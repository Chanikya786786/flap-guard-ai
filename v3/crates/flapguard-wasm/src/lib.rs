// Note: Only `#[wasm_bindgen]` macro-generated FFI shims exist here; zero hand-written
// `unsafe` blocks are used. All clinical & DSP logic executes inside `#![forbid(unsafe_code)]`
// crates (`flapguard-core` and `flapguard-dsp`).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use flapguard_core::{
    ArtifactCode, ClassMask, ConformalDecision, GateDecision, RawVitals, RecommendedCheck,
    build_mondrian_set, can_discharge, evaluate_physiological_gate, recommend_next_best_check,
};
use flapguard_dsp::doppler::analyze_doppler_audio;
use flapguard_dsp::rppg::analyze_aether_grid;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Debug, Deserialize)]
struct WasmRawVitals {
    flap_temp_c: Option<f64>,
    control_temp_c: Option<f64>,
    tissue_spo2_pct: Option<f64>,
    doppler_flow_cms: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct WasmGateResult {
    status: String,
    temp_delta_c: Option<f64>,
    tissue_spo2_pct: Option<f64>,
    doppler_flow_cms: Option<f64>,
    modality_count: u8,
    artifact_code: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct WasmDischargeResult {
    allowed: bool,
    open_alerts: u32,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct WasmConformalResult {
    abstained_ood: bool,
    ambiguous: bool,
    conformal_set: Vec<String>,
    next_best_check: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WasmRppgRequest {
    fps: f64,
    flap_patches_rgb: Vec<Vec<[f64; 3]>>,
    ref_patches_rgb: Vec<Vec<[f64; 3]>>,
}

#[derive(Debug, Deserialize)]
struct WasmDopplerRequest {
    sample_rate_hz: u32,
    pcm: Vec<f32>,
}

fn artifact_code_str(code: ArtifactCode) -> &'static str {
    match code {
        ArtifactCode::NonFiniteReading => "non_finite_reading",
        ArtifactCode::IncompleteTempPair => "incomplete_temp_pair",
        ArtifactCode::FlapTempOutOfBounds => "flap_temp_out_of_bounds",
        ArtifactCode::ControlTempOutOfBounds => "control_temp_out_of_bounds",
        ArtifactCode::ImplausibleTempGradient => "implausible_temp_gradient",
        ArtifactCode::Spo2OutOfBounds => "spo2_out_of_bounds",
        ArtifactCode::ProbableNirsDetachment => "probable_nirs_detachment",
        ArtifactCode::DopplerOutOfBounds => "doppler_out_of_bounds",
    }
}

fn check_str(check: RecommendedCheck) -> &'static str {
    match check {
        RecommendedCheck::CaptureVideoRppg => "capture_video_rppg",
        RecommendedCheck::CaptureDopplerAudio => "capture_doppler_audio",
        RecommendedCheck::CaptureRawFlapPhoto => "capture_raw_flap_photo",
        RecommendedCheck::MeasureBilateralTemp => "measure_bilateral_temp",
        RecommendedCheck::MeasureTissueSpo2 => "measure_tissue_spo2",
        RecommendedCheck::UrgentBedsideSurgeonExam => "urgent_bedside_surgeon_exam",
    }
}

pub fn evaluate_physiological_gate_json_inner(input_json: &str) -> Result<String, String> {
    let raw: WasmRawVitals =
        serde_json::from_str(input_json).map_err(|e| format!("Invalid vitals JSON: {e}"))?;
    let decision = evaluate_physiological_gate(RawVitals {
        flap_temp_c: raw.flap_temp_c,
        control_temp_c: raw.control_temp_c,
        tissue_spo2_pct: raw.tissue_spo2_pct,
        doppler_flow_cms: raw.doppler_flow_cms,
    });
    let out = match decision {
        GateDecision::Valid(v) => WasmGateResult {
            status: "valid".to_owned(),
            temp_delta_c: v.temp_delta_c,
            tissue_spo2_pct: v.tissue_spo2_pct,
            doppler_flow_cms: v.doppler_flow_cms,
            modality_count: v.modality_count,
            artifact_code: None,
        },
        GateDecision::Artifact(code) => WasmGateResult {
            status: "artifact".to_owned(),
            temp_delta_c: None,
            tissue_spo2_pct: None,
            doppler_flow_cms: None,
            modality_count: 0,
            artifact_code: Some(artifact_code_str(code).to_owned()),
        },
        GateDecision::InsufficientModalities { provided } => WasmGateResult {
            status: "insufficient_modalities".to_owned(),
            temp_delta_c: None,
            tissue_spo2_pct: None,
            doppler_flow_cms: None,
            modality_count: provided,
            artifact_code: None,
        },
    };
    serde_json::to_string(&out).map_err(|e| e.to_string())
}

pub fn can_discharge_json_inner(open_alerts: u32) -> String {
    let out = match can_discharge(open_alerts) {
        Ok(()) => WasmDischargeResult {
            allowed: true,
            open_alerts: 0,
        },
        Err(blocked) => WasmDischargeResult {
            allowed: false,
            open_alerts: blocked.open_alerts,
        },
    };
    serde_json::to_string(&out)
        .unwrap_or_else(|_| r#"{"allowed":false,"open_alerts":1}"#.to_owned())
}

pub fn build_mondrian_set_json_inner(
    p_normal: f64,
    p_venous: f64,
    p_arterial: f64,
    q_normal: f64,
    q_venous: f64,
    q_arterial: f64,
    available_modality_bits: u8,
) -> String {
    let dec = build_mondrian_set(
        [p_normal, p_venous, p_arterial],
        [q_normal, q_venous, q_arterial],
    );
    let out = match dec {
        ConformalDecision::Calibrated { mask, ambiguous } => {
            let mut set = Vec::new();
            if mask.contains(ClassMask::NORMAL) {
                set.push("Normal".to_owned());
            }
            if mask.contains(ClassMask::VENOUS) {
                set.push("VenousCompromise".to_owned());
            }
            if mask.contains(ClassMask::ARTERIAL) {
                set.push("ArterialCompromise".to_owned());
            }
            let rec = recommend_next_best_check(mask, available_modality_bits)
                .map(|c| check_str(c).to_owned());
            WasmConformalResult {
                abstained_ood: false,
                ambiguous,
                conformal_set: set,
                next_best_check: rec,
            }
        }
        ConformalDecision::AbstainOutOfDistribution => WasmConformalResult {
            abstained_ood: true,
            ambiguous: true,
            conformal_set: Vec::new(),
            next_best_check: Some("urgent_bedside_surgeon_exam".to_owned()),
        },
    };
    serde_json::to_string(&out).unwrap_or_else(|_| {
        r#"{"abstained_ood":true,"ambiguous":true,"conformal_set":[],"next_best_check":"urgent_bedside_surgeon_exam"}"#.to_owned()
    })
}

pub fn analyze_aether_rppg_json_inner(input_json: &str) -> Result<String, String> {
    let req: WasmRppgRequest =
        serde_json::from_str(input_json).map_err(|e| format!("Invalid rPPG JSON: {e}"))?;
    let report = analyze_aether_grid(&req.flap_patches_rgb, &req.ref_patches_rgb, req.fps)
        .map_err(|e| e.to_string())?;
    serde_json::to_string(&report).map_err(|e| e.to_string())
}

pub fn analyze_doppler_audio_json_inner(input_json: &str) -> Result<String, String> {
    let req: WasmDopplerRequest =
        serde_json::from_str(input_json).map_err(|e| format!("Invalid Doppler JSON: {e}"))?;
    let report = analyze_doppler_audio(&req.pcm, req.sample_rate_hz).map_err(|e| e.to_string())?;
    serde_json::to_string(&report).map_err(|e| e.to_string())
}

#[wasm_bindgen]
pub fn evaluate_physiological_gate_json(input_json: &str) -> Result<String, JsValue> {
    evaluate_physiological_gate_json_inner(input_json).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen]
pub fn can_discharge_json(open_alerts: u32) -> String {
    can_discharge_json_inner(open_alerts)
}

#[wasm_bindgen]
pub fn build_mondrian_set_json(
    p_normal: f64,
    p_venous: f64,
    p_arterial: f64,
    q_normal: f64,
    q_venous: f64,
    q_arterial: f64,
    available_modality_bits: u8,
) -> String {
    build_mondrian_set_json_inner(
        p_normal,
        p_venous,
        p_arterial,
        q_normal,
        q_venous,
        q_arterial,
        available_modality_bits,
    )
}

#[wasm_bindgen]
pub fn analyze_aether_rppg_json(input_json: &str) -> Result<String, JsValue> {
    analyze_aether_rppg_json_inner(input_json).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen]
pub fn analyze_doppler_audio_json(input_json: &str) -> Result<String, JsValue> {
    analyze_doppler_audio_json_inner(input_json).map_err(|e| JsValue::from_str(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_json_wrappers_match_core_and_dsp_contracts() {
        let detached = evaluate_physiological_gate_json_inner(
            r#"{"flap_temp_c":36.0,"control_temp_c":36.5,"tissue_spo2_pct":9.0,"doppler_flow_cms":18.0}"#,
        )
        .expect("gate");
        let parsed: WasmGateResult = serde_json::from_str(&detached).expect("decode");
        assert_eq!(parsed.status, "artifact");
        assert_eq!(
            parsed.artifact_code.as_deref(),
            Some("probable_nirs_detachment")
        );

        let blocked: WasmDischargeResult =
            serde_json::from_str(&can_discharge_json_inner(2)).expect("discharge");
        assert!(!blocked.allowed);
        assert_eq!(blocked.open_alerts, 2);

        let conf: WasmConformalResult = serde_json::from_str(&build_mondrian_set_json_inner(
            0.10,
            0.48,
            0.42,
            0.85,
            0.80,
            0.80,
            0b0000_0011,
        ))
        .expect("conformal");
        assert!(!conf.abstained_ood);
        assert!(conf.ambiguous);
        assert_eq!(conf.next_best_check.as_deref(), Some("capture_video_rppg"));

        let pcm: Vec<f32> = (0..1024)
            .map(|i| {
                (0.5 * (2.0 * std::f64::consts::PI * 1_000.0 * (i as f64) / 16_000.0).sin()) as f32
            })
            .collect();
        let dopp_in = serde_json::json!({ "sample_rate_hz": 16000, "pcm": pcm }).to_string();
        let dopp_out = analyze_doppler_audio_json_inner(&dopp_in).expect("doppler");
        let dopp_val: serde_json::Value = serde_json::from_str(&dopp_out).expect("json");
        assert_eq!(dopp_val["n_mels"], 64);
    }
}
