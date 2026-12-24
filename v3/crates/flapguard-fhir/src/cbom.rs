use serde_json::{Value, json};

pub const CYCLONEDX_SPEC_VERSION: &str = "1.7";

#[derive(Debug, Clone)]
pub struct CbomContext {
    pub app_version: String,
    pub inference_model_id: String,
    pub ed25519_public_key_hex: String,
    pub ml_dsa_65_public_key_sha256: String,
}

/// Generates an OWASP CycloneDX 1.7 (ECMA-424 2nd Edition) unified SBOM + CBOM
/// document capturing software components, cryptographic algorithms (including NIST
/// quantum security levels), active public key material, and dependency links.
pub fn generate_cyclonedx_1_7_cbom(ctx: &CbomContext) -> Value {
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": CYCLONEDX_SPEC_VERSION,
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "bom-ref": "app-flapguard-v3",
                "name": "flapguard-v3",
                "version": ctx.app_version,
                "description": "Formally verified Rust + Multimodal Deep Learning clinical perfusion monitor",
                "properties": [
                    { "name": "flapguard:safety_kernel", "value": "flapguard-core (no_std, forbid(unsafe_code), Kani CaDiCaL verified)" },
                    { "name": "flapguard:inference_model_id", "value": ctx.inference_model_id },
                    { "name": "flapguard:pqc_policy", "value": "Dual-signed classical + NIST FIPS 204 ML-DSA-65 + AES-256-GCM sealed keystore (NIST IR 8547 & CERT-In v2.0 Table 9 aligned)" }
                ]
            }
        },
        "components": [
            {
                "type": "library",
                "bom-ref": "crate-flapguard-core",
                "name": "flapguard-core",
                "version": ctx.app_version,
                "purl": format!("pkg:cargo/flapguard-core@{}", ctx.app_version)
            },
            {
                "type": "library",
                "bom-ref": "crate-flapguard-audit",
                "name": "flapguard-audit",
                "version": ctx.app_version,
                "purl": format!("pkg:cargo/flapguard-audit@{}", ctx.app_version)
            },
            {
                "type": "library",
                "bom-ref": "crate-fips204",
                "name": "fips204",
                "version": "0.5",
                "purl": "pkg:cargo/fips204@0.5"
            },
            {
                "type": "library",
                "bom-ref": "crate-ed25519-dalek",
                "name": "ed25519-dalek",
                "version": "3",
                "purl": "pkg:cargo/ed25519-dalek@3"
            },
            {
                "type": "library",
                "bom-ref": "crate-aes-gcm",
                "name": "aes-gcm",
                "version": "0.11",
                "purl": "pkg:cargo/aes-gcm@0.11"
            },
            {
                "type": "library",
                "bom-ref": "crate-sha2",
                "name": "sha2",
                "version": "0.10",
                "purl": "pkg:cargo/sha2@0.10"
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-algo-ml-dsa-65",
                "name": "ML-DSA-65",
                "cryptoProperties": {
                    "assetType": "algorithm",
                    "algorithmProperties": {
                        "primitive": "signature",
                        "algorithmFamily": "ML-DSA",
                        "parameterSetIdentifier": "65",
                        "executionEnvironment": "software-plain-ram",
                        "implementationPlatform": "x86_64",
                        "cryptoFunctions": ["keygen", "sign", "verify"],
                        "classicalSecurityLevel": 192,
                        "nistQuantumSecurityLevel": 3
                    },
                    "oid": "2.16.840.1.101.3.4.3.18"
                }
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-algo-ed25519",
                "name": "Ed25519",
                "cryptoProperties": {
                    "assetType": "algorithm",
                    "algorithmProperties": {
                        "primitive": "signature",
                        "algorithmFamily": "EdDSA",
                        "parameterSetIdentifier": "25519",
                        "ellipticCurve": "rfc8032/Ed25519",
                        "executionEnvironment": "software-plain-ram",
                        "cryptoFunctions": ["keygen", "sign", "verify"],
                        "classicalSecurityLevel": 128,
                        "nistQuantumSecurityLevel": 0
                    },
                    "oid": "1.3.101.112"
                }
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-algo-aes-256-gcm",
                "name": "AES-256-GCM",
                "cryptoProperties": {
                    "assetType": "algorithm",
                    "algorithmProperties": {
                        "primitive": "ae",
                        "algorithmFamily": "AES",
                        "parameterSetIdentifier": "256",
                        "mode": "gcm",
                        "cryptoFunctions": ["encrypt", "decrypt", "tag"],
                        "classicalSecurityLevel": 256,
                        "nistQuantumSecurityLevel": 1
                    },
                    "oid": "2.16.840.1.101.3.4.1.46"
                }
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-algo-sha256",
                "name": "SHA-256",
                "cryptoProperties": {
                    "assetType": "algorithm",
                    "algorithmProperties": {
                        "primitive": "hash",
                        "algorithmFamily": "SHA-2",
                        "parameterSetIdentifier": "256",
                        "cryptoFunctions": ["digest"],
                        "classicalSecurityLevel": 128,
                        "nistQuantumSecurityLevel": 1
                    },
                    "oid": "2.16.840.1.101.3.4.2.1"
                }
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-algo-ml-kem-768",
                "name": "ML-KEM-768",
                "cryptoProperties": {
                    "assetType": "algorithm",
                    "algorithmProperties": {
                        "primitive": "kem",
                        "algorithmFamily": "ML-KEM",
                        "parameterSetIdentifier": "768",
                        "cryptoFunctions": ["encapsulate", "decapsulate"],
                        "classicalSecurityLevel": 192,
                        "nistQuantumSecurityLevel": 3
                    },
                    "oid": "2.16.840.1.101.3.4.4.2"
                }
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-key-audit-ed25519-pub",
                "name": "Audit Ledger Ed25519 Verification Key",
                "cryptoProperties": {
                    "assetType": "related-crypto-material",
                    "relatedCryptoMaterialProperties": {
                        "type": "public-key",
                        "id": ctx.ed25519_public_key_hex,
                        "state": "active",
                        "size": 256,
                        "algorithmRef": "crypto-algo-ed25519"
                    }
                }
            },
            {
                "type": "cryptographic-asset",
                "bom-ref": "crypto-key-audit-mldsa65-pub",
                "name": "Audit Ledger ML-DSA-65 Verification Key (SHA-256 Fingerprint)",
                "cryptoProperties": {
                    "assetType": "related-crypto-material",
                    "relatedCryptoMaterialProperties": {
                        "type": "public-key",
                        "id": ctx.ml_dsa_65_public_key_sha256,
                        "state": "active",
                        "size": 15616,
                        "algorithmRef": "crypto-algo-ml-dsa-65"
                    }
                }
            }
        ],
        "dependencies": [
            {
                "ref": "app-flapguard-v3",
                "dependsOn": ["crate-flapguard-core", "crate-flapguard-audit", "crate-aes-gcm", "crypto-algo-aes-256-gcm"]
            },
            {
                "ref": "crate-flapguard-audit",
                "dependsOn": [
                    "crate-fips204",
                    "crate-ed25519-dalek",
                    "crate-sha2",
                    "crypto-algo-ml-dsa-65",
                    "crypto-algo-ed25519",
                    "crypto-algo-sha256",
                    "crypto-key-audit-ed25519-pub",
                    "crypto-key-audit-mldsa65-pub"
                ]
            },
            {
                "ref": "crate-fips204",
                "provides": ["crypto-algo-ml-dsa-65"]
            },
            {
                "ref": "crate-ed25519-dalek",
                "provides": ["crypto-algo-ed25519"]
            },
            {
                "ref": "crate-aes-gcm",
                "provides": ["crypto-algo-aes-256-gcm"]
            },
            {
                "ref": "crate-sha2",
                "provides": ["crypto-algo-sha256"]
            }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyclonedx_1_7_cbom_reports_pqc_levels_aes_gcm_and_active_key_ids() {
        let bom = generate_cyclonedx_1_7_cbom(&CbomContext {
            app_version: "3.0.0-alpha.1".to_owned(),
            inference_model_id: "ort-multimodal-fp32:d21c121dc77c".to_owned(),
            ed25519_public_key_hex: "aa11bb22".to_owned(),
            ml_dsa_65_public_key_sha256: "cc33dd44".to_owned(),
        });
        assert_eq!(bom["bomFormat"], "CycloneDX");
        assert_eq!(bom["specVersion"], "1.7");
        let components = bom["components"].as_array().expect("components");
        let mldsa = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-algo-ml-dsa-65")
            .expect("ML-DSA-65 entry");
        assert_eq!(
            mldsa["cryptoProperties"]["algorithmProperties"]["nistQuantumSecurityLevel"],
            3
        );
        let aes = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-algo-aes-256-gcm")
            .expect("AES-256-GCM entry");
        assert_eq!(
            aes["cryptoProperties"]["algorithmProperties"]["classicalSecurityLevel"],
            256
        );
        let pqc_key = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-key-audit-mldsa65-pub")
            .expect("ML-DSA-65 pub key");
        assert_eq!(
            pqc_key["cryptoProperties"]["relatedCryptoMaterialProperties"]["id"],
            "cc33dd44"
        );
    }
}
