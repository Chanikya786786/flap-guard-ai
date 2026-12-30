#![no_main]

use flapguard_core::{
    ConformalDecision, GateDecision, RawVitals, RecommendedCheck, build_mondrian_set,
    evaluate_physiological_gate, modality_bits, recommend_next_best_check,
};
use libfuzzer_sys::fuzz_target;

fn read_opt_f64(flag: u8, bytes: &[u8]) -> Option<f64> {
    if flag & 1 == 0 {
        return None;
    }
    let arr: [u8; 8] = bytes.try_into().ok()?;
    Some(f64::from_le_bytes(arr))
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 86 {
        return;
    }
    let raw = RawVitals {
        flap_temp_c: read_opt_f64(data[0], &data[4..12]),
        control_temp_c: read_opt_f64(data[1], &data[12..20]),
        tissue_spo2_pct: read_opt_f64(data[2], &data[20..28]),
        doppler_flow_cms: read_opt_f64(data[3], &data[28..36]),
    };

    if let GateDecision::Valid(v) = evaluate_physiological_gate(raw) {
        assert!(v.modality_count >= 2);
        if let Some(dt) = v.temp_delta_c {
            assert!(dt.is_finite() && (-15.0..=15.0).contains(&dt));
        }
        if let Some(spo2) = v.tissue_spo2_pct {
            assert!(spo2.is_finite() && (30.0..=100.0).contains(&spo2));
        }
        if let Some(flow) = v.doppler_flow_cms {
            assert!(flow.is_finite() && (0.0..=200.0).contains(&flow));
        }
    }

    let probs = [
        f64::from_le_bytes(data[36..44].try_into().unwrap()),
        f64::from_le_bytes(data[44..52].try_into().unwrap()),
        f64::from_le_bytes(data[52..60].try_into().unwrap()),
    ];
    let quantiles = [
        f64::from_le_bytes(data[60..68].try_into().unwrap()),
        f64::from_le_bytes(data[68..76].try_into().unwrap()),
        f64::from_le_bytes(data[76..84].try_into().unwrap()),
    ];
    let avail = data[84] & 0x3F;

    if let ConformalDecision::Calibrated { mask, .. } = build_mondrian_set(probs, quantiles)
        && let Some(rec) = recommend_next_best_check(mask, avail)
    {
        match rec {
            RecommendedCheck::CaptureVideoRppg => assert_eq!(avail & modality_bits::VIDEO_RPPG, 0),
            RecommendedCheck::CaptureDopplerAudio => {
                assert_eq!(avail & modality_bits::DOPPLER_AUDIO, 0)
            }
            RecommendedCheck::CaptureRawFlapPhoto => assert_eq!(avail & modality_bits::RAW_PHOTO, 0),
            RecommendedCheck::MeasureBilateralTemp => {
                assert_eq!(avail & modality_bits::BILATERAL_TEMP, 0)
            }
            RecommendedCheck::MeasureTissueSpo2 => {
                assert_eq!(avail & modality_bits::TISSUE_SPO2, 0)
            }
            RecommendedCheck::UrgentBedsideSurgeonExam => {}
        }
    }
});
