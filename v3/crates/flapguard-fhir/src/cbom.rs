use serde_json::{Value, json};

pub const CYCLONEDX_SPEC_VERSION: &str = "1.7";

include!(concat!(env!("OUT_DIR"), "/lockfile_inventory.rs"));

#[derive(Debug, Clone)]
pub struct CbomContext {
    pub app_version: String,
    pub inference_model_id: String,
    pub ed25519_public_key_hex: String,
    pub ml_dsa_65_public_key_sha256: String,
}

/// Generates an OWASP CycloneDX 1.7 (ECMA-424 2nd Edition) unified SBOM + CBOM
/// embedding the complete build-time `Cargo.lock` crate inventory alongside live
/// post-quantum / classical cryptographic assets, NIST quantum security levels,
/// active public key fingerprints, and `complete` composition declarations.
pub fn generate_cyclonedx_1_7_cbom(ctx: &CbomContext) -> Value {
    let mut components: Vec<Value> = Vec::with_capacity(LOCKFILE_CRATES.len() + 12);
    let mut app_depends_on: Vec<String> = Vec::with_capacity(LOCKFILE_CRATES.len() + 4);
    let mut crypto_providers: Vec<Value> = Vec::new();

    for &(name, version) in LOCKFILE_CRATES {
        let bom_ref = format!("pkg:cargo/{name}@{version}");
        components.push(json!({
            "type": "library",
            "bom-ref": bom_ref,
            "name": name,
            "version": version,
            "purl": bom_ref,
        }));
        if name.starts_with("flapguard-") {
            app_depends_on.push(bom_ref.clone());
        }
        match name {
            "fips204" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-ml-dsa-65"],
            })),
            "ed25519-dalek" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-ed25519"],
            })),
            "aes-gcm" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-aes-256-gcm"],
            })),
            "sha2" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-sha256"],
            })),
            _ => {}
        }
    }

    let crypto_assets = vec![
        json!({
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
        }),
        json!({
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
        }),
        json!({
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
        }),
        json!({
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
        }),
        json!({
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
        }),
        json!({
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
        }),
        json!({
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
        }),
    ];
    components.extend(crypto_assets);

    app_depends_on.extend([
        "crypto-algo-ml-dsa-65".to_owned(),
        "crypto-algo-ed25519".to_owned(),
        "crypto-algo-aes-256-gcm".to_owned(),
        "crypto-algo-sha256".to_owned(),
        "crypto-algo-ml-kem-768".to_owned(),
        "crypto-key-audit-ed25519-pub".to_owned(),
        "crypto-key-audit-mldsa65-pub".to_owned(),
    ]);

    let mut dependencies = vec![json!({
        "ref": "app-flapguard-v3",
        "dependsOn": app_depends_on,
    })];
    dependencies.extend(crypto_providers);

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
                    { "name": "flapguard:lockfile_crates_count", "value": LOCKFILE_CRATES.len().to_string() },
                    { "name": "flapguard:pqc_policy", "value": "Dual-signed Ed25519 + NIST FIPS 204 ML-DSA-65 + AES-256-GCM sealed keystore (NIST IR 8547 & CERT-In v2.0 Table 9 aligned)" }
                ]
            }
        },
        "components": components,
        "dependencies": dependencies,
        "compositions": [
            {
                "aggregate": "complete",
                "assemblies": ["app-flapguard-v3"]
            }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyclonedx_1_7_cbom_embeds_full_cargo_lock_and_pqc_crypto_assets() {
        let bom = generate_cyclonedx_1_7_cbom(&CbomContext {
            app_version: "3.0.0-alpha.1".to_owned(),
            inference_model_id: "ort-multimodal-fp32:d21c121dc77c".to_owned(),
            ed25519_public_key_hex: "aa11bb22".to_owned(),
            ml_dsa_65_public_key_sha256: "cc33dd44".to_owned(),
        });
        assert_eq!(bom["bomFormat"], "CycloneDX");
        assert_eq!(bom["specVersion"], "1.7");
        assert_eq!(bom["compositions"][0]["aggregate"], "complete");

        let components = bom["components"].as_array().expect("components");
        assert!(
            components.len() >= 200,
            "Expected complete workspace Cargo.lock SBOM (>= 200 components), got {}",
            components.len()
        );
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
