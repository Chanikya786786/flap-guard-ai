use std::f64::consts::{PI, SQRT_2};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::DspError;

pub const CARDIAC_LOW_HZ: f64 = 0.5;
pub const CARDIAC_HIGH_HZ: f64 = 4.0;
pub const MIN_VIDEO_FRAMES: usize = 64;

#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Biquad {
    fn butterworth_lowpass(fs: f64, fc: f64) -> Self {
        let w0 = 2.0 * PI * fc / fs;
        let c = w0.cos();
        let alpha = w0.sin() / SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - c) * 0.5) / a0,
            b1: (1.0 - c) / a0,
            b2: ((1.0 - c) * 0.5) / a0,
            a1: (-2.0 * c) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn butterworth_highpass(fs: f64, fc: f64) -> Self {
        let w0 = 2.0 * PI * fc / fs;
        let c = w0.cos();
        let alpha = w0.sin() / SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + c) * 0.5) / a0,
            b1: -(1.0 + c) / a0,
            b2: ((1.0 + c) * 0.5) / a0,
            a1: (-2.0 * c) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn filter_forward(&self, input: &[f64]) -> Vec<f64> {
        let mut out = Vec::with_capacity(input.len());
        let mut z1 = 0.0_f64;
        let mut z2 = 0.0_f64;
        for &x in input {
            let y = self.b0 * x + z1;
            z1 = self.b1 * x - self.a1 * y + z2;
            z2 = self.b2 * x - self.a2 * y;
            out.push(y);
        }
        out
    }

    fn filtfilt(&self, input: &[f64]) -> Vec<f64> {
        let n = input.len();
        if n < 4 {
            return input.to_vec();
        }
        let pad = 24_usize.min(n - 1);
        let first = input[0];
        let last = input[n - 1];
        let mut padded = Vec::with_capacity(n + 2 * pad);
        for k in (1..=pad).rev() {
            padded.push(2.0 * first - input[k]);
        }
        padded.extend_from_slice(input);
        for k in 1..=pad {
            padded.push(2.0 * last - input[n - 1 - k]);
        }

        let mut fwd = self.filter_forward(&padded);
        fwd.reverse();
        let mut bwd = self.filter_forward(&fwd);
        bwd.reverse();
        bwd[pad..pad + n].to_vec()
    }
}

/// Zero-phase 4th-order Butterworth bandpass filter (`filtfilt` HP + LP).
pub fn zero_phase_bandpass_butterworth(
    signal: &[f64],
    fps: f64,
    low_hz: f64,
    high_hz: f64,
) -> Result<Vec<f64>, DspError> {
    if !fps.is_finite() || !(10.0..=240.0).contains(&fps) {
        return Err(DspError::InvalidSamplingRate);
    }
    if low_hz <= 0.0 || high_hz >= fps * 0.49 || low_hz >= high_hz {
        return Err(DspError::InvalidConfig(
            "Bandpass cutoffs must satisfy 0 < low < high < Nyquist",
        ));
    }
    if signal.iter().any(|x| !x.is_finite()) {
        return Err(DspError::NonFiniteInput);
    }
    let hp = Biquad::butterworth_highpass(fps, low_hz);
    let lp = Biquad::butterworth_lowpass(fps, high_hz);
    let after_hp = hp.filtfilt(signal);
    Ok(lp.filtfilt(&after_hp))
}

/// Extracts a pulse trace using Wang et al. (2017) Plane-Orthogonal-to-Skin (POS)
/// with temporal normalization and 1.6-second overlap-add alpha tuning.
pub fn extract_pos_signal(rgb_frames: &[[f64; 3]], fps: f64) -> Result<Vec<f64>, DspError> {
    if !fps.is_finite() || !(10.0..=240.0).contains(&fps) {
        return Err(DspError::InvalidSamplingRate);
    }
    let n = rgb_frames.len();
    if n < MIN_VIDEO_FRAMES {
        return Err(DspError::InsufficientSamples {
            minimum: MIN_VIDEO_FRAMES,
            actual: n,
        });
    }
    for frame in rgb_frames {
        if !frame[0].is_finite() || !frame[1].is_finite() || !frame[2].is_finite() {
            return Err(DspError::NonFiniteInput);
        }
    }

    let win = ((1.6 * fps).round() as usize).clamp(16, n);
    let mut h_out = vec![0.0_f64; n];

    for end in win..=n {
        let start = end - win;
        let slice = &rgb_frames[start..end];
        let inv_w = 1.0 / (win as f64);

        let mut mean_r = 0.0;
        let mut mean_g = 0.0;
        let mut mean_b = 0.0;
        for f in slice {
            mean_r += f[0];
            mean_g += f[1];
            mean_b += f[2];
        }
        mean_r = (mean_r * inv_w).abs().max(1e-6);
        mean_g = (mean_g * inv_w).abs().max(1e-6);
        mean_b = (mean_b * inv_w).abs().max(1e-6);

        let mut s1 = Vec::with_capacity(win);
        let mut s2 = Vec::with_capacity(win);
        for f in slice {
            let rn = f[0] / mean_r;
            let gn = f[1] / mean_g;
            let bn = f[2] / mean_b;
            s1.push(gn - bn);
            s2.push(-2.0 * rn + gn + bn);
        }

        let std1 = std_dev(&s1);
        let std2 = std_dev(&s2);
        let alpha = if std2 > 1e-9 { std1 / std2 } else { 0.0 };

        let mut h_win = Vec::with_capacity(win);
        let mut h_mean = 0.0;
        for (&v1, &v2) in s1.iter().zip(s2.iter()) {
            let hv = v1 + alpha * v2;
            h_mean += hv;
            h_win.push(hv);
        }
        h_mean *= inv_w;

        for (dst, &hv) in h_out[start..end].iter_mut().zip(h_win.iter()) {
            *dst += hv - h_mean;
        }
    }

    Ok(h_out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AetherPerfusionReport {
    pub flap_patch_count: usize,
    pub reference_patch_count: usize,
    pub dominant_bpm: f64,
    pub flap_spatial_coherence: f64,
    pub reference_spatial_coherence: f64,
    pub reference_corrected_coherence: f64,
    pub snr_db: f64,
    pub pulse_amplitude_ratio: f64,
    pub artifact_warning: bool,
    /// Ready-to-fuse `[coherence, snr_db, pulse_amp_ratio, has_rppg=1.0]` tensor for `FlapPerfusionMultimodalNet`.
    pub rppg_features: [f32; 4],
}

/// Evaluates AETHER-style dual-ROI spatial phase coherence with in-image non-perfused
/// reference subtraction to suppress lighting flicker and camera auto-exposure artifacts.
pub fn analyze_aether_grid(
    flap_patches_rgb: &[Vec<[f64; 3]>],
    ref_patches_rgb: &[Vec<[f64; 3]>],
    fps: f64,
) -> Result<AetherPerfusionReport, DspError> {
    if flap_patches_rgb.is_empty() || ref_patches_rgb.is_empty() {
        return Err(DspError::EmptyRegion);
    }
    let n = flap_patches_rgb[0].len();
    if n < MIN_VIDEO_FRAMES {
        return Err(DspError::InsufficientSamples {
            minimum: MIN_VIDEO_FRAMES,
            actual: n,
        });
    }
    if flap_patches_rgb.iter().any(|p| p.len() != n) || ref_patches_rgb.iter().any(|p| p.len() != n)
    {
        return Err(DspError::MismatchedPatchLengths);
    }

    let mut flap_traces = Vec::with_capacity(flap_patches_rgb.len());
    for patch in flap_patches_rgb {
        let pos = extract_pos_signal(patch, fps)?;
        flap_traces.push(zero_phase_bandpass_butterworth(
            &pos,
            fps,
            CARDIAC_LOW_HZ,
            CARDIAC_HIGH_HZ,
        )?);
    }

    let mut ref_traces = Vec::with_capacity(ref_patches_rgb.len());
    for patch in ref_patches_rgb {
        let pos = extract_pos_signal(patch, fps)?;
        ref_traces.push(zero_phase_bandpass_butterworth(
            &pos,
            fps,
            CARDIAC_LOW_HZ,
            CARDIAC_HIGH_HZ,
        )?);
    }

    let n_fft = (n * 4).next_power_of_two().max(512);
    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(n_fft);
    let hann: Vec<f64> = (0..n)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f64) / ((n - 1) as f64)).cos()))
        .collect();

    let compute_spec = |trace: &[f64]| -> Vec<Complex<f64>> {
        let mut buf = vec![Complex::new(0.0, 0.0); n_fft];
        for ((dst, &x), &w) in buf.iter_mut().zip(trace.iter()).zip(hann.iter()) {
            dst.re = x * w;
        }
        fft.process(&mut buf);
        buf
    };

    let flap_specs: Vec<Vec<Complex<f64>>> = flap_traces.iter().map(|t| compute_spec(t)).collect();
    let ref_specs: Vec<Vec<Complex<f64>>> = ref_traces.iter().map(|t| compute_spec(t)).collect();

    let bin_hz = fps / (n_fft as f64);
    let min_bin = ((CARDIAC_LOW_HZ / bin_hz).ceil() as usize).max(1);
    let max_bin = ((CARDIAC_HIGH_HZ / bin_hz).floor() as usize).min(n_fft / 2 - 1);

    let mut mean_power = vec![0.0_f64; max_bin + 1];
    let inv_flap = 1.0 / (flap_specs.len() as f64);
    for spec in &flap_specs {
        for (bin, p_dst) in mean_power
            .iter_mut()
            .enumerate()
            .take(max_bin + 1)
            .skip(min_bin)
        {
            *p_dst += spec[bin].norm_sqr() * inv_flap;
        }
    }

    let mut peak_bin = min_bin;
    let mut peak_power = -1.0_f64;
    for (bin, &pwr) in mean_power
        .iter()
        .enumerate()
        .take(max_bin + 1)
        .skip(min_bin)
    {
        if pwr > peak_power {
            peak_power = pwr;
            peak_bin = bin;
        }
    }

    let dominant_hz = (peak_bin as f64) * bin_hz;
    let dominant_bpm = dominant_hz * 60.0;

    let flap_coherence = phase_coherence_at_bin(&flap_specs, peak_bin);
    let ref_coherence = phase_coherence_at_bin(&ref_specs, peak_bin);
    let corrected_coherence = (flap_coherence - ref_coherence).clamp(0.0, 1.0);

    // Cardiac band SNR around peak (+/- 0.15 Hz vs remaining cardiac band)
    let half_band = ((0.15 / bin_hz).ceil() as usize).max(1);
    let sig_lo = peak_bin.saturating_sub(half_band).max(min_bin);
    let sig_hi = (peak_bin + half_band).min(max_bin);
    let mut sig_energy = 0.0_f64;
    let mut noise_energy = 0.0_f64;
    for (bin, &pwr) in mean_power
        .iter()
        .enumerate()
        .take(max_bin + 1)
        .skip(min_bin)
    {
        if (sig_lo..=sig_hi).contains(&bin) {
            sig_energy += pwr;
        } else {
            noise_energy += pwr;
        }
    }
    let snr_db = 10.0 * ((sig_energy + 1e-12) / (noise_energy + 1e-12)).log10();

    let flap_rms = mean_rms(&flap_traces);
    let ref_rms = mean_rms(&ref_traces);
    let pulse_amp_ratio = (flap_rms / (ref_rms + 1e-6)).min(50.0);
    let artifact_warning = ref_coherence >= 0.45;

    Ok(AetherPerfusionReport {
        flap_patch_count: flap_patches_rgb.len(),
        reference_patch_count: ref_patches_rgb.len(),
        dominant_bpm,
        flap_spatial_coherence: flap_coherence,
        reference_spatial_coherence: ref_coherence,
        reference_corrected_coherence: corrected_coherence,
        snr_db,
        pulse_amplitude_ratio: pulse_amp_ratio,
        artifact_warning,
        rppg_features: [
            corrected_coherence as f32,
            snr_db.clamp(-20.0, 30.0) as f32,
            pulse_amp_ratio as f32,
            1.0,
        ],
    })
}

fn phase_coherence_at_bin(specs: &[Vec<Complex<f64>>], bin: usize) -> f64 {
    if specs.is_empty() {
        return 0.0;
    }
    let mut sum_re = 0.0_f64;
    let mut sum_im = 0.0_f64;
    let mut active = 0_usize;
    for spec in specs {
        let c = spec[bin];
        let mag = c.norm();
        if mag > 1e-9 {
            sum_re += c.re / mag;
            sum_im += c.im / mag;
            active += 1;
        }
    }
    if active == 0 {
        return 0.0;
    }
    ((sum_re * sum_re + sum_im * sum_im).sqrt() / (specs.len() as f64)).clamp(0.0, 1.0)
}

fn std_dev(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let inv = 1.0 / (xs.len() as f64);
    let mean = xs.iter().sum::<f64>() * inv;
    let var = xs.iter().map(|&x| (x - mean) * (x - mean)).sum::<f64>() * inv;
    var.sqrt()
}

fn mean_rms(traces: &[Vec<f64>]) -> f64 {
    if traces.is_empty() {
        return 0.0;
    }
    let total: f64 = traces
        .iter()
        .map(|t| {
            let e = t.iter().map(|&x| x * x).sum::<f64>() / (t.len().max(1) as f64);
            e.sqrt()
        })
        .sum();
    total / (traces.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lcg_noise(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u = ((*seed >> 33) as f64) / (u32::MAX as f64);
        (u - 0.5) * 2.0
    }

    #[test]
    fn perfused_flap_extracts_75_bpm_and_high_reference_corrected_coherence() {
        let fps = 30.0;
        let frames = 300_usize; // 10 seconds
        let hr_hz = 1.25; // 75 BPM
        let mut seed = 42_u64;

        let mut flap_patches = Vec::new();
        for p in 0..16 {
            let phase_jitter = (p as f64) * 0.02;
            let mut patch = Vec::with_capacity(frames);
            for t in 0..frames {
                let sec = (t as f64) / fps;
                let pulse = (2.0 * PI * hr_hz * sec + phase_jitter).sin();
                // Hemoglobin absorbs strongest in green channel (classic rPPG dichromatic response)
                let r = 180.0 + 0.5 * pulse + 0.25 * lcg_noise(&mut seed);
                let g = 130.0 + 2.2 * pulse + 0.25 * lcg_noise(&mut seed);
                let b = 110.0 + 0.3 * pulse + 0.25 * lcg_noise(&mut seed);
                patch.push([r, g, b]);
            }
            flap_patches.push(patch);
        }

        let mut ref_patches = Vec::new();
        for _ in 0..16 {
            let mut patch = Vec::with_capacity(frames);
            for _ in 0..frames {
                patch.push([
                    200.0 + 1.5 * lcg_noise(&mut seed),
                    200.0 + 1.5 * lcg_noise(&mut seed),
                    200.0 + 1.5 * lcg_noise(&mut seed),
                ]);
            }
            ref_patches.push(patch);
        }

        let report = analyze_aether_grid(&flap_patches, &ref_patches, fps).expect("aether");
        assert!(
            (report.dominant_bpm - 75.0).abs() <= 3.0,
            "Expected ~75 BPM, got {:.2}",
            report.dominant_bpm
        );
        assert!(
            report.reference_corrected_coherence >= 0.65,
            "Expected strong corrected coherence, got {:.3}",
            report.reference_corrected_coherence
        );
        assert!(!report.artifact_warning);
        assert_eq!(report.rppg_features[3], 1.0);
    }

    #[test]
    fn global_lighting_flicker_in_both_rois_is_canceled_by_reference_correction() {
        let fps = 30.0;
        let frames = 300_usize;
        let flicker_hz = 1.4; // Mimics 84 BPM lighting/autoexposure oscillation
        let mut seed = 99_u64;

        let make_flicker_grid = |seed: &mut u64| -> Vec<Vec<[f64; 3]>> {
            (0..16)
                .map(|_| {
                    (0..frames)
                        .map(|t| {
                            let sec = (t as f64) / fps;
                            let flk = (2.0 * PI * flicker_hz * sec).sin();
                            [
                                150.0 + 0.4 * flk + 0.1 * lcg_noise(seed),
                                140.0 + 2.5 * flk + 0.1 * lcg_noise(seed),
                                130.0 + 0.2 * flk + 0.1 * lcg_noise(seed),
                            ]
                        })
                        .collect()
                })
                .collect()
        };

        let flap = make_flicker_grid(&mut seed);
        let reference = make_flicker_grid(&mut seed);
        let report = analyze_aether_grid(&flap, &reference, fps).expect("aether flicker");
        assert!(report.artifact_warning);
        assert!(
            report.reference_corrected_coherence <= 0.10,
            "Global lighting flicker must cancel out; got {:.3}",
            report.reference_corrected_coherence
        );
    }

    #[test]
    fn non_finite_rgb_is_rejected() {
        let bad = vec![vec![[f64::NAN, 100.0, 100.0]; 80]];
        let ok = vec![vec![[100.0, 100.0, 100.0]; 80]];
        assert_eq!(
            analyze_aether_grid(&bad, &ok, 30.0).unwrap_err(),
            DspError::NonFiniteInput
        );
    }
}
