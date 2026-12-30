#![no_main]

use flapguard_inference::image_prep::decode_rgb_nchw;
use flapguard_inference::manifest::ModelReleaseManifest;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(tensor) = decode_rgb_nchw(data, 64) {
        assert_eq!(tensor.len(), 3 * 64 * 64);
        assert!(tensor.iter().all(|v| v.is_finite()));
    }
    if let Ok(manifest) = serde_json::from_slice::<ModelReleaseManifest>(data) {
        let _ = manifest.canonical_signing_bytes();
        let _ = manifest.verify_against_weights(
            "0000000000000000000000000000000000000000000000000000000000000000",
            "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
            None,
            None,
        );
    }
});
