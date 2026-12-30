#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ehr_push;
pub mod observability;
pub mod security;
pub mod store;

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use flapguard_audit::{AuditEntry, DualSignedLedger, VerificationSummary, sha512_hex};
use flapguard_core::{
    ArtifactCode, ClassMask, ConformalDecision, GateDecision, RawVitals, RecommendedCheck,
    ValidatedVitals, build_mondrian_set, can_discharge, evaluate_physiological_gate, modality_bits,
    recommend_next_best_check,
};
use flapguard_dsp::doppler::{DopplerAcousticReport, analyze_doppler_audio};
use flapguard_dsp::rppg::{AetherPerfusionReport, analyze_aether_grid};
use flapguard_fhir::cbom::{CbomContext, generate_cyclonedx_1_7_cbom};
use flapguard_fhir::r4::{
    FhirAssessmentSnapshot, build_capability_statement, build_smart_configuration,
};
use flapguard_fhir::validator::build_validated_perfusion_fhir_bundle;
use flapguard_inference::manifest::ModelReleaseManifest;
#[cfg(feature = "onnx-runtime")]
use flapguard_inference::{MultimodalTensors, OnnxMultimodalEngine};
use futures_util::StreamExt as _;
use observability::{RateLimiter, ServerMetrics};
use security::{
    AuthError, AuthPolicy, AuthenticatedClinician, KeystoreKek, SecurityConfig,
    build_strict_cors_layer, current_epoch_secs, ed25519_to_jwk, required_scopes_for_path,
};
use serde::{Deserialize, Serialize};
use store::{AtomicClinicalCommit, ClinicalStore, IdempotencyRecord, PatientAssessmentRecord};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;

const DEFAULT_IDEMPOTENCY_TTL_SECS: u64 = 86_400;

/// Runtime-agnostic inference boundary mirroring `v3/contracts/wit/flapguard.wit`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelScores {
    pub p_normal: f64,
    pub p_venous: f64,
    pub p_arterial: f64,
    pub ood_distance: f64,
}

/// Unified multimodal inference input carrying validated vitals, optional DSP vectors,
/// and optional raw PNG/JPEG flap + control skin image bytes.
#[derive(Debug, Clone, Copy)]
pub struct MultimodalInferenceInput<'a> {
    pub vitals: ValidatedVitals,
    pub hours_post_op: f64,
    pub rppg_features: Option<[f32; 4]>,
    pub audio_features: Option<[f32; 8]>,
    pub flap_image_bytes: Option<&'a [u8]>,
    pub control_image_bytes: Option<&'a [u8]>,
}

/// Runtime model calibration & governance metadata loaded from a verified `ModelReleaseManifest`.
#[derive(Debug, Clone)]
pub struct ModelCalibrationPolicy {
    pub mondrian_quantiles: [f64; 3],
    pub ood_distance_threshold: f64,
    pub data_provenance: String,
    pub clinical_deployment_eligible: bool,
}

impl Default for ModelCalibrationPolicy {
    fn default() -> Self {
        Self {
            mondrian_quantiles: [0.85, 0.85, 0.85],
            ood_distance_threshold: 1_000.0,
            data_provenance: "uncalibrated_default".to_owned(),
            clinical_deployment_eligible: false,
        }
    }
}

impl From<&ModelReleaseManifest> for ModelCalibrationPolicy {
    fn from(m: &ModelReleaseManifest) -> Self {
        Self {
            mondrian_quantiles: m.mondrian_quantiles,
            ood_distance_threshold: m.ood_distance_threshold,
            data_provenance: m.data_provenance.clone(),
            clinical_deployment_eligible: m.clinical_deployment_eligible,
        }
    }
}

pub trait InferencePort: Send + Sync {
    fn model_id(&self) -> &str;
    fn calibration_policy(&self) -> ModelCalibrationPolicy {
        ModelCalibrationPolicy::default()
    }
    fn score_multimodal(&self, input: MultimodalInferenceInput<'_>) -> Result<ModelScores, String>;
}

/// Deterministic physiological calibration adapter used when no ONNX artifact is mounted.
#[derive(Debug, Default)]
pub struct CalibratedBaselinePort;

impl InferencePort for CalibratedBaselinePort {
    fn model_id(&self) -> &str {
        "calibrated-baseline-port-v3.0"
    }

    fn score_multimodal(&self, input: MultimodalInferenceInput<'_>) -> Result<ModelScores, String> {
        let dt = input.vitals.temp_delta_c.unwrap_or(0.5);
        let spo2 = input.vitals.tissue_spo2_pct.unwrap_or(94.0);
        let doppler = input.vitals.doppler_flow_cms.unwrap_or(18.0);

        let venous_signal = (dt - 1.4).max(0.0) * 1.1 + (88.0 - spo2).max(0.0) * 0.14;
        let arterial_signal = (11.0 - doppler).max(0.0) * 0.35 + (dt - 2.0).max(0.0) * 0.7;

        let e_norm = (2.2 - venous_signal - arterial_signal)
            .clamp(-10.0, 10.0)
            .exp();
        let e_ven = (venous_signal - 0.3).clamp(-10.0, 10.0).exp();
        let e_art = (arterial_signal - 0.5).clamp(-10.0, 10.0).exp();
        let denom = e_norm + e_ven + e_art;

        Ok(ModelScores {
            p_normal: e_norm / denom,
            p_venous: e_ven / denom,
            p_arterial: e_art / denom,
            ood_distance: 0.15,
        })
    }
}

/// Production ONNX Runtime adapter executing exported PyTorch multimodal neural networks
/// inside the Rust Axum server behind `flapguard-core` formal safety guards.
#[cfg(feature = "onnx-runtime")]
pub struct OnnxInferencePort {
    engine: OnnxMultimodalEngine,
}

#[cfg(feature = "onnx-runtime")]
impl OnnxInferencePort {
    pub fn from_file(model_path: impl AsRef<FsPath>, image_size: usize) -> Result<Self, String> {
        let engine = OnnxMultimodalEngine::from_file(model_path, image_size)
            .map_err(|e| format!("Failed to mount ONNX model: {e}"))?;
        Ok(Self { engine })
    }

    pub fn from_manifest(
        manifest_path: impl AsRef<FsPath>,
        required_ed25519_pk_hex: Option<&str>,
        required_ml_dsa_87_pk_hex: Option<&str>,
    ) -> Result<Self, String> {
        let engine = OnnxMultimodalEngine::from_manifest(
            manifest_path,
            required_ed25519_pk_hex,
            required_ml_dsa_87_pk_hex,
        )
        .map_err(|e| format!("Failed to mount manifest-verified ONNX model: {e}"))?;
        Ok(Self { engine })
    }
}

#[cfg(feature = "onnx-runtime")]
impl InferencePort for OnnxInferencePort {
    fn model_id(&self) -> &str {
        self.engine.model_tag()
    }

    fn calibration_policy(&self) -> ModelCalibrationPolicy {
        self.engine.manifest().map_or_else(
            ModelCalibrationPolicy::default,
            ModelCalibrationPolicy::from,
        )
    }

    fn score_multimodal(&self, input: MultimodalInferenceInput<'_>) -> Result<ModelScores, String> {
        let mut tensors = MultimodalTensors::from_validated_vitals(
            input.vitals,
            input.hours_post_op,
            self.engine.image_size(),
        )
        .with_encoded_images(input.flap_image_bytes, input.control_image_bytes)
        .map_err(|e| format!("invalid_image: {e}"))?;

        if let Some(rppg) = input.rppg_features {
            tensors.rppg_features = rppg;
        }
        if let Some(audio) = input.audio_features {
            tensors.audio_features = audio;
        }

        match self.engine.infer(tensors) {
            Ok(out) => Ok(ModelScores {
                p_normal: out.p_normal,
                p_venous: out.p_venous,
                p_arterial: out.p_arterial,
                ood_distance: out.ood_distance,
            }),
            Err(_) => Ok(ModelScores {
                p_normal: f64::NAN,
                p_venous: f64::NAN,
                p_arterial: f64::NAN,
                ood_distance: f64::INFINITY,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WardEvent {
    pub event_type: String,
    pub patient_id: String,
    pub summary: String,
    pub audit_seq: u64,
}

/// Single coordinated state struct guarded by one mutex to eliminate TOCTOU
/// idempotency races, lock-ordering deadlocks, and memory/disk split-brain.
pub struct ClinicalLedgerState {
    pub ledger: DualSignedLedger,
    pub open_alerts: HashMap<String, u32>,
    pub latest_fhir_bundles: HashMap<String, serde_json::Value>,
    pub patient_history: HashMap<String, Vec<PatientAssessmentRecord>>,
    pub idempotency_cache: HashMap<String, IdempotencyRecord>,
}

pub fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

/// Fail-closed ONNX inference loader supporting `FLAPGUARD_REQUIRE_ONNX=1` and
/// `FLAPGUARD_REQUIRE_SIGNED_MANIFEST=1` so production deployments never silently
/// downgrade to heuristic baseline scoring when neural artifacts are missing.
#[cfg(feature = "onnx-runtime")]
pub fn resolve_inference_port(
    candidate_manifest: &FsPath,
    candidate_model: &FsPath,
    image_size: usize,
    req_ed_pk: Option<&str>,
    req_pqc_pk: Option<&str>,
    require_onnx: bool,
    require_signed_manifest: bool,
) -> Result<(Arc<dyn InferencePort>, String), String> {
    if candidate_manifest.exists() {
        let port = OnnxInferencePort::from_manifest(candidate_manifest, req_ed_pk, req_pqc_pk)?;
        let cal = port.calibration_policy();
        let msg = format!(
            "Mounted manifest-verified ONNX model: {} (provenance={}, clinical_eligible={}, q={:?}, ood_max={:.2})",
            port.model_id(),
            cal.data_provenance,
            cal.clinical_deployment_eligible,
            cal.mondrian_quantiles,
            cal.ood_distance_threshold
        );
        return Ok((Arc::new(port), msg));
    }
    if require_signed_manifest {
        return Err(format!(
            "Refusing to boot: FLAPGUARD_REQUIRE_SIGNED_MANIFEST=1 requires a dual-signed manifest at {}",
            candidate_manifest.display()
        ));
    }
    if candidate_model.exists() {
        let port = OnnxInferencePort::from_file(candidate_model, image_size)?;
        let msg = format!(
            "Mounted live ONNX multimodal neural network: {} ({})",
            port.model_id(),
            candidate_model.display()
        );
        return Ok((Arc::new(port), msg));
    }
    if require_onnx {
        return Err(format!(
            "Refusing to boot: FLAPGUARD_REQUIRE_ONNX=1 forbids baseline fallback and no ONNX model was found at {} (or manifest at {})",
            candidate_model.display(),
            candidate_manifest.display()
        ));
    }
    Ok((
        Arc::new(CalibratedBaselinePort),
        format!(
            "No ONNX artifact found at {}; using calibrated baseline port.",
            candidate_model.display()
        ),
    ))
}

pub struct AppState {
    pub inference: Arc<dyn InferencePort>,
    pub clinical: Mutex<ClinicalLedgerState>,
    pub store: Option<ClinicalStore>,
    pub keystore_mode: String,
    pub phi_at_rest_encryption: String,
    pub events_tx: broadcast::Sender<WardEvent>,
    pub mondrian_quantiles: [f64; 3],
    pub ood_distance_threshold: f64,
    pub model_provenance: String,
    pub clinical_deployment_eligible: bool,
    pub public_base_url: String,
    pub auth_policy: AuthPolicy,
    pub security_config: SecurityConfig,
    pub idempotency_ttl_secs: u64,
    pub rate_limiter: RateLimiter,
    pub metrics: ServerMetrics,
}

fn idempotency_ttl_from_env() -> u64 {
    std::env::var("FLAPGUARD_IDEMPOTENCY_TTL_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(DEFAULT_IDEMPOTENCY_TTL_SECS)
}

impl AppState {
    /// Ephemeral in-memory state for fast isolated tests (loopback dev policy).
    pub fn new(inference: Arc<dyn InferencePort>) -> Result<Arc<Self>, String> {
        Self::new_with_security(
            inference,
            AuthPolicy::LocalDevLoopbackOnly,
            SecurityConfig::default(),
        )
    }

    pub fn new_with_security(
        inference: Arc<dyn InferencePort>,
        auth_policy: AuthPolicy,
        security_config: SecurityConfig,
    ) -> Result<Arc<Self>, String> {
        let ledger = DualSignedLedger::new().map_err(|e| format!("Audit init failed: {e:?}"))?;
        let (events_tx, _) = broadcast::channel(128);
        let public_base_url = std::env::var("FLAPGUARD_PUBLIC_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8080".to_owned());
        let cal = inference.calibration_policy();
        Ok(Arc::new(Self {
            inference,
            clinical: Mutex::new(ClinicalLedgerState {
                ledger,
                open_alerts: HashMap::new(),
                latest_fhir_bundles: HashMap::new(),
                patient_history: HashMap::new(),
                idempotency_cache: HashMap::new(),
            }),
            store: None,
            keystore_mode: "ephemeral-in-memory".to_owned(),
            phi_at_rest_encryption: "ephemeral-in-memory".to_owned(),
            events_tx,
            mondrian_quantiles: cal.mondrian_quantiles,
            ood_distance_threshold: cal.ood_distance_threshold,
            model_provenance: cal.data_provenance,
            clinical_deployment_eligible: cal.clinical_deployment_eligible,
            public_base_url,
            auth_policy,
            security_config,
            idempotency_ttl_secs: idempotency_ttl_from_env(),
            rate_limiter: RateLimiter::from_env(),
            metrics: ServerMetrics::default(),
        }))
    }

    /// Production ACID persistent state backed by `redb 5.0.1` (default loopback policy).
    pub fn with_redb(
        inference: Arc<dyn InferencePort>,
        db_path: impl AsRef<FsPath>,
    ) -> Result<Arc<Self>, String> {
        Self::with_redb_full(
            inference,
            db_path,
            AuthPolicy::LocalDevLoopbackOnly,
            SecurityConfig::from_env(),
            &KeystoreKek::DevLoopbackPlaintext,
            idempotency_ttl_from_env(),
            RateLimiter::from_env(),
        )
    }

    /// Backwards-compatible constructor using loopback dev keystore unless overridden via `with_redb_full`.
    pub fn with_redb_and_security(
        inference: Arc<dyn InferencePort>,
        db_path: impl AsRef<FsPath>,
        auth_policy: AuthPolicy,
        security_config: SecurityConfig,
    ) -> Result<Arc<Self>, String> {
        Self::with_redb_full(
            inference,
            db_path,
            auth_policy,
            security_config,
            &KeystoreKek::DevLoopbackPlaintext,
            idempotency_ttl_from_env(),
            RateLimiter::from_env(),
        )
    }

    /// Full production ACID persistent state with AES-256-GCM envelope keystore sealing,
    /// startup idempotency TTL pruning, SMART OAuth2 JWT enforcement, and bounded rate limiting.
    pub fn with_redb_full(
        inference: Arc<dyn InferencePort>,
        db_path: impl AsRef<FsPath>,
        auth_policy: AuthPolicy,
        security_config: SecurityConfig,
        kek: &KeystoreKek,
        idempotency_ttl_secs: u64,
        rate_limiter: RateLimiter,
    ) -> Result<Arc<Self>, String> {
        let store = ClinicalStore::open(db_path)?;
        let keys = store.load_or_create_keys(kek)?;
        let entries = store.load_audit_entries()?;
        let ledger = DualSignedLedger::from_key_material_and_entries(keys, entries)
            .map_err(|e| format!("Persisted PQC audit chain integrity failure: {e:?}"))?;
        let open_alerts = store.load_open_alerts()?;
        let latest_fhir_bundles = store.load_fhir_bundles()?;
        let patient_history = store.load_patient_history()?;
        let mut idempotency_cache = store.load_idempotency_records()?;

        let now_secs = current_epoch_secs();
        let ttl = idempotency_ttl_secs.max(1);
        let expired: Vec<String> = idempotency_cache
            .iter()
            .filter(|(_, r)| is_idempotency_expired(r, now_secs, ttl))
            .map(|(k, _)| k.clone())
            .collect();
        if !expired.is_empty() {
            store.prune_idempotency_keys(&expired)?;
            for k in &expired {
                idempotency_cache.remove(k);
            }
        }

        let (events_tx, _) = broadcast::channel(128);
        let public_base_url = std::env::var("FLAPGUARD_PUBLIC_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8080".to_owned());

        let phi_at_rest_encryption = store.phi_encryption_mode().to_owned();
        let cal = inference.calibration_policy();
        Ok(Arc::new(Self {
            inference,
            clinical: Mutex::new(ClinicalLedgerState {
                ledger,
                open_alerts,
                latest_fhir_bundles,
                patient_history,
                idempotency_cache,
            }),
            store: Some(store),
            keystore_mode: kek.mode_label().to_owned(),
            phi_at_rest_encryption,
            events_tx,
            mondrian_quantiles: cal.mondrian_quantiles,
            ood_distance_threshold: cal.ood_distance_threshold,
            model_provenance: cal.data_provenance,
            clinical_deployment_eligible: cal.clinical_deployment_eligible,
            public_base_url,
            auth_policy,
            security_config,
            idempotency_ttl_secs: ttl,
            rate_limiter,
            metrics: ServerMetrics::default(),
        }))
    }

    pub fn audit_entry_count(&self) -> usize {
        self.clinical.lock().map_or(0, |g| g.ledger.entries().len())
    }

    pub fn audit_entries_snapshot(&self) -> Vec<AuditEntry> {
        self.clinical
            .lock()
            .map_or_else(|_| Vec::new(), |g| g.ledger.entries().to_vec())
    }
}

#[derive(Debug, Deserialize)]
pub struct EvaluateAssessmentRequest {
    pub patient_id: String,
    pub actor_id: String,
    pub hours_post_op: f64,
    pub flap_temp_c: Option<f64>,
    pub control_temp_c: Option<f64>,
    pub tissue_spo2_pct: Option<f64>,
    pub doppler_flow_cms: Option<f64>,
    #[serde(default)]
    pub has_raw_photo: bool,
    #[serde(default)]
    pub has_video_rppg: bool,
    #[serde(default)]
    pub has_doppler_audio: bool,
    #[serde(default)]
    pub rppg_features: Option<[f32; 4]>,
    #[serde(default)]
    pub audio_features: Option<[f32; 8]>,
    #[serde(default)]
    pub flap_image_b64: Option<String>,
    #[serde(default)]
    pub control_image_b64: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RppgAnalyzeRequest {
    pub fps: f64,
    pub flap_patches_rgb: Vec<Vec<[f64; 3]>>,
    pub ref_patches_rgb: Vec<Vec<[f64; 3]>>,
}

#[derive(Debug, Deserialize)]
pub struct DopplerAnalyzeRequest {
    pub sample_rate_hz: u32,
    pub pcm: Vec<f32>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EvaluateAssessmentResponse {
    pub outcome: String,
    pub alarm_suppressed: bool,
    pub artifact_code: Option<String>,
    pub model_id: Option<String>,
    pub conformal_set: Vec<String>,
    pub ambiguous: bool,
    pub abstained_ood: bool,
    pub next_best_check: Option<String>,
    pub open_alerts_for_patient: u32,
    pub audit_seq: u64,
}

#[derive(Debug, Deserialize)]
pub struct ResolveAlertsRequest {
    pub actor_id: String,
    pub clinical_note: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ResolveAlertsResponse {
    pub patient_id: String,
    pub previous_open_alerts: u32,
    pub open_alerts: u32,
    pub audit_seq: u64,
}

#[derive(Debug, Deserialize)]
pub struct DischargeRequest {
    pub actor_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DischargeResponse {
    pub patient_id: String,
    pub discharged: bool,
    pub open_alerts: u32,
    pub message: String,
    pub audit_seq: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub safety_kernel: String,
    pub inference_port: String,
    pub model_provenance: String,
    pub clinical_deployment_eligible: bool,
    pub persistence: String,
    pub keystore_mode: String,
    pub phi_at_rest_encryption: String,
    pub auth_mode: String,
    pub pqc_audit: String,
    pub audit_entries: usize,
    pub audit_intact: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PatientRosterSummary {
    pub patient_id: String,
    pub open_alerts: u32,
    pub assessment_count: usize,
    pub latest_outcome: Option<String>,
    pub latest_conformal_set: Vec<String>,
    pub last_audit_seq: u64,
    pub last_timestamp_epoch_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WardRosterResponse {
    pub total_patients: usize,
    pub patients: Vec<PatientRosterSummary>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PatientHistoryResponse {
    pub patient_id: String,
    pub open_alerts: u32,
    pub total_assessments: usize,
    pub assessments: Vec<PatientAssessmentRecord>,
}

#[derive(Debug, Deserialize)]
pub struct AuditEntriesQuery {
    #[serde(default)]
    pub after_seq: u64,
    #[serde(default = "default_audit_page_limit")]
    pub limit: usize,
}

fn default_audit_page_limit() -> usize {
    100
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AuditEntriesPageResponse {
    pub total_entries: usize,
    pub returned: usize,
    pub entries: Vec<AuditEntry>,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = build_strict_cors_layer(&state.security_config.allowed_origins);

    let public_routes = Router::new()
        .route("/health", get(health_handler))
        .route("/.well-known/jwks.json", get(jwks_handler))
        .route("/fhir/metadata", get(fhir_metadata_handler))
        .route(
            "/fhir/.well-known/smart-configuration",
            get(smart_configuration_handler),
        )
        .layer(DefaultBodyLimit::max(64 * 1024));

    let clinical_protected = Router::new()
        .route(
            "/v3/assessments/evaluate",
            post(evaluate_assessment_handler),
        )
        .route("/v3/patients", get(ward_roster_handler))
        .route(
            "/v3/patients/{patient_id}/assessments",
            get(patient_history_handler),
        )
        .route(
            "/v3/patients/{patient_id}/alerts/resolve",
            post(resolve_alerts_handler),
        )
        .route(
            "/v3/patients/{patient_id}/discharge",
            post(discharge_handler),
        )
        .route("/v3/audit/verify", get(verify_audit_handler))
        .route("/v3/audit/entries", get(audit_entries_handler))
        .route("/v3/compliance/cbom", get(cbom_handler))
        .route("/v3/stream", get(sse_stream_handler))
        .route("/metrics", get(metrics_handler))
        .route(
            "/fhir/Patient/{patient_id}/$perfusion-bundle",
            get(fhir_patient_bundle_handler),
        )
        .layer(DefaultBodyLimit::max(256 * 1024));

    let multimodal_protected = Router::new()
        .route(
            "/v3/assessments/evaluate-multimodal",
            post(evaluate_assessment_handler),
        )
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024));

    let dsp_protected = Router::new()
        .route("/v3/dsp/rppg", post(analyze_rppg_handler))
        .route("/v3/dsp/doppler", post(analyze_doppler_handler))
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024));

    let protected_routes = clinical_protected
        .merge(multimodal_protected)
        .merge(dsp_protected)
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            smart_auth_middleware,
        ));

    public_routes
        .merge(protected_routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            telemetry_and_security_headers_middleware,
        ))
        .layer(cors)
        .with_state(state)
}

async fn telemetry_and_security_headers_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    state.metrics.inc_requests();
    let is_sse = req.uri().path().starts_with("/v3/stream");
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if is_sse {
            "no-cache, no-store, no-transform"
        } else {
            "no-store"
        }),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=(), usb=()"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    res
}

async fn rate_limit_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let client_key = req
        .extensions()
        .get::<AuthenticatedClinician>()
        .map(|c| format!("sub:{}", c.subject))
        .or_else(|| {
            req.headers()
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(',').next())
                .map(|ip| format!("ip:{}", ip.trim()))
        })
        .unwrap_or_else(|| "local-default".to_owned());

    if let Err(retry_after) = state.rate_limiter.check(&client_key) {
        state.metrics.inc_rate_limited();
        let retry_val = HeaderValue::from_str(&retry_after.to_string())
            .unwrap_or_else(|_| HeaderValue::from_static("60"));
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_val)],
            Json(serde_json::json!({
                "error": "rate_limit_exceeded",
                "retry_after_secs": retry_after
            })),
        )
            .into_response();
    }

    next.run(req).await
}

async fn smart_auth_middleware(
    State(state): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let AuthPolicy::StrictSmartJwt(ref verifier) = state.auth_policy else {
        return next.run(req).await;
    };

    let bearer = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let Some(token) = bearer else {
        state.metrics.inc_auth_rejected();
        return auth_error_response(StatusCode::UNAUTHORIZED, &AuthError::MissingBearerToken);
    };

    let clinician = match verifier.verify_token(token, current_epoch_secs()) {
        Ok(c) => c,
        Err(err) => {
            state.metrics.inc_auth_rejected();
            return auth_error_response(StatusCode::UNAUTHORIZED, &err);
        }
    };

    let required = required_scopes_for_path(req.uri().path());
    if !clinician.has_any_scope(required) {
        state.metrics.inc_auth_rejected();
        return auth_error_response(
            StatusCode::FORBIDDEN,
            &AuthError::InsufficientScope { required },
        );
    }

    req.extensions_mut().insert(clinician);
    next.run(req).await
}

fn auth_error_response(status: StatusCode, err: &AuthError) -> Response {
    (
        status,
        [(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static(r#"Bearer realm="flapguard-v3-smart""#),
        )],
        Json(serde_json::json!({
            "error": err.label(),
            "status": status.as_u16()
        })),
    )
        .into_response()
}

fn internal_error_response(msg: &str) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "error": msg })),
    )
        .into_response()
}

fn effective_actor_id(
    verified: Option<&AuthenticatedClinician>,
    requested_actor_id: &str,
) -> String {
    verified.map_or_else(|| requested_actor_id.to_owned(), |c| c.subject.clone())
}

fn extract_scoped_idempotency_key(headers: &HeaderMap, route_scope: &str) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|raw| raw.trim().trim_matches('"').trim())
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(|k| format!("{route_scope}:{k}"))
}

fn is_idempotency_expired(rec: &IdempotencyRecord, now_secs: u64, ttl_secs: u64) -> bool {
    rec.created_epoch_secs > 0 && now_secs.saturating_sub(rec.created_epoch_secs) >= ttl_secs
}

fn collect_expired_idempotency_keys(
    guard: &ClinicalLedgerState,
    now_secs: u64,
    ttl_secs: u64,
) -> Vec<String> {
    guard
        .idempotency_cache
        .iter()
        .filter(|(_, r)| is_idempotency_expired(r, now_secs, ttl_secs))
        .take(64)
        .map(|(k, _)| k.clone())
        .collect()
}

fn check_idempotency_hit(
    guard: &ClinicalLedgerState,
    scoped_key: Option<&str>,
    payload_fp: Option<&str>,
    now_secs: u64,
    ttl_secs: u64,
    metrics: &ServerMetrics,
) -> Option<Response> {
    let (Some(key), Some(fp)) = (scoped_key, payload_fp) else {
        return None;
    };
    let existing = guard.idempotency_cache.get(key)?;
    if is_idempotency_expired(existing, now_secs, ttl_secs) {
        return None;
    }
    if existing.payload_sha512 != fp {
        return Some(
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({
                    "error": "idempotency_key_payload_mismatch",
                    "detail": "Idempotency-Key was previously used with a different clinical payload."
                })),
            )
                .into_response(),
        );
    }
    metrics.inc_idempotent_replays();
    let status = StatusCode::from_u16(existing.status_code).unwrap_or(StatusCode::OK);
    Some(
        (
            status,
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                ),
                (
                    HeaderName::from_static("x-idempotent-replay"),
                    HeaderValue::from_static("true"),
                ),
            ],
            existing.response_json.clone(),
        )
            .into_response(),
    )
}

fn assessment_fingerprint(actor_id: &str, req: &EvaluateAssessmentRequest) -> String {
    let mut bytes = Vec::with_capacity(256);
    bytes.extend_from_slice(actor_id.as_bytes());
    bytes.push(b'|');
    bytes.extend_from_slice(req.patient_id.as_bytes());
    bytes.push(b'|');
    bytes.extend_from_slice(&req.hours_post_op.to_bits().to_be_bytes());
    for opt in [
        req.flap_temp_c,
        req.control_temp_c,
        req.tissue_spo2_pct,
        req.doppler_flow_cms,
    ] {
        match opt {
            Some(v) => {
                bytes.push(1);
                bytes.extend_from_slice(&v.to_bits().to_be_bytes());
            }
            None => bytes.push(0),
        }
    }
    bytes.push(u8::from(req.has_raw_photo));
    bytes.push(u8::from(req.has_video_rppg));
    bytes.push(u8::from(req.has_doppler_audio));
    if let Some(arr) = req.rppg_features {
        bytes.push(1);
        for v in arr {
            bytes.extend_from_slice(&v.to_bits().to_be_bytes());
        }
    } else {
        bytes.push(0);
    }
    if let Some(arr) = req.audio_features {
        bytes.push(1);
        for v in arr {
            bytes.extend_from_slice(&v.to_bits().to_be_bytes());
        }
    } else {
        bytes.push(0);
    }
    for opt_img in [&req.flap_image_b64, &req.control_image_b64] {
        match opt_img {
            Some(s) => {
                bytes.push(1);
                bytes.extend_from_slice(sha512_hex(s.as_bytes()).as_bytes());
            }
            None => bytes.push(0),
        }
    }
    sha512_hex(&bytes)
}

/// Constant-time O(1) liveness probe (zero O(N) ML-DSA-65 stalls under load).
async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (entries, intact) = state
        .clinical
        .lock()
        .map_or((0, false), |g| g.ledger.head_integrity_o1());
    Json(HealthResponse {
        status: if intact {
            "ok".to_owned()
        } else {
            "degraded".to_owned()
        },
        safety_kernel: "flapguard-core-no_std-v3".to_owned(),
        inference_port: state.inference.model_id().to_owned(),
        model_provenance: state.model_provenance.clone(),
        clinical_deployment_eligible: state.clinical_deployment_eligible,
        persistence: if state.store.is_some() {
            "redb-5.0-acid".to_owned()
        } else {
            "in-memory".to_owned()
        },
        keystore_mode: state.keystore_mode.clone(),
        phi_at_rest_encryption: state.phi_at_rest_encryption.clone(),
        auth_mode: state.auth_policy.mode_label().to_owned(),
        pqc_audit: "SHA-512 + Ed25519 + NIST-FIPS-204-ML-DSA-87 (CNSA 2.0 Level 5)".to_owned(),
        audit_entries: entries,
        audit_intact: intact,
    })
}

async fn metrics_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (audit_entries, open_patients) = state.clinical.lock().map_or((0, 0), |g| {
        let open = g.open_alerts.values().filter(|&&c| c > 0).count();
        (g.ledger.entries().len(), open)
    });
    let body = state
        .metrics
        .render_prometheus(audit_entries, open_patients);
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
        )],
        body,
    )
}

async fn jwks_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut keys = Vec::new();
    if let Ok(guard) = state.clinical.lock() {
        let (ed_hex, _) = guard.ledger.public_key_metadata();
        if let Ok(bytes) = hex::decode(ed_hex)
            && let Ok(arr) = <[u8; 32]>::try_from(bytes.as_slice())
        {
            keys.push(ed25519_to_jwk(&arr, "flapguard-audit-ed25519"));
        }
    }
    if let AuthPolicy::StrictSmartJwt(ref verifier) = state.auth_policy {
        keys.extend(verifier.jwks());
    }
    Json(serde_json::json!({ "keys": keys }))
}

async fn ward_roster_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let Ok(guard) = state.clinical.lock() else {
        return internal_error_response("clinical_state_lock_poisoned");
    };
    let mut patient_ids: HashSet<&str> = HashSet::new();
    for k in guard.patient_history.keys() {
        patient_ids.insert(k.as_str());
    }
    for k in guard.open_alerts.keys() {
        patient_ids.insert(k.as_str());
    }

    let mut patients: Vec<PatientRosterSummary> = patient_ids
        .into_iter()
        .map(|pid| {
            let open_alerts = guard.open_alerts.get(pid).copied().unwrap_or(0);
            let hist = guard.patient_history.get(pid);
            let latest = hist.and_then(|v| v.last());
            PatientRosterSummary {
                patient_id: pid.to_owned(),
                open_alerts,
                assessment_count: hist.map_or(0, Vec::len),
                latest_outcome: latest.map(|r| r.outcome.clone()),
                latest_conformal_set: latest.map_or_else(Vec::new, |r| r.conformal_set.clone()),
                last_audit_seq: latest.map_or(0, |r| r.audit_seq),
                last_timestamp_epoch_ms: latest.map_or(0, |r| r.timestamp_epoch_ms),
            }
        })
        .collect();

    patients.sort_by(|a, b| {
        b.open_alerts
            .cmp(&a.open_alerts)
            .then_with(|| b.last_audit_seq.cmp(&a.last_audit_seq))
            .then_with(|| a.patient_id.cmp(&b.patient_id))
    });

    (
        StatusCode::OK,
        Json(WardRosterResponse {
            total_patients: patients.len(),
            patients,
        }),
    )
        .into_response()
}

async fn patient_history_handler(
    State(state): State<Arc<AppState>>,
    Path(patient_id): Path<String>,
) -> impl IntoResponse {
    let Ok(guard) = state.clinical.lock() else {
        return internal_error_response("clinical_state_lock_poisoned");
    };
    let assessments = guard
        .patient_history
        .get(&patient_id)
        .cloned()
        .unwrap_or_default();
    let open_alerts = guard.open_alerts.get(&patient_id).copied().unwrap_or(0);
    (
        StatusCode::OK,
        Json(PatientHistoryResponse {
            patient_id,
            open_alerts,
            total_assessments: assessments.len(),
            assessments,
        }),
    )
        .into_response()
}

async fn audit_entries_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<AuditEntriesQuery>,
) -> impl IntoResponse {
    let Ok(guard) = state.clinical.lock() else {
        return internal_error_response("clinical_state_lock_poisoned");
    };
    let total_entries = guard.ledger.entries().len();
    let entries = guard.ledger.entries_page(q.after_seq, q.limit);
    (
        StatusCode::OK,
        Json(AuditEntriesPageResponse {
            total_entries,
            returned: entries.len(),
            entries,
        }),
    )
        .into_response()
}

async fn evaluate_assessment_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    auth: Option<Extension<AuthenticatedClinician>>,
    Json(req): Json<EvaluateAssessmentRequest>,
) -> Response {
    let actor_id = effective_actor_id(auth.as_ref().map(|e| &e.0), &req.actor_id);
    let scoped_key = extract_scoped_idempotency_key(&headers, "POST:/v3/assessments/evaluate");
    let payload_fp = scoped_key
        .as_ref()
        .map(|_| assessment_fingerprint(&actor_id, &req));
    let now_secs = current_epoch_secs();

    if let Ok(guard) = state.clinical.lock()
        && let Some(replay) = check_idempotency_hit(
            &guard,
            scoped_key.as_deref(),
            payload_fp.as_deref(),
            now_secs,
            state.idempotency_ttl_secs,
            &state.metrics,
        )
    {
        return replay;
    }

    let gate = evaluate_physiological_gate(RawVitals {
        flap_temp_c: req.flap_temp_c,
        control_temp_c: req.control_temp_c,
        tissue_spo2_pct: req.tissue_spo2_pct,
        doppler_flow_cms: req.doppler_flow_cms,
    });

    let precomputed = match gate {
        GateDecision::InsufficientModalities { provided } => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({
                    "error": "insufficient_modalities",
                    "provided": provided,
                    "required": 2
                })),
            )
                .into_response();
        }
        GateDecision::Artifact(code) => Err(code),
        GateDecision::Valid(validated) => {
            let flap_img_bytes = match req.flap_image_b64.as_deref() {
                Some(b64) if !b64.trim().is_empty() => match BASE64_STD.decode(b64.trim()) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        return (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            Json(serde_json::json!({
                                "error": "invalid_flap_image_base64",
                                "detail": e.to_string()
                            })),
                        )
                            .into_response();
                    }
                },
                _ => None,
            };
            let ctrl_img_bytes = match req.control_image_b64.as_deref() {
                Some(b64) if !b64.trim().is_empty() => match BASE64_STD.decode(b64.trim()) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        return (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            Json(serde_json::json!({
                                "error": "invalid_control_image_base64",
                                "detail": e.to_string()
                            })),
                        )
                            .into_response();
                    }
                },
                _ => None,
            };

            let scores = match state.inference.score_multimodal(MultimodalInferenceInput {
                vitals: validated,
                hours_post_op: req.hours_post_op,
                rppg_features: req.rppg_features,
                audio_features: req.audio_features,
                flap_image_bytes: flap_img_bytes.as_deref(),
                control_image_bytes: ctrl_img_bytes.as_deref(),
            }) {
                Ok(s) => s,
                Err(err) => {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(serde_json::json!({
                            "error": "multimodal_input_rejected",
                            "detail": err
                        })),
                    )
                        .into_response();
                }
            };

            let conf = if !scores.ood_distance.is_finite()
                || scores.ood_distance > state.ood_distance_threshold
            {
                ConformalDecision::AbstainOutOfDistribution
            } else {
                build_mondrian_set(
                    [scores.p_normal, scores.p_venous, scores.p_arterial],
                    state.mondrian_quantiles,
                )
            };
            Ok((validated, scores, conf))
        }
    };

    let mut guard = match state.clinical.lock() {
        Ok(g) => g,
        Err(_) => return internal_error_response("clinical_state_lock_poisoned"),
    };

    if let Some(replay) = check_idempotency_hit(
        &guard,
        scoped_key.as_deref(),
        payload_fp.as_deref(),
        now_secs,
        state.idempotency_ttl_secs,
        &state.metrics,
    ) {
        return replay;
    }

    let effective_ms = now_epoch_ms();
    let (
        status,
        body_json,
        prepared_entry,
        next_alerts,
        fhir_bundle,
        history_rec,
        ward_event,
        was_artifact,
    ) = match precomputed {
        Err(code) => {
            let code_str = artifact_label(code).to_owned();
            let payload = format!("patient={}|artifact={code_str}", req.patient_id);
            let Ok(entry) = guard.ledger.prepare_entry(
                "sensor_artifact_suppressed",
                &actor_id,
                payload.as_bytes(),
            ) else {
                return internal_error_response("audit_signing_failed");
            };
            let open_alerts = guard.open_alerts.get(&req.patient_id).copied().unwrap_or(0);
            let audit_seq = entry.seq;
            let Ok(bundle) = build_validated_perfusion_fhir_bundle(&FhirAssessmentSnapshot {
                patient_id: req.patient_id.clone(),
                actor_id: actor_id.clone(),
                assessment_id: format!("{}-{audit_seq}", req.patient_id),
                effective_epoch_ms: effective_ms,
                validated_vitals: None,
                flap_temp_c: req.flap_temp_c,
                control_temp_c: req.control_temp_c,
                artifact_code: Some(code_str.clone()),
                conformal_set: Vec::new(),
                ambiguous: false,
                abstained_ood: false,
                next_best_check: None,
                model_id: None,
                audit_seq,
            }) else {
                return internal_error_response("fhir_r4_validation_failed");
            };
            let hist = PatientAssessmentRecord {
                audit_seq,
                timestamp_epoch_ms: effective_ms,
                patient_id: req.patient_id.clone(),
                actor_id: actor_id.clone(),
                hours_post_op: req.hours_post_op,
                flap_temp_c: req.flap_temp_c,
                control_temp_c: req.control_temp_c,
                temp_delta_c: None,
                tissue_spo2_pct: req.tissue_spo2_pct,
                doppler_flow_cms: req.doppler_flow_cms,
                outcome: "artifact".to_owned(),
                artifact_code: Some(code_str.clone()),
                model_id: None,
                conformal_set: Vec::new(),
                ambiguous: false,
                abstained_ood: false,
                next_best_check: None,
                open_alerts_after: open_alerts,
            };
            let resp = EvaluateAssessmentResponse {
                outcome: "artifact".to_owned(),
                alarm_suppressed: true,
                artifact_code: Some(code_str.clone()),
                model_id: None,
                conformal_set: Vec::new(),
                ambiguous: false,
                abstained_ood: false,
                next_best_check: None,
                open_alerts_for_patient: open_alerts,
                audit_seq,
            };
            let body = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned());
            let ev = WardEvent {
                event_type: "sensor_artifact".to_owned(),
                patient_id: req.patient_id.clone(),
                summary: format!("Artifact suppressed: {code_str}"),
                audit_seq,
            };
            (StatusCode::OK, body, entry, None, bundle, hist, ev, true)
        }

        Ok((validated, scores, conf)) => {
            let mut avail_bits = 0_u8;
            if validated.temp_delta_c.is_some() {
                avail_bits |= modality_bits::BILATERAL_TEMP;
            }
            if validated.tissue_spo2_pct.is_some() {
                avail_bits |= modality_bits::TISSUE_SPO2;
            }
            if validated.doppler_flow_cms.is_some() {
                avail_bits |= modality_bits::DOPPLER_FLOW;
            }
            if req.has_raw_photo || req.flap_image_b64.is_some() {
                avail_bits |= modality_bits::RAW_PHOTO;
            }
            if req.has_video_rppg || req.rppg_features.is_some() {
                avail_bits |= modality_bits::VIDEO_RPPG;
            }
            if req.has_doppler_audio || req.audio_features.is_some() {
                avail_bits |= modality_bits::DOPPLER_AUDIO;
            }

            let (cset_labels, ambiguous, abstained_ood, next_check, should_alert) = match conf {
                ConformalDecision::Calibrated { mask, ambiguous } => {
                    let labels = mask_labels(mask);
                    let rec = recommend_next_best_check(mask, avail_bits).map(check_label);
                    let alert =
                        mask.contains(ClassMask::VENOUS) || mask.contains(ClassMask::ARTERIAL);
                    (labels, ambiguous, false, rec, alert)
                }
                ConformalDecision::AbstainOutOfDistribution => (
                    Vec::new(),
                    true,
                    true,
                    Some("urgent_bedside_surgeon_exam".to_owned()),
                    true,
                ),
            };

            let current_alerts = guard.open_alerts.get(&req.patient_id).copied().unwrap_or(0);
            let next_count = if should_alert {
                current_alerts.saturating_add(1)
            } else {
                current_alerts
            };
            let alert_write = if should_alert { Some(next_count) } else { None };

            let payload = format!(
                "patient={}|model={}|cset={:?}|ood={:.3}|alert={should_alert}",
                req.patient_id,
                state.inference.model_id(),
                cset_labels,
                scores.ood_distance
            );
            let Ok(entry) =
                guard
                    .ledger
                    .prepare_entry("clinical_assessment", &actor_id, payload.as_bytes())
            else {
                return internal_error_response("audit_signing_failed");
            };
            let audit_seq = entry.seq;
            let outcome_str = if abstained_ood {
                "abstained_ood".to_owned()
            } else {
                "evaluated".to_owned()
            };
            let model_tag = state.inference.model_id().to_owned();
            let Ok(bundle) = build_validated_perfusion_fhir_bundle(&FhirAssessmentSnapshot {
                patient_id: req.patient_id.clone(),
                actor_id: actor_id.clone(),
                assessment_id: format!("{}-{audit_seq}", req.patient_id),
                effective_epoch_ms: effective_ms,
                validated_vitals: Some(validated),
                flap_temp_c: req.flap_temp_c,
                control_temp_c: req.control_temp_c,
                artifact_code: None,
                conformal_set: cset_labels.clone(),
                ambiguous,
                abstained_ood,
                next_best_check: next_check.clone(),
                model_id: Some(model_tag.clone()),
                audit_seq,
            }) else {
                return internal_error_response("fhir_r4_validation_failed");
            };
            let hist = PatientAssessmentRecord {
                audit_seq,
                timestamp_epoch_ms: effective_ms,
                patient_id: req.patient_id.clone(),
                actor_id: actor_id.clone(),
                hours_post_op: req.hours_post_op,
                flap_temp_c: req.flap_temp_c,
                control_temp_c: req.control_temp_c,
                temp_delta_c: validated.temp_delta_c,
                tissue_spo2_pct: validated.tissue_spo2_pct,
                doppler_flow_cms: validated.doppler_flow_cms,
                outcome: outcome_str.clone(),
                artifact_code: None,
                model_id: Some(model_tag.clone()),
                conformal_set: cset_labels.clone(),
                ambiguous,
                abstained_ood,
                next_best_check: next_check.clone(),
                open_alerts_after: next_count,
            };
            let resp = EvaluateAssessmentResponse {
                outcome: outcome_str,
                alarm_suppressed: false,
                artifact_code: None,
                model_id: Some(model_tag),
                conformal_set: cset_labels.clone(),
                ambiguous,
                abstained_ood,
                next_best_check: next_check,
                open_alerts_for_patient: next_count,
                audit_seq,
            };
            let body = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned());
            let ev = WardEvent {
                event_type: "assessment_evaluated".to_owned(),
                patient_id: req.patient_id.clone(),
                summary: format!("Set={cset_labels:?} open_alerts={next_count}"),
                audit_seq,
            };
            (
                StatusCode::OK,
                body,
                entry,
                alert_write,
                bundle,
                hist,
                ev,
                false,
            )
        }
    };

    let expired_keys =
        collect_expired_idempotency_keys(&guard, now_secs, state.idempotency_ttl_secs);
    let idemp_record = match (&scoped_key, &payload_fp) {
        (Some(k), Some(fp)) => Some((
            k.clone(),
            IdempotencyRecord {
                payload_sha512: fp.clone(),
                status_code: status.as_u16(),
                response_json: body_json.clone(),
                created_epoch_secs: now_secs,
            },
        )),
        _ => None,
    };

    if let Some(store) = &state.store {
        let batch = AtomicClinicalCommit {
            audit_entry: Some(&prepared_entry),
            open_alerts: next_alerts.map(|c| (req.patient_id.as_str(), c)),
            fhir_bundle: Some((req.patient_id.as_str(), &fhir_bundle)),
            history_record: Some(&history_rec),
            idempotency: idemp_record.as_ref().map(|(k, r)| (k.as_str(), r)),
            expired_idempotency_keys: &expired_keys,
        };
        if let Err(err) = store.commit_atomic(batch) {
            return internal_error_response(&format!("acid_persistence_failed: {err}"));
        }
    }

    if guard.ledger.commit_prepared(prepared_entry).is_err() {
        return internal_error_response("audit_commit_failed");
    }
    if let Some(count) = next_alerts {
        guard.open_alerts.insert(req.patient_id.clone(), count);
    }
    guard
        .latest_fhir_bundles
        .insert(req.patient_id.clone(), fhir_bundle);
    guard
        .patient_history
        .entry(req.patient_id.clone())
        .or_default()
        .push(history_rec);
    for exp_k in &expired_keys {
        guard.idempotency_cache.remove(exp_k);
    }
    if let Some((k, r)) = idemp_record {
        guard.idempotency_cache.insert(k, r);
    }
    drop(guard);

    state.metrics.inc_assessments();
    if was_artifact {
        state.metrics.inc_artifacts_suppressed();
    }
    let _ = state.events_tx.send(ward_event);

    (
        status,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body_json,
    )
        .into_response()
}

async fn resolve_alerts_handler(
    State(state): State<Arc<AppState>>,
    Path(patient_id): Path<String>,
    headers: HeaderMap,
    auth: Option<Extension<AuthenticatedClinician>>,
    Json(req): Json<ResolveAlertsRequest>,
) -> Response {
    let actor_id = effective_actor_id(auth.as_ref().map(|e| &e.0), &req.actor_id);
    if req.clinical_note.trim().is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": "clinical_note_required" })),
        )
            .into_response();
    }

    let route_scope = format!("POST:/v3/patients/{patient_id}/alerts/resolve");
    let scoped_key = extract_scoped_idempotency_key(&headers, &route_scope);
    let payload_fp = scoped_key.as_ref().map(|_| {
        sha512_hex(format!("{actor_id}|{patient_id}|{}", req.clinical_note.trim()).as_bytes())
    });
    let now_secs = current_epoch_secs();

    let mut guard = match state.clinical.lock() {
        Ok(g) => g,
        Err(_) => return internal_error_response("clinical_state_lock_poisoned"),
    };
    if let Some(replay) = check_idempotency_hit(
        &guard,
        scoped_key.as_deref(),
        payload_fp.as_deref(),
        now_secs,
        state.idempotency_ttl_secs,
        &state.metrics,
    ) {
        return replay;
    }

    let previous = guard.open_alerts.get(&patient_id).copied().unwrap_or(0);
    let payload = format!(
        "patient={patient_id}|resolved_previous={previous}|note={}",
        req.clinical_note.trim()
    );
    let Ok(entry) = guard
        .ledger
        .prepare_entry("alerts_resolved", &actor_id, payload.as_bytes())
    else {
        return internal_error_response("audit_signing_failed");
    };
    let audit_seq = entry.seq;
    let resp = ResolveAlertsResponse {
        patient_id: patient_id.clone(),
        previous_open_alerts: previous,
        open_alerts: 0,
        audit_seq,
    };
    let body_json = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned());
    let expired_keys =
        collect_expired_idempotency_keys(&guard, now_secs, state.idempotency_ttl_secs);
    let idemp_record = match (&scoped_key, &payload_fp) {
        (Some(k), Some(fp)) => Some((
            k.clone(),
            IdempotencyRecord {
                payload_sha512: fp.clone(),
                status_code: StatusCode::OK.as_u16(),
                response_json: body_json.clone(),
                created_epoch_secs: now_secs,
            },
        )),
        _ => None,
    };

    if let Some(store) = &state.store {
        let batch = AtomicClinicalCommit {
            audit_entry: Some(&entry),
            open_alerts: Some((patient_id.as_str(), 0)),
            fhir_bundle: None,
            history_record: None,
            idempotency: idemp_record.as_ref().map(|(k, r)| (k.as_str(), r)),
            expired_idempotency_keys: &expired_keys,
        };
        if let Err(err) = store.commit_atomic(batch) {
            return internal_error_response(&format!("acid_persistence_failed: {err}"));
        }
    }

    if guard.ledger.commit_prepared(entry).is_err() {
        return internal_error_response("audit_commit_failed");
    }
    guard.open_alerts.insert(patient_id.clone(), 0);
    for exp_k in &expired_keys {
        guard.idempotency_cache.remove(exp_k);
    }
    if let Some((k, r)) = idemp_record {
        guard.idempotency_cache.insert(k, r);
    }
    drop(guard);

    let _ = state.events_tx.send(WardEvent {
        event_type: "alerts_resolved".to_owned(),
        patient_id,
        summary: format!("Clinician resolved {previous} alert(s)"),
        audit_seq,
    });
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body_json,
    )
        .into_response()
}

async fn discharge_handler(
    State(state): State<Arc<AppState>>,
    Path(patient_id): Path<String>,
    headers: HeaderMap,
    auth: Option<Extension<AuthenticatedClinician>>,
    Json(req): Json<DischargeRequest>,
) -> Response {
    let actor_id = effective_actor_id(auth.as_ref().map(|e| &e.0), &req.actor_id);
    let route_scope = format!("POST:/v3/patients/{patient_id}/discharge");
    let scoped_key = extract_scoped_idempotency_key(&headers, &route_scope);
    let payload_fp = scoped_key
        .as_ref()
        .map(|_| sha512_hex(format!("{actor_id}|{patient_id}|discharge").as_bytes()));
    let now_secs = current_epoch_secs();

    let mut guard = match state.clinical.lock() {
        Ok(g) => g,
        Err(_) => return internal_error_response("clinical_state_lock_poisoned"),
    };
    if let Some(replay) = check_idempotency_hit(
        &guard,
        scoped_key.as_deref(),
        payload_fp.as_deref(),
        now_secs,
        state.idempotency_ttl_secs,
        &state.metrics,
    ) {
        return replay;
    }

    let open = guard.open_alerts.get(&patient_id).copied().unwrap_or(0);
    let (status, event_type, payload, discharged, message, emit_sse) = match can_discharge(open) {
        Err(blocked) => (
            StatusCode::CONFLICT,
            "discharge_blocked",
            format!(
                "patient={patient_id}|blocked_open_alerts={}",
                blocked.open_alerts
            ),
            false,
            format!(
                "Discharge blocked: {} unresolved clinical alert(s) remain open.",
                blocked.open_alerts
            ),
            false,
        ),
        Ok(()) => (
            StatusCode::OK,
            "patient_discharged",
            format!("patient={patient_id}|discharged=true"),
            true,
            "Patient discharged cleanly.".to_owned(),
            true,
        ),
    };

    let Ok(entry) = guard
        .ledger
        .prepare_entry(event_type, &actor_id, payload.as_bytes())
    else {
        return internal_error_response("audit_signing_failed");
    };
    let audit_seq = entry.seq;
    let resp = DischargeResponse {
        patient_id: patient_id.clone(),
        discharged,
        open_alerts: open,
        message,
        audit_seq,
    };
    let body_json = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned());
    let expired_keys =
        collect_expired_idempotency_keys(&guard, now_secs, state.idempotency_ttl_secs);
    let idemp_record = match (&scoped_key, &payload_fp) {
        (Some(k), Some(fp)) => Some((
            k.clone(),
            IdempotencyRecord {
                payload_sha512: fp.clone(),
                status_code: status.as_u16(),
                response_json: body_json.clone(),
                created_epoch_secs: now_secs,
            },
        )),
        _ => None,
    };

    if let Some(store) = &state.store {
        let batch = AtomicClinicalCommit {
            audit_entry: Some(&entry),
            open_alerts: None,
            fhir_bundle: None,
            history_record: None,
            idempotency: idemp_record.as_ref().map(|(k, r)| (k.as_str(), r)),
            expired_idempotency_keys: &expired_keys,
        };
        if let Err(err) = store.commit_atomic(batch) {
            return internal_error_response(&format!("acid_persistence_failed: {err}"));
        }
    }

    if guard.ledger.commit_prepared(entry).is_err() {
        return internal_error_response("audit_commit_failed");
    }
    for exp_k in &expired_keys {
        guard.idempotency_cache.remove(exp_k);
    }
    if let Some((k, r)) = idemp_record {
        guard.idempotency_cache.insert(k, r);
    }
    drop(guard);

    if status == StatusCode::CONFLICT {
        state.metrics.inc_discharge_blocked();
    }
    if emit_sse {
        let _ = state.events_tx.send(WardEvent {
            event_type: "patient_discharged".to_owned(),
            patient_id,
            summary: "Patient discharged with zero open alerts".to_owned(),
            audit_seq,
        });
    }

    (
        status,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body_json,
    )
        .into_response()
}

async fn verify_audit_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.clinical.lock() {
        Ok(guard) => match guard.ledger.verify_chain() {
            Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
            Err(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "intact": false, "error": format!("{err:?}") })),
            )
                .into_response(),
        },
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "intact": false, "error": "ledger_lock_poisoned" })),
        )
            .into_response(),
    }
}

async fn cbom_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (ed_pk, pqc_pk_sha512) = state.clinical.lock().ok().map_or_else(
        || (String::new(), String::new()),
        |g| g.ledger.public_key_metadata(),
    );

    let bom = generate_cyclonedx_1_7_cbom(&CbomContext {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        inference_model_id: state.inference.model_id().to_owned(),
        ed25519_public_key_hex: ed_pk,
        ml_dsa_87_public_key_sha512: pqc_pk_sha512,
    });
    let body = serde_json::to_string(&bom).unwrap_or_else(|_| "{}".to_owned());
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/vnd.cyclonedx+json"),
        )],
        body,
    )
}

async fn fhir_metadata_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cap = build_capability_statement(&state.public_base_url, env!("CARGO_PKG_VERSION"));
    let body = serde_json::to_string(&cap).unwrap_or_else(|_| "{}".to_owned());
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/fhir+json"),
        )],
        body,
    )
}

async fn smart_configuration_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(build_smart_configuration(&state.public_base_url))
}

async fn fhir_patient_bundle_handler(
    State(state): State<Arc<AppState>>,
    Path(patient_id): Path<String>,
) -> impl IntoResponse {
    let maybe_bundle = state
        .clinical
        .lock()
        .ok()
        .and_then(|g| g.latest_fhir_bundles.get(&patient_id).cloned());
    match maybe_bundle {
        Some(bundle) => {
            let body = serde_json::to_string(&bundle).unwrap_or_else(|_| "{}".to_owned());
            (
                StatusCode::OK,
                [(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/fhir+json"),
                )],
                body,
            )
                .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "resourceType": "OperationOutcome",
                "issue": [{
                    "severity": "error",
                    "code": "not-found",
                    "diagnostics": format!("No perfusion assessments recorded for Patient/{patient_id}")
                }]
            })),
        )
            .into_response(),
    }
}

async fn analyze_rppg_handler(Json(req): Json<RppgAnalyzeRequest>) -> impl IntoResponse {
    match analyze_aether_grid(&req.flap_patches_rgb, &req.ref_patches_rgb, req.fps) {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn analyze_doppler_handler(Json(req): Json<DopplerAnalyzeRequest>) -> impl IntoResponse {
    match analyze_doppler_audio(&req.pcm, req.sample_rate_hz) {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

pub fn dsp_report_types_ready(_r: &AetherPerfusionReport, _d: &DopplerAcousticReport) {}

async fn sse_stream_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let rx = state.events_tx.subscribe();
    let stream = BroadcastStream::new(rx).map(|item| -> Result<Event, Infallible> {
        let ev = match item {
            Ok(ward_ev) => Event::default()
                .event(ward_ev.event_type.as_str())
                .id(ward_ev.audit_seq.to_string())
                .json_data(&ward_ev)
                .unwrap_or_else(|_| Event::default().event("error").data("encode_failed")),
            Err(BroadcastStreamRecvError::Lagged(skipped)) => Event::default()
                .event("resync")
                .data(serde_json::json!({ "skipped": skipped }).to_string()),
        };
        Ok(ev)
    });

    (
        [(
            HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        )],
        Sse::new(stream).keep_alive(KeepAlive::default()),
    )
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn artifact_label(code: ArtifactCode) -> &'static str {
    match code {
        ArtifactCode::NonFiniteReading => "non_finite_reading",
        ArtifactCode::IncompleteTempPair => "incomplete_temp_pair",
        ArtifactCode::FlapTempOutOfBounds => "flap_temp_out_of_bounds",
        ArtifactCode::ControlTempOutOfBounds => "control_temp_out_of_bounds",
        ArtifactCode::ImplausibleTempGradient => "implausible_temp_gradient",
        ArtifactCode::Spo2OutOfBounds => "spo2_out_of_bounds",
        ArtifactCode::ProbableNirsDetachment => "probable_nirs_detachment",
        ArtifactCode::DopplerOutOfBounds => "doppler_out_of_bounds",
    }
}

fn check_label(check: RecommendedCheck) -> String {
    match check {
        RecommendedCheck::CaptureVideoRppg => "capture_video_rppg",
        RecommendedCheck::CaptureDopplerAudio => "capture_doppler_audio",
        RecommendedCheck::CaptureRawFlapPhoto => "capture_raw_flap_photo",
        RecommendedCheck::MeasureBilateralTemp => "measure_bilateral_temp",
        RecommendedCheck::MeasureTissueSpo2 => "measure_tissue_spo2",
        RecommendedCheck::UrgentBedsideSurgeonExam => "urgent_bedside_surgeon_exam",
    }
    .to_owned()
}

fn mask_labels(mask: ClassMask) -> Vec<String> {
    let mut out = Vec::new();
    if mask.contains(ClassMask::NORMAL) {
        out.push("Normal".to_owned());
    }
    if mask.contains(ClassMask::VENOUS) {
        out.push("VenousCompromise".to_owned());
    }
    if mask.contains(ClassMask::ARTERIAL) {
        out.push("ArterialCompromise".to_owned());
    }
    out
}

pub fn verify_summary_ok(s: &VerificationSummary) -> bool {
    s.intact
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::Request;
    use ed25519_dalek::SigningKey;
    use http_body_util::BodyExt as _;
    use security::{SmartJwtVerifier, mint_test_eddsa_jwt};
    use tower::ServiceExt as _;

    fn random_signing_key() -> SigningKey {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).expect("os csprng");
        SigningKey::from_bytes(&seed)
    }

    #[tokio::test]
    async fn detached_probe_suppressed_and_logged_in_pqc_audit() {
        let state = AppState::new(Arc::new(CalibratedBaselinePort)).expect("state");
        let app = build_router(state);

        let body = serde_json::json!({
            "patient_id": "SBX-102",
            "actor_id": "dr-alden",
            "hours_post_op": 24.0,
            "flap_temp_c": 36.0,
            "control_temp_c": 36.5,
            "tissue_spo2_pct": 9.0,
            "doppler_flow_cms": 18.0
        });

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.expect("body").to_bytes();
        let parsed: EvaluateAssessmentResponse =
            serde_json::from_slice(&bytes).expect("json decode");
        assert_eq!(parsed.outcome, "artifact");
        assert!(parsed.alarm_suppressed);
        assert_eq!(
            parsed.artifact_code.as_deref(),
            Some("probable_nirs_detachment")
        );
        assert_eq!(parsed.open_alerts_for_patient, 0);
        assert_eq!(parsed.audit_seq, 1);

        let audit_res = app
            .oneshot(
                Request::builder()
                    .uri("/v3/audit/verify")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(audit_res.status(), StatusCode::OK);
        let audit_bytes = audit_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let summary: VerificationSummary =
            serde_json::from_slice(&audit_bytes).expect("summary json");
        assert!(verify_summary_ok(&summary));
        assert_eq!(summary.checked_entries, 1);
    }

    #[tokio::test]
    async fn compromise_broadcasts_sse_and_blocks_discharge_with_409() {
        let state = AppState::new(Arc::new(CalibratedBaselinePort)).expect("state");
        let mut rx = state.events_tx.subscribe();
        let app = build_router(state);

        let assess_body = serde_json::json!({
            "patient_id": "SBX-102",
            "actor_id": "dr-alden",
            "hours_post_op": 24.0,
            "flap_temp_c": 34.0,
            "control_temp_c": 36.5,
            "tissue_spo2_pct": 76.0,
            "doppler_flow_cms": 9.0
        });

        let eval_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(assess_body.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(eval_res.status(), StatusCode::OK);
        let eval_bytes = eval_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let eval: EvaluateAssessmentResponse =
            serde_json::from_slice(&eval_bytes).expect("decode eval");
        assert_eq!(eval.outcome, "evaluated");
        assert!(eval.conformal_set.contains(&"VenousCompromise".to_owned()));
        assert_eq!(eval.open_alerts_for_patient, 1);

        let sse_event = rx.recv().await.expect("broadcast event");
        assert_eq!(sse_event.patient_id, "SBX-102");
        assert_eq!(sse_event.event_type, "assessment_evaluated");

        let discharge_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/patients/SBX-102/discharge")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"actor_id":"dr-alden"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(discharge_res.status(), StatusCode::CONFLICT);
        let d_bytes = discharge_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let d_resp: DischargeResponse = serde_json::from_slice(&d_bytes).expect("decode discharge");
        assert!(!d_resp.discharged);
        assert_eq!(d_resp.open_alerts, 1);

        let clean_discharge = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/patients/SBX-101/discharge")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"actor_id":"dr-alden"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(clean_discharge.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn live_onnx_model_executes_end_to_end_through_axum_and_pqc_audit() {
        let onnx_path = FsPath::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("ml")
            .join("artifacts")
            .join("flapguard_multimodal_fp32.onnx");
        if !onnx_path.exists() {
            if std::env::var("FLAPGUARD_REQUIRE_ONNX_PARITY").as_deref() == Ok("1") {
                panic!("Missing ONNX artifact at {}", onnx_path.display());
            }
            return;
        }

        let manifest_path = onnx_path
            .parent()
            .expect("artifacts parent")
            .join("model_manifest.json");
        let port = if manifest_path.exists() {
            OnnxInferencePort::from_manifest(&manifest_path, None, None).expect("mount manifest")
        } else {
            OnnxInferencePort::from_file(&onnx_path, 128).expect("mount onnx")
        };
        let expected_prefix = port.model_id().to_owned();
        assert!(expected_prefix.starts_with("ort-multimodal-fp32:"));

        let state = AppState::new(Arc::new(port)).expect("state");
        let app = build_router(state);

        let assess_body = serde_json::json!({
            "patient_id": "SBX-ONNX-1",
            "actor_id": "dr-alden",
            "hours_post_op": 24.0,
            "flap_temp_c": 34.2,
            "control_temp_c": 36.5,
            "tissue_spo2_pct": 78.5,
            "doppler_flow_cms": 9.2,
            "rppg_features": [0.72, 8.4, 3.1, 1.0],
            "audio_features": [0.35, 1.8, 1.2, 0.9, -1.2, -0.8, -0.5, 1.0]
        });

        let eval_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(assess_body.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");

        assert_eq!(eval_res.status(), StatusCode::OK);
        let bytes = eval_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let parsed: EvaluateAssessmentResponse = serde_json::from_slice(&bytes).expect("decode");
        assert_eq!(parsed.outcome, "evaluated");
        assert_eq!(parsed.model_id.as_deref(), Some(expected_prefix.as_str()));
        assert!(!parsed.conformal_set.is_empty());
        assert_eq!(parsed.audit_seq, 1);

        let audit_res = app
            .oneshot(
                Request::builder()
                    .uri("/v3/audit/verify")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(audit_res.status(), StatusCode::OK);
        let audit_bytes = audit_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let summary: VerificationSummary = serde_json::from_slice(&audit_bytes).expect("summary");
        assert!(verify_summary_ok(&summary));
    }

    #[tokio::test]
    async fn dsp_endpoints_extract_rppg_and_doppler_features_over_http() {
        let state = AppState::new(Arc::new(CalibratedBaselinePort)).expect("state");
        let app = build_router(state);

        let frames = 90_usize;
        let fps = 30.0_f64;
        let flap_patch: Vec<[f64; 3]> = (0..frames)
            .map(|t| {
                let s = (2.0 * std::f64::consts::PI * 1.25 * (t as f64) / fps).sin();
                [180.0 + 0.5 * s, 130.0 + 2.0 * s, 110.0 + 0.3 * s]
            })
            .collect();
        let ref_patch: Vec<[f64; 3]> = (0..frames)
            .map(|t| {
                let n = ((t * 17) % 11) as f64 * 0.1;
                [200.0 + n, 200.0 - n, 200.0 + n]
            })
            .collect();

        let rppg_req = serde_json::json!({
            "fps": fps,
            "flap_patches_rgb": [flap_patch],
            "ref_patches_rgb": [ref_patch]
        });
        let rppg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/dsp/rppg")
                    .header("content-type", "application/json")
                    .body(Body::from(rppg_req.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(rppg_res.status(), StatusCode::OK);
        let r_bytes = rppg_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let r_rep: AetherPerfusionReport = serde_json::from_slice(&r_bytes).expect("decode rppg");
        assert_eq!(r_rep.rppg_features[3], 1.0);

        let pcm: Vec<f32> = (0..1024)
            .map(|i| {
                (0.5 * (2.0 * std::f64::consts::PI * 900.0 * (i as f64) / 16_000.0).sin()) as f32
            })
            .collect();
        let dopp_req = serde_json::json!({ "sample_rate_hz": 16000, "pcm": pcm });
        let dopp_res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/dsp/doppler")
                    .header("content-type", "application/json")
                    .body(Body::from(dopp_req.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dopp_res.status(), StatusCode::OK);
        let d_bytes = dopp_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let d_rep: DopplerAcousticReport =
            serde_json::from_slice(&d_bytes).expect("decode doppler");
        assert_eq!(d_rep.n_mels, 64);
        assert_eq!(d_rep.audio_features[7], 1.0);
        dsp_report_types_ready(&r_rep, &d_rep);
    }

    #[tokio::test]
    async fn fhir_r4_smart_discovery_bundle_and_cyclonedx_1_7_cbom_work_over_http() {
        let state = AppState::new(Arc::new(CalibratedBaselinePort)).expect("state");
        let app = build_router(state);

        let smart_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/fhir/.well-known/smart-configuration")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(smart_res.status(), StatusCode::OK);
        let smart_json: serde_json::Value = serde_json::from_slice(
            &smart_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(smart_json["code_challenge_methods_supported"][0], "S256");

        let meta_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/fhir/metadata")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(meta_res.status(), StatusCode::OK);
        let meta_json: serde_json::Value = serde_json::from_slice(
            &meta_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(meta_json["fhirVersion"], "4.0.1");

        let eval_body = serde_json::json!({
            "patient_id": "SBX-FHIR-1",
            "actor_id": "dr-alden",
            "hours_post_op": 18.0,
            "flap_temp_c": 34.1,
            "control_temp_c": 36.4,
            "tissue_spo2_pct": 79.0,
            "doppler_flow_cms": 10.5
        });
        let eval_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(eval_body.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(eval_res.status(), StatusCode::OK);

        let bundle_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/fhir/Patient/SBX-FHIR-1/$perfusion-bundle")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(bundle_res.status(), StatusCode::OK);
        let bundle_json: serde_json::Value = serde_json::from_slice(
            &bundle_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(bundle_json["entry"].as_array().expect("entries").len(), 4);

        let cbom_res = app
            .oneshot(
                Request::builder()
                    .uri("/v3/compliance/cbom")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(cbom_res.status(), StatusCode::OK);
        let cbom_json: serde_json::Value = serde_json::from_slice(
            &cbom_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(cbom_json["specVersion"], "1.7");
    }

    #[tokio::test]
    async fn aes256_gcm_sealed_keystore_survives_restart_and_fails_closed_on_wrong_kek_or_tamper() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("sealed.redb");
        let kek_a = KeystoreKek::from_hex(
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        )
        .expect("kek A");
        let kek_b = KeystoreKek::from_hex(
            "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100",
        )
        .expect("kek B");

        let fp_1: String;
        {
            let state1 = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek_a,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot 1 sealed");
            assert_eq!(state1.keystore_mode, "aes-256-gcm-sealed");
            let app1 = build_router(state1);
            let res = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "patient_id": "SBX-SEAL-1",
                                "actor_id": "dr-alden",
                                "hours_post_op": 6.0,
                                "flap_temp_c": 36.1,
                                "control_temp_c": 36.5,
                                "tissue_spo2_pct": 95.0,
                                "doppler_flow_cms": 19.0
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res.status(), StatusCode::OK);
            let aud = app1
                .oneshot(
                    Request::builder()
                        .uri("/v3/audit/verify")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let summary: VerificationSummary =
                serde_json::from_slice(&aud.into_body().collect().await.expect("body").to_bytes())
                    .expect("summary");
            fp_1 = summary.ml_dsa_87_public_key_sha512;
        }

        // Reboot with correct KEK succeeds & preserves exact PQC public key
        {
            let state2 = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek_a,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot 2 sealed");
            let app2 = build_router(state2);
            let aud = app2
                .oneshot(
                    Request::builder()
                        .uri("/v3/audit/verify")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let summary: VerificationSummary =
                serde_json::from_slice(&aud.into_body().collect().await.expect("body").to_bytes())
                    .expect("summary");
            assert_eq!(summary.ml_dsa_87_public_key_sha512, fp_1);
            assert_eq!(summary.checked_entries, 1);
        }

        // Wrong KEK fails closed
        assert!(
            AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek_b,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .is_err()
        );

        // Missing KEK (dev plaintext mode) on a sealed DB fails closed
        assert!(AppState::with_redb(Arc::new(CalibratedBaselinePort), &db_path).is_err());

        // 1-byte ciphertext/tag tamper fails closed even with correct KEK
        {
            let store = ClinicalStore::open(&db_path).expect("open");
            store.tamper_sealed_keystore_for_test().expect("tamper");
        }
        assert!(
            AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek_a,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn ward_roster_longitudinal_history_paginated_audit_and_ttl_pruning_survive_restart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("longitudinal.redb");

        {
            let state = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &KeystoreKek::DevLoopbackPlaintext,
                60,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot 1");
            let app = build_router(state.clone());

            // Patient A: normal at 6h
            let _ = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "patient_id": "BED-01",
                                "actor_id": "dr-alden",
                                "hours_post_op": 6.0,
                                "flap_temp_c": 36.2,
                                "control_temp_c": 36.5,
                                "tissue_spo2_pct": 95.0,
                                "doppler_flow_cms": 19.0
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");

            // Patient B: two assessments (normal at 6h, venous compromise at 18h)
            for (hrs, ft, spo2, dopp) in [(6.0, 36.1, 94.0, 18.5), (18.0, 33.9, 75.0, 8.8)] {
                let _ = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/v3/assessments/evaluate")
                            .header("content-type", "application/json")
                            .body(Body::from(
                                serde_json::json!({
                                    "patient_id": "BED-02",
                                    "actor_id": "dr-alden",
                                    "hours_post_op": hrs,
                                    "flap_temp_c": ft,
                                    "control_temp_c": 36.5,
                                    "tissue_spo2_pct": spo2,
                                    "doppler_flow_cms": dopp
                                })
                                .to_string(),
                            ))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
            }

            // Inject an expired idempotency key directly to prove startup TTL pruning
            if let Some(store) = &state.store {
                let old_rec = IdempotencyRecord {
                    payload_sha512: "old".to_owned(),
                    status_code: 200,
                    response_json: "{}".to_owned(),
                    created_epoch_secs: current_epoch_secs().saturating_sub(3600),
                };
                store
                    .commit_atomic(AtomicClinicalCommit {
                        idempotency: Some(("POST:/v3/assessments/evaluate:expired-key", &old_rec)),
                        ..AtomicClinicalCommit::default()
                    })
                    .expect("insert expired key");
            }
        }

        // Reboot: expired key pruned, ward roster sorted (BED-02 alert first), longitudinal history intact
        let state2 = AppState::with_redb_full(
            Arc::new(CalibratedBaselinePort),
            &db_path,
            AuthPolicy::LocalDevLoopbackOnly,
            SecurityConfig::default(),
            &KeystoreKek::DevLoopbackPlaintext,
            60,
            RateLimiter::new(100, Duration::from_secs(60)),
        )
        .expect("boot 2");
        assert!(
            state2
                .clinical
                .lock()
                .expect("lock")
                .idempotency_cache
                .is_empty(),
            "Expired idempotency keys must be pruned at boot"
        );
        let app2 = build_router(state2);

        let roster_res = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v3/patients")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(roster_res.status(), StatusCode::OK);
        let roster: WardRosterResponse = serde_json::from_slice(
            &roster_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("roster");
        assert_eq!(roster.total_patients, 2);
        assert_eq!(roster.patients[0].patient_id, "BED-02");
        assert_eq!(roster.patients[0].open_alerts, 1);
        assert_eq!(roster.patients[0].assessment_count, 2);

        let hist_res = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v3/patients/BED-02/assessments")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(hist_res.status(), StatusCode::OK);
        let hist: PatientHistoryResponse = serde_json::from_slice(
            &hist_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("hist");
        assert_eq!(hist.total_assessments, 2);
        assert_eq!(hist.assessments[0].hours_post_op, 6.0);
        assert_eq!(hist.assessments[1].hours_post_op, 18.0);

        let page_res = app2
            .oneshot(
                Request::builder()
                    .uri("/v3/audit/entries?after_seq=1&limit=2")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(page_res.status(), StatusCode::OK);
        let page: AuditEntriesPageResponse = serde_json::from_slice(
            &page_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("page");
        assert_eq!(page.total_entries, 3);
        assert_eq!(page.returned, 2);
        assert_eq!(page.entries[0].seq, 2);
        assert_eq!(page.entries[1].seq, 3);
    }

    #[tokio::test]
    async fn rate_limiter_enforces_429_and_prometheus_metrics_export_counters() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("rl.redb");
        let state = AppState::with_redb_full(
            Arc::new(CalibratedBaselinePort),
            &db_path,
            AuthPolicy::LocalDevLoopbackOnly,
            SecurityConfig::default(),
            &KeystoreKek::DevLoopbackPlaintext,
            3600,
            RateLimiter::new(2, Duration::from_secs(60)),
        )
        .expect("state");
        let app = build_router(state);

        // First 2 protected requests succeed; 3rd hits HTTP 429 with Retry-After
        for expected in [
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS,
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/v3/patients")
                        .header("x-forwarded-for", "10.0.0.42")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res.status(), expected);
            if expected == StatusCode::TOO_MANY_REQUESTS {
                assert!(res.headers().get(header::RETRY_AFTER).is_some());
            }
        }

        // Different client fetches /metrics and observes rate_limited_total == 1
        let m_res = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .header("x-forwarded-for", "10.0.0.99")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(m_res.status(), StatusCode::OK);
        let text = String::from_utf8(
            m_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes()
                .to_vec(),
        )
        .expect("utf8");
        assert!(text.contains("flapguard_rate_limited_total 1"));
        assert!(text.contains("flapguard_requests_total 4"));
    }

    #[tokio::test]
    async fn redb_acid_persistence_survives_restart_and_resolves_alerts_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("clinical.redb");

        let first_pqc_fp: String;
        {
            let state1 =
                AppState::with_redb(Arc::new(CalibratedBaselinePort), &db_path).expect("boot 1");
            let app1 = build_router(state1);

            let eval_body = serde_json::json!({
                "patient_id": "SBX-PERSIST-1",
                "actor_id": "dr-alden",
                "hours_post_op": 22.0,
                "flap_temp_c": 33.9,
                "control_temp_c": 36.5,
                "tissue_spo2_pct": 75.0,
                "doppler_flow_cms": 8.5
            });
            let eval_res = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .body(Body::from(eval_body.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(eval_res.status(), StatusCode::OK);

            let audit_res = app1
                .oneshot(
                    Request::builder()
                        .uri("/v3/audit/verify")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let summary: VerificationSummary = serde_json::from_slice(
                &audit_res
                    .into_body()
                    .collect()
                    .await
                    .expect("body")
                    .to_bytes(),
            )
            .expect("summary");
            assert_eq!(summary.checked_entries, 1);
            first_pqc_fp = summary.ml_dsa_87_public_key_sha512;
        }

        {
            let state2 =
                AppState::with_redb(Arc::new(CalibratedBaselinePort), &db_path).expect("boot 2");
            let app2 = build_router(state2);

            let health_res = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/health")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let health: HealthResponse = serde_json::from_slice(
                &health_res
                    .into_body()
                    .collect()
                    .await
                    .expect("body")
                    .to_bytes(),
            )
            .expect("health");
            assert_eq!(health.persistence, "redb-5.0-acid");
            assert_eq!(health.audit_entries, 1);
            assert!(health.audit_intact);

            let audit_res = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/v3/audit/verify")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let summary2: VerificationSummary = serde_json::from_slice(
                &audit_res
                    .into_body()
                    .collect()
                    .await
                    .expect("body")
                    .to_bytes(),
            )
            .expect("summary2");
            assert_eq!(summary2.ml_dsa_87_public_key_sha512, first_pqc_fp);

            let blocked_res = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/patients/SBX-PERSIST-1/discharge")
                        .header("content-type", "application/json")
                        .body(Body::from(r#"{"actor_id":"dr-alden"}"#))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(blocked_res.status(), StatusCode::CONFLICT);

            let fhir_res = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/fhir/Patient/SBX-PERSIST-1/$perfusion-bundle")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(fhir_res.status(), StatusCode::OK);

            let res_alerts = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/patients/SBX-PERSIST-1/alerts/resolve")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            r#"{"actor_id":"dr-alden","clinical_note":"Venous pedicle decompressed; flap warm and pink"}"#,
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res_alerts.status(), StatusCode::OK);

            let ok_discharge = app2
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/patients/SBX-PERSIST-1/discharge")
                        .header("content-type", "application/json")
                        .body(Body::from(r#"{"actor_id":"dr-alden"}"#))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(ok_discharge.status(), StatusCode::OK);
        }

        {
            let store = ClinicalStore::open(&db_path).expect("reopen store");
            let mut entries = store.load_audit_entries().expect("load entries");
            assert_eq!(entries.len(), 4);
            entries[0].actor_id = "tampered-offline".to_owned();
            store
                .persist_audit_entry(&entries[0])
                .expect("overwrite tampered");
        }
        let boot3 = AppState::with_redb(Arc::new(CalibratedBaselinePort), &db_path);
        assert!(
            boot3.is_err(),
            "Server MUST fail closed when persisted audit entry is tampered offline"
        );
    }

    #[tokio::test]
    async fn idempotency_key_prevents_duplicate_alerts_survives_restart_and_rejects_mismatch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("idemp.redb");
        let key = "019b4f00-0000-7000-8000-000000000001";
        let payload = serde_json::json!({
            "patient_id": "SBX-IDEMP-1",
            "actor_id": "dr-alden",
            "hours_post_op": 24.0,
            "flap_temp_c": 34.0,
            "control_temp_c": 36.5,
            "tissue_spo2_pct": 76.0,
            "doppler_flow_cms": 9.0
        });

        {
            let state1 =
                AppState::with_redb(Arc::new(CalibratedBaselinePort), &db_path).expect("boot 1");
            let app1 = build_router(state1);

            let res1 = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .header("idempotency-key", key)
                        .body(Body::from(payload.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res1.status(), StatusCode::OK);
            assert!(res1.headers().get("x-idempotent-replay").is_none());
            let r1: EvaluateAssessmentResponse =
                serde_json::from_slice(&res1.into_body().collect().await.expect("body").to_bytes())
                    .expect("decode");
            assert_eq!(r1.audit_seq, 1);
            assert_eq!(r1.open_alerts_for_patient, 1);

            let res2 = app1
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .header("idempotency-key", key)
                        .body(Body::from(payload.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res2.status(), StatusCode::OK);
            assert_eq!(
                res2.headers()
                    .get("x-idempotent-replay")
                    .and_then(|v| v.to_str().ok()),
                Some("true")
            );
            let r2: EvaluateAssessmentResponse =
                serde_json::from_slice(&res2.into_body().collect().await.expect("body").to_bytes())
                    .expect("decode");
            assert_eq!(r2.audit_seq, 1);
            assert_eq!(r2.open_alerts_for_patient, 1);
        }

        {
            let state2 =
                AppState::with_redb(Arc::new(CalibratedBaselinePort), &db_path).expect("boot 2");
            let app2 = build_router(state2.clone());

            let res3 = app2
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .header("idempotency-key", format!("\"{key}\""))
                        .body(Body::from(payload.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res3.status(), StatusCode::OK);
            assert_eq!(
                res3.headers()
                    .get("x-idempotent-replay")
                    .and_then(|v| v.to_str().ok()),
                Some("true")
            );

            let altered = serde_json::json!({
                "patient_id": "SBX-IDEMP-1",
                "actor_id": "dr-alden",
                "hours_post_op": 24.0,
                "flap_temp_c": 36.2,
                "control_temp_c": 36.5,
                "tissue_spo2_pct": 95.0,
                "doppler_flow_cms": 19.0
            });
            let mismatch = app2
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .header("idempotency-key", key)
                        .body(Body::from(altered.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(mismatch.status(), StatusCode::UNPROCESSABLE_ENTITY);

            assert_eq!(state2.audit_entry_count(), 1);
        }
    }

    #[tokio::test]
    async fn strict_smart_jwt_enforces_401_403_binds_audit_actor_and_enforces_cors() {
        let sk = random_signing_key();
        let verifier = SmartJwtVerifier::from_ed25519_bytes(
            sk.verifying_key().to_bytes(),
            "smart-auth-1",
            "https://ehr.hospital.org",
            "https://flapguard.hospital.org",
        )
        .expect("verifier");

        let state = AppState::new_with_security(
            Arc::new(CalibratedBaselinePort),
            AuthPolicy::StrictSmartJwt(Arc::new(verifier)),
            SecurityConfig {
                allowed_origins: vec!["https://ward.hospital.org".to_owned()],
            },
        )
        .expect("state");
        let app = build_router(state.clone());

        let jwks_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/.well-known/jwks.json")
                    .header("origin", "https://ward.hospital.org")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(jwks_res.status(), StatusCode::OK);
        assert_eq!(
            jwks_res
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("https://ward.hospital.org")
        );
        let jwks_json: serde_json::Value = serde_json::from_slice(
            &jwks_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("jwks");
        assert_eq!(jwks_json["keys"].as_array().expect("keys").len(), 2);

        let bad_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .header("origin", "https://evil.example")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert!(
            bad_origin
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );

        let eval_payload = serde_json::json!({
            "patient_id": "SBX-SEC-1",
            "actor_id": "spoofed-intern",
            "hours_post_op": 12.0,
            "flap_temp_c": 36.2,
            "control_temp_c": 36.5,
            "tissue_spo2_pct": 95.0,
            "doppler_flow_cms": 19.0
        });
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(eval_payload.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let now = current_epoch_secs();
        let read_only_tok = mint_test_eddsa_jwt(
            &sk,
            "smart-auth-1",
            "EdDSA",
            &serde_json::json!({
                "iss": "https://ehr.hospital.org",
                "aud": "https://flapguard.hospital.org",
                "sub": "practitioner/dr-rao",
                "exp": now + 300,
                "scope": "patient/Observation.rs"
            }),
        );
        let forbidden = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/patients/SBX-SEC-1/discharge")
                    .header("content-type", "application/json")
                    .header(header::AUTHORIZATION, format!("Bearer {read_only_tok}"))
                    .body(Body::from(r#"{"actor_id":"spoofed-intern"}"#))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

        let clin_tok = mint_test_eddsa_jwt(
            &sk,
            "smart-auth-1",
            "EdDSA",
            &serde_json::json!({
                "iss": "https://ehr.hospital.org",
                "aud": "https://flapguard.hospital.org",
                "sub": "practitioner/dr-rao",
                "exp": now + 300,
                "scope": "user/Observation.crus user/RiskAssessment.crus"
            }),
        );
        let ok_res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .header(header::AUTHORIZATION, format!("Bearer {clin_tok}"))
                    .body(Body::from(eval_payload.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ok_res.status(), StatusCode::OK);

        let snap = state.audit_entries_snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].actor_id, "practitioner/dr-rao");
    }

    #[tokio::test]
    async fn security_headers_and_route_body_limits_are_enforced() {
        let state = AppState::new(Arc::new(CalibratedBaselinePort)).expect("state");
        let app = build_router(state);

        let health_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(health_res.status(), StatusCode::OK);
        assert_eq!(
            health_res
                .headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            health_res
                .headers()
                .get(header::X_FRAME_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert_eq!(
            health_res
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            health_res
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; frame-ancestors 'none'")
        );
        assert!(
            health_res
                .headers()
                .get("permissions-policy")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("camera=()"))
        );
        assert_eq!(
            health_res
                .headers()
                .get("cross-origin-resource-policy")
                .and_then(|v| v.to_str().ok()),
            Some("same-origin")
        );

        let oversized_clinical = format!("{}{}", " ".repeat(300 * 1024), "{}");
        let res_413 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(oversized_clinical))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(res_413.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let pcm: Vec<f32> = (0..1024)
            .map(|i| {
                (0.5 * (2.0 * std::f64::consts::PI * 900.0 * (i as f64) / 16_000.0).sin()) as f32
            })
            .collect();
        let dsp_json = serde_json::json!({ "sample_rate_hz": 16000, "pcm": pcm }).to_string();
        let padded_dsp = format!("{}{dsp_json}", " ".repeat(2_200_000));
        let dsp_res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/dsp/doppler")
                    .header("content-type", "application/json")
                    .body(Body::from(padded_dsp))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(dsp_res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn multimodal_route_decodes_real_png_rejects_corrupt_image_and_abstains_on_high_ood() {
        // 1. Corrupt image bytes on /v3/assessments/evaluate-multimodal -> HTTP 422 (zero audit entry)
        let onnx_path = FsPath::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("ml")
            .join("artifacts")
            .join("flapguard_multimodal_fp32.onnx");
        if onnx_path.exists() {
            let port = OnnxInferencePort::from_file(&onnx_path, 128).expect("mount onnx");
            let state = AppState::new(Arc::new(port)).expect("state");
            let app = build_router(state.clone());

            let bad_img = serde_json::json!({
                "patient_id": "SBX-IMG-BAD",
                "actor_id": "dr-alden",
                "hours_post_op": 12.0,
                "flap_temp_c": 36.1,
                "control_temp_c": 36.5,
                "tissue_spo2_pct": 94.0,
                "doppler_flow_cms": 18.0,
                "flap_image_b64": BASE64_STD.encode(b"definitely-not-a-png")
            });
            let bad_res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate-multimodal")
                        .header("content-type", "application/json")
                        .body(Body::from(bad_img.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(bad_res.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(state.audit_entry_count(), 0);

            // Minimal valid 1x1 RGB PNG (69 bytes)
            let valid_1x1_png: &[u8] = &[
                0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
                0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
                0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
                0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
                0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
            ];
            let good_img = serde_json::json!({
                "patient_id": "SBX-IMG-OK",
                "actor_id": "dr-alden",
                "hours_post_op": 12.0,
                "flap_temp_c": 36.1,
                "control_temp_c": 36.5,
                "tissue_spo2_pct": 94.0,
                "doppler_flow_cms": 18.0,
                "flap_image_b64": BASE64_STD.encode(valid_1x1_png),
                "control_image_b64": BASE64_STD.encode(valid_1x1_png)
            });
            let ok_res = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate-multimodal")
                        .header("content-type", "application/json")
                        .body(Body::from(good_img.to_string()))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(ok_res.status(), StatusCode::OK);
            assert_eq!(state.audit_entry_count(), 1);
        }

        // 2. OOD distance exceeding manifest threshold forces OOD abstention + open alert
        struct HighOodPort;
        impl InferencePort for HighOodPort {
            fn model_id(&self) -> &str {
                "high-ood-test-port"
            }
            fn calibration_policy(&self) -> ModelCalibrationPolicy {
                ModelCalibrationPolicy {
                    mondrian_quantiles: [0.85, 0.85, 0.85],
                    ood_distance_threshold: 5.0,
                    data_provenance: "pipeline_smoke_test".to_owned(),
                    clinical_deployment_eligible: false,
                }
            }
            fn score_multimodal(
                &self,
                _input: MultimodalInferenceInput<'_>,
            ) -> Result<ModelScores, String> {
                Ok(ModelScores {
                    p_normal: 0.99,
                    p_venous: 0.005,
                    p_arterial: 0.005,
                    ood_distance: 42.0,
                })
            }
        }

        let ood_state = AppState::new(Arc::new(HighOodPort)).expect("ood state");
        let ood_app = build_router(ood_state);
        let ood_res = ood_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v3/assessments/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "patient_id": "SBX-OOD-1",
                            "actor_id": "dr-alden",
                            "hours_post_op": 12.0,
                            "flap_temp_c": 36.1,
                            "control_temp_c": 36.5,
                            "tissue_spo2_pct": 94.0,
                            "doppler_flow_cms": 18.0
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(ood_res.status(), StatusCode::OK);
        let ood_parsed: EvaluateAssessmentResponse = serde_json::from_slice(
            &ood_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("decode");
        assert_eq!(ood_parsed.outcome, "abstained_ood");
        assert!(ood_parsed.abstained_ood);
        assert_eq!(
            ood_parsed.next_best_check.as_deref(),
            Some("urgent_bedside_surgeon_exam")
        );
        assert_eq!(ood_parsed.open_alerts_for_patient, 1);
    }

    #[tokio::test]
    async fn argon2id_passphrase_seals_cnsa2_keystore_and_rejects_wrong_passphrase() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("argon2_sealed.redb");
        let good_kek = KeystoreKek::from_passphrase("Microvascular-Zenith-2026!").expect("pass");
        let bad_kek = KeystoreKek::from_passphrase("Wrong-Passphrase-9999!").expect("bad pass");
        assert!(KeystoreKek::from_passphrase("too-short").is_err());

        let fp_1: String;
        {
            let state1 = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &good_kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot 1 argon2id");
            assert_eq!(state1.keystore_mode, "argon2id-aes-256-gcm-sealed");
            let app1 = build_router(state1);
            let aud = app1
                .oneshot(
                    Request::builder()
                        .uri("/v3/audit/verify")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let summary: VerificationSummary =
                serde_json::from_slice(&aud.into_body().collect().await.expect("body").to_bytes())
                    .expect("summary");
            assert!(summary.algorithms.contains("ML-DSA-87"));
            assert!(summary.algorithms.contains("SHA-512"));
            fp_1 = summary.ml_dsa_87_public_key_sha512;
        }

        {
            let state2 = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &good_kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot 2 argon2id");
            let app2 = build_router(state2);
            let aud = app2
                .oneshot(
                    Request::builder()
                        .uri("/v3/audit/verify")
                        .body(Body::empty())
                        .expect("req"),
                )
                .await
                .expect("resp");
            let summary: VerificationSummary =
                serde_json::from_slice(&aud.into_body().collect().await.expect("body").to_bytes())
                    .expect("summary");
            assert_eq!(summary.ml_dsa_87_public_key_sha512, fp_1);
        }

        assert!(
            AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &bad_kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .is_err()
        );
    }
    #[tokio::test]
    async fn encrypted_redb_stores_zero_plaintext_phi_on_disk_and_survives_restart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("phi_zero_leak.redb");
        let kek = KeystoreKek::from_passphrase("Zero-Leak-PHI-At-Rest-2026!").expect("pass");

        let secret_patient = "PAT-ZERO-LEAK-9942";
        let secret_actor = "dr-zero-leak-microsurgeon";
        let secret_note = "Pedicle-decompressed-unique-clinical-note-7741";
        let secret_idemp = "019b4f00-0000-7000-8000-994277419942";

        {
            let state1 = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_path,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot 1 encrypted");
            assert_eq!(
                state1.phi_at_rest_encryption,
                "hkdf-sha512-aes-256-gcm-aead-blind-index"
            );
            let app1 = build_router(state1);

            let eval_res = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .header("idempotency-key", secret_idemp)
                        .body(Body::from(
                            serde_json::json!({
                                "patient_id": secret_patient,
                                "actor_id": secret_actor,
                                "hours_post_op": 16.0,
                                "flap_temp_c": 33.8,
                                "control_temp_c": 36.5,
                                "tissue_spo2_pct": 74.0,
                                "doppler_flow_cms": 8.4
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(eval_res.status(), StatusCode::OK);

            let resolve_res = app1
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/v3/patients/{secret_patient}/alerts/resolve"))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "actor_id": secret_actor,
                                "clinical_note": secret_note
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(resolve_res.status(), StatusCode::OK);
        }

        // Raw byte scan of the entire .redb file: ZERO plaintext PHI strings may appear on disk
        let raw_db_bytes = std::fs::read(&db_path).expect("read raw redb file");
        for needle in [
            secret_patient,
            secret_actor,
            secret_note,
            secret_idemp,
            "RiskAssessment",
            "VenousCompromise",
        ] {
            let found = raw_db_bytes
                .windows(needle.len())
                .any(|w| w == needle.as_bytes());
            assert!(
                !found,
                "Plaintext PHI token '{needle}' leaked in raw encrypted .redb file!"
            );
        }

        // Reboot with correct passphrase restores every clinical & audit view cleanly
        let state2 = AppState::with_redb_full(
            Arc::new(CalibratedBaselinePort),
            &db_path,
            AuthPolicy::LocalDevLoopbackOnly,
            SecurityConfig::default(),
            &kek,
            3600,
            RateLimiter::new(100, Duration::from_secs(60)),
        )
        .expect("boot 2 encrypted");
        let app2 = build_router(state2);

        let health_res = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        let health: HealthResponse = serde_json::from_slice(
            &health_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("health");
        assert_eq!(
            health.phi_at_rest_encryption,
            "hkdf-sha512-aes-256-gcm-aead-blind-index"
        );
        assert_eq!(health.audit_entries, 2);

        let hist_res = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/v3/patients/{secret_patient}/assessments"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        let hist: PatientHistoryResponse = serde_json::from_slice(
            &hist_res
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes(),
        )
        .expect("hist");
        assert_eq!(hist.total_assessments, 1);
        assert_eq!(hist.open_alerts, 0);

        let fhir_res = app2
            .oneshot(
                Request::builder()
                    .uri(format!("/fhir/Patient/{secret_patient}/$perfusion-bundle"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(fhir_res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn encrypted_redb_fails_closed_on_row_tamper_and_cross_patient_ciphertext_swap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_swap = dir.path().join("swap.redb");
        let db_tamper = dir.path().join("tamper.redb");
        let kek = KeystoreKek::from_hex(
            "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff",
        )
        .expect("kek");

        // 1. Cross-patient FHIR ciphertext swap MUST fail closed via row-key AAD + blind-index check
        {
            let st = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_swap,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot swap");
            let app = build_router(st);
            for pid in ["PAT-SWAP-A", "PAT-SWAP-B"] {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/v3/assessments/evaluate")
                            .header("content-type", "application/json")
                            .body(Body::from(
                                serde_json::json!({
                                    "patient_id": pid,
                                    "actor_id": "dr-alden",
                                    "hours_post_op": 12.0,
                                    "flap_temp_c": 36.1,
                                    "control_temp_c": 36.5,
                                    "tissue_spo2_pct": 95.0,
                                    "doppler_flow_cms": 19.0
                                })
                                .to_string(),
                            ))
                            .expect("req"),
                    )
                    .await
                    .expect("resp");
                assert_eq!(res.status(), StatusCode::OK);
            }
        }
        {
            let raw = ClinicalStore::open(&db_swap).expect("open raw");
            raw.swap_first_two_sealed_fhir_rows_for_test()
                .expect("swap rows");
        }
        assert!(
            AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_swap,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .is_err(),
            "Cross-patient ciphertext swap MUST fail AES-256-GCM AAD verification"
        );

        // 2. 1-bit tamper in an encrypted audit row MUST fail closed on reboot
        {
            let st = AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_tamper,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .expect("boot tamper");
            let app = build_router(st);
            let res = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v3/assessments/evaluate")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({
                                "patient_id": "PAT-TAMPER-1",
                                "actor_id": "dr-alden",
                                "hours_post_op": 8.0,
                                "flap_temp_c": 36.1,
                                "control_temp_c": 36.5,
                                "tissue_spo2_pct": 95.0,
                                "doppler_flow_cms": 19.0
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp");
            assert_eq!(res.status(), StatusCode::OK);
        }
        {
            let raw = ClinicalStore::open(&db_tamper).expect("open raw");
            raw.tamper_sealed_audit_row_for_test(1)
                .expect("tamper audit row 1");
        }
        assert!(
            AppState::with_redb_full(
                Arc::new(CalibratedBaselinePort),
                &db_tamper,
                AuthPolicy::LocalDevLoopbackOnly,
                SecurityConfig::default(),
                &kek,
                3600,
                RateLimiter::new(100, Duration::from_secs(60)),
            )
            .is_err(),
            "1-bit tamper in encrypted audit row MUST fail closed"
        );
    }

    #[test]
    fn resolve_inference_port_fails_closed_when_onnx_or_signed_manifest_required() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing_manifest = dir.path().join("missing_manifest.json");
        let missing_model = dir.path().join("missing.onnx");

        // Default allows calibrated baseline fallback
        let (port, _) = resolve_inference_port(
            &missing_manifest,
            &missing_model,
            128,
            None,
            None,
            false,
            false,
        )
        .expect("baseline fallback allowed");
        assert_eq!(port.model_id(), "calibrated-baseline-port-v3.0");

        // FLAPGUARD_REQUIRE_ONNX=1 fails closed when missing
        assert!(
            resolve_inference_port(
                &missing_manifest,
                &missing_model,
                128,
                None,
                None,
                true,
                false,
            )
            .is_err()
        );

        // FLAPGUARD_REQUIRE_SIGNED_MANIFEST=1 fails closed when manifest missing
        assert!(
            resolve_inference_port(
                &missing_manifest,
                &missing_model,
                128,
                None,
                None,
                false,
                true,
            )
            .is_err()
        );
    }
}
