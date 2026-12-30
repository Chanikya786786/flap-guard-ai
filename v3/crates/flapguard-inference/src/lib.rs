#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod image_prep;
pub mod manifest;

#[cfg(feature = "onnx-runtime")]
use std::fs;
#[cfg(feature = "onnx-runtime")]
use std::path::Path;
#[cfg(feature = "onnx-runtime")]
use std::sync::{Mutex, OnceLock};
#[cfg(feature = "onnx-runtime")]
use std::time::Instant;

use flapguard_core::ValidatedVitals;
use image_prep::decode_rgb_nchw;
#[cfg(feature = "onnx-runtime")]
use manifest::ModelReleaseManifest;
#[cfg(feature = "onnx-runtime")]
use ort::environment::Environment;
#[cfg(feature = "onnx-runtime")]
use ort::session::Session;
#[cfg(feature = "onnx-runtime")]
use ort::session::builder::GraphOptimizationLevel;
#[cfg(feature = "onnx-runtime")]
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
#[cfg(feature = "onnx-runtime")]
use sha2::{Digest, Sha256, Sha512};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferenceError {
    Io(String),
    Runtime(String),
    ShapeMismatch { expected: usize, actual: usize },
    InvalidImage(String),
    ManifestInvalid(String),
    LockPoisoned,
    InvalidOutput(String),
}

impl std::fmt::Display for InferenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
            Self::Runtime(msg) => write!(f, "ONNX Runtime error: {msg}"),
            Self::ShapeMismatch { expected, actual } => {
                write!(
                    f,
                    "Tensor length mismatch: expected {expected}, got {actual}"
                )
            }
            Self::InvalidImage(msg) => write!(f, "Invalid image input: {msg}"),
            Self::ManifestInvalid(msg) => write!(f, "Invalid model manifest: {msg}"),
            Self::LockPoisoned => write!(f, "ONNX session mutex poisoned"),
            Self::InvalidOutput(msg) => write!(f, "Invalid model output: {msg}"),
        }
    }
}

impl std::error::Error for InferenceError {}

/// Full 6-stream multimodal input matching `FlapPerfusionMultimodalNet`.
#[derive(Debug, Clone)]
pub struct MultimodalTensors {
    pub image_size: usize,
    pub flap_image: Vec<f32>,
    pub control_image: Vec<f32>,
    pub has_control_image: f32,
    pub vitals: [f32; 8],
    pub rppg_features: [f32; 4],
    pub audio_features: [f32; 8],
}

impl MultimodalTensors {
    /// Constructs neutral-image + validated-vitals tensors for vitals-first bedside calls
    /// while preserving exact multimodal graph execution.
    pub fn from_validated_vitals(
        vitals: ValidatedVitals,
        hours_post_op: f64,
        image_size: usize,
    ) -> Self {
        let img_len = 3_usize
            .saturating_mul(image_size)
            .saturating_mul(image_size);
        let dt = vitals.temp_delta_c.unwrap_or(0.0) as f32;
        let spo2 = vitals.tissue_spo2_pct.unwrap_or(0.0) as f32;
        let doppler = vitals.doppler_flow_cms.unwrap_or(0.0) as f32;
        let hpo = if hours_post_op.is_finite() {
            hours_post_op.clamp(0.0, 2_000.0) as f32
        } else {
            0.0
        };

        Self {
            image_size,
            flap_image: vec![0.0_f32; img_len],
            control_image: vec![0.0_f32; img_len],
            has_control_image: 0.0,
            vitals: [
                dt,
                spo2,
                doppler,
                hpo,
                if vitals.temp_delta_c.is_some() {
                    1.0
                } else {
                    0.0
                },
                if vitals.tissue_spo2_pct.is_some() {
                    1.0
                } else {
                    0.0
                },
                if vitals.doppler_flow_cms.is_some() {
                    1.0
                } else {
                    0.0
                },
                1.0,
            ],
            rppg_features: [0.0; 4],
            audio_features: [0.0; 8],
        }
    }

    /// Decodes optional raw PNG/JPEG flap and contralateral control skin images into
    /// normalized CHW `f32` tensors with decompression-bomb resource bounds.
    pub fn with_encoded_images(
        mut self,
        flap_image_bytes: Option<&[u8]>,
        control_image_bytes: Option<&[u8]>,
    ) -> Result<Self, InferenceError> {
        if let Some(flap_raw) = flap_image_bytes {
            self.flap_image = decode_rgb_nchw(flap_raw, self.image_size)?;
        }
        if let Some(ctrl_raw) = control_image_bytes {
            self.control_image = decode_rgb_nchw(ctrl_raw, self.image_size)?;
            self.has_control_image = 1.0;
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MultimodalOutput {
    pub p_normal: f64,
    pub p_venous: f64,
    pub p_arterial: f64,
    pub ordinal_gt_normal: f64,
    pub ordinal_gt_suspicious: f64,
    pub ood_distance: f64,
    pub latency_ms: f64,
}

#[cfg(feature = "onnx-runtime")]
static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

/// Returns the single process-wide ONNX Runtime `Environment` (thread-safe across
/// concurrent sessions, hot-reloads, and parallel test threads) with telemetry disabled.
#[cfg(feature = "onnx-runtime")]
fn shared_ort_env() -> Result<&'static Environment, InferenceError> {
    let res = ORT_ENV.get_or_init(|| {
        ort::init()
            .with_name("flapguard-v3")
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())
    });
    match res {
        Ok(env) => Ok(env),
        Err(msg) => Err(InferenceError::Runtime(msg.clone())),
    }
}

/// Thread-safe Rust ONNX Runtime engine holding the compiled session, SHA-256 provenance,
/// and optional verified release manifest metadata.
#[cfg(feature = "onnx-runtime")]
pub struct OnnxMultimodalEngine {
    session: Mutex<Session>,
    image_size: usize,
    model_sha256: String,
    model_tag: String,
    manifest: Option<ModelReleaseManifest>,
}

#[cfg(feature = "onnx-runtime")]
impl OnnxMultimodalEngine {
    pub fn from_file(
        model_path: impl AsRef<Path>,
        image_size: usize,
    ) -> Result<Self, InferenceError> {
        Self::load_internal(model_path.as_ref(), image_size, None)
    }

    /// Loads an ONNX model paired with a `ModelReleaseManifest`, verifying weight SHA-256,
    /// Mondrian quantile bounds, PCCP provenance lock, and optional/required Ed25519 + ML-DSA-65 signatures.
    pub fn from_manifest(
        manifest_path: impl AsRef<Path>,
        required_ed25519_pk_hex: Option<&str>,
        required_ml_dsa_87_pk_hex: Option<&str>,
    ) -> Result<Self, InferenceError> {
        let m_path = manifest_path.as_ref();
        let manifest = ModelReleaseManifest::from_file(m_path)?;
        let parent = m_path.parent().unwrap_or_else(|| Path::new("."));
        let model_path = parent.join(&manifest.onnx_filename);

        let bytes = fs::read(&model_path).map_err(|e| InferenceError::Io(e.to_string()))?;
        let actual_sha256 = hex::encode(Sha256::digest(&bytes));
        let actual_sha512 = hex::encode(Sha512::digest(&bytes));

        manifest.verify_against_weights(
            &actual_sha256,
            &actual_sha512,
            required_ed25519_pk_hex,
            required_ml_dsa_87_pk_hex,
        )?;

        Self::load_from_bytes(bytes, actual_sha256, manifest.image_size, Some(manifest))
    }

    fn load_internal(
        path: &Path,
        image_size: usize,
        manifest: Option<ModelReleaseManifest>,
    ) -> Result<Self, InferenceError> {
        let bytes = fs::read(path).map_err(|e| InferenceError::Io(e.to_string()))?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let model_sha256 = hex::encode(hasher.finalize());
        Self::load_from_bytes(bytes, model_sha256, image_size, manifest)
    }

    fn load_from_bytes(
        bytes: Vec<u8>,
        model_sha256: String,
        image_size: usize,
        manifest: Option<ModelReleaseManifest>,
    ) -> Result<Self, InferenceError> {
        let short_hash = model_sha256.get(0..12).unwrap_or(&model_sha256);
        let model_tag = format!("ort-multimodal-fp32:{short_hash}");

        let env = shared_ort_env()?;
        let session = Session::builder(env)
            .map_err(|e| InferenceError::Runtime(e.to_string()))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| InferenceError::Runtime(e.to_string()))?
            .with_intra_threads(2)
            .map_err(|e| InferenceError::Runtime(e.to_string()))?
            .commit_from_memory(&bytes)
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;

        Ok(Self {
            session: Mutex::new(session),
            image_size,
            model_sha256,
            model_tag,
            manifest,
        })
    }

    pub fn model_sha256(&self) -> &str {
        &self.model_sha256
    }

    pub fn model_tag(&self) -> &str {
        &self.model_tag
    }

    pub fn image_size(&self) -> usize {
        self.image_size
    }

    pub fn manifest(&self) -> Option<&ModelReleaseManifest> {
        self.manifest.as_ref()
    }

    pub fn infer(&self, input: MultimodalTensors) -> Result<MultimodalOutput, InferenceError> {
        let expected_img = 3_usize
            .saturating_mul(self.image_size)
            .saturating_mul(self.image_size);
        if input.image_size != self.image_size || input.flap_image.len() != expected_img {
            return Err(InferenceError::ShapeMismatch {
                expected: expected_img,
                actual: input.flap_image.len(),
            });
        }
        if input.control_image.len() != expected_img {
            return Err(InferenceError::ShapeMismatch {
                expected: expected_img,
                actual: input.control_image.len(),
            });
        }

        let t_flap = Tensor::from_array((
            [1_usize, 3, self.image_size, self.image_size],
            input.flap_image,
        ))
        .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let t_ctrl = Tensor::from_array((
            [1_usize, 3, self.image_size, self.image_size],
            input.control_image,
        ))
        .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let t_has_ctrl = Tensor::from_array(([1_usize, 1], vec![input.has_control_image]))
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let t_vitals = Tensor::from_array(([1_usize, 8], input.vitals.to_vec()))
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let t_rppg = Tensor::from_array(([1_usize, 4], input.rppg_features.to_vec()))
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let t_audio = Tensor::from_array(([1_usize, 8], input.audio_features.to_vec()))
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;

        let named_inputs = vec![
            ("flap_image", t_flap.into_dyn()),
            ("control_image", t_ctrl.into_dyn()),
            ("has_control_image", t_has_ctrl.into_dyn()),
            ("vitals", t_vitals.into_dyn()),
            ("rppg_features", t_rppg.into_dyn()),
            ("audio_features", t_audio.into_dyn()),
        ];

        let mut guard = self
            .session
            .lock()
            .map_err(|_| InferenceError::LockPoisoned)?;
        let started = Instant::now();
        let outputs = guard
            .run(named_inputs)
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let latency_ms = started.elapsed().as_secs_f64() * 1_000.0;

        let (_, probs) = outputs["etiology_probs"]
            .try_extract_tensor::<f32>()
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let (_, ord) = outputs["ordinal_cum_probs"]
            .try_extract_tensor::<f32>()
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let (_, ood) = outputs["ood_distance"]
            .try_extract_tensor::<f32>()
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;

        let (Some(&p0), Some(&p1), Some(&p2)) = (probs.first(), probs.get(1), probs.get(2)) else {
            return Err(InferenceError::InvalidOutput(
                "etiology_probs must have 3 elements".to_owned(),
            ));
        };
        let (Some(&o0), Some(&o1)) = (ord.first(), ord.get(1)) else {
            return Err(InferenceError::InvalidOutput(
                "ordinal_cum_probs must have 2 elements".to_owned(),
            ));
        };
        let Some(&ood_val) = ood.first() else {
            return Err(InferenceError::InvalidOutput(
                "ood_distance must have 1 element".to_owned(),
            ));
        };

        Ok(MultimodalOutput {
            p_normal: f64::from(p0),
            p_venous: f64::from(p1),
            p_arterial: f64::from(p2),
            ordinal_gt_normal: f64::from(o0),
            ordinal_gt_suspicious: f64::from(o1),
            ood_distance: f64::from(ood_val),
            latency_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::path::PathBuf;

    use ed25519_dalek::{Signer as _, SigningKey};
    use fips204::ml_dsa_87;
    use fips204::traits::{SerDes as _, Signer as _};
    use image::{ImageFormat, Rgb, RgbImage};

    #[derive(Deserialize)]
    struct GoldenInputs {
        flap_image: Vec<f32>,
        control_image: Vec<f32>,
        has_control_image: Vec<f32>,
        vitals: Vec<f32>,
        rppg_features: Vec<f32>,
        audio_features: Vec<f32>,
    }

    #[derive(Deserialize)]
    struct GoldenOutputs {
        etiology_probs: Vec<f32>,
        ordinal_cum_probs: Vec<f32>,
        ood_distance: Vec<f32>,
    }

    #[derive(Deserialize)]
    struct GoldenFixture {
        image_size: usize,
        onnx_filename: String,
        model_sha256: String,
        inputs: GoldenInputs,
        expected_outputs: GoldenOutputs,
    }

    fn artifacts_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("ml")
            .join("artifacts")
    }

    fn encode_solid_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = RgbImage::from_pixel(width, height, Rgb(rgb));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png)
            .expect("encode png");
        buf.into_inner()
    }

    #[test]
    fn real_png_decoding_normalizes_chw_and_rejects_corrupt_bytes() {
        let png = encode_solid_png(32, 32, [210, 120, 115]);
        let tensor = decode_rgb_nchw(&png, 128).expect("decode png");
        assert_eq!(tensor.len(), 3 * 128 * 128);
        assert!(tensor.iter().all(|v| v.is_finite()));
        // Red channel normalized > green channel normalized for warm pink tissue
        assert!(tensor[0] > tensor[128 * 128]);

        let corrupt = decode_rgb_nchw(b"not-a-valid-png-or-jpeg", 128);
        assert!(matches!(corrupt, Err(InferenceError::InvalidImage(_))));
    }

    #[test]
    fn dual_signed_model_manifest_verifies_and_rejects_tampering() {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).expect("csprng");
        let ed_sk = SigningKey::from_bytes(&seed);
        let ed_pk_hex = hex::encode(ed_sk.verifying_key().to_bytes());
        let (pqc_pk, pqc_sk) = ml_dsa_87::try_keygen().expect("pqc keygen");
        let pqc_pk_hex = hex::encode(pqc_pk.into_bytes());

        let fake_sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let fake_sha512 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let mut manifest = ModelReleaseManifest {
            schema_version: "3.0.0".to_owned(),
            model_version: "3.0.0-proxy-1".to_owned(),
            backbone: "convnext_atto".to_owned(),
            image_size: 128,
            onnx_filename: "flapguard_multimodal_fp32.onnx".to_owned(),
            model_sha256: fake_sha256.to_owned(),
            model_sha512: Some(fake_sha512.to_owned()),
            mondrian_alpha: 0.10,
            mondrian_quantiles: [0.82, 0.78, 0.75],
            ood_distance_threshold: 18.5,
            data_provenance: "public_proxy_benchmark".to_owned(),
            clinical_deployment_eligible: false,
            ed25519_sig_hex: None,
            ml_dsa_87_sig_hex: None,
        };

        let digest: [u8; 64] = Sha512::digest(manifest.canonical_signing_bytes()).into();
        manifest.ed25519_sig_hex = Some(hex::encode(ed_sk.sign(&digest).to_bytes()));
        let pqc_sig = pqc_sk
            .try_sign(&digest, b"flapguard-v3-cnsa2-model-manifest")
            .expect("pqc sign");
        manifest.ml_dsa_87_sig_hex = Some(hex::encode(pqc_sig));

        manifest
            .verify_against_weights(
                fake_sha256,
                fake_sha512,
                Some(&ed_pk_hex),
                Some(&pqc_pk_hex),
            )
            .expect("valid CNSA 2.0 dual-signed manifest must pass");

        // Weight SHA-512 mismatch MUST fail closed
        assert!(
            manifest
                .verify_against_weights(
                    fake_sha256,
                    "ffffffff",
                    Some(&ed_pk_hex),
                    Some(&pqc_pk_hex)
                )
                .is_err()
        );

        // Tampering Mondrian quantile invalidates both signatures
        let mut tampered = manifest.clone();
        tampered.mondrian_quantiles[1] = 0.99;
        assert!(
            tampered
                .verify_against_weights(
                    fake_sha256,
                    fake_sha512,
                    Some(&ed_pk_hex),
                    Some(&pqc_pk_hex)
                )
                .is_err()
        );

        // Claiming clinical_deployment_eligible=true with proxy provenance MUST fail closed
        let mut bogus_clinical = manifest;
        bogus_clinical.clinical_deployment_eligible = true;
        assert!(
            bogus_clinical
                .verify_against_weights(fake_sha256, fake_sha512, None, None)
                .is_err()
        );
    }

    #[test]
    fn rust_ort_matches_pytorch_fp32_golden_fixture() {
        let dir = artifacts_dir();
        let fixture_path = dir.join("parity_golden.json");
        if !fixture_path.exists() {
            if std::env::var("FLAPGUARD_REQUIRE_ONNX_PARITY").as_deref() == Ok("1") {
                panic!(
                    "FLAPGUARD_REQUIRE_ONNX_PARITY=1 but {} is missing; run `uv run python -m flapguard_ml.cli_export` first",
                    fixture_path.display()
                );
            }
            return;
        }

        let raw = fs::read_to_string(&fixture_path).expect("read parity_golden.json");
        let fixture: GoldenFixture = serde_json::from_str(&raw).expect("parse parity_golden.json");
        let onnx_path = dir.join(&fixture.onnx_filename);

        let engine =
            OnnxMultimodalEngine::from_file(&onnx_path, fixture.image_size).expect("load onnx");
        assert_eq!(engine.model_sha256(), fixture.model_sha256);

        let out = engine
            .infer(MultimodalTensors {
                image_size: fixture.image_size,
                flap_image: fixture.inputs.flap_image,
                control_image: fixture.inputs.control_image,
                has_control_image: fixture.inputs.has_control_image[0],
                vitals: fixture.inputs.vitals.try_into().expect("8 vitals"),
                rppg_features: fixture.inputs.rppg_features.try_into().expect("4 rppg"),
                audio_features: fixture.inputs.audio_features.try_into().expect("8 audio"),
            })
            .expect("ort infer");

        let got = [
            out.p_normal,
            out.p_venous,
            out.p_arterial,
            out.ordinal_gt_normal,
            out.ordinal_gt_suspicious,
            out.ood_distance,
        ];
        let exp = [
            f64::from(fixture.expected_outputs.etiology_probs[0]),
            f64::from(fixture.expected_outputs.etiology_probs[1]),
            f64::from(fixture.expected_outputs.etiology_probs[2]),
            f64::from(fixture.expected_outputs.ordinal_cum_probs[0]),
            f64::from(fixture.expected_outputs.ordinal_cum_probs[1]),
            f64::from(fixture.expected_outputs.ood_distance[0]),
        ];

        let max_diff = got
            .iter()
            .zip(exp.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f64, f64::max);

        println!(
            "PyTorch 2.16 <-> Rust ort 1.31 parity: max_abs_diff={max_diff:.3e} | latency={:.2}ms | model={}",
            out.latency_ms,
            engine.model_tag()
        );
        assert!(
            max_diff < 1e-4,
            "PyTorch vs Rust ort numerical drift too high: {max_diff}"
        );
        assert!(out.ordinal_gt_normal >= out.ordinal_gt_suspicious - 1e-6);

        // Also verify real PNG image decoding runs cleanly through live ONNX session
        let pink_png = encode_solid_png(64, 64, [215, 130, 125]);
        let dusk_png = encode_solid_png(64, 64, [95, 70, 135]);
        let vitals = ValidatedVitals {
            temp_delta_c: Some(2.3),
            tissue_spo2_pct: Some(78.5),
            doppler_flow_cms: Some(9.2),
            modality_count: 3,
        };
        let t_with_img = MultimodalTensors::from_validated_vitals(vitals, 24.0, fixture.image_size)
            .with_encoded_images(Some(&dusk_png), Some(&pink_png))
            .expect("decode images");
        let t_no_img = MultimodalTensors::from_validated_vitals(vitals, 24.0, fixture.image_size);
        let out_img = engine.infer(t_with_img).expect("infer with real png");
        let out_zero = engine.infer(t_no_img).expect("infer neutral");
        assert!(
            (out_img.ood_distance - out_zero.ood_distance).abs() > 1e-5
                || (out_img.p_venous - out_zero.p_venous).abs() > 1e-5,
            "Real image bytes must materially influence multimodal ONNX output"
        );
    }

    #[test]
    fn concurrent_sessions_share_single_process_ort_environment() {
        let onnx_path = artifacts_dir().join("flapguard_multimodal_fp32.onnx");
        if !onnx_path.exists() {
            if std::env::var("FLAPGUARD_REQUIRE_ONNX_PARITY").as_deref() == Ok("1") {
                panic!("Missing ONNX artifact at {}", onnx_path.display());
            }
            return;
        }

        let handles: Vec<_> = (0..4)
            .map(|_| {
                let p = onnx_path.clone();
                std::thread::spawn(move || {
                    let engine = OnnxMultimodalEngine::from_file(&p, 128)
                        .expect("concurrent OnnxMultimodalEngine load must share one OrtEnv");
                    let vitals = ValidatedVitals {
                        temp_delta_c: Some(1.8),
                        tissue_spo2_pct: Some(84.0),
                        doppler_flow_cms: Some(12.0),
                        modality_count: 3,
                    };
                    let out = engine
                        .infer(MultimodalTensors::from_validated_vitals(vitals, 12.0, 128))
                        .expect("concurrent infer");
                    assert!(out.p_normal.is_finite());
                    assert!(out.ood_distance.is_finite());
                })
            })
            .collect();

        for h in handles {
            h.join().expect("worker thread panicked");
        }
    }
}
