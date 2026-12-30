#![no_main]

use std::sync::OnceLock;

use flapguard_server::security::SmartJwtVerifier;
use libfuzzer_sys::fuzz_target;

static VERIFIER: OnceLock<SmartJwtVerifier> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let verifier = VERIFIER.get_or_init(|| {
        SmartJwtVerifier::from_ed25519_bytes(
            [7_u8; 32],
            "fuzz-kid",
            "https://ehr.hospital.org",
            "https://flapguard.hospital.org",
        )
        .expect("static fuzz key")
    });

    if let Ok(s) = std::str::from_utf8(data) {
        // Must never panic on arbitrary UTF-8 bearer tokens or JWKS JSON payloads
        let _ = verifier.verify_token(s, 1_800_000_000);
        let _ = SmartJwtVerifier::from_jwks_json(
            s,
            "https://ehr.hospital.org",
            "https://flapguard.hospital.org",
        );
    }
});
