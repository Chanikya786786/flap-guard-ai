// Note: Only `uniffi` proc-macro FFI scaffolding lives in this adapter crate; zero hand-written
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

uniffi::setup_scaffolding!();

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MobileRawVitals {
    pub flap_temp_c: Option<f64>,
    pub control_temp_c: Option<f64>,
    pub tissue_spo2_pct: Option<f64>,
    pub doppler_flow_cms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MobileGateDecision {
    pub status: String,
    pub temp_delta_c: Option<f64>,
    pub tissue_spo2_pct: Option<f64>,
    pub doppler_flow_cms: Option<f64>,
    pub modality_count: u8,
    pub artifact_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileDischargeDecision {
    pub allowed: bool,
    pub open_alerts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileConformalDecision {
    pub abstained_ood: bool,
    pub ambiguous: bool,
    pub conformal_set: Vec<String>,
    pub next_best_check: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MobileRppgReport {
    pub dominant_bpm: f64,
    pub flap_spatial_coherence: f64,
    pub reference_spatial_coherence: f64,
    pub reference_corrected_coherence: f64,
    pub snr_db: f64,
    pub pulse_amplitude_ratio: f64,
    pub artifact_warning: bool,
    pub rppg_features: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MobileDopplerReport {
    pub sample_rate_hz: u32,
    pub n_mels: u32,
    pub n_frames: u32,
    pub rms_energy: f64,
    pub pulsatility_index: f64,
    pub spectral_centroid_hz: f64,
    pub high_to_low_band_ratio: f64,
    pub audio_features: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum MobileDspError {
    InvalidInput { reason: String },
    ProcessingFailed { reason: String },
}

impl std::fmt::Display for MobileDspError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInput { reason } => write!(f, "Invalid input: {reason}"),
            Self::ProcessingFailed { reason } => write!(f, "DSP failed: {reason}"),
        }
    }
}

impl std::error::Error for MobileDspError {}

fn artifact_code_label(code: ArtifactCode) -> &'static str {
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

fn check_label(check: RecommendedCheck) -> &'static str {
    match check {
        RecommendedCheck::CaptureVideoRppg => "capture_video_rppg",
        RecommendedCheck::CaptureDopplerAudio => "capture_doppler_audio",
        RecommendedCheck::CaptureRawFlapPhoto => "capture_raw_flap_photo",
        RecommendedCheck::MeasureBilateralTemp => "measure_bilateral_temp",
        RecommendedCheck::MeasureTissueSpo2 => "measure_tissue_spo2",
        RecommendedCheck::UrgentBedsideSurgeonExam => "urgent_bedside_surgeon_exam",
    }
}

#[uniffi::export]
pub fn evaluate_physiological_gate_mobile(input: MobileRawVitals) -> MobileGateDecision {
    match evaluate_physiological_gate(RawVitals {
        flap_temp_c: input.flap_temp_c,
        control_temp_c: input.control_temp_c,
        tissue_spo2_pct: input.tissue_spo2_pct,
        doppler_flow_cms: input.doppler_flow_cms,
    }) {
        GateDecision::Valid(v) => MobileGateDecision {
            status: "valid".to_owned(),
            temp_delta_c: v.temp_delta_c,
            tissue_spo2_pct: v.tissue_spo2_pct,
            doppler_flow_cms: v.doppler_flow_cms,
            modality_count: v.modality_count,
            artifact_code: None,
        },
        GateDecision::Artifact(code) => MobileGateDecision {
            status: "artifact".to_owned(),
            temp_delta_c: None,
            tissue_spo2_pct: None,
            doppler_flow_cms: None,
            modality_count: 0,
            artifact_code: Some(artifact_code_label(code).to_owned()),
        },
        GateDecision::InsufficientModalities { provided } => MobileGateDecision {
            status: "insufficient_modalities".to_owned(),
            temp_delta_c: None,
            tissue_spo2_pct: None,
            doppler_flow_cms: None,
            modality_count: provided,
            artifact_code: None,
        },
    }
}

#[uniffi::export]
pub fn can_discharge_mobile(open_alerts: u32) -> MobileDischargeDecision {
    match can_discharge(open_alerts) {
        Ok(()) => MobileDischargeDecision {
            allowed: true,
            open_alerts: 0,
        },
        Err(blocked) => MobileDischargeDecision {
            allowed: false,
            open_alerts: blocked.open_alerts,
        },
    }
}

#[uniffi::export]
pub fn evaluate_mondrian_and_next_check_mobile(
    probs: Vec<f64>,
    quantiles: Vec<f64>,
    available_modality_bits: u8,
) -> MobileConformalDecision {
    let (Some(&p0), Some(&p1), Some(&p2)) = (probs.first(), probs.get(1), probs.get(2)) else {
        return MobileConformalDecision {
            abstained_ood: true,
            ambiguous: true,
            conformal_set: Vec::new(),
            next_best_check: Some("urgent_bedside_surgeon_exam".to_owned()),
        };
    };
    let (Some(&q0), Some(&q1), Some(&q2)) = (quantiles.first(), quantiles.get(1), quantiles.get(2))
    else {
        return MobileConformalDecision {
            abstained_ood: true,
            ambiguous: true,
            conformal_set: Vec::new(),
            next_best_check: Some("urgent_bedside_surgeon_exam".to_owned()),
        };
    };

    match build_mondrian_set([p0, p1, p2], [q0, q1, q2]) {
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
                .map(|c| check_label(c).to_owned());
            MobileConformalDecision {
                abstained_ood: false,
                ambiguous,
                conformal_set: set,
                next_best_check: rec,
            }
        }
        ConformalDecision::AbstainOutOfDistribution => MobileConformalDecision {
            abstained_ood: true,
            ambiguous: true,
            conformal_set: Vec::new(),
            next_best_check: Some("urgent_bedside_surgeon_exam".to_owned()),
        },
    }
}

fn unflatten_patches(
    flat: &[f64],
    patch_count: usize,
    frame_count: usize,
) -> Result<Vec<Vec<[f64; 3]>>, MobileDspError> {
    let expected = patch_count
        .checked_mul(frame_count)
        .and_then(|v| v.checked_mul(3))
        .ok_or_else(|| MobileDspError::InvalidInput {
            reason: "Patch dimensions overflow".to_owned(),
        })?;
    if expected == 0 || flat.len() != expected {
        return Err(MobileDspError::InvalidInput {
            reason: format!(
                "Expected {expected} RGB values ({patch_count}x{frame_count}x3), got {}",
                flat.len()
            ),
        });
    }

    let mut out = Vec::with_capacity(patch_count);
    for p in 0..patch_count {
        let mut patch = Vec::with_capacity(frame_count);
        let base = p * frame_count * 3;
        for f in 0..frame_count {
            let idx = base + f * 3;
            patch.push([flat[idx], flat[idx + 1], flat[idx + 2]]);
        }
        out.push(patch);
    }
    Ok(out)
}

#[uniffi::export]
pub fn analyze_rppg_flat_mobile(
    flap_rgb_flat: Vec<f64>,
    flap_patch_count: u32,
    ref_rgb_flat: Vec<f64>,
    ref_patch_count: u32,
    frame_count: u32,
    fps: f64,
) -> Result<MobileRppgReport, MobileDspError> {
    let flap = unflatten_patches(
        &flap_rgb_flat,
        flap_patch_count as usize,
        frame_count as usize,
    )?;
    let reference = unflatten_patches(
        &ref_rgb_flat,
        ref_patch_count as usize,
        frame_count as usize,
    )?;
    let rep = analyze_aether_grid(&flap, &reference, fps).map_err(|e| {
        MobileDspError::ProcessingFailed {
            reason: e.to_string(),
        }
    })?;
    Ok(MobileRppgReport {
        dominant_bpm: rep.dominant_bpm,
        flap_spatial_coherence: rep.flap_spatial_coherence,
        reference_spatial_coherence: rep.reference_spatial_coherence,
        reference_corrected_coherence: rep.reference_corrected_coherence,
        snr_db: rep.snr_db,
        pulse_amplitude_ratio: rep.pulse_amplitude_ratio,
        artifact_warning: rep.artifact_warning,
        rppg_features: rep.rppg_features.to_vec(),
    })
}

#[uniffi::export]
pub fn analyze_doppler_mobile(
    pcm: Vec<f32>,
    sample_rate_hz: u32,
) -> Result<MobileDopplerReport, MobileDspError> {
    let rep = analyze_doppler_audio(&pcm, sample_rate_hz).map_err(|e| {
        MobileDspError::ProcessingFailed {
            reason: e.to_string(),
        }
    })?;
    Ok(MobileDopplerReport {
        sample_rate_hz: rep.sample_rate_hz,
        n_mels: u32::try_from(rep.n_mels).unwrap_or(u32::MAX),
        n_frames: u32::try_from(rep.n_frames).unwrap_or(u32::MAX),
        rms_energy: rep.rms_energy,
        pulsatility_index: rep.pulsatility_index,
        spectral_centroid_hz: rep.spectral_centroid_hz,
        high_to_low_band_ratio: rep.high_to_low_band_ratio,
        audio_features: rep.audio_features.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_uniffi_exports_preserve_safety_and_dsp_contracts() {
        let gate = evaluate_physiological_gate_mobile(MobileRawVitals {
            flap_temp_c: Some(36.0),
            control_temp_c: Some(36.5),
            tissue_spo2_pct: Some(9.0),
            doppler_flow_cms: Some(18.0),
        });
        assert_eq!(gate.status, "artifact");
        assert_eq!(
            gate.artifact_code.as_deref(),
            Some("probable_nirs_detachment")
        );

        let dis = can_discharge_mobile(1);
        assert!(!dis.allowed);
        assert_eq!(dis.open_alerts, 1);

        let conf = evaluate_mondrian_and_next_check_mobile(
            vec![0.10, 0.48, 0.42],
            vec![0.85, 0.80, 0.80],
            0b0000_0011,
        );
        assert!(conf.ambiguous);
        assert_eq!(conf.next_best_check.as_deref(), Some("capture_video_rppg"));

        let frames = 90_u32;
        let fps = 30.0_f64;
        let mut flap = Vec::new();
        let mut reference = Vec::new();
        for t in 0..frames {
            let s = (2.0 * std::f64::consts::PI * 1.25 * f64::from(t) / fps).sin();
            flap.extend_from_slice(&[180.0 + 0.5 * s, 130.0 + 2.0 * s, 110.0 + 0.3 * s]);
            let n = f64::from((t * 17) % 11) * 0.1;
            reference.extend_from_slice(&[200.0 + n, 200.0 - n, 200.0 + n]);
        }
        let rppg = analyze_rppg_flat_mobile(flap, 1, reference, 1, frames, fps).expect("rppg");
        assert_eq!(rppg.rppg_features.len(), 4);
        assert_eq!(rppg.rppg_features[3], 1.0);
    }
}
