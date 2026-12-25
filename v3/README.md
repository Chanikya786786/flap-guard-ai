# FlapGuard v3 — Formally Verified Multimodal Clinical Perfusion System

FlapGuard v3 is a cross-platform (Rust Server, Browser WebAssembly PWA, Android Native) microvascular free-flap perfusion monitoring system combining formal verification, post-quantum cryptographic auditing, multimodal deep learning, contactless signal processing, and HL7 FHIR R4 interoperability.

> **Clinical Governance Notice:** Engineering architecture, safety invariants, numerical parity (2.384e-7 PyTorch <-> Rust ONNX FP32), cryptographic security, and compliance gates are verified end-to-end. Neural weights remain locked to clinical_deployment_eligible: false by v3/ml/src/flapguard_ml/pccp_gate.py (enforcing v3/governance/pccp_gates.json, data_provenance == "irb_clinical_cohort", and require_human_cryptographic_signoff: true) until trained and externally validated on an IRB-approved free-flap cohort.

## Verified Architecture (Modules 0A - 14)

| Component | Stack & Verified Guarantees |
| :--- | :--- |
| v3/crates/flapguard-core | no_std, forbid(unsafe_code), fixed-point integer clinical units, 6 Kani CaDiCaL formal proofs (+ exhaustive 2,048-state modality check), 4,096-case Proptest fuzzing |
| v3/crates/flapguard-audit | Dual-signed SHA-512 hash chain (Ed25519 + NIST FIPS 204 ML-DSA-87), ZeroizeOnDrop keys, O(1) liveness check, prepare/commit rollback safety |
| v3/crates/flapguard-dsp | Native + WASM32 contactless video rPPG (POS + zero-phase Butterworth + AETHER flicker cancellation) & 64-band Log-Mel acoustic Doppler (rustfft 6.4.1) |
| v3/crates/flapguard-fhir | HL7 FHIR R4 (4.0.1) Bundles with NIRS method/bodySite precision + strict R4 validator, SMART v2.2 discovery, build-time full-lockfile CycloneDX 1.7 SBOM+CBOM |
| v3/crates/flapguard-inference | Safe Rust ONNX Runtime 1.31 (ort 2.0.0-rc.15), decompression-safe PNG/JPEG decoding, dual-signed Ed25519+ML-DSA-87 model release manifests & OOD abstention |
| v3/crates/flapguard-server | Axum 0.8.9, single-transaction redb 5.0.1 ACID store, AES-256-GCM + Argon2id (RFC 9106) sealed keystore, multi-kid JWKS + jti revocation, longitudinal patient history & ward roster, scoped Idempotency-Key + TTL pruning, rate limiting (429), Prometheus /metrics, outbound EHR FHIR pusher, SSE /v3/stream |
| v3/crates/flapguard-wasm & v3/web | wasm-bindgen 0.2.130 .wasm + React 19.3.1 / Vite 8.4.5 / TS 7.1.2 PWA with Web Crypto AES-256-GCM outbox, SMART v2.2 PKCE S256, live webcam rPPG & mic Doppler, ICU ward roster, SVG trends & WCAG 2.2 AA/AAA |
| v3/crates/flapguard-mobile & v3/android | UniFFI 0.33.0 + cargo-ndk 4.1.2 (arm64-v8a & x86_64 16 KB .so), AGP 9.5.0, Compose M3, live CameraX 1.6.1 RAW/16-patch rPPG, 16 kHz AudioRecord Doppler, ONNX Runtime Android 1.31.1, Tink 1.24 + DataStore 1.3 encrypted outbox, OkHttp 5.5 HTTPS sync, 16/16 .so 16 KB aligned R8 release |
| v3/ml & v3/governance | PyTorch 2.16 Siamese/CORAL multimodal net, modality-dropout training + LOMO ablation + Mondrian calibration CLI, IEC 62304 / ISO 14971 / FDA PCCP traceability pack |
| v3/deploy | Distroless Debian 13 (gcr.io/distroless/cc-debian13:nonroot) server image, Caddy 2.11.9 PQC Hybrid TLS 1.3 (X25519MLKEM768) edge proxy & hardened docker-compose.yml |

## Full Verification Commands

```powershell
# 1. ML Lab + Export FP32 ONNX + Golden Parity Fixture + Model Manifest
cd v3/ml && uv sync && uv run pytest -v
uv run python -m flapguard_ml.cli_export --out-dir artifacts --backbone convnext_atto --image-size 128

# 2. Rust Workspace (8 crates + PyTorch<->Rust parity + Live TCP Strict E2E + RustSec 0-CVE Audit)
cd ..
$env:FLAPGUARD_REQUIRE_ONNX_PARITY = "1"
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets && cargo audit
python scripts/generate_sbom_cbom.py --check

# 3. Web Clinical Station (Real Rust WASM + TS 7.1 + 14/14 Vitest + axe-core WCAG 2.2 AA + PWA + npm audit)
cd web && npm ci && npm run typecheck && npm run test && npm run build && npm audit --audit-level=high

# 4. Android Native (arm64-v8a + x86_64 16 KB .so + 9/9 JUnit + Debug & R8 Release APKs + 16 KB Dual Audit)
cd .. && cargo ndk -t arm64-v8a -t x86_64 --platform 26 -o android/app/src/main/jniLibs build -p flapguard-mobile --release
cd android && .\gradlew.bat testDebugUnitTest assembleDebug assembleRelease --no-daemon
python ..\scripts\verify_android_16kb.py app\build\outputs\apk\release\app-release-unsigned.apk
```

## Supply-Chain Provenance & Container Gates

- **6-Pillar CI (`.github/workflows/v3-zenith-gates.yml`):** Kani formal proofs, Rust/WASM/Web, PyTorch↔Rust ORT parity, Android 16 KB UniFFI/Compose, RustSec/npm/SBOM audit, and live Distroless + Caddy 2.11.9 TLS 1.3 container E2E + Trivy `v0.36.0` scan.
- **Keyless Release Attestation (`.github/workflows/v3-release-attest.yml`):** Tags matching `v3.*` publish `SHA512SUMS.txt`, 470-asset CycloneDX 1.7 SBOM+CBOM, and keyless Sigstore SLSA v1 + SBOM attestations via `actions/attest@v4`.
