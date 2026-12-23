#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use flapguard_core::ValidatedVitals;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferenceError {
    Io(String),
    Runtime(String),
    ShapeMismatch { expected: usize, actual: usize },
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

/// Thread-safe Rust ONNX Runtime engine holding the compiled session and SHA-256 provenance.
pub struct OnnxMultimodalEngine {
    session: Mutex<Session>,
    image_size: usize,
    model_sha256: String,
    model_tag: String,
}

impl OnnxMultimodalEngine {
    pub fn from_file(
        model_path: impl AsRef<Path>,
        image_size: usize,
    ) -> Result<Self, InferenceError> {
        let path = model_path.as_ref();
        let bytes = fs::read(path).map_err(|e| InferenceError::Io(e.to_string()))?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let model_sha256 = hex::encode(hasher.finalize());
        let short_hash = model_sha256.get(0..12).unwrap_or(&model_sha256);
        let model_tag = format!("ort-multimodal-fp32:{short_hash}");

        let env = ort::init()
            .build()
            .map_err(|e| InferenceError::Runtime(e.to_string()))?;
        let session = Session::builder(&env)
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
    use std::path::PathBuf;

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
    }
}
