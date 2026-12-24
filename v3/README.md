# FlapGuard v3 — Formally Verified Multimodal Clinical Perfusion System

FlapGuard v3 is a cross-platform (Rust Server, Browser WebAssembly, Android Native) microvascular free-flap perfusion monitoring system combining formal verification, post-quantum cryptographic auditing, multimodal deep learning, contactless signal processing, and HL7 FHIR R4 interoperability.

> **Clinical Governance Notice:** The architecture, inference parity (2.384e-7 PyTorch <-> Rust ONNX FP32), safety invariants, and compliance gates are verified end-to-end. Neural weights are gated to clinical_deployment_eligible: false by v3/ml/src/flapguard_ml/pccp_gate.py (enforcing v3/governance/pccp_gates.json thresholds, data_provenance == "irb_clinical_cohort", and require_human_cryptographic_signoff: true) until trained and externally validated on an IRB-approved free-flap cohort.

## Architecture (8 Rust Crates + ML Lab + Web + Android)

| Component | Stack & Guarantees |
| :--- | :--- |
| v3/crates/flapguard-core | no_std, forbid(unsafe_code), fixed-point integer clinical units, 5 Kani CaDiCaL formal proofs, 4,096-case Proptest fuzzing |
| v3/crates/flapguard-audit | Dual-signed SHA-256 hash chain (Ed25519 + NIST FIPS 204 ML-DSA-65) with prepare/commit rollback safety |
| v3/crates/flapguard-dsp | Native + WASM32 contactless video rPPG (POS + zero-phase Butterworth + AETHER flicker cancellation) & 64-band Log-Mel acoustic Doppler (rustfft 6.4.1) |
| v3/crates/flapguard-fhir | HL7 FHIR R4 (4.0.1) Bundles (LOINC 8310-5, 59408-5, 11692-1), SMART App Launch v2.2 discovery, OWASP CycloneDX 1.7 SBOM/CBOM |
| v3/crates/flapguard-inference | Safe Rust ONNX Runtime 1.31 (ort 2.0.0-rc.15) executing exported PyTorch FP32 multimodal graphs |
| v3/crates/flapguard-server | Axum 0.8.9 + single-transaction redb 5.0.1 ACID store, SMART v2.2 EdDSA JWT auth (401/403), fail-closed non-loopback guard, scoped Idempotency-Key, strict CORS, PHI security headers, per-route DefaultBodyLimit (256 KiB clinical / 8 MiB DSP), SSE /v3/stream |
| v3/crates/flapguard-wasm & v3/web | wasm-bindgen 0.2.130 .wasm + React 19.3.1 / Vite 8.4.5 / TS 7.1.2 station with authenticated fetch SSE, UUIDv7 IndexedDB outbox, WCAG 2.2 AA/AAA Light & OLED Dark |
| v3/crates/flapguard-mobile & v3/android | UniFFI 0.33.0 + cargo-ndk 4.1.2 (arm64-v8a & x86_64 16 KB-aligned .so), AGP 9.5.0, Compose M3, CameraX 1.6.1 Adobe DNG RAW, R8-minified release APK (zipalign -c -P 16 4) |
| v3/ml | PyTorch 2.16 DINOv3-ConvNeXt Siamese/CORAL multimodal net, FPN segmentation, DopplerAudioCNN, Mondrian conformal calibration, PCCP provenance gate |

## Verification Commands

```powershell
# 1. ML Lab + Export FP32 ONNX + Golden Parity Fixture
cd v3/ml
uv sync
uv run pytest -v
uv run python -m flapguard_ml.cli_export --out-dir artifacts --backbone convnext_atto --image-size 128

# 2. Rust Workspace (8 crates + PyTorch<->Rust parity + Live TCP Strict E2E + RustSec Audit)
cd ..
$env:FLAPGUARD_REQUIRE_ONNX_PARITY = "1"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo audit

# 3. Web Clinical Station (Real Rust WASM + TS 7.1 + Vitest + axe-core WCAG 2.2 AA + Vite 8 + npm audit)
cd web
npm ci
npm run typecheck
npm run test
npm run build
npm audit --audit-level=high

# 4. Android Native (arm64-v8a + x86_64 16 KB .so + JNA Rust tests + Debug & R8 Release APKs + 16 KB audit)
cd ..
cargo ndk -t arm64-v8a -t x86_64 --platform 26 -o android/app/src/main/jniLibs build -p flapguard-mobile --release
cd android
.\gradlew.bat testDebugUnitTest assembleDebug assembleRelease --no-daemon
python ..\scripts\verify_android_16kb.py app\build\outputs\apk\release\app-release-unsigned.apk
```

## Hospital LAN Deployment Posture

Binding FLAPGUARD_BIND to any non-loopback interface (0.0.0.0 or LAN IP) fails closed at startup unless an Ed25519 SMART JWT public key (FLAPGUARD_JWT_ED25519_PUB_HEX or FLAPGUARD_JWT_ED25519_PUB_B64U) is configured. Terminate Post-Quantum Hybrid TLS 1.3 (X25519MLKEM768) in front of 127.0.0.1:8080 using v3/deploy/tls/Caddyfile (Caddy >= 2.11.1) or v3/deploy/tls/nginx-flapguard-pqc.conf (Nginx + OpenSSL >= 3.5.6).
