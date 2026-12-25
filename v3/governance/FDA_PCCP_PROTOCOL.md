# FlapGuard v3 — FDA Predetermined Change Control Plan (PCCP) Engineering Protocol

Aligned with the FDA Final Guidance on *Marketing Submission Recommendations for a Predetermined Change Control Plan for Artificial Intelligence-Enabled Device Software Functions* (Aug 2025 / updated 2026) and mechanically enforced by `v3/governance/pccp_gates.json` and `v3/ml/src/flapguard_ml/pccp_gate.py`.

## 1. Description of Modifications (Bounded Scope)
Planned future post-authorization modifications are strictly limited to:
1. **Model Weight Retraining & Recalibration:** Updating `FlapPerfusionMultimodalNet` weights, OOD centroid, and Mondrian conformal quantiles (`q_hat`) on newly acquired, IRB-approved multi-center free-flap cohorts covering Fitzpatrick I–VI / Monk Skin Tone Scale strata.
2. **Modality Calibration Updates:** Re-fitting `ood_distance_threshold` and per-class nonconformity quantiles without altering the formally verified `flapguard-core` safety invariants (`evaluate_physiological_gate`, `can_discharge`).

*Out of Scope (Requires New Marketing Submission):* Changes to intended use, target anatomy beyond microvascular free flaps, removal of the physiological artifact gate, or autonomous therapeutic actuation.

## 2. Modification Protocol (Automated Verification Gates)
Every challenger model must pass ALL automated gates in `v3/governance/pccp_gates.json` before human sign-off:
- **Zero Patient Leakage:** Strict `patient_id` group-isolated train/calibration/test splits (`patient_group_split` + `assert_zero_patient_leakage`).
- **Clinical Sensitivity & Calibration Floors:** Venous compromise sensitivity `>= 0.92`, arterial compromise sensitivity `>= 0.94`, minimum Mondrian class-conditional coverage `>= 0.88`, Expected Calibration Error `<= 0.05`.
- **Missing-Modality Resilience (LOMO):** Verified non-degradation under Leave-One-Modality-Out ablation across visual, vitals, rPPG, and Doppler audio streams.
- **Cross-Runtime Bit-Exactness & Edge Budget:** PyTorch ↔ Rust ONNX Runtime FP32 max absolute diff `< 1e-4`, on-device latency `<= 150 ms`, peak RAM `<= 256 MB`.
- **Cryptographic Release Provenance:** Challenger weights and quantiles are bound into `model_manifest.json` (SHA-512 + Ed25519 + NIST FIPS 204 ML-DSA-87) with `require_human_cryptographic_signoff: true`.

## 3. Impact Assessment & Rollback
- All inference evaluations log `model_id` (SHA-256 prefix) into the immutable dual-signed PQC audit ledger and FHIR R4 `RiskAssessment` resources.
- Rollback to the prior champion model requires restoring the prior signed `model_manifest.json` + `.onnx` artifact; `flapguard-server` verifies SHA-256 and signatures fail-closed at startup.
