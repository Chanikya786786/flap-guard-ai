#![cfg_attr(not(any(test, kani)), no_std)]
#![forbid(unsafe_code)]
#![cfg_attr(
    not(any(test, kani)),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub const PPM_ONE: u32 = 1_000_000;
pub const TEMP_FLAP_MIN_MILLI_C: i32 = 20_000;
pub const TEMP_CTRL_MIN_MILLI_C: i32 = 28_000;
pub const TEMP_MAX_MILLI_C: i32 = 42_500;
pub const TEMP_MAX_ABS_DELTA_MILLI_C: u32 = 8_000;
pub const SPO2_DETACH_MIN_BPS: u32 = 3_000;
pub const SPO2_MAX_BPS: u32 = 10_000;
pub const DOPPLER_MAX_CENTI_CMS: u32 = 12_000;

/// Branchless, IEEE-754 bit-exact `abs` for `no_std` (clears sign bit, handles -0.0).
#[inline]
const fn abs_f64(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & 0x7fff_ffff_ffff_ffff)
}

/// Converts a finite unit-interval probability `[0.0, 1.0]` into deterministic
/// integer parts-per-million (`0..=1_000_000`), rejecting NaN, +/-Inf, or out-of-range inputs.
#[inline]
pub fn f64_unit_to_ppm(x: f64) -> Option<u32> {
    if !x.is_finite() || !(0.0..=1.0).contains(&x) {
        return None;
    }
    let scaled = x * 1_000_000.0 + 0.5;
    let ppm = scaled as u32;
    Some(ppm.min(PPM_ONE))
}

/// Deterministic physiological artifact codes that suppress false risk alarms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactCode {
    NonFiniteReading,
    IncompleteTempPair,
    FlapTempOutOfBounds,
    ControlTempOutOfBounds,
    ImplausibleTempGradient,
    Spo2OutOfBounds,
    ProbableNirsDetachment,
    DopplerOutOfBounds,
}

/// Fixed-point integer clinical readings verified exhaustively by Kani without
/// IEEE-754 rounding drift across x86, ARM, or WebAssembly:
/// - `flap_temp_milli_c`, `control_temp_milli_c`: millidegrees Celsius (`36_500` = `36.500°C`)
/// - `tissue_spo2_bps`: basis points (`9_500` = `95.00%`)
/// - `doppler_centi_cms`: hundredths of cm/s (`1_800` = `18.00 cm/s`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedVitals {
    pub flap_temp_milli_c: Option<i32>,
    pub control_temp_milli_c: Option<i32>,
    pub tissue_spo2_bps: Option<u32>,
    pub doppler_centi_cms: Option<u32>,
}

/// Physiologically verified fixed-point integer readings guaranteed within contact bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidatedFixedVitals {
    pub temp_delta_milli_c: Option<i32>,
    pub tissue_spo2_bps: Option<u32>,
    pub doppler_centi_cms: Option<u32>,
    pub modality_count: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedGateDecision {
    Valid(ValidatedFixedVitals),
    Artifact(ArtifactCode),
    InsufficientModalities { provided: u8 },
}

/// Raw unvalidated floating-point bedside inputs at HTTP/FFI boundaries
/// (may contain NaN, +/-Inf, or detached probes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawVitals {
    pub flap_temp_c: Option<f64>,
    pub control_temp_c: Option<f64>,
    pub tissue_spo2_pct: Option<f64>,
    pub doppler_flow_cms: Option<f64>,
}

/// Physiologically verified readings guaranteed finite and within contact bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValidatedVitals {
    pub temp_delta_c: Option<f64>,
    pub tissue_spo2_pct: Option<f64>,
    pub doppler_flow_cms: Option<f64>,
    pub modality_count: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GateDecision {
    Valid(ValidatedVitals),
    Artifact(ArtifactCode),
    InsufficientModalities { provided: u8 },
}

/// Hard clinical discharge safety error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DischargeBlocked {
    pub open_alerts: u32,
}

/// Compact stack-only 3-class Mondrian conformal set bitmask:
/// bit 0 = Normal, bit 1 = Venous Compromise, bit 2 = Arterial Compromise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassMask(u8);

impl ClassMask {
    pub const NORMAL: u8 = 0b001;
    pub const VENOUS: u8 = 0b010;
    pub const ARTERIAL: u8 = 0b100;

    #[inline]
    pub const fn new(bits: u8) -> Self {
        Self(bits & 0b111)
    }

    #[inline]
    pub const fn bits(self) -> u8 {
        self.0
    }

    #[inline]
    pub const fn contains(self, flag: u8) -> bool {
        (self.0 & flag) != 0
    }

    #[inline]
    pub const fn count(self) -> u8 {
        self.0.count_ones() as u8
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConformalDecision {
    Calibrated { mask: ClassMask, ambiguous: bool },
    AbstainOutOfDistribution,
}

/// Modality availability flags for active next-best-check selection.
pub mod modality_bits {
    pub const BILATERAL_TEMP: u8 = 1 << 0;
    pub const TISSUE_SPO2: u8 = 1 << 1;
    pub const DOPPLER_FLOW: u8 = 1 << 2;
    pub const RAW_PHOTO: u8 = 1 << 3;
    pub const VIDEO_RPPG: u8 = 1 << 4;
    pub const DOPPLER_AUDIO: u8 = 1 << 5;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecommendedCheck {
    CaptureVideoRppg,
    CaptureDopplerAudio,
    CaptureRawFlapPhoto,
    MeasureBilateralTemp,
    MeasureTissueSpo2,
    UrgentBedsideSurgeonExam,
}

/// Formally verified pure-integer physiological and sensor-detachment gate.
pub const fn evaluate_physiological_gate_fixed(input: FixedVitals) -> FixedGateDecision {
    if input.flap_temp_milli_c.is_some() != input.control_temp_milli_c.is_some() {
        return FixedGateDecision::Artifact(ArtifactCode::IncompleteTempPair);
    }

    let temp_delta_milli_c = match (input.flap_temp_milli_c, input.control_temp_milli_c) {
        (Some(flap), Some(ctrl)) => {
            if flap < TEMP_FLAP_MIN_MILLI_C || flap > TEMP_MAX_MILLI_C {
                return FixedGateDecision::Artifact(ArtifactCode::FlapTempOutOfBounds);
            }
            if ctrl < TEMP_CTRL_MIN_MILLI_C || ctrl > TEMP_MAX_MILLI_C {
                return FixedGateDecision::Artifact(ArtifactCode::ControlTempOutOfBounds);
            }
            let delta = ctrl - flap;
            if delta.unsigned_abs() > TEMP_MAX_ABS_DELTA_MILLI_C {
                return FixedGateDecision::Artifact(ArtifactCode::ImplausibleTempGradient);
            }
            Some(delta)
        }
        _ => None,
    };

    if let Some(spo2_bps) = input.tissue_spo2_bps {
        if spo2_bps > SPO2_MAX_BPS {
            return FixedGateDecision::Artifact(ArtifactCode::Spo2OutOfBounds);
        }
        if spo2_bps < SPO2_DETACH_MIN_BPS {
            return FixedGateDecision::Artifact(ArtifactCode::ProbableNirsDetachment);
        }
    }

    if let Some(doppler_centi) = input.doppler_centi_cms
        && doppler_centi > DOPPLER_MAX_CENTI_CMS
    {
        return FixedGateDecision::Artifact(ArtifactCode::DopplerOutOfBounds);
    }

    let modality_count = (temp_delta_milli_c.is_some() as u8)
        + (input.tissue_spo2_bps.is_some() as u8)
        + (input.doppler_centi_cms.is_some() as u8);

    if modality_count < 2 {
        return FixedGateDecision::InsufficientModalities {
            provided: modality_count,
        };
    }

    FixedGateDecision::Valid(ValidatedFixedVitals {
        temp_delta_milli_c,
        tissue_spo2_bps: input.tissue_spo2_bps,
        doppler_centi_cms: input.doppler_centi_cms,
        modality_count,
    })
}

/// Evaluates raw IEEE-754 bedside inputs by sanitizing non-finite / out-of-range
/// values at the boundary and delegating to `evaluate_physiological_gate_fixed`.
pub fn evaluate_physiological_gate(input: RawVitals) -> GateDecision {
    for val in [
        input.flap_temp_c,
        input.control_temp_c,
        input.tissue_spo2_pct,
        input.doppler_flow_cms,
    ]
    .into_iter()
    .flatten()
    {
        if !val.is_finite() {
            return GateDecision::Artifact(ArtifactCode::NonFiniteReading);
        }
    }

    if input.flap_temp_c.is_some() != input.control_temp_c.is_some() {
        return GateDecision::Artifact(ArtifactCode::IncompleteTempPair);
    }

    let (flap_milli, ctrl_milli) = match (input.flap_temp_c, input.control_temp_c) {
        (Some(flap), Some(ctrl)) => {
            if !(20.0..=42.5).contains(&flap) {
                return GateDecision::Artifact(ArtifactCode::FlapTempOutOfBounds);
            }
            if !(28.0..=42.5).contains(&ctrl) {
                return GateDecision::Artifact(ArtifactCode::ControlTempOutOfBounds);
            }
            let delta = ctrl - flap;
            if !delta.is_finite() || abs_f64(delta) > 8.0 {
                return GateDecision::Artifact(ArtifactCode::ImplausibleTempGradient);
            }
            (
                Some((flap * 1_000.0 + 0.5) as i32),
                Some((ctrl * 1_000.0 + 0.5) as i32),
            )
        }
        _ => (None, None),
    };

    let spo2_bps = match input.tissue_spo2_pct {
        Some(spo2) => {
            if !(0.0..=100.0).contains(&spo2) {
                return GateDecision::Artifact(ArtifactCode::Spo2OutOfBounds);
            }
            if spo2 < 30.0 {
                return GateDecision::Artifact(ArtifactCode::ProbableNirsDetachment);
            }
            Some(((spo2 * 100.0 + 0.5) as u32).min(SPO2_MAX_BPS))
        }
        None => None,
    };

    let doppler_centi = match input.doppler_flow_cms {
        Some(doppler) => {
            if !(0.0..=120.0).contains(&doppler) {
                return GateDecision::Artifact(ArtifactCode::DopplerOutOfBounds);
            }
            Some(((doppler * 100.0 + 0.5) as u32).min(DOPPLER_MAX_CENTI_CMS))
        }
        None => None,
    };

    match evaluate_physiological_gate_fixed(FixedVitals {
        flap_temp_milli_c: flap_milli,
        control_temp_milli_c: ctrl_milli,
        tissue_spo2_bps: spo2_bps,
        doppler_centi_cms: doppler_centi,
    }) {
        FixedGateDecision::Valid(v) => GateDecision::Valid(ValidatedVitals {
            temp_delta_c: v.temp_delta_milli_c.map(|d| f64::from(d) / 1_000.0),
            tissue_spo2_pct: v.tissue_spo2_bps.map(|s| f64::from(s) / 100.0),
            doppler_flow_cms: v.doppler_centi_cms.map(|d| f64::from(d) / 100.0),
            modality_count: v.modality_count,
        }),
        FixedGateDecision::Artifact(code) => GateDecision::Artifact(code),
        FixedGateDecision::InsufficientModalities { provided } => {
            GateDecision::InsufficientModalities { provided }
        }
    }
}

/// Enforces the ICU discharge invariant: no patient may be discharged while
/// any unresolved clinical perfusion alert remains open.
#[inline]
pub const fn can_discharge(open_alerts: u32) -> Result<(), DischargeBlocked> {
    if open_alerts > 0 {
        Err(DischargeBlocked { open_alerts })
    } else {
        Ok(())
    }
}

/// Exact integer fixed-point (`0..=1_000_000` ppm) Mondrian conformal set builder
/// for `[Normal, VenousCompromise, ArterialCompromise]`.
pub const fn build_mondrian_set_ppm(
    probs_ppm: [u32; 3],
    quantiles_ppm: [u32; 3],
) -> ConformalDecision {
    if probs_ppm[0] > PPM_ONE
        || probs_ppm[1] > PPM_ONE
        || probs_ppm[2] > PPM_ONE
        || quantiles_ppm[0] > PPM_ONE
        || quantiles_ppm[1] > PPM_ONE
        || quantiles_ppm[2] > PPM_ONE
    {
        return ConformalDecision::AbstainOutOfDistribution;
    }

    let sum = probs_ppm[0] + probs_ppm[1] + probs_ppm[2];
    if sum < 990_000 || sum > 1_010_000 {
        return ConformalDecision::AbstainOutOfDistribution;
    }

    let mut bits = 0_u8;
    if (PPM_ONE - probs_ppm[0]) <= quantiles_ppm[0] {
        bits |= ClassMask::NORMAL;
    }
    if (PPM_ONE - probs_ppm[1]) <= quantiles_ppm[1] {
        bits |= ClassMask::VENOUS;
    }
    if (PPM_ONE - probs_ppm[2]) <= quantiles_ppm[2] {
        bits |= ClassMask::ARTERIAL;
    }

    let mask = ClassMask::new(bits);
    if mask.is_empty() {
        return ConformalDecision::AbstainOutOfDistribution;
    }

    ConformalDecision::Calibrated {
        mask,
        ambiguous: mask.count() >= 2,
    }
}

/// Sanitizes IEEE-754 probabilities and Mondrian quantiles into exact ppm
/// and delegates to `build_mondrian_set_ppm`.
pub fn build_mondrian_set(probs: [f64; 3], quantiles: [f64; 3]) -> ConformalDecision {
    let (Some(p0), Some(p1), Some(p2), Some(q0), Some(q1), Some(q2)) = (
        f64_unit_to_ppm(probs[0]),
        f64_unit_to_ppm(probs[1]),
        f64_unit_to_ppm(probs[2]),
        f64_unit_to_ppm(quantiles[0]),
        f64_unit_to_ppm(quantiles[1]),
        f64_unit_to_ppm(quantiles[2]),
    ) else {
        return ConformalDecision::AbstainOutOfDistribution;
    };
    build_mondrian_set_ppm([p0, p1, p2], [q0, q1, q2])
}

/// Active information-seeking selector: when the conformal prediction set is
/// ambiguous (`count >= 2`), returns the highest-value missing bedside check
/// to collapse diagnostic uncertainty.
pub const fn recommend_next_best_check(
    mask: ClassMask,
    available_bits: u8,
) -> Option<RecommendedCheck> {
    if mask.count() <= 1 {
        return None;
    }
    if (available_bits & modality_bits::VIDEO_RPPG) == 0 {
        return Some(RecommendedCheck::CaptureVideoRppg);
    }
    if (available_bits & modality_bits::DOPPLER_AUDIO) == 0 {
        return Some(RecommendedCheck::CaptureDopplerAudio);
    }
    if (available_bits & modality_bits::RAW_PHOTO) == 0 {
        return Some(RecommendedCheck::CaptureRawFlapPhoto);
    }
    if (available_bits & modality_bits::BILATERAL_TEMP) == 0 {
        return Some(RecommendedCheck::MeasureBilateralTemp);
    }
    if (available_bits & modality_bits::TISSUE_SPO2) == 0 {
        return Some(RecommendedCheck::MeasureTissueSpo2);
    }
    Some(RecommendedCheck::UrgentBedsideSurgeonExam)
}

// ===========================================================================
// Formal Verification Harnesses (Kani Model Checker - Pure Fixed-Point Proofs)
// Zero symbolic f64 arithmetic circuits -> discharges exhaustively in seconds.
// ===========================================================================
#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    #[kani::solver(cadical)]
    fn proof_fixed_artifact_gate_total_and_bounded() {
        let input = FixedVitals {
            flap_temp_milli_c: kani::any(),
            control_temp_milli_c: kani::any(),
            tissue_spo2_bps: kani::any(),
            doppler_centi_cms: kani::any(),
        };
        if let FixedGateDecision::Valid(v) = evaluate_physiological_gate_fixed(input) {
            assert!(v.modality_count >= 2 && v.modality_count <= 3);
            if let Some(dt) = v.temp_delta_milli_c {
                assert!(dt.unsigned_abs() <= TEMP_MAX_ABS_DELTA_MILLI_C);
            }
            if let Some(s) = v.tissue_spo2_bps {
                assert!(s >= SPO2_DETACH_MIN_BPS && s <= SPO2_MAX_BPS);
            }
            if let Some(d) = v.doppler_centi_cms {
                assert!(d <= DOPPLER_MAX_CENTI_CMS);
            }
        }
    }

    #[kani::proof]
    #[kani::solver(cadical)]
    fn proof_discharge_blocked_when_alerts_open() {
        let open_alerts: u32 = kani::any();
        match can_discharge(open_alerts) {
            Ok(()) => assert!(open_alerts == 0),
            Err(err) => {
                assert!(open_alerts > 0);
                assert!(err.open_alerts == open_alerts);
            }
        }
    }

    #[kani::proof]
    #[kani::solver(cadical)]
    fn proof_mondrian_conformal_ppm_never_empty_and_abstains_on_invalid() {
        let probs_ppm: [u32; 3] = [kani::any(), kani::any(), kani::any()];
        let quantiles_ppm: [u32; 3] = [kani::any(), kani::any(), kani::any()];
        match build_mondrian_set_ppm(probs_ppm, quantiles_ppm) {
            ConformalDecision::Calibrated { mask, ambiguous } => {
                let c = mask.count();
                assert!((1..=3).contains(&c));
                assert!(ambiguous == (c >= 2));
            }
            ConformalDecision::AbstainOutOfDistribution => {}
        }
    }

    #[kani::proof]
    #[kani::solver(cadical)]
    fn proof_next_best_check_total_and_unambiguous_terminates() {
        let raw_bits: u8 = kani::any();
        let avail: u8 = kani::any();
        let mask = ClassMask::new(raw_bits);
        let rec = recommend_next_best_check(mask, avail);
        if mask.count() <= 1 {
            assert!(rec.is_none());
        } else {
            assert!(rec.is_some());
        }
    }

    #[kani::proof]
    #[kani::solver(cadical)]
    fn proof_end_to_end_clinical_pipeline_compositional_safety() {
        let vitals = FixedVitals {
            flap_temp_milli_c: kani::any(),
            control_temp_milli_c: kani::any(),
            tissue_spo2_bps: kani::any(),
            doppler_centi_cms: kani::any(),
        };
        let probs_ppm: [u32; 3] = [kani::any(), kani::any(), kani::any()];
        let quantiles_ppm: [u32; 3] = [kani::any(), kani::any(), kani::any()];
        let avail_bits: u8 = kani::any();

        if let FixedGateDecision::Valid(v) = evaluate_physiological_gate_fixed(vitals) {
            assert!(v.modality_count >= 2);
            if let ConformalDecision::Calibrated { mask, ambiguous } =
                build_mondrian_set_ppm(probs_ppm, quantiles_ppm)
            {
                let next = recommend_next_best_check(mask, avail_bits);
                assert!(next.is_some() == ambiguous);
            }
        }
    }
}

// ===========================================================================
// Native Windows Unit + Proptest 1.12 IEEE-754 Boundary Fuzzing Suite
// ===========================================================================
#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn detached_nirs_probe_is_flagged_as_artifact() {
        let dec = evaluate_physiological_gate(RawVitals {
            flap_temp_c: Some(36.0),
            control_temp_c: Some(36.5),
            tissue_spo2_pct: Some(9.0),
            doppler_flow_cms: Some(18.0),
        });
        assert_eq!(
            dec,
            GateDecision::Artifact(ArtifactCode::ProbableNirsDetachment)
        );
    }

    #[test]
    fn sub_threshold_spo2_29_999_never_rounds_into_valid_range() {
        let dec = evaluate_physiological_gate(RawVitals {
            flap_temp_c: Some(36.0),
            control_temp_c: Some(36.5),
            tissue_spo2_pct: Some(29.999),
            doppler_flow_cms: Some(18.0),
        });
        assert_eq!(
            dec,
            GateDecision::Artifact(ArtifactCode::ProbableNirsDetachment)
        );
    }

    #[test]
    fn nan_input_never_passes_gate() {
        let dec = evaluate_physiological_gate(RawVitals {
            flap_temp_c: Some(f64::NAN),
            control_temp_c: Some(36.5),
            tissue_spo2_pct: Some(92.0),
            doppler_flow_cms: Some(18.0),
        });
        assert_eq!(dec, GateDecision::Artifact(ArtifactCode::NonFiniteReading));
    }

    #[test]
    fn venous_compromise_passes_gate_cleanly() {
        let dec = evaluate_physiological_gate(RawVitals {
            flap_temp_c: Some(34.2),
            control_temp_c: Some(36.5),
            tissue_spo2_pct: Some(78.5),
            doppler_flow_cms: Some(9.2),
        });
        match dec {
            GateDecision::Valid(v) => {
                assert_eq!(v.modality_count, 3);
                assert!((v.temp_delta_c.unwrap() - 2.3).abs() < 1e-9);
            }
            other => panic!("Expected Valid vitals, got {other:?}"),
        }
    }

    #[test]
    fn mondrian_set_flags_ambiguity_and_recommends_video_rppg() {
        let dec = build_mondrian_set([0.10, 0.48, 0.42], [0.85, 0.80, 0.80]);
        match dec {
            ConformalDecision::Calibrated { mask, ambiguous } => {
                assert!(ambiguous);
                assert!(mask.contains(ClassMask::VENOUS));
                assert!(mask.contains(ClassMask::ARTERIAL));
                assert_eq!(
                    recommend_next_best_check(
                        mask,
                        modality_bits::BILATERAL_TEMP | modality_bits::TISSUE_SPO2
                    ),
                    Some(RecommendedCheck::CaptureVideoRppg),
                );
            }
            ConformalDecision::AbstainOutOfDistribution => panic!("Expected calibrated set"),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]

        #[test]
        fn prop_gate_never_returns_invalid_or_non_finite_vitals(
            f in proptest::option::of(any::<f64>()),
            c in proptest::option::of(any::<f64>()),
            s in proptest::option::of(any::<f64>()),
            d in proptest::option::of(any::<f64>()),
        ) {
            let dec = evaluate_physiological_gate(RawVitals {
                flap_temp_c: f,
                control_temp_c: c,
                tissue_spo2_pct: s,
                doppler_flow_cms: d,
            });
            if let GateDecision::Valid(v) = dec {
                prop_assert!(v.modality_count >= 2 && v.modality_count <= 3);
                if let Some(dt) = v.temp_delta_c {
                    prop_assert!(dt.is_finite() && dt.abs() <= 8.0);
                }
                if let Some(sp) = v.tissue_spo2_pct {
                    prop_assert!(sp.is_finite() && (30.0..=100.0).contains(&sp));
                }
                if let Some(dp) = v.doppler_flow_cms {
                    prop_assert!(dp.is_finite() && (0.0..=120.0).contains(&dp));
                }
            }
        }

        #[test]
        fn prop_discharge_guard_is_exact(open_alerts in any::<u32>()) {
            match can_discharge(open_alerts) {
                Ok(()) => prop_assert_eq!(open_alerts, 0),
                Err(e) => {
                    prop_assert!(open_alerts > 0);
                    prop_assert_eq!(e.open_alerts, open_alerts);
                }
            }
        }

        #[test]
        fn prop_mondrian_conformal_is_total_and_bounded(
            p0 in any::<f64>(),
            p1 in any::<f64>(),
            p2 in any::<f64>(),
            q0 in any::<f64>(),
            q1 in any::<f64>(),
            q2 in any::<f64>(),
        ) {
            let dec = build_mondrian_set([p0, p1, p2], [q0, q1, q2]);
            if let ConformalDecision::Calibrated { mask, ambiguous } = dec {
                prop_assert!(mask.count() >= 1 && mask.count() <= 3);
                prop_assert_eq!(ambiguous, mask.count() >= 2);
            }
        }

        #[test]
        fn prop_f64_unit_to_ppm_never_exceeds_ppm_one(x in any::<f64>()) {
            match f64_unit_to_ppm(x) {
                Some(ppm) => {
                    prop_assert!(x.is_finite() && (0.0..=1.0).contains(&x));
                    prop_assert!(ppm <= PPM_ONE);
                }
                None => prop_assert!(!x.is_finite() || !(0.0..=1.0).contains(&x)),
            }
        }
    }
}

#[cfg(any(test, kani))]
fn assert_next_best_check_sound(mask: ClassMask, avail_bits: u8) {
    if let Some(check) = recommend_next_best_check(mask, avail_bits) {
        match check {
            RecommendedCheck::CaptureVideoRppg => {
                assert_eq!(avail_bits & modality_bits::VIDEO_RPPG, 0);
            }
            RecommendedCheck::CaptureDopplerAudio => {
                assert_eq!(avail_bits & modality_bits::DOPPLER_AUDIO, 0);
            }
            RecommendedCheck::CaptureRawFlapPhoto => {
                assert_eq!(avail_bits & modality_bits::RAW_PHOTO, 0);
            }
            RecommendedCheck::MeasureBilateralTemp => {
                assert_eq!(avail_bits & modality_bits::BILATERAL_TEMP, 0);
            }
            RecommendedCheck::MeasureTissueSpo2 => {
                assert_eq!(avail_bits & modality_bits::TISSUE_SPO2, 0);
            }
            RecommendedCheck::UrgentBedsideSurgeonExam => {}
        }
    }
}

#[cfg(test)]
mod m14_exhaustive_tests {
    use super::*;

    #[test]
    fn exhaustive_next_best_check_never_recommends_existing_modality_across_all_2048_states() {
        for raw_mask in 0_u8..8_u8 {
            let mask = ClassMask(raw_mask);
            for avail_bits in 0_u8..=u8::MAX {
                assert_next_best_check_sound(mask, avail_bits);
            }
        }
    }
}

#[cfg(kani)]
mod m14_kani_proofs {
    use super::*;

    #[kani::proof]
    fn proof_next_best_check_never_recommends_existing_modality() {
        let raw_mask: u8 = kani::any();
        kani::assume(raw_mask < 8);
        let avail_bits: u8 = kani::any();
        let mask = ClassMask(raw_mask);
        assert_next_best_check_sound(mask, avail_bits);
    }
}
