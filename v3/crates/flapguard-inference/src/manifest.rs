use std::fs;
use std::path::Path;

use ed25519_dalek::{Signature as EdSignature, VerifyingKey};
use fips204::ml_dsa_87;
use fips204::traits::{SerDes as _, Verifier as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};

use crate::InferenceError;

const MODEL_MANIFEST_PQC_CTX: &[u8] = b"flapguard-v3-cnsa2-model-manifest";

/// Signed CNSA 2.0 model release manifest binding ONNX weight SHA-512 (+ SHA-256),
/// calibrated Mondrian conformal quantiles, OOD abstention threshold, and PCCP provenance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelReleaseManifest {
    pub schema_version: String,
    pub model_version: String,
    pub backbone: String,
    pub image_size: usize,
    pub onnx_filename: String,
    pub model_sha256: String,
    #[serde(default)]
    pub model_sha512: Option<String>,
    pub mondrian_alpha: f64,
    pub mondrian_quantiles: [f64; 3],
    pub ood_distance_threshold: f64,
    pub data_provenance: String,
    pub clinical_deployment_eligible: bool,
    #[serde(default)]
    pub ed25519_sig_hex: Option<String>,
    #[serde(default)]
    pub ml_dsa_87_sig_hex: Option<String>,
}

impl ModelReleaseManifest {
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, InferenceError> {
        let raw = fs::read_to_string(path.as_ref())
            .map_err(|e| InferenceError::Io(format!("Failed reading model manifest: {e}")))?;
        serde_json::from_str(&raw).map_err(|e| {
            InferenceError::ManifestInvalid(format!("Failed parsing model manifest JSON: {e}"))
        })
    }

    /// Deterministic canonical signing message shared across Python ML export and Rust verification.
    pub fn canonical_signing_bytes(&self) -> Vec<u8> {
        let sha512_part = self
            .model_sha512
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        format!(
            "flapguard-manifest-v2|{}|{}|{}|{}|{}|{}|{:.6}|{:.6},{:.6},{:.6}|{:.6}|{}|{}",
            self.schema_version,
            self.model_version,
            self.backbone,
            self.image_size,
            self.model_sha256.to_ascii_lowercase(),
            sha512_part,
            self.mondrian_alpha,
            self.mondrian_quantiles[0],
            self.mondrian_quantiles[1],
            self.mondrian_quantiles[2],
            self.ood_distance_threshold,
            self.data_provenance,
            self.clinical_deployment_eligible,
        )
        .into_bytes()
    }

    /// Validates parameter bounds, ONNX SHA-512 + SHA-256 weight integrity, PCCP provenance lock,
    /// and optional/required Ed25519 + NIST FIPS 204 ML-DSA-87 release signatures over SHA-512.
    pub fn verify_against_weights(
        &self,
        actual_onnx_sha256: &str,
        actual_onnx_sha512: &str,
        required_ed25519_pk_hex: Option<&str>,
        required_ml_dsa_87_pk_hex: Option<&str>,
    ) -> Result<(), InferenceError> {
        if self.image_size == 0 || self.image_size > 2048 {
            return Err(InferenceError::ManifestInvalid(format!(
                "Invalid manifest image_size: {}",
                self.image_size
            )));
        }
        if !self.model_sha256.eq_ignore_ascii_case(actual_onnx_sha256) {
            return Err(InferenceError::ManifestInvalid(format!(
                "ONNX SHA-256 mismatch: manifest={} vs disk={actual_onnx_sha256}",
                self.model_sha256
            )));
        }
        if let Some(expected_512) = self.model_sha512.as_deref()
            && !expected_512.eq_ignore_ascii_case(actual_onnx_sha512)
        {
            return Err(InferenceError::ManifestInvalid(format!(
                "ONNX SHA-512 mismatch: manifest={expected_512} vs disk={actual_onnx_sha512}"
            )));
        }
        if !self.mondrian_alpha.is_finite()
            || self.mondrian_alpha <= 0.0
            || self.mondrian_alpha >= 0.5
        {
            return Err(InferenceError::ManifestInvalid(
                "Manifest mondrian_alpha out of (0, 0.5)".to_owned(),
            ));
        }
        for q in self.mondrian_quantiles {
            if !q.is_finite() || !(0.0..=1.0).contains(&q) {
                return Err(InferenceError::ManifestInvalid(
                    "Manifest mondrian_quantiles must be finite in [0, 1]".to_owned(),
                ));
            }
        }
        if !self.ood_distance_threshold.is_finite() || self.ood_distance_threshold <= 0.0 {
            return Err(InferenceError::ManifestInvalid(
                "Manifest ood_distance_threshold must be finite and > 0".to_owned(),
            ));
        }
        if self.clinical_deployment_eligible && self.data_provenance != "irb_clinical_cohort" {
            return Err(InferenceError::ManifestInvalid(
                "Manifest claims clinical_deployment_eligible=true without irb_clinical_cohort provenance"
                    .to_owned(),
            ));
        }

        let digest: [u8; 64] = Sha512::digest(self.canonical_signing_bytes()).into();

        if let Some(pk_hex) = required_ed25519_pk_hex {
            let pk_bytes = hex::decode(pk_hex.trim()).map_err(|e| {
                InferenceError::ManifestInvalid(format!("Invalid Ed25519 public key hex: {e}"))
            })?;
            let pk_arr: [u8; 32] = pk_bytes.try_into().map_err(|_| {
                InferenceError::ManifestInvalid("Ed25519 public key must be 32 bytes".to_owned())
            })?;
            let vk = VerifyingKey::from_bytes(&pk_arr).map_err(|e| {
                InferenceError::ManifestInvalid(format!("Invalid Ed25519 public key: {e}"))
            })?;
            let sig_hex = self.ed25519_sig_hex.as_deref().ok_or_else(|| {
                InferenceError::ManifestInvalid(
                    "Manifest missing required ed25519_sig_hex signature".to_owned(),
                )
            })?;
            let sig_bytes = hex::decode(sig_hex.trim()).map_err(|e| {
                InferenceError::ManifestInvalid(format!("Invalid ed25519_sig_hex: {e}"))
            })?;
            let sig = EdSignature::try_from(sig_bytes.as_slice()).map_err(|_| {
                InferenceError::ManifestInvalid("Invalid Ed25519 signature length".to_owned())
            })?;
            vk.verify_strict(&digest, &sig).map_err(|_| {
                InferenceError::ManifestInvalid(
                    "Manifest Ed25519 signature verification failed".to_owned(),
                )
            })?;
        }

        if let Some(pqc_pk_hex) = required_ml_dsa_87_pk_hex {
            let pk_bytes = hex::decode(pqc_pk_hex.trim()).map_err(|e| {
                InferenceError::ManifestInvalid(format!("Invalid ML-DSA-87 public key hex: {e}"))
            })?;
            let pk_arr: [u8; ml_dsa_87::PK_LEN] = pk_bytes.try_into().map_err(|_| {
                InferenceError::ManifestInvalid("Invalid ML-DSA-87 public key length".to_owned())
            })?;
            let vk = ml_dsa_87::PublicKey::try_from_bytes(pk_arr).map_err(|_| {
                InferenceError::ManifestInvalid("Invalid ML-DSA-87 public key bytes".to_owned())
            })?;
            let sig_hex = self.ml_dsa_87_sig_hex.as_deref().ok_or_else(|| {
                InferenceError::ManifestInvalid(
                    "Manifest missing required ml_dsa_87_sig_hex signature".to_owned(),
                )
            })?;
            let sig_bytes = hex::decode(sig_hex.trim()).map_err(|e| {
                InferenceError::ManifestInvalid(format!("Invalid ml_dsa_87_sig_hex: {e}"))
            })?;
            let sig_arr: [u8; ml_dsa_87::SIG_LEN] = sig_bytes.try_into().map_err(|_| {
                InferenceError::ManifestInvalid("Invalid ML-DSA-87 signature length".to_owned())
            })?;
            if !vk.verify(&digest, &sig_arr, MODEL_MANIFEST_PQC_CTX) {
                return Err(InferenceError::ManifestInvalid(
                    "Manifest ML-DSA-87 PQC signature verification failed".to_owned(),
                ));
            }
        }

        Ok(())
    }
}
