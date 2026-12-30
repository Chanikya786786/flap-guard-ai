#![no_main]

use flapguard_dsp::doppler::analyze_doppler_audio;
use flapguard_dsp::rppg::analyze_aether_grid;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 16 {
        return;
    }

    // 1. Fuzz Doppler 64-band Log-Mel acoustic pipeline (f32 PCM)
    let sample_rate = match data[0] % 4 {
        0 => 8_000,
        1 => 16_000,
        2 => 44_100,
        _ => 48_000,
    };
    let pcm: Vec<f32> = data[1..]
        .chunks_exact(4)
        .take(2048)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    if let Ok(rep) = analyze_doppler_audio(&pcm, sample_rate) {
        assert!(rep.audio_features.iter().all(|v| v.is_finite()));
        assert!(rep.pulsatility_index.is_finite());
        assert!(rep.spectral_centroid_hz.is_finite());
    }

    // 2. Fuzz AETHER rPPG dual-ROI RGB pipeline (f64 RGB frames)
    let fps = f64::from((data[1] % 60).max(1));
    let rgb_frames: Vec<[f64; 3]> = data[2..]
        .chunks_exact(24)
        .take(128)
        .map(|c| {
            [
                f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]),
                f64::from_le_bytes([c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]]),
                f64::from_le_bytes([c[16], c[17], c[18], c[19], c[20], c[21], c[22], c[23]]),
            ]
        })
        .collect();
    if rgb_frames.len() >= 2 {
        let half = rgb_frames.len() / 2;
        let flap = vec![rgb_frames[..half].to_vec()];
        let reference = vec![rgb_frames[half..half * 2].to_vec()];
        if let Ok(rep) = analyze_aether_grid(&flap, &reference, fps) {
            assert!(rep.rppg_features.iter().all(|v| v.is_finite()));
            assert!(rep.heart_rate_bpm.is_finite());
        }
    }
});
