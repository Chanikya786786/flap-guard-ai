use serde_json::{Value, json};

pub const CYCLONEDX_SPEC_VERSION: &str = "1.7";

include!(concat!(env!("OUT_DIR"), "/lockfile_inventory.rs"));

#[derive(Debug, Clone)]
pub struct CbomContext {
    pub app_version: String,
    pub inference_model_id: String,
    pub ed25519_public_key_hex: String,
    pub ml_dsa_87_public_key_sha512: String,
}

/// Generates an OWASP CycloneDX 1.7 (ECMA-424 2nd Edition) unified SBOM + CBOM
/// embedding the complete build-time `Cargo.lock` crate inventory alongside CNSA 2.0
/// Level 5 post-quantum cryptography (`ML-DSA-87`, `ML-KEM-1024`, `SHA-512`, `AES-256-GCM`,
/// `Argon2id` RFC 9106 KDF, `Ed25519`) and `complete` composition declarations.
pub fn generate_cyclonedx_1_7_cbom(ctx: &CbomContext) -> Value {
    let mut components: Vec<Value> = Vec::with_capacity(LOCKFILE_CRATES.len() + 14);
    let mut app_depends_on: Vec<String> = Vec::with_capacity(LOCKFILE_CRATES.len() + 8);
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
                "provides": ["crypto-algo-ml-dsa-87"],
            })),
            "ed25519-dalek" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-ed25519"],
            })),
            "aes-gcm" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-aes-256-gcm"],
            })),
            "argon2" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-argon2id"],
            })),
            "sha2" => crypto_providers.push(json!({
                "ref": bom_ref,
                "provides": ["crypto-algo-sha512"],
            })),
            _ => {}
        }
    }

    let crypto_assets = vec![
        json!({
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-ml-dsa-87",
            "name": "ML-DSA-87",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "signature",
                    "algorithmFamily": "ML-DSA",
                    "parameterSetIdentifier": "87",
                    "executionEnvironment": "software-plain-ram",
                    "implementationPlatform": "x86_64",
                    "cryptoFunctions": ["keygen", "sign", "verify"],
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 5
                },
                "oid": "2.16.840.1.101.3.4.3.19"
            }
        }),
        json!({
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-ml-kem-1024",
            "name": "ML-KEM-1024",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "kem",
                    "algorithmFamily": "ML-KEM",
                    "parameterSetIdentifier": "1024",
                    "cryptoFunctions": ["encapsulate", "decapsulate"],
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 5
                },
                "oid": "2.16.840.1.101.3.4.4.3"
            }
        }),
        json!({
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-sha512",
            "name": "SHA-512",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "hash",
                    "algorithmFamily": "SHA-2",
                    "parameterSetIdentifier": "512",
                    "cryptoFunctions": ["digest"],
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 3
                },
                "oid": "2.16.840.1.101.3.4.2.3"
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
            "bom-ref": "crypto-algo-argon2id",
            "name": "Argon2id",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "kdf",
                    "algorithmFamily": "Argon2",
                    "parameterSetIdentifier": "argon2id-v19-m65536-t3-p1",
                    "cryptoFunctions": ["keyderive"],
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 1
                }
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
            "bom-ref": "crypto-key-audit-mldsa87-pub",
            "name": "Audit Ledger ML-DSA-87 Verification Key (SHA-512 Fingerprint)",
            "cryptoProperties": {
                "assetType": "related-crypto-material",
                "relatedCryptoMaterialProperties": {
                    "type": "public-key",
                    "id": ctx.ml_dsa_87_public_key_sha512,
                    "state": "active",
                    "size": 20736,
                    "algorithmRef": "crypto-algo-ml-dsa-87"
                }
            }
        }),
    ];
    components.extend(crypto_assets);

    app_depends_on.extend([
        "crypto-algo-ml-dsa-87".to_owned(),
        "crypto-algo-ml-kem-1024".to_owned(),
        "crypto-algo-sha512".to_owned(),
        "crypto-algo-aes-256-gcm".to_owned(),
        "crypto-algo-argon2id".to_owned(),
        "crypto-algo-ed25519".to_owned(),
        "crypto-key-audit-ed25519-pub".to_owned(),
        "crypto-key-audit-mldsa87-pub".to_owned(),
    ]);

    let mut dependencies = vec![json!({
        "ref": "app-flapguard-v3",
        "dependsOn": app_depends_on,
    })];
    dependencies.extend(crypto_providers);

    json!({
        "$schema": "https://cyclonedx.org/schema/bom-1.7.schema.json",
        "bomFormat": "CycloneDX",
        "specVersion": CYCLONEDX_SPEC_VERSION,
        "serialNumber": "urn:uuid:f1a960a3-3004-4c5a-9b07-000000000007",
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
                    { "name": "flapguard:pqc_policy", "value": "CNSA 2.0 Level 5: Dual-signed Ed25519 + NIST FIPS 204 ML-DSA-87 + SHA-512 + AES-256-GCM + Argon2id RFC 9106 KDF + ML-KEM-1024 TLS" }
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
    fn cyclonedx_1_7_cbom_embeds_full_cargo_lock_and_cnsa2_level5_crypto_assets() {
        let bom = generate_cyclonedx_1_7_cbom(&CbomContext {
            app_version: "3.0.0-rc.4".to_owned(),
            inference_model_id: "ort-multimodal-fp32:d21c121dc77c".to_owned(),
            ed25519_public_key_hex: "aa11bb22".to_owned(),
            ml_dsa_87_public_key_sha512: "cc33dd44".to_owned(),
        });
        assert_eq!(bom["bomFormat"], "CycloneDX");
        assert_eq!(bom["specVersion"], "1.7");
        assert_eq!(bom["compositions"][0]["aggregate"], "complete");

        let components = bom["components"].as_array().expect("components");
        assert!(components.len() >= 200);

        let mldsa = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-algo-ml-dsa-87")
            .expect("ML-DSA-87 entry");
        assert_eq!(
            mldsa["cryptoProperties"]["algorithmProperties"]["nistQuantumSecurityLevel"],
            5
        );
        let mlkem = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-algo-ml-kem-1024")
            .expect("ML-KEM-1024 entry");
        assert_eq!(
            mlkem["cryptoProperties"]["algorithmProperties"]["nistQuantumSecurityLevel"],
            5
        );
        let sha512 = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-algo-sha512")
            .expect("SHA-512 entry");
        assert_eq!(
            sha512["cryptoProperties"]["algorithmProperties"]["classicalSecurityLevel"],
            256
        );
        assert!(
            components
                .iter()
                .any(|c| c["bom-ref"] == "crypto-algo-argon2id")
        );
        let pqc_key = components
            .iter()
            .find(|c| c["bom-ref"] == "crypto-key-audit-mldsa87-pub")
            .expect("ML-DSA-87 pub key");
        assert_eq!(
            pqc_key["cryptoProperties"]["relatedCryptoMaterialProperties"]["id"],
            "cc33dd44"
        );
    }
}
