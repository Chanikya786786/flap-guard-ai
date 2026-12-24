#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use flapguard_server::{
    AppState, CalibratedBaselinePort, InferencePort, OnnxInferencePort, build_router,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bind_addr = std::env::var("FLAPGUARD_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let db_path = std::env::var("FLAPGUARD_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data/flapguard_v3.redb"));
    let image_size: usize = std::env::var("FLAPGUARD_ONNX_IMAGE_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(128);

    let candidate_model = std::env::var("FLAPGUARD_ONNX_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("ml/artifacts/flapguard_multimodal_fp32.onnx"));

    let inference: Arc<dyn InferencePort> = if candidate_model.exists() {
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

    let state = AppState::with_redb(inference, &db_path)?;
    let restored_entries = state.ledger.lock().map_or(0, |g| g.entries().len());
    println!(
        "Opened verified redb 5.0 ACID clinical ledger at {} ({restored_entries} verified entries)",
        db_path.display()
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
