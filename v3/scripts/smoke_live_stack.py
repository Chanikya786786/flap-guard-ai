from __future__ import annotations

import argparse
import base64
import json
import ssl
import time
import urllib.error
import urllib.request
from typing import Any


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def mint_smart_eddsa_jwt(priv_hex: str, issuer: str, audience: str, subject: str, scope: str, kid: str = "smart-auth-1") -> str:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    sk = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(priv_hex))
    now = int(time.time())
    header = {"alg": "EdDSA", "typ": "JWT", "kid": kid}
    claims = {
        "iss": issuer.rstrip("/"),
        "aud": audience.rstrip("/"),
        "sub": subject,
        "jti": f"smoke-{now}",
        "exp": now + 600,
        "scope": scope,
    }
    signing_input = (
        f"{b64url(json.dumps(header, separators=(',', ':')).encode())}."
        f"{b64url(json.dumps(claims, separators=(',', ':')).encode())}"
    )
    sig = sk.sign(signing_input.encode("ascii"))
    return f"{signing_input}.{b64url(sig)}"


def http_req(
    url: str,
    method: str = "GET",
    headers: dict[str, str] | None = None,
    body: dict[str, Any] | None = None,
    ssl_ctx: ssl.SSLContext | None = None,
) -> tuple[int, dict[str, str], str]:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    hdrs = dict(headers or {})
    if data is not None:
        hdrs.setdefault("Content-Type", "application/json")
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, context=ssl_ctx, timeout=15) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, {k.lower(): v for k, v in resp.headers.items()}, raw
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        return e.code, {k.lower(): v for k, v in e.headers.items()}, raw


def wait_for_health(base_url: str, ssl_ctx: ssl.SSLContext | None, retries: int = 30) -> tuple[dict[str, Any], dict[str, str]]:
    last_err = ""
    for _ in range(retries):
        try:
            code, hdrs, raw = http_req(f"{base_url}/health", ssl_ctx=ssl_ctx)
            if code == 200:
                try:
                    return json.loads(raw), hdrs
                except json.JSONDecodeError as je:
                    last_err = f"HTTP 200 non-JSON ({je}): {raw[:160]!r}"
                    time.sleep(1.0)
                    continue
            last_err = f"HTTP {code}: {raw[:120]}"
        except Exception as exc:
            last_err = str(exc)
        time.sleep(1.0)
    raise RuntimeError(f"Server did not become healthy at {base_url}/health: {last_err}")


def main() -> int:
    parser = argparse.ArgumentParser(description="Live end-to-end runtime verifier for FlapGuard v3 stack")
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--ed25519-priv-hex", default=None)
    parser.add_argument("--public-url", default=None)
    parser.add_argument("--edge-https", action="store_true")
    parser.add_argument("--insecure-tls", action="store_true")
    args = parser.parse_args()

    base = args.base_url.rstrip("/")
    pub_url = (args.public_url or base).rstrip("/")
    ssl_ctx = None
    if base.startswith("https://"):
        ssl_ctx = ssl.create_default_context()
        if args.insecure_tls:
            ssl_ctx.check_hostname = False
            ssl_ctx.verify_mode = ssl.CERT_NONE

    # 1. Health & Security Headers
    health, h_hdrs = wait_for_health(base, ssl_ctx)
    assert health["status"] == "ok", f"Unhealthy status: {health}"
    assert health["audit_intact"] is True, f"Audit not intact: {health}"
    assert health["clinical_deployment_eligible"] is False, "PCCP clinical lock violated!"
    assert "ML-DSA-87" in health["pqc_audit"] and "SHA-512" in health["pqc_audit"], f"Expected CNSA 2.0 audit: {health}"
    for req_hdr in (
        "x-content-type-options",
        "x-frame-options",
        "referrer-policy",
        "cache-control",
        "content-security-policy",
        "permissions-policy",
        "cross-origin-resource-policy",
    ):
        assert req_hdr in h_hdrs, f"Missing hardened header '{req_hdr}' on /health: {h_hdrs}"
    print(f"[PASS] /health ok | keystore={health['keystore_mode']} | auth={health['auth_mode']} | 7 security headers present")

    # 2. Public Discovery (JWKS + FHIR R4 + SMART v2.2 PKCE S256)
    c_jwks, _, r_jwks = http_req(f"{base}/.well-known/jwks.json", ssl_ctx=ssl_ctx)
    assert c_jwks == 200 and len(json.loads(r_jwks)["keys"]) >= 1
    c_meta, _, r_meta = http_req(f"{base}/fhir/metadata", ssl_ctx=ssl_ctx)
    assert c_meta == 200 and json.loads(r_meta)["fhirVersion"] == "4.0.1"
    c_smart, _, r_smart = http_req(f"{base}/fhir/.well-known/smart-configuration", ssl_ctx=ssl_ctx)
    assert c_smart == 200 and "S256" in json.loads(r_smart)["code_challenge_methods_supported"]
    print("[PASS] Public discovery (.well-known/jwks.json, FHIR 4.0.1 metadata, SMART PKCE S256)")

    # 3. Edge Caddy TLS 1.3 Web PWA & WASM CSP Check (when --edge-https)
    if args.edge_https:
        c_idx, idx_hdrs, idx_body = http_req(f"{base}/", ssl_ctx=ssl_ctx)
        assert c_idx == 200 and "FlapGuard v3 Clinical Station" in idx_body
        assert "'wasm-unsafe-eval'" in idx_hdrs.get("content-security-policy", ""), f"Bad edge CSP: {idx_hdrs}"
        assert "strict-transport-security" in idx_hdrs, f"Missing HSTS header: {idx_hdrs}"
        c_sw, _, sw_body = http_req(f"{base}/sw.js", ssl_ctx=ssl_ctx)
        assert c_sw == 200 and "offline_no_phi_cache" in sw_body
        c_man, _, man_body = http_req(f"{base}/manifest.webmanifest", ssl_ctx=ssl_ctx)
        assert c_man == 200 and json.loads(man_body)["short_name"] == "FlapGuard v3"
        print("[PASS] Caddy TLS 1.3 Web PWA (index.html + sw.js + manifest.webmanifest + WASM CSP + HSTS)")

    # 4. Strict Auth Rejection & Authenticated Clinical Lifecycle
    auth_hdrs: dict[str, str] = {}
    if args.ed25519_priv_hex:
        c_unauth, _, _ = http_req(f"{base}/v3/patients", ssl_ctx=ssl_ctx)
        assert c_unauth == 401, f"Expected 401 without Bearer token, got {c_unauth}"
        tok = mint_smart_eddsa_jwt(
            args.ed25519_priv_hex,
            issuer=pub_url,
            audience=pub_url,
            subject="practitioner/dr-smoke",
            scope="user/Observation.crus user/RiskAssessment.crus user/AuditEvent.rs",
        )
        auth_hdrs["Authorization"] = f"Bearer {tok}"
        print("[PASS] Strict SMART EdDSA JWT enforces 401 unauthenticated & accepts signed Bearer")

    idemp_key = "019b5800-0000-7000-8000-000000000001"
    eval_payload = {
        "patient_id": "BED-SMOKE-1",
        "actor_id": "spoofed-actor",
        "hours_post_op": 18.0,
        "flap_temp_c": 34.0,
        "control_temp_c": 36.5,
        "tissue_spo2_pct": 76.0,
        "doppler_flow_cms": 9.0,
    }
    eval_hdrs = {**auth_hdrs, "Idempotency-Key": idemp_key}
    c1, _, r1 = http_req(f"{base}/v3/assessments/evaluate", "POST", eval_hdrs, eval_payload, ssl_ctx)
    assert c1 == 200, f"Evaluate failed: HTTP {c1} {r1}"
    j1 = json.loads(r1)
    assert j1["open_alerts_for_patient"] == 1 and j1["audit_seq"] == 1

    c2, h2, r2 = http_req(f"{base}/v3/assessments/evaluate", "POST", eval_hdrs, eval_payload, ssl_ctx)
    assert c2 == 200 and h2.get("x-idempotent-replay") == "true" and json.loads(r2)["audit_seq"] == 1

    c_blk, _, r_blk = http_req(
        f"{base}/v3/patients/BED-SMOKE-1/discharge",
        "POST",
        auth_hdrs,
        {"actor_id": "dr-smoke"},
        ssl_ctx,
    )
    assert c_blk == 409 and json.loads(r_blk)["discharged"] is False

    c_aud, _, r_aud = http_req(f"{base}/v3/audit/verify", headers=auth_hdrs, ssl_ctx=ssl_ctx)
    j_aud = json.loads(r_aud)
    assert c_aud == 200 and j_aud["intact"] is True and "ML-DSA-87" in j_aud["algorithms"]

    c_cbom, _, r_cbom = http_req(f"{base}/v3/compliance/cbom", headers=auth_hdrs, ssl_ctx=ssl_ctx)
    j_cbom = json.loads(r_cbom)
    assert c_cbom == 200 and j_cbom["specVersion"] == "1.7" and len(j_cbom["components"]) >= 200

    c_fhir, _, r_fhir = http_req(f"{base}/fhir/Patient/BED-SMOKE-1/$perfusion-bundle", headers=auth_hdrs, ssl_ctx=ssl_ctx)
    assert c_fhir == 200 and "Near-infrared spectroscopy" in r_fhir

    c_res, _, _ = http_req(
        f"{base}/v3/patients/BED-SMOKE-1/alerts/resolve",
        "POST",
        auth_hdrs,
        {"actor_id": "dr-smoke", "clinical_note": "Pedicle verified patent; warm pink flap"},
        ssl_ctx,
    )
    assert c_res == 200

    c_dis, _, r_dis = http_req(
        f"{base}/v3/patients/BED-SMOKE-1/discharge",
        "POST",
        auth_hdrs,
        {"actor_id": "dr-smoke"},
        ssl_ctx,
    )
    assert c_dis == 200 and json.loads(r_dis)["discharged"] is True

    print("[PASS] Full live clinical lifecycle (UUIDv7 eval+replay -> 409 block -> ML-DSA-87 audit -> CycloneDX 1.7 -> FHIR R4 NIRS -> resolve -> 200 discharge)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
