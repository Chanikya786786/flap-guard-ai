#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use flapguard_server::observability::RateLimiter;
use flapguard_server::security::{
    SecurityConfig, resolve_auth_policy_for_bind, resolve_keystore_kek_for_bind,
};
use flapguard_server::{
    AppState, CalibratedBaselinePort, InferencePort, OnnxInferencePort, build_router,
};

/// 8 MiB stack for both bootstrap and every Tokio worker thread so CNSA 2.0 Level 5
/// `ML-DSA-87` lattice keygen/signing + `Argon2id` never overflow Windows' 1 MiB default main stack.
const SERVER_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let handle = std::thread::Builder::new()
        .name("flapguard-main".to_owned())
        .stack_size(SERVER_THREAD_STACK_BYTES)
        .spawn(|| -> Result<(), String> {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(SERVER_THREAD_STACK_BYTES)
                .build()
                .map_err(|e| format!("Failed building Tokio runtime: {e}"))?;
            rt.block_on(run_server()).map_err(|e| e.to_string())
        })
        .map_err(|e| format!("Failed spawning FlapGuard main thread: {e}"))?;

    match handle.join() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(msg)) => Err(msg.into()),
        Err(_) => Err("FlapGuard main runtime thread panicked".into()),
    }
}

async fn run_server() -> Result<(), Box<dyn std::error::Error>> {
    let bind_addr = std::env::var("FLAPGUARD_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let public_base_url =
        std::env::var("FLAPGUARD_PUBLIC_URL").unwrap_or_else(|_| format!("http://{bind_addr}"));
    let db_path = std::env::var("FLAPGUARD_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data/flapguard_v3.redb"));
    let image_size: usize = std::env::var("FLAPGUARD_ONNX_IMAGE_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(128);
    let idempotency_ttl_secs: u64 = std::env::var("FLAPGUARD_IDEMPOTENCY_TTL_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&v| v > 0)
        .unwrap_or(86_400);

    // Fail closed if binding to any non-loopback LAN interface without SMART JWT + AES-256-GCM KEK
    let auth_policy = resolve_auth_policy_for_bind(&bind_addr, &public_base_url)?;
    let keystore_kek = resolve_keystore_kek_for_bind(&bind_addr)?;
    let security_config = SecurityConfig::from_env();
    let rate_limiter = RateLimiter::from_env();

    let candidate_manifest = std::env::var("FLAPGUARD_MODEL_MANIFEST")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("ml/artifacts/model_manifest.json"));
    let candidate_model = std::env::var("FLAPGUARD_ONNX_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("ml/artifacts/flapguard_multimodal_fp32.onnx"));
    let req_ed_pk = std::env::var("FLAPGUARD_MODEL_SIGNING_ED25519_PUB_HEX")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let req_pqc_pk = std::env::var("FLAPGUARD_MODEL_SIGNING_MLDSA87_PUB_HEX")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let inference: Arc<dyn InferencePort> = if candidate_manifest.exists() {
        let port = OnnxInferencePort::from_manifest(
            &candidate_manifest,
            req_ed_pk.as_deref(),
            req_pqc_pk.as_deref(),
        )?;
        let cal = port.calibration_policy();
        println!(
            "Mounted manifest-verified ONNX model: {} (provenance={}, clinical_eligible={}, q={:?}, ood_max={:.2})",
            port.model_id(),
            cal.data_provenance,
            cal.clinical_deployment_eligible,
            cal.mondrian_quantiles,
            cal.ood_distance_threshold
        );
        Arc::new(port)
    } else if candidate_model.exists() {
        let port = OnnxInferencePort::from_file(&candidate_model, image_size)?;
        println!(
            "Mounted live ONNX multimodal neural network: {} ({})",
            port.model_id(),
            candidate_model.display()
        );
        Arc::new(port)
    } else {
        println!(
            "No ONNX artifact found at {}; using calibrated baseline port.",
            candidate_model.display()
        );
        Arc::new(CalibratedBaselinePort)
    };

    let state = AppState::with_redb_full(
        inference,
        &db_path,
        auth_policy.clone(),
        security_config.clone(),
        &keystore_kek,
        idempotency_ttl_secs,
        rate_limiter,
    )?;
    let restored_entries = state.audit_entry_count();
    println!(
        "Opened verified redb 5.0 ACID clinical ledger at {} ({restored_entries} verified entries, keystore={})",
        db_path.display(),
        state.keystore_mode
    );
    println!(
        "Security posture: auth={} | cors_origins={:?} | idempotency_ttl={}s",
        auth_policy.mode_label(),
        security_config.allowed_origins,
        idempotency_ttl_secs
    );

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    println!("FlapGuard v3 Rust server listening on http://{bind_addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
