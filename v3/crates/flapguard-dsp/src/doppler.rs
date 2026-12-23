use std::f64::consts::PI;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::DspError;

pub const DOPPLER_MIN_HZ: f64 = 80.0;
pub const DOPPLER_MAX_HZ: f64 = 4_000.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogMelSpectrogram {
    pub n_mels: usize,
    pub n_frames: usize,
    /// Row-major `(n_mels, n_frames)` log-compressed Mel filterbank energy.
    pub data: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DopplerAcousticReport {
    pub sample_rate_hz: u32,
    pub n_mels: usize,
    pub n_frames: usize,
    pub rms_energy: f64,
    pub pulsatility_index: f64,
    pub spectral_centroid_hz: f64,
    pub high_to_low_band_ratio: f64,
    /// Ready-to-fuse 8-dim Doppler feature vector for `FlapPerfusionMultimodalNet`.
    pub audio_features: [f32; 8],
}

#[inline]
fn hz_to_mel(hz: f64) -> f64 {
    2_595.0 * (1.0 + hz / 700.0).log10()
}

#[inline]
fn mel_to_hz(mel: f64) -> f64 {
    700.0 * (10.0_f64.powf(mel / 2_595.0) - 1.0)
}

/// Computes a deterministic Log-Mel spectrogram `(n_mels, n_frames)` over `80–4000 Hz`
/// using Hann-windowed `rustfft 6.4.1` frames for handheld acoustic Doppler clips.
pub fn extract_log_mel_spectrogram(
    pcm: &[f32],
    sample_rate_hz: u32,
    n_fft: usize,
    hop_len: usize,
    n_mels: usize,
) -> Result<LogMelSpectrogram, DspError> {
    if !(4_000..=96_000).contains(&sample_rate_hz) {
        return Err(DspError::InvalidSamplingRate);
    }
    if n_fft < 64 || !n_fft.is_power_of_two() || hop_len == 0 || n_mels < 8 {
        return Err(DspError::InvalidConfig(
            "Require power-of-two n_fft >= 64, hop_len > 0, n_mels >= 8",
        ));
    }
    if pcm.len() < n_fft {
        return Err(DspError::InsufficientSamples {
            minimum: n_fft,
            actual: pcm.len(),
        });
    }
    if pcm.iter().any(|x| !x.is_finite()) {
        return Err(DspError::NonFiniteInput);
    }

    let fs = f64::from(sample_rate_hz);
    let f_max = DOPPLER_MAX_HZ.min(fs * 0.49);
    let n_bins = n_fft / 2 + 1;
    let n_frames = (pcm.len() - n_fft) / hop_len + 1;

    // Build triangular Mel filterbank weights
    let mel_lo = hz_to_mel(DOPPLER_MIN_HZ);
    let mel_hi = hz_to_mel(f_max);
    let mel_points: Vec<f64> = (0..=n_mels + 1)
        .map(|i| mel_lo + (mel_hi - mel_lo) * (i as f64) / ((n_mels + 1) as f64))
        .collect();
    let hz_points: Vec<f64> = mel_points.into_iter().map(mel_to_hz).collect();
    let bin_hz = fs / (n_fft as f64);

    let mut filterbank: Vec<Vec<(usize, f64)>> = Vec::with_capacity(n_mels);
    for m in 0..n_mels {
        let f_left = hz_points[m];
        let f_center = hz_points[m + 1];
        let f_right = hz_points[m + 2];
        let mut weights = Vec::new();
        for k in 0..n_bins {
            let f = (k as f64) * bin_hz;
            if f >= f_left && f <= f_center && f_center > f_left {
                weights.push((k, (f - f_left) / (f_center - f_left)));
            } else if f > f_center && f <= f_right && f_right > f_center {
                weights.push((k, (f_right - f) / (f_right - f_center)));
            }
        }
        filterbank.push(weights);
    }

    let hann: Vec<f64> = (0..n_fft)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f64) / ((n_fft - 1) as f64)).cos()))
        .collect();

    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(n_fft);
    let mut buf = vec![Complex::new(0.0, 0.0); n_fft];
    let mut data = vec![0.0_f32; n_mels * n_frames];

    for frame_idx in 0..n_frames {
        let start = frame_idx * hop_len;
        for ((dst, &sample), &w) in buf
            .iter_mut()
            .zip(pcm[start..start + n_fft].iter())
            .zip(hann.iter())
        {
            dst.re = f64::from(sample) * w;
            dst.im = 0.0;
        }
        fft.process(&mut buf);

        for (m, weights) in filterbank.iter().enumerate() {
            let mut mel_power = 0.0_f64;
            for &(k, weight) in weights {
                mel_power += buf[k].norm_sqr() * weight;
            }
            let log_e = (mel_power + 1e-6).ln() as f32;
            data[m * n_frames + frame_idx] = log_e;
        }
    }

    Ok(LogMelSpectrogram {
        n_mels,
        n_frames,
        data,
    })
}

/// Extracts acoustic Doppler flow biomarkers + Log-Mel shape for bedside microvascular screening.
pub fn analyze_doppler_audio(
    pcm: &[f32],
    sample_rate_hz: u32,
) -> Result<DopplerAcousticReport, DspError> {
    let n_fft = 512_usize;
    let hop_len = 256_usize;
    let n_mels = 64_usize;
    let spec = extract_log_mel_spectrogram(pcm, sample_rate_hz, n_fft, hop_len, n_mels)?;

    let rms_energy = (pcm
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / (pcm.len() as f64))
        .sqrt();

    // Frame-level RMS envelope to quantify arterial pulsatility vs continuous venous hum
    let mut frame_rms = Vec::with_capacity(spec.n_frames);
    for frame_idx in 0..spec.n_frames {
        let start = frame_idx * hop_len;
        let e = pcm[start..start + n_fft]
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            / (n_fft as f64);
        frame_rms.push(e.sqrt());
    }
    let env_mean = frame_rms.iter().sum::<f64>() / (frame_rms.len().max(1) as f64);
    let env_max = frame_rms.iter().copied().fold(0.0_f64, f64::max);
    let env_min = frame_rms.iter().copied().fold(f64::INFINITY, f64::min);
    let pulsatility_index = if env_mean > 1e-6 {
        ((env_max - env_min) / env_mean).clamp(0.0, 20.0)
    } else {
        0.0
    };

    // Band power summary across low (80-600 Hz venous/baseline) vs high (600-3500 Hz arterial systolic)
    let mut mel_means = vec![0.0_f64; n_mels];
    for (m, m_dst) in mel_means.iter_mut().enumerate() {
        let row = &spec.data[m * spec.n_frames..(m + 1) * spec.n_frames];
        *m_dst = row.iter().map(|&v| f64::from(v).exp()).sum::<f64>() / (spec.n_frames as f64);
    }

    let split_mel = n_mels / 3;
    let low_band: f64 = mel_means[..split_mel].iter().sum();
    let high_band: f64 = mel_means[split_mel..].iter().sum();
    let high_to_low_band_ratio = (high_band / (low_band + 1e-6)).min(100.0);

    let fs = f64::from(sample_rate_hz);
    let f_max = DOPPLER_MAX_HZ.min(fs * 0.49);
    let mel_lo = hz_to_mel(DOPPLER_MIN_HZ);
    let mel_hi = hz_to_mel(f_max);
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for (m, &e) in mel_means.iter().enumerate() {
        let mel_c = mel_lo + (mel_hi - mel_lo) * ((m as f64) + 0.5) / (n_mels as f64);
        num += mel_to_hz(mel_c) * e;
        den += e;
    }
    let spectral_centroid_hz = if den > 1e-9 { num / den } else { 0.0 };

    // 4 coarse Mel-band log-energies + 3 clinical summary biomarkers + has_audio flag
    let q = n_mels / 4;
    let band_log = |idx: usize| -> f32 {
        let slice = &mel_means[idx * q..(idx + 1) * q];
        let avg = slice.iter().sum::<f64>() / (slice.len().max(1) as f64);
        (avg + 1e-6).ln() as f32
    };

    Ok(DopplerAcousticReport {
        sample_rate_hz,
        n_mels,
        n_frames: spec.n_frames,
        rms_energy,
        pulsatility_index,
        spectral_centroid_hz,
        high_to_low_band_ratio,
        audio_features: [
            rms_energy as f32,
            pulsatility_index as f32,
            (spectral_centroid_hz / 1_000.0) as f32,
            high_to_low_band_ratio.ln_1p() as f32,
            band_log(0),
            band_log(1),
            band_log(2),
            1.0,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulsatile_arterial_doppler_has_higher_pi_and_centroid_than_venous_hum() {
        let sr = 16_000_u32;
        let len = (sr as usize) * 2; // 2 seconds

        // Pulsatile arterial flow: 1.25 Hz systolic bursts carrying 1200 Hz Doppler shift
        let arterial: Vec<f32> = (0..len)
            .map(|i| {
                let t = (i as f64) / f64::from(sr);
                let beat = ((t * 1.25) % 1.0) < 0.25;
                let env = if beat { 0.85 } else { 0.04 };
                (env * (2.0 * PI * 1_200.0 * t).sin()) as f32
            })
            .collect();

        // Continuous low-pitched venous hum: steady 260 Hz flow
        let venous: Vec<f32> = (0..len)
            .map(|i| {
                let t = (i as f64) / f64::from(sr);
                (0.45 * (2.0 * PI * 260.0 * t).sin()) as f32
            })
            .collect();

        let rep_art = analyze_doppler_audio(&arterial, sr).expect("arterial");
        let rep_ven = analyze_doppler_audio(&venous, sr).expect("venous");

        assert_eq!(rep_art.n_mels, 64);
        assert!(rep_art.pulsatility_index > rep_ven.pulsatility_index * 3.0);
        assert!(rep_art.spectral_centroid_hz > rep_ven.spectral_centroid_hz * 2.0);
        assert_eq!(rep_art.audio_features[7], 1.0);
    }

    #[test]
    fn non_finite_audio_is_rejected() {
        let mut pcm = vec![0.0_f32; 1024];
        pcm[10] = f32::INFINITY;
        assert_eq!(
            analyze_doppler_audio(&pcm, 16_000).unwrap_err(),
            DspError::NonFiniteInput
        );
    }
}
