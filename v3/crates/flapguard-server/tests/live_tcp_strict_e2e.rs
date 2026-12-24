#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer as _, SigningKey};
use flapguard_server::security::{
    AuthPolicy, SecurityConfig, SmartJwtVerifier, current_epoch_secs,
};
use flapguard_server::{AppState, CalibratedBaselinePort, build_router};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

fn mint_eddsa_jwt(sk: &SigningKey, kid: &str, claims: &Value) -> String {
    let hdr =
        URL_SAFE_NO_PAD.encode(json!({ "alg": "EdDSA", "typ": "JWT", "kid": kid }).to_string());
    let pay = URL_SAFE_NO_PAD.encode(claims.to_string());
    let input = format!("{hdr}.{pay}");
    let sig = URL_SAFE_NO_PAD.encode(sk.sign(input.as_bytes()).to_bytes());
    format!("{input}.{sig}")
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Option<&str>,
) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("tcp connect");
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        ));
    } else {
        req.push_str("\r\n");
    }
    stream.write_all(req.as_bytes()).await.expect("write req");
    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.expect("read resp");
    String::from_utf8(out).expect("utf8 http response")
}

#[test]
fn real_server_binary_refuses_unauthenticated_lan_bind() {
    let bin = env!("CARGO_BIN_EXE_flapguard-server");
    let output = Command::new(bin)
        .env("FLAPGUARD_BIND", "0.0.0.0:18099")
        .env_remove("FLAPGUARD_JWT_ED25519_PUB_HEX")
        .env_remove("FLAPGUARD_JWT_ED25519_PUB_B64U")
        .env_remove("FLAPGUARD_AUTH_MODE")
        .output()
        .expect("spawn flapguard-server");

    assert!(
        !output.status.success(),
        "flapguard-server MUST fail closed when binding 0.0.0.0 without a JWT verifying key"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Refusing to bind unauthenticated server"),
        "Unexpected stderr: {stderr}"
    );
}

#[tokio::test]
async fn live_tcp_strict_jwt_authenticated_sse_and_atomic_idempotency_e2e() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("live_tcp_e2e.redb");

    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).expect("os csprng");
    let sk = SigningKey::from_bytes(&seed);
    let verifier = SmartJwtVerifier::from_ed25519_bytes(
        sk.verifying_key().to_bytes(),
        "smart-e2e-1",
        "https://ehr.hospital.lan",
        "https://flapguard.hospital.lan",
    )
    .expect("verifier");

    let state = AppState::with_redb_and_security(
        Arc::new(CalibratedBaselinePort),
        &db_path,
        AuthPolicy::StrictSmartJwt(Arc::new(verifier)),
        SecurityConfig {
            allowed_origins: vec!["https://station.hospital.lan".to_owned()],
        },
    )
    .expect("state");

    let app = build_router(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let now = current_epoch_secs();
    let clin_jwt = mint_eddsa_jwt(
        &sk,
        "smart-e2e-1",
        &json!({
            "iss": "https://ehr.hospital.lan",
            "aud": "https://flapguard.hospital.lan",
            "sub": "practitioner/dr-chen",
            "exp": now + 600,
            "scope": "user/Observation.crus user/RiskAssessment.crus"
        }),
    );

    // 1. Unauthenticated GET /v3/stream MUST return HTTP 401 over TCP
    let unauth_sse = send_http(addr, "GET", "/v3/stream", &[], None).await;
    assert!(
        unauth_sse.starts_with("HTTP/1.1 401"),
        "Expected 401 on unauth SSE, got: {unauth_sse}"
    );

    // 2. Open live authenticated TCP SSE stream with Authorization: Bearer
    let mut sse_stream = TcpStream::connect(addr).await.expect("sse connect");
    let sse_req = format!(
        "GET /v3/stream HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\nAuthorization: Bearer {clin_jwt}\r\n\r\n"
    );
    sse_stream
        .write_all(sse_req.as_bytes())
        .await
        .expect("write sse req");

    let mut sse_buf = Vec::new();
    let mut tmp = [0_u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(3), sse_stream.read(&mut tmp))
        .await
        .expect("sse headers timeout")
        .expect("sse read");
    sse_buf.extend_from_slice(&tmp[..n]);
    let sse_head = String::from_utf8_lossy(&sse_buf);
    assert!(
        sse_head.starts_with("HTTP/1.1 200")
            && sse_head.to_ascii_lowercase().contains("text/event-stream"),
        "Expected live 200 text/event-stream, got: {sse_head}"
    );

    // 3. Submit clinical compromise assessment with Idempotency-Key over TCP
    let eval_body = json!({
        "patient_id": "SBX-LIVE-TCP-1",
        "actor_id": "spoofed-body-actor",
        "hours_post_op": 20.0,
        "flap_temp_c": 34.0,
        "control_temp_c": 36.5,
        "tissue_spo2_pct": 76.0,
        "doppler_flow_cms": 9.0
    })
    .to_string();
    let idemp_key = "019b5000-0000-7000-8000-000000000042";
    let eval_resp = send_http(
        addr,
        "POST",
        "/v3/assessments/evaluate",
        &[
            ("Authorization", format!("Bearer {clin_jwt}")),
            ("Idempotency-Key", idemp_key.to_owned()),
        ],
        Some(&eval_body),
    )
    .await;
    assert!(
        eval_resp.starts_with("HTTP/1.1 200"),
        "Expected 200 on authenticated evaluate, got: {eval_resp}"
    );

    // 4. Confirm the live authenticated TCP SSE stream received the pushed event
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !String::from_utf8_lossy(&sse_buf).contains("SBX-LIVE-TCP-1") {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        let read_n = tokio::time::timeout(rem, sse_stream.read(&mut tmp))
            .await
            .expect("timed out waiting for live SSE frame")
            .expect("sse read frame");
        assert!(read_n > 0, "SSE stream closed before delivering event");
        sse_buf.extend_from_slice(&tmp[..read_n]);
    }
    let sse_text = String::from_utf8_lossy(&sse_buf);
    assert!(sse_text.contains("event: assessment_evaluated"));
    assert!(sse_text.contains("SBX-LIVE-TCP-1"));

    // 5. Replay same Idempotency-Key -> X-Idempotent-Replay: true & zero duplicate alerts/audit rows
    let replay_resp = send_http(
        addr,
        "POST",
        "/v3/assessments/evaluate",
        &[
            ("Authorization", format!("Bearer {clin_jwt}")),
            ("Idempotency-Key", idemp_key.to_owned()),
        ],
        Some(&eval_body),
    )
    .await;
    assert!(replay_resp.starts_with("HTTP/1.1 200"));
    assert!(
        replay_resp
            .to_ascii_lowercase()
            .contains("x-idempotent-replay: true")
    );
    assert_eq!(state.audit_entry_count(), 1);
    assert_eq!(
        state.audit_entries_snapshot()[0].actor_id,
        "practitioner/dr-chen"
    );

    // 6. Test Idempotency-Key deduplication on /alerts/resolve as well
    let resolve_body = json!({
        "actor_id": "ignored",
        "clinical_note": "Pedicle checked patent on Doppler"
    })
    .to_string();
    let res_key = "019b5000-0000-7000-8000-000000000043";
    let r1 = send_http(
        addr,
        "POST",
        "/v3/patients/SBX-LIVE-TCP-1/alerts/resolve",
        &[
            ("Authorization", format!("Bearer {clin_jwt}")),
            ("Idempotency-Key", res_key.to_owned()),
        ],
        Some(&resolve_body),
    )
    .await;
    assert!(r1.starts_with("HTTP/1.1 200"));
    let r2 = send_http(
        addr,
        "POST",
        "/v3/patients/SBX-LIVE-TCP-1/alerts/resolve",
        &[
            ("Authorization", format!("Bearer {clin_jwt}")),
            ("Idempotency-Key", res_key.to_owned()),
        ],
        Some(&resolve_body),
    )
    .await;
    assert!(r2.starts_with("HTTP/1.1 200"));
    assert!(
        r2.to_ascii_lowercase()
            .contains("x-idempotent-replay: true")
    );
    assert_eq!(state.audit_entry_count(), 2);

    server_task.abort();
}

#[test]
fn real_server_binary_refuses_lan_bind_without_keystore_kek() {
    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).expect("os csprng");
    let sk = SigningKey::from_bytes(&seed);
    let pub_hex = hex::encode(sk.verifying_key().to_bytes());

    let bin = env!("CARGO_BIN_EXE_flapguard-server");
    let output = Command::new(bin)
        .env("FLAPGUARD_BIND", "0.0.0.0:18098")
        .env("FLAPGUARD_JWT_ED25519_PUB_HEX", pub_hex)
        .env_remove("FLAPGUARD_KEY_KEK_HEX")
        .output()
        .expect("spawn flapguard-server");

    assert!(
        !output.status.success(),
        "flapguard-server MUST fail closed on 0.0.0.0 when FLAPGUARD_KEY_KEK_HEX is unset"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Refusing to boot unsealed keystore"),
        "Unexpected stderr: {stderr}"
    );
}
