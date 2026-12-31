#![no_main]

use std::sync::OnceLock;

use flapguard_server::security::SmartJwtVerifier;
use libfuzzer_sys::fuzz_target;

// Verified RFC 8032 Section 7.1 Test Vector 1 Ed25519 public key (test-only deterministic point).
const RFC8032_TEST_VECTOR_1_PUB_HEX: &str =
    "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

static VERIFIER: OnceLock<SmartJwtVerifier> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let verifier = VERIFIER.get_or_init(|| {
        SmartJwtVerifier::from_hex(
            RFC8032_TEST_VECTOR_1_PUB_HEX,
            "fuzz-kid",
            "https://ehr.hospital.org",
            "https://flapguard.hospital.org",
        )
        .expect("RFC 8032 section 7.1 Ed25519 test vector")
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
