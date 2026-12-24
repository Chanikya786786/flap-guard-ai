#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod security;
pub mod store;

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use flapguard_audit::{DualSignedLedger, VerificationSummary, sha256_hex};
use flapguard_core::{
    ArtifactCode, ClassMask, ConformalDecision, GateDecision, RawVitals, RecommendedCheck,
    ValidatedVitals, build_mondrian_set, can_discharge, evaluate_physiological_gate, modality_bits,
    recommend_next_best_check,
};
use flapguard_dsp::doppler::{DopplerAcousticReport, analyze_doppler_audio};
use flapguard_dsp::rppg::{AetherPerfusionReport, analyze_aether_grid};
use flapguard_fhir::cbom::{CbomContext, generate_cyclonedx_1_7_cbom};
use flapguard_fhir::r4::{
    FhirAssessmentSnapshot, build_capability_statement, build_perfusion_fhir_bundle,
    build_smart_configuration,
};
use flapguard_inference::{MultimodalTensors, OnnxMultimodalEngine};
use futures_util::StreamExt as _;
use security::{
    AuthError, AuthPolicy, AuthenticatedClinician, SecurityConfig, build_strict_cors_layer,
    current_epoch_secs, ed25519_to_jwk, required_scopes_for_path,
};
use serde::{Deserialize, Serialize};
use store::{ClinicalStore, IdempotencyRecord};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;

/// Runtime-agnostic inference boundary mirroring `v3/contracts/wit/flapguard.wit`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelScores {
    pub p_normal: f64,
    pub p_venous: f64,
    pub p_arterial: f64,
    pub ood_distance: f64,
}

pub trait InferencePort: Send + Sync {
    fn model_id(&self) -> &str;
    fn score_multimodal(
        &self,
        vitals: ValidatedVitals,
        hours_post_op: f64,
        rppg_features: Option<[f32; 4]>,
        audio_features: Option<[f32; 8]>,
    ) -> ModelScores;
}

/// Deterministic physiological calibration adapter used when no ONNX artifact is mounted.
#[derive(Debug, Default)]
pub struct CalibratedBaselinePort;

impl InferencePort for CalibratedBaselinePort {
    fn model_id(&self) -> &str {
        "calibrated-baseline-port-v3.0"
    }

    fn score_multimodal(
        &self,
        vitals: ValidatedVitals,
        _hours_post_op: f64,
        _rppg_features: Option<[f32; 4]>,
        _audio_features: Option<[f32; 8]>,
    ) -> ModelScores {
        let dt = vitals.temp_delta_c.unwrap_or(0.5);
        let spo2 = vitals.tissue_spo2_pct.unwrap_or(94.0);
        let doppler = vitals.doppler_flow_cms.unwrap_or(18.0);

        let venous_signal = (dt - 1.4).max(0.0) * 1.1 + (88.0 - spo2).max(0.0) * 0.14;
        let arterial_signal = (11.0 - doppler).max(0.0) * 0.35 + (dt - 2.0).max(0.0) * 0.7;

        let e_norm = (2.2 - venous_signal - arterial_signal)
            .clamp(-10.0, 10.0)
            .exp();
        let e_ven = (venous_signal - 0.3).clamp(-10.0, 10.0).exp();
        let e_art = (arterial_signal - 0.5).clamp(-10.0, 10.0).exp();
        let denom = e_norm + e_ven + e_art;

        ModelScores {
            p_normal: e_norm / denom,
            p_venous: e_ven / denom,
            p_arterial: e_art / denom,
            ood_distance: 0.15,
        }
    }
}

/// Production ONNX Runtime adapter executing exported PyTorch multimodal neural networks
/// inside the Rust Axum server behind `flapguard-core` formal safety guards.
pub struct OnnxInferencePort {
    engine: OnnxMultimodalEngine,
}

impl OnnxInferencePort {
    pub fn from_file(model_path: impl AsRef<FsPath>, image_size: usize) -> Result<Self, String> {
        let engine = OnnxMultimodalEngine::from_file(model_path, image_size)
            .map_err(|e| format!("Failed to mount ONNX model: {e}"))?;
        Ok(Self { engine })
    }
}

impl InferencePort for OnnxInferencePort {
    fn model_id(&self) -> &str {
        self.engine.model_tag()
    }

    fn score_multimodal(
        &self,
        vitals: ValidatedVitals,
        hours_post_op: f64,
        rppg_features: Option<[f32; 4]>,
        audio_features: Option<[f32; 8]>,
    ) -> ModelScores {
        let mut tensors = MultimodalTensors::from_validated_vitals(
            vitals,
            hours_post_op,
            self.engine.image_size(),
        );
        if let Some(rppg) = rppg_features {
            tensors.rppg_features = rppg;
        }
        if let Some(audio) = audio_features {
            tensors.audio_features = audio;
        }

        match self.engine.infer(tensors) {
            Ok(out) => ModelScores {
                p_normal: out.p_normal,
                p_venous: out.p_venous,
                p_arterial: out.p_arterial,
                ood_distance: out.ood_distance,
            },
            Err(_) => ModelScores {
                p_normal: f64::NAN,
                p_venous: f64::NAN,
                p_arterial: f64::NAN,
                ood_distance: f64::INFINITY,
            },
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

pub struct AppState {
    pub inference: Arc<dyn InferencePort>,
    pub ledger: Mutex<DualSignedLedger>,
    pub open_alerts: Mutex<HashMap<String, u32>>,
    pub latest_fhir_bundles: Mutex<HashMap<String, serde_json::Value>>,
    pub idempotency_cache: Mutex<HashMap<String, IdempotencyRecord>>,
    pub store: Option<ClinicalStore>,
    pub events_tx: broadcast::Sender<WardEvent>,
    pub mondrian_quantiles: [f64; 3],
    pub public_base_url: String,
    pub auth_policy: AuthPolicy,
    pub security_config: SecurityConfig,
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
        Ok(Arc::new(Self {
            inference,
            ledger: Mutex::new(ledger),
            open_alerts: Mutex::new(HashMap::new()),
            latest_fhir_bundles: Mutex::new(HashMap::new()),
            idempotency_cache: Mutex::new(HashMap::new()),
            store: None,
            events_tx,
            mondrian_quantiles: [0.85, 0.85, 0.85],
            public_base_url,
            auth_policy,
            security_config,
        }))
    }

    /// Production ACID persistent state backed by `redb 5.0.1` (default loopback policy).
    pub fn with_redb(
        inference: Arc<dyn InferencePort>,
        db_path: impl AsRef<FsPath>,
    ) -> Result<Arc<Self>, String> {
        Self::with_redb_and_security(
            inference,
            db_path,
            AuthPolicy::LocalDevLoopbackOnly,
            SecurityConfig::from_env(),
        )
    }

    /// Production ACID persistent state with explicit SMART OAuth2 JWT & CORS hardening.
    pub fn with_redb_and_security(
        inference: Arc<dyn InferencePort>,
        db_path: impl AsRef<FsPath>,
        auth_policy: AuthPolicy,
        security_config: SecurityConfig,
    ) -> Result<Arc<Self>, String> {
        let store = ClinicalStore::open(db_path)?;
        let keys = store.load_or_create_keys()?;
        let entries = store.load_audit_entries()?;
        let ledger = DualSignedLedger::from_key_material_and_entries(keys, entries)
            .map_err(|e| format!("Persisted PQC audit chain integrity failure: {e:?}"))?;
        let open_alerts = store.load_open_alerts()?;
        let latest_fhir_bundles = store.load_fhir_bundles()?;
        let idempotency_cache = store.load_idempotency_records()?;
        let (events_tx, _) = broadcast::channel(128);
        let public_base_url = std::env::var("FLAPGUARD_PUBLIC_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8080".to_owned());

        Ok(Arc::new(Self {
            inference,
            ledger: Mutex::new(ledger),
            open_alerts: Mutex::new(open_alerts),
            latest_fhir_bundles: Mutex::new(latest_fhir_bundles),
            idempotency_cache: Mutex::new(idempotency_cache),
            store: Some(store),
            events_tx,
            mondrian_quantiles: [0.85, 0.85, 0.85],
            public_base_url,
            auth_policy,
            security_config,
        }))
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
    pub persistence: String,
    pub auth_mode: String,
    pub pqc_audit: String,
    pub audit_entries: usize,
    pub audit_intact: bool,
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
        );

    let protected_routes = Router::new()
        .route(
            "/v3/assessments/evaluate",
            post(evaluate_assessment_handler),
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
        .route("/v3/compliance/cbom", get(cbom_handler))
        .route("/v3/dsp/rppg", post(analyze_rppg_handler))
        .route("/v3/dsp/doppler", post(analyze_doppler_handler))
        .route("/v3/stream", get(sse_stream_handler))
        .route(
            "/fhir/Patient/{patient_id}/$perfusion-bundle",
            get(fhir_patient_bundle_handler),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            smart_auth_middleware,
        ));

    public_routes
        .merge(protected_routes)
        .layer(cors)
        .with_state(state)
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
        return auth_error_response(StatusCode::UNAUTHORIZED, &AuthError::MissingBearerToken);
    };

    let clinician = match verifier.verify_token(token, current_epoch_secs()) {
        Ok(c) => c,
        Err(err) => return auth_error_response(StatusCode::UNAUTHORIZED, &err),
    };

    let required = required_scopes_for_path(req.uri().path());
    if !clinician.has_any_scope(required) {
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

fn effective_actor_id(
    verified: Option<&AuthenticatedClinician>,
    requested_actor_id: &str,
) -> String {
    verified.map_or_else(|| requested_actor_id.to_owned(), |c| c.subject.clone())
}

fn extract_idempotency_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|raw| raw.trim().trim_matches('"').trim())
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(ToOwned::to_owned)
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
    sha256_hex(&bytes)
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (entries, intact) = match state.ledger.lock() {
        Ok(guard) => match guard.verify_chain() {
            Ok(v) => (v.checked_entries, v.intact),
            Err(_) => (guard.entries().len(), false),
        },
        Err(_) => (0, false),
    };
    Json(HealthResponse {
        status: "ok".to_owned(),
        safety_kernel: "flapguard-core-no_std-v3".to_owned(),
        inference_port: state.inference.model_id().to_owned(),
        persistence: if state.store.is_some() {
            "redb-5.0-acid".to_owned()
        } else {
            "in-memory".to_owned()
        },
        auth_mode: state.auth_policy.mode_label().to_owned(),
        pqc_audit: "SHA-256 + Ed25519 + NIST-FIPS-204-ML-DSA-65".to_owned(),
        audit_entries: entries,
        audit_intact: intact,
    })
}

async fn jwks_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut keys = Vec::new();
    if let Ok(guard) = state.ledger.lock() {
        let (ed_hex, _) = guard.public_key_metadata();
        if let Ok(bytes) = hex::decode(ed_hex)
            && let Ok(arr) = <[u8; 32]>::try_from(bytes.as_slice())
        {
            keys.push(ed25519_to_jwk(&arr, "flapguard-audit-ed25519"));
        }
    }
    if let AuthPolicy::StrictSmartJwt(ref verifier) = state.auth_policy {
        keys.push(verifier.jwk());
    }
    Json(serde_json::json!({ "keys": keys }))
}

async fn evaluate_assessment_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    auth: Option<Extension<AuthenticatedClinician>>,
    Json(req): Json<EvaluateAssessmentRequest>,
) -> Response {
    let actor_id = effective_actor_id(auth.as_ref().map(|e| &e.0), &req.actor_id);
    let idempotency_key = extract_idempotency_key(&headers);
    let payload_fp = idempotency_key
        .as_ref()
        .map(|_| assessment_fingerprint(&actor_id, &req));

    // Enforce IETF draft-ietf-httpapi-idempotency-key-header-09 before any side effects
    if let (Some(key), Some(fp)) = (&idempotency_key, &payload_fp)
        && let Ok(guard) = state.idempotency_cache.lock()
        && let Some(existing) = guard.get(key)
    {
        if existing.payload_sha256 != *fp {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({
                    "error": "idempotency_key_payload_mismatch",
                    "detail": "Idempotency-Key was previously used with a different clinical payload."
                })),
            )
                .into_response();
        }
        let status = StatusCode::from_u16(existing.status_code).unwrap_or(StatusCode::OK);
        return (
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
            .into_response();
    }

    let gate = evaluate_physiological_gate(RawVitals {
        flap_temp_c: req.flap_temp_c,
        control_temp_c: req.control_temp_c,
        tissue_spo2_pct: req.tissue_spo2_pct,
        doppler_flow_cms: req.doppler_flow_cms,
    });

    let (status, body_json) = match gate {
        GateDecision::InsufficientModalities { provided } => (
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({
                "error": "insufficient_modalities",
                "provided": provided,
                "required": 2
            })
            .to_string(),
        ),

        GateDecision::Artifact(code) => {
            let code_str = artifact_label(code).to_owned();
            let payload = format!("patient={}|artifact={code_str}", req.patient_id);
            let audit_seq = append_audit(
                &state,
                "sensor_artifact_suppressed",
                &actor_id,
                payload.as_bytes(),
            );
            let open_alerts = current_open_alerts(&state, &req.patient_id);

            let fhir_bundle = build_perfusion_fhir_bundle(&FhirAssessmentSnapshot {
                patient_id: req.patient_id.clone(),
                actor_id: actor_id.clone(),
                assessment_id: format!("{}-{audit_seq}", req.patient_id),
                effective_epoch_ms: now_epoch_ms(),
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
            });
            store_fhir_bundle(&state, &req.patient_id, fhir_bundle);

            let _ = state.events_tx.send(WardEvent {
                event_type: "sensor_artifact".to_owned(),
                patient_id: req.patient_id.clone(),
                summary: format!("Artifact suppressed: {code_str}"),
                audit_seq,
            });
            let resp = EvaluateAssessmentResponse {
                outcome: "artifact".to_owned(),
                alarm_suppressed: true,
                artifact_code: Some(code_str),
                model_id: None,
                conformal_set: Vec::new(),
                ambiguous: false,
                abstained_ood: false,
                next_best_check: None,
                open_alerts_for_patient: open_alerts,
                audit_seq,
            };
            (
                StatusCode::OK,
                serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned()),
            )
        }

        GateDecision::Valid(validated) => {
            let scores = state.inference.score_multimodal(
                validated,
                req.hours_post_op,
                req.rppg_features,
                req.audio_features,
            );
            let conf = build_mondrian_set(
                [scores.p_normal, scores.p_venous, scores.p_arterial],
                state.mondrian_quantiles,
            );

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
            if req.has_raw_photo {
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

            let open_alerts = if should_alert {
                increment_open_alerts(&state, &req.patient_id)
            } else {
                current_open_alerts(&state, &req.patient_id)
            };

            let payload = format!(
                "patient={}|model={}|cset={:?}|ood={:.3}|alert={should_alert}",
                req.patient_id,
                state.inference.model_id(),
                cset_labels,
                scores.ood_distance
            );
            let audit_seq =
                append_audit(&state, "clinical_assessment", &actor_id, payload.as_bytes());

            let fhir_bundle = build_perfusion_fhir_bundle(&FhirAssessmentSnapshot {
                patient_id: req.patient_id.clone(),
                actor_id,
                assessment_id: format!("{}-{audit_seq}", req.patient_id),
                effective_epoch_ms: now_epoch_ms(),
                validated_vitals: Some(validated),
                flap_temp_c: req.flap_temp_c,
                control_temp_c: req.control_temp_c,
                artifact_code: None,
                conformal_set: cset_labels.clone(),
                ambiguous,
                abstained_ood,
                next_best_check: next_check.clone(),
                model_id: Some(state.inference.model_id().to_owned()),
                audit_seq,
            });
            store_fhir_bundle(&state, &req.patient_id, fhir_bundle);

            let _ = state.events_tx.send(WardEvent {
                event_type: "assessment_evaluated".to_owned(),
                patient_id: req.patient_id.clone(),
                summary: format!("Set={cset_labels:?} open_alerts={open_alerts}"),
                audit_seq,
            });

            let resp = EvaluateAssessmentResponse {
                outcome: if abstained_ood {
                    "abstained_ood".to_owned()
                } else {
                    "evaluated".to_owned()
                },
                alarm_suppressed: false,
                artifact_code: None,
                model_id: Some(state.inference.model_id().to_owned()),
                conformal_set: cset_labels,
                ambiguous,
                abstained_ood,
                next_best_check: next_check,
                open_alerts_for_patient: open_alerts,
                audit_seq,
            };
            (
                StatusCode::OK,
                serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned()),
            )
        }
    };

    if let (Some(key), Some(fp)) = (idempotency_key, payload_fp) {
        let rec = IdempotencyRecord {
            payload_sha256: fp,
            status_code: status.as_u16(),
            response_json: body_json.clone(),
        };
        store_idempotency_record(&state, &key, rec);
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

async fn resolve_alerts_handler(
    State(state): State<Arc<AppState>>,
    Path(patient_id): Path<String>,
    auth: Option<Extension<AuthenticatedClinician>>,
    Json(req): Json<ResolveAlertsRequest>,
) -> impl IntoResponse {
    let actor_id = effective_actor_id(auth.as_ref().map(|e| &e.0), &req.actor_id);
    if req.clinical_note.trim().is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": "clinical_note_required" })),
        )
            .into_response();
    }
    let previous = set_open_alerts(&state, &patient_id, 0);
    let payload = format!(
        "patient={patient_id}|resolved_previous={previous}|note={}",
        req.clinical_note.trim()
    );
    let audit_seq = append_audit(&state, "alerts_resolved", &actor_id, payload.as_bytes());
    let _ = state.events_tx.send(WardEvent {
        event_type: "alerts_resolved".to_owned(),
        patient_id: patient_id.clone(),
        summary: format!("Clinician resolved {previous} alert(s)"),
        audit_seq,
    });
    (
        StatusCode::OK,
        Json(ResolveAlertsResponse {
            patient_id,
            previous_open_alerts: previous,
            open_alerts: 0,
            audit_seq,
        }),
    )
        .into_response()
}

async fn discharge_handler(
    State(state): State<Arc<AppState>>,
    Path(patient_id): Path<String>,
    auth: Option<Extension<AuthenticatedClinician>>,
    Json(req): Json<DischargeRequest>,
) -> impl IntoResponse {
    let actor_id = effective_actor_id(auth.as_ref().map(|e| &e.0), &req.actor_id);
    let open = current_open_alerts(&state, &patient_id);
    match can_discharge(open) {
        Err(blocked) => {
            let payload = format!(
                "patient={patient_id}|blocked_open_alerts={}",
                blocked.open_alerts
            );
            let audit_seq =
                append_audit(&state, "discharge_blocked", &actor_id, payload.as_bytes());
            (
                StatusCode::CONFLICT,
                Json(DischargeResponse {
                    patient_id,
                    discharged: false,
                    open_alerts: blocked.open_alerts,
                    message: format!(
                        "Discharge blocked: {} unresolved clinical alert(s) remain open.",
                        blocked.open_alerts
                    ),
                    audit_seq,
                }),
            )
        }
        Ok(()) => {
            let payload = format!("patient={patient_id}|discharged=true");
            let audit_seq =
                append_audit(&state, "patient_discharged", &actor_id, payload.as_bytes());
            let _ = state.events_tx.send(WardEvent {
                event_type: "patient_discharged".to_owned(),
                patient_id: patient_id.clone(),
                summary: "Patient discharged with zero open alerts".to_owned(),
                audit_seq,
            });
            (
                StatusCode::OK,
                Json(DischargeResponse {
                    patient_id,
                    discharged: true,
                    open_alerts: 0,
                    message: "Patient discharged cleanly.".to_owned(),
                    audit_seq,
                }),
            )
        }
    }
}

async fn verify_audit_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.ledger.lock() {
        Ok(guard) => match guard.verify_chain() {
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
    let (ed_pk, pqc_pk_sha256) = state.ledger.lock().ok().map_or_else(
        || (String::new(), String::new()),
        |g| g.public_key_metadata(),
    );

    let bom = generate_cyclonedx_1_7_cbom(&CbomContext {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        inference_model_id: state.inference.model_id().to_owned(),
        ed25519_public_key_hex: ed_pk,
        ml_dsa_65_public_key_sha256: pqc_pk_sha256,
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
        .latest_fhir_bundles
        .lock()
        .ok()
        .and_then(|g| g.get(&patient_id).cloned());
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

fn store_idempotency_record(state: &AppState, key: &str, rec: IdempotencyRecord) {
    if let Some(store) = &state.store {
        let _ = store.persist_idempotency_record(key, &rec);
    }
    if let Ok(mut g) = state.idempotency_cache.lock() {
        g.insert(key.to_owned(), rec);
    }
}

fn store_fhir_bundle(state: &AppState, patient_id: &str, bundle: serde_json::Value) {
    if let Some(store) = &state.store {
        let _ = store.persist_fhir_bundle(patient_id, &bundle);
    }
    if let Ok(mut g) = state.latest_fhir_bundles.lock() {
        g.insert(patient_id.to_owned(), bundle);
    }
}

fn append_audit(state: &AppState, event_type: &str, actor_id: &str, payload: &[u8]) -> u64 {
    let entry_opt = state
        .ledger
        .lock()
        .ok()
        .and_then(|mut g| g.append(event_type, actor_id, payload).ok());
    if let Some(entry) = entry_opt {
        if let Some(store) = &state.store {
            let _ = store.persist_audit_entry(&entry);
        }
        entry.seq
    } else {
        0
    }
}

fn current_open_alerts(state: &AppState, patient_id: &str) -> u32 {
    state
        .open_alerts
        .lock()
        .ok()
        .and_then(|g| g.get(patient_id).copied())
        .unwrap_or(0)
}

fn increment_open_alerts(state: &AppState, patient_id: &str) -> u32 {
    let next = state.open_alerts.lock().ok().map_or(0, |mut g| {
        let counter = g.entry(patient_id.to_owned()).or_insert(0);
        *counter = counter.saturating_add(1);
        *counter
    });
    if let Some(store) = &state.store {
        let _ = store.persist_open_alerts(patient_id, next);
    }
    next
}

fn set_open_alerts(state: &AppState, patient_id: &str, new_val: u32) -> u32 {
    let prev = state.open_alerts.lock().ok().map_or(0, |mut g| {
        let old = g.get(patient_id).copied().unwrap_or(0);
        g.insert(patient_id.to_owned(), new_val);
        old
    });
    if let Some(store) = &state.store {
        let _ = store.persist_open_alerts(patient_id, new_val);
    }
    prev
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
    use axum::body::Body;
    use axum::http::Request;
    use ed25519_dalek::SigningKey;
    use http_body_util::BodyExt as _;
    use rand_core::OsRng;
    use security::{SmartJwtVerifier, mint_test_eddsa_jwt};
    use tower::ServiceExt as _;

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

        let port = OnnxInferencePort::from_file(&onnx_path, 128).expect("mount onnx");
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
            first_pqc_fp = summary.ml_dsa_65_public_key_sha256;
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
            assert_eq!(summary2.ml_dsa_65_public_key_sha256, first_pqc_fp);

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

        // First submission + immediate retry in Boot #1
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

        // Reboot #2: replay across restart returns cached seq #1 AND altered payload fails with 422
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

            let guard = state2.ledger.lock().expect("ledger");
            assert_eq!(guard.entries().len(), 1);
        }
    }

    #[tokio::test]
    async fn strict_smart_jwt_enforces_401_403_binds_audit_actor_and_enforces_cors() {
        let sk = SigningKey::generate(&mut OsRng);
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

        let guard = state.ledger.lock().expect("ledger");
        assert_eq!(guard.entries().len(), 1);
        assert_eq!(guard.entries()[0].actor_id, "practitioner/dr-rao");
    }
}
