#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use flapguard_server::{AppState, CalibratedBaselinePort, build_router};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bind_addr = std::env::var("FLAPGUARD_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let state = AppState::new(Arc::new(CalibratedBaselinePort))?;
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
