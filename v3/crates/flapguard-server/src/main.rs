#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use flapguard_server::observability::RateLimiter;
use flapguard_server::security::{
    SecurityConfig, resolve_auth_policy_for_bind, resolve_keystore_kek_for_bind,
};
use flapguard_server::{AppState, build_router, env_flag_enabled, resolve_inference_port};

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
    let require_onnx = env_flag_enabled("FLAPGUARD_REQUIRE_ONNX");
    let require_signed_manifest = env_flag_enabled("FLAPGUARD_REQUIRE_SIGNED_MANIFEST");

    let (inference, inference_msg) = resolve_inference_port(
        &candidate_manifest,
        &candidate_model,
        image_size,
        req_ed_pk.as_deref(),
        req_pqc_pk.as_deref(),
        require_onnx,
        require_signed_manifest,
    )?;
    println!("{inference_msg}");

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
        "Opened verified redb 5.0 ACID clinical ledger at {} ({restored_entries} verified entries, keystore={}, phi_at_rest={})",
        db_path.display(),
        state.keystore_mode,
        state.phi_at_rest_encryption
    );
    println!(
        "Security posture: auth={} | cors_origins={:?} | idempotency_ttl={}s | require_onnx={} | require_signed_manifest={}",
        auth_policy.mode_label(),
        security_config.allowed_origins,
        idempotency_ttl_secs,
        require_onnx,
        require_signed_manifest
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
