use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use crate::security::is_loopback_bind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHttpTarget {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EhrPushReceipt {
    pub http_status: u16,
    pub accepted: bool,
}

/// Parses and validates an outbound hospital EHR FHIR endpoint URL.
/// Fails closed if cleartext `http://` targets any non-loopback host.
pub fn parse_and_validate_ehr_url(url: &str) -> Result<ParsedHttpTarget, String> {
    let trimmed = url.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https".to_owned(), r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http".to_owned(), r)
    } else {
        return Err("EHR URL must start with https:// (or http:// on loopback)".to_owned());
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_owned()),
        None => (rest, "/".to_owned()),
    };
    if authority.is_empty() {
        return Err("EHR URL missing host authority".to_owned());
    }

    let (host, port) = if let Some((h, p_str)) = authority.rsplit_once(':') {
        let p = p_str
            .parse::<u16>()
            .map_err(|_| format!("Invalid port in EHR URL: '{p_str}'"))?;
        (h.to_owned(), p)
    } else {
        (
            authority.to_owned(),
            if scheme == "https" { 443 } else { 80 },
        )
    };

    let bind_probe = format!("{host}:{port}");
    if scheme == "http" && !is_loopback_bind(&bind_probe) {
        return Err(format!(
            "Refusing cleartext HTTP FHIR push to non-loopback host '{host}'; use HTTPS or terminate via local PQC TLS sidecar."
        ));
    }

    Ok(ParsedHttpTarget {
        scheme,
        host,
        port,
        path,
    })
}

/// Pushes a validated HL7 FHIR R4 transaction Bundle to a local/sidecar FHIR HTTP endpoint
/// (e.g., loopback Caddy/Envoy PQC TLS egress proxy or local HAPI FHIR gateway).
pub async fn push_fhir_bundle_http(
    endpoint_url: &str,
    bundle: &Value,
    bearer_token: Option<&str>,
    idempotency_key: Option<&str>,
    timeout: Duration,
) -> Result<EhrPushReceipt, String> {
    let target = parse_and_validate_ehr_url(endpoint_url)?;
    if target.scheme != "http" {
        return Err(
            "Direct TLS termination is delegated to the hospital PQC TLS sidecar proxy; point FLAPGUARD_EHR_FHIR_URL at your loopback sidecar (http://127.0.0.1:<port>/fhir)."
                .to_owned(),
        );
    }

    let body = serde_json::to_string(bundle)
        .map_err(|e| format!("Failed serializing FHIR bundle: {e}"))?;
    let mut req = format!(
        "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/fhir+json\r\nAccept: application/fhir+json\r\nConnection: close\r\nContent-Length: {}\r\n",
        target.path,
        target.host,
        target.port,
        body.len()
    );
    if let Some(tok) = bearer_token.map(str::trim).filter(|s| !s.is_empty()) {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if let Some(key) = idempotency_key.map(str::trim).filter(|s| !s.is_empty()) {
        req.push_str(&format!("Idempotency-Key: {key}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&body);

    let addr = format!("{}:{}", target.host, target.port);
    let mut stream = tokio::time::timeout(timeout, TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Timed out connecting to EHR FHIR gateway {addr}"))?
        .map_err(|e| format!("Failed connecting to EHR FHIR gateway {addr}: {e}"))?;

    tokio::time::timeout(timeout, stream.write_all(req.as_bytes()))
        .await
        .map_err(|_| "Timed out writing FHIR transaction request".to_owned())?
        .map_err(|e| format!("Failed writing FHIR transaction request: {e}"))?;

    let mut resp_bytes = Vec::new();
    tokio::time::timeout(timeout, stream.read_to_end(&mut resp_bytes))
        .await
        .map_err(|_| "Timed out reading FHIR transaction response".to_owned())?
        .map_err(|e| format!("Failed reading FHIR transaction response: {e}"))?;

    let status_line = String::from_utf8_lossy(&resp_bytes)
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("Malformed HTTP status line from EHR gateway: '{status_line}'"))?;

    Ok(EhrPushReceipt {
        http_status: code,
        accepted: (200..300).contains(&code),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flapguard_fhir::r4::FhirAssessmentSnapshot;
    use flapguard_fhir::validator::build_validated_perfusion_fhir_bundle;
    use tokio::net::TcpListener;

    #[test]
    fn rejects_cleartext_http_to_non_loopback_hospital_host() {
        assert!(parse_and_validate_ehr_url("http://10.24.0.50:8080/fhir").is_err());
        assert!(parse_and_validate_ehr_url("https://ehr.hospital.lan/fhir").is_ok());
        assert!(parse_and_validate_ehr_url("http://127.0.0.1:8085/fhir").is_ok());
    }

    #[tokio::test]
    async fn pushes_validated_fhir_r4_bundle_to_loopback_ehr_gateway() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock ehr");
        let addr = listener.local_addr().expect("addr");

        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0_u8; 8192];
            let n = sock.read(&mut buf).await.expect("read");
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            assert!(text.starts_with("POST /fhir HTTP/1.1"));
            assert!(text.contains("application/fhir+json"));
            assert!(text.contains("Authorization: Bearer ehr-jwt-token"));
            assert!(text.contains("Near-infrared spectroscopy"));
            let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            sock.write_all(resp.as_bytes()).await.expect("write");
        });

        let bundle = build_validated_perfusion_fhir_bundle(&FhirAssessmentSnapshot {
            patient_id: "BED-EHR-1".to_owned(),
            actor_id: "practitioner/dr-chen".to_owned(),
            assessment_id: "BED-EHR-1-1".to_owned(),
            effective_epoch_ms: 1_800_000_000_000,
            validated_vitals: Some(flapguard_core::ValidatedVitals {
                temp_delta_c: Some(2.2),
                tissue_spo2_pct: Some(77.0),
                doppler_flow_cms: Some(9.5),
                modality_count: 3,
            }),
            flap_temp_c: Some(34.3),
            control_temp_c: Some(36.5),
            artifact_code: None,
            conformal_set: vec!["VenousCompromise".to_owned()],
            ambiguous: false,
            abstained_ood: false,
            next_best_check: None,
            model_id: Some("ort-multimodal-fp32:test".to_owned()),
            audit_seq: 1,
        })
        .expect("validated bundle");

        let url = format!("http://{addr}/fhir");
        let receipt = push_fhir_bundle_http(
            &url,
            &bundle,
            Some("ehr-jwt-token"),
            Some("019b5100-0000-7000-8000-000000000001"),
            Duration::from_secs(3),
        )
        .await
        .expect("ehr push");

        assert!(receipt.accepted);
        assert_eq!(receipt.http_status, 200);
        server_task.await.expect("mock ehr done");
    }
}
