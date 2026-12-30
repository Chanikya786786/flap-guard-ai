use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use aes_gcm::aead::{Aead, Nonce as AeadNonce, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use flapguard_audit::{AuditEntry, AuditKeyMaterial};
use hkdf::Hkdf;
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha512;
use zeroize::Zeroizing;

use crate::security::{KeystoreKek, derive_kek_argon2id};

const KEYSTORE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("keystore");

// Legacy loopback-dev plaintext tables (never written when a KEK / Argon2id passphrase is active)
const AUDIT_TABLE: TableDefinition<u64, &str> = TableDefinition::new("audit_entries");
const ALERTS_TABLE: TableDefinition<&str, u32> = TableDefinition::new("open_alerts");
const FHIR_TABLE: TableDefinition<&str, &str> = TableDefinition::new("fhir_bundles");
const IDEMPOTENCY_TABLE: TableDefinition<&str, &str> = TableDefinition::new("idempotency_keys");
const HISTORY_TABLE: TableDefinition<u64, &str> = TableDefinition::new("patient_history");

// Production AES-256-GCM + keyed HMAC-SHA-512 blind-index tables (zero plaintext PHI on disk)
const AUDIT_ENC_TABLE: TableDefinition<u64, &[u8]> = TableDefinition::new("audit_entries_aead");
const ALERTS_ENC_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("open_alerts_aead");
const FHIR_ENC_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("fhir_bundles_aead");
const IDEMPOTENCY_ENC_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("idempotency_keys_aead");
const HISTORY_ENC_TABLE: TableDefinition<u64, &[u8]> = TableDefinition::new("patient_history_aead");

const AUDIT_KEYS_LEGACY_KEY: &str = "audit_keys_v3_cnsa2_dev";
const AUDIT_KEYS_SEALED_KEY: &str = "audit_keys_v3_cnsa2_aead";
const ARGON2_SALT_KEY: &str = "audit_kek_argon2_salt_v1";
const DATA_KDF_SALT_KEY: &str = "redb_phi_hkdf_salt_v1";

const SEALED_MAGIC: &[u8; 8] = b"FGAEAD2\0";
const ROW_SEALED_MAGIC: &[u8; 8] = b"FGPHI01\0";
const KEYSTORE_AAD: &[u8] = b"flapguard-v3-cnsa2-keystore-v3";
const HKDF_INFO_DATA_AEAD: &[u8] = b"flapguard-v3-redb-phi-aead-aes256gcm-v1";
const HKDF_INFO_BLIND_KEY: &[u8] = b"flapguard-v3-redb-key-blind-index-hmac-sha512-v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdempotencyRecord {
    pub payload_sha512: String,
    pub status_code: u16,
    pub response_json: String,
    #[serde(default)]
    pub created_epoch_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PatientAssessmentRecord {
    pub audit_seq: u64,
    pub timestamp_epoch_ms: u64,
    pub patient_id: String,
    pub actor_id: String,
    pub hours_post_op: f64,
    pub flap_temp_c: Option<f64>,
    pub control_temp_c: Option<f64>,
    pub temp_delta_c: Option<f64>,
    pub tissue_spo2_pct: Option<f64>,
    pub doppler_flow_cms: Option<f64>,
    pub outcome: String,
    pub artifact_code: Option<String>,
    pub model_id: Option<String>,
    pub conformal_set: Vec<String>,
    pub ambiguous: bool,
    pub abstained_ood: bool,
    pub next_best_check: Option<String>,
    pub open_alerts_after: u32,
}

#[derive(Serialize, Deserialize)]
struct SealedAlertRow {
    patient_id: String,
    open_alerts: u32,
}

#[derive(Serialize, Deserialize)]
struct SealedFhirRow {
    patient_id: String,
    bundle: Value,
}

#[derive(Serialize, Deserialize)]
struct SealedIdempotencyRow {
    key: String,
    record: IdempotencyRecord,
}

/// All-or-nothing clinical mutation persisted in a single redb 5.0 ACID transaction.
#[derive(Debug, Clone, Copy, Default)]
pub struct AtomicClinicalCommit<'a> {
    pub audit_entry: Option<&'a AuditEntry>,
    pub open_alerts: Option<(&'a str, u32)>,
    pub fhir_bundle: Option<(&'a str, &'a Value)>,
    pub history_record: Option<&'a PatientAssessmentRecord>,
    pub idempotency: Option<(&'a str, &'a IdempotencyRecord)>,
    pub expired_idempotency_keys: &'a [String],
}

#[derive(Clone)]
struct PhiDataCipher {
    aead_key: Zeroizing<[u8; 32]>,
    blind_key: Zeroizing<[u8; 32]>,
}

impl PhiDataCipher {
    fn derive_from_kek(kek: &[u8; 32], hkdf_salt: &[u8; 32]) -> Result<Self, String> {
        let hk = Hkdf::<Sha512>::new(Some(hkdf_salt.as_slice()), kek.as_slice());
        let mut aead_key = Zeroizing::new([0_u8; 32]);
        let mut blind_key = Zeroizing::new([0_u8; 32]);
        hk.expand(HKDF_INFO_DATA_AEAD, &mut *aead_key)
            .map_err(|_| "HKDF-SHA-512 expand failed for PHI AEAD key".to_owned())?;
        hk.expand(HKDF_INFO_BLIND_KEY, &mut *blind_key)
            .map_err(|_| "HKDF-SHA-512 expand failed for blind index key".to_owned())?;
        Ok(Self {
            aead_key,
            blind_key,
        })
    }

    fn blind_index(&self, table_tag: &str, logical_key: &str) -> Result<[u8; 32], String> {
        let mut msg = Vec::with_capacity(table_tag.len() + 1 + logical_key.len());
        msg.extend_from_slice(table_tag.as_bytes());
        msg.push(b'|');
        msg.extend_from_slice(logical_key.as_bytes());
        // RFC 5869 HKDF-Extract(salt=key, IKM=msg) is HMAC-SHA-512(key, msg).
        let (prk, _) = Hkdf::<Sha512>::extract(Some(self.blind_key.as_slice()), &msg);
        let prefix = prk
            .get(..32)
            .ok_or_else(|| "HKDF-SHA-512 blind index prefix too short".to_owned())?;
        <[u8; 32]>::try_from(prefix).map_err(|_| "Blind index conversion failed".to_owned())
    }

    fn build_row_aad(table_tag: &str, storage_key_bytes: &[u8]) -> Vec<u8> {
        let mut aad = Vec::with_capacity(24 + table_tag.len() + 1 + storage_key_bytes.len());
        aad.extend_from_slice(b"flapguard-v3-phi-row-v1|");
        aad.extend_from_slice(table_tag.as_bytes());
        aad.push(b'|');
        aad.extend_from_slice(storage_key_bytes);
        aad
    }

    fn seal_json<T: Serialize>(
        &self,
        table_tag: &str,
        storage_key_bytes: &[u8],
        value: &T,
    ) -> Result<Vec<u8>, String> {
        let plaintext = Zeroizing::new(
            serde_json::to_vec(value)
                .map_err(|e| format!("PHI serialize failed for '{table_tag}': {e}"))?,
        );
        let cipher = Aes256Gcm::new_from_slice(self.aead_key.as_slice())
            .map_err(|_| "Invalid PHI AES-256-GCM key length".to_owned())?;
        let mut nonce_bytes = [0_u8; 12];
        getrandom::fill(&mut nonce_bytes)
            .map_err(|_| "OS CSPRNG nonce generation failed for PHI row".to_owned())?;
        let nonce = AeadNonce::<Aes256Gcm>::from(nonce_bytes);
        let aad = Self::build_row_aad(table_tag, storage_key_bytes);
        let ciphertext = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_slice(),
                    aad: &aad,
                },
            )
            .map_err(|_| format!("AES-256-GCM row encryption failed for '{table_tag}'"))?;

        let mut out =
            Vec::with_capacity(ROW_SEALED_MAGIC.len() + nonce_bytes.len() + ciphertext.len());
        out.extend_from_slice(ROW_SEALED_MAGIC);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    fn unseal_json<T: for<'de> Deserialize<'de>>(
        &self,
        table_tag: &str,
        storage_key_bytes: &[u8],
        blob: &[u8],
    ) -> Result<T, String> {
        if blob.len() < ROW_SEALED_MAGIC.len() + 12 + 16 {
            return Err(format!(
                "Truncated encrypted PHI row in table '{table_tag}'"
            ));
        }
        let magic = blob
            .get(..8)
            .ok_or_else(|| format!("Missing PHI row magic in '{table_tag}'"))?;
        if magic != ROW_SEALED_MAGIC {
            return Err(format!(
                "Invalid encrypted PHI row header in table '{table_tag}'"
            ));
        }
        let nonce_slice = blob
            .get(8..20)
            .ok_or_else(|| format!("Missing PHI row nonce in '{table_tag}'"))?;
        let nonce_arr: [u8; 12] = nonce_slice
            .try_into()
            .map_err(|_| format!("Invalid PHI row nonce length in '{table_tag}'"))?;
        let ct = blob
            .get(20..)
            .ok_or_else(|| format!("Missing PHI row ciphertext in '{table_tag}'"))?;

        let nonce = AeadNonce::<Aes256Gcm>::from(nonce_arr);
        let cipher = Aes256Gcm::new_from_slice(self.aead_key.as_slice())
            .map_err(|_| "Invalid PHI AES-256-GCM key length".to_owned())?;
        let aad = Self::build_row_aad(table_tag, storage_key_bytes);
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(&nonce, Payload { msg: ct, aad: &aad })
                .map_err(|_| {
                    format!(
                        "AES-256-GCM PHI row authentication failed in '{table_tag}' (tamper, row swap, or wrong key)"
                    )
                })?,
        );
        serde_json::from_slice(plaintext.as_slice())
            .map_err(|e| format!("Corrupted decrypted PHI JSON in '{table_tag}': {e}"))
    }
}

fn seal_key_material(keys: &AuditKeyMaterial, kek: &[u8; 32]) -> Result<Vec<u8>, String> {
    let plaintext = Zeroizing::new(
        serde_json::to_vec(keys).map_err(|e| format!("Key serialization failed: {e}"))?,
    );
    let cipher =
        Aes256Gcm::new_from_slice(kek).map_err(|_| "Invalid AES-256-GCM KEK length".to_owned())?;
    let mut nonce_bytes = [0_u8; 12];
    getrandom::fill(&mut nonce_bytes)
        .map_err(|_| "OS CSPRNG nonce generation failed".to_owned())?;
    let nonce = AeadNonce::<Aes256Gcm>::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext.as_slice(),
                aad: KEYSTORE_AAD,
            },
        )
        .map_err(|_| "AES-256-GCM keystore encryption failed".to_owned())?;

    let mut out = Vec::with_capacity(SEALED_MAGIC.len() + nonce_bytes.len() + ciphertext.len());
    out.extend_from_slice(SEALED_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn unseal_key_material(blob: &[u8], kek: &[u8; 32]) -> Result<AuditKeyMaterial, String> {
    if blob.len() < SEALED_MAGIC.len() + 12 + 16 {
        return Err("Corrupted sealed keystore envelope header".to_owned());
    }
    let magic = blob
        .get(..8)
        .ok_or_else(|| "Missing sealed keystore header".to_owned())?;
    if magic != SEALED_MAGIC {
        return Err("Corrupted sealed keystore envelope header".to_owned());
    }
    let nonce_slice = blob
        .get(8..20)
        .ok_or_else(|| "Missing sealed keystore nonce".to_owned())?;
    let nonce_arr: [u8; 12] = nonce_slice
        .try_into()
        .map_err(|_| "Invalid sealed keystore nonce length".to_owned())?;
    let ct = blob
        .get(20..)
        .ok_or_else(|| "Missing sealed keystore ciphertext".to_owned())?;

    let nonce = AeadNonce::<Aes256Gcm>::from(nonce_arr);
    let cipher =
        Aes256Gcm::new_from_slice(kek).map_err(|_| "Invalid AES-256-GCM KEK length".to_owned())?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: ct,
                    aad: KEYSTORE_AAD,
                },
            )
            .map_err(|_| {
                "AES-256-GCM keystore decryption failed (wrong FLAPGUARD_KEY_KEK_HEX or tampered DB)"
                    .to_owned()
            })?,
    );
    serde_json::from_slice(plaintext.as_slice())
        .map_err(|e| format!("Corrupted decrypted keystore JSON: {e}"))
}

type ResolvedKek = (Option<Zeroizing<[u8; 32]>>, Option<[u8; 16]>);

fn resolve_effective_kek(
    kek: &KeystoreKek,
    stored_salt: Option<&[u8]>,
) -> Result<ResolvedKek, String> {
    match kek {
        KeystoreKek::DevLoopbackPlaintext => Ok((None, None)),
        KeystoreKek::SealedAes256Gcm(k) => Ok((Some(k.clone()), None)),
        KeystoreKek::PassphraseArgon2id(pass) => {
            if let Some(raw_salt) = stored_salt {
                let salt: [u8; 16] = raw_salt
                    .try_into()
                    .map_err(|_| "Corrupted Argon2id keystore salt length".to_owned())?;
                Ok((Some(derive_kek_argon2id(pass, &salt)?), None))
            } else {
                let mut new_salt = [0_u8; 16];
                getrandom::fill(&mut new_salt)
                    .map_err(|_| "OS CSPRNG Argon2id salt generation failed".to_owned())?;
                Ok((Some(derive_kek_argon2id(pass, &new_salt)?), Some(new_salt)))
            }
        }
    }
}

pub struct ClinicalStore {
    db: Database,
    phi_cipher: Mutex<Option<PhiDataCipher>>,
}

impl ClinicalStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating DB directory {}: {e}", parent.display()))?;
        }

        let db = Database::create(p).map_err(|e| format!("redb open failed: {e}"))?;
        let write_txn = db
            .begin_write()
            .map_err(|e| format!("redb init write_txn failed: {e}"))?;
        {
            let _ = write_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| format!("redb init keystore table failed: {e}"))?;
            let _ = write_txn
                .open_table(AUDIT_TABLE)
                .map_err(|e| format!("redb init audit table failed: {e}"))?;
            let _ = write_txn
                .open_table(ALERTS_TABLE)
                .map_err(|e| format!("redb init alerts table failed: {e}"))?;
            let _ = write_txn
                .open_table(FHIR_TABLE)
                .map_err(|e| format!("redb init fhir table failed: {e}"))?;
            let _ = write_txn
                .open_table(IDEMPOTENCY_TABLE)
                .map_err(|e| format!("redb init idempotency table failed: {e}"))?;
            let _ = write_txn
                .open_table(HISTORY_TABLE)
                .map_err(|e| format!("redb init history table failed: {e}"))?;
            let _ = write_txn
                .open_table(AUDIT_ENC_TABLE)
                .map_err(|e| format!("redb init encrypted audit table failed: {e}"))?;
            let _ = write_txn
                .open_table(ALERTS_ENC_TABLE)
                .map_err(|e| format!("redb init encrypted alerts table failed: {e}"))?;
            let _ = write_txn
                .open_table(FHIR_ENC_TABLE)
                .map_err(|e| format!("redb init encrypted fhir table failed: {e}"))?;
            let _ = write_txn
                .open_table(IDEMPOTENCY_ENC_TABLE)
                .map_err(|e| format!("redb init encrypted idempotency table failed: {e}"))?;
            let _ = write_txn
                .open_table(HISTORY_ENC_TABLE)
                .map_err(|e| format!("redb init encrypted history table failed: {e}"))?;
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb init commit failed: {e}"))?;

        Ok(Self {
            db,
            phi_cipher: Mutex::new(None),
        })
    }

    pub fn phi_encryption_active(&self) -> bool {
        self.phi_cipher.lock().is_ok_and(|g| g.is_some())
    }

    pub fn phi_encryption_mode(&self) -> &'static str {
        if self.phi_encryption_active() {
            "hkdf-sha512-aes-256-gcm-aead-blind-index"
        } else {
            "disabled-loopback-dev-only"
        }
    }

    fn current_cipher(&self) -> Result<Option<PhiDataCipher>, String> {
        self.phi_cipher
            .lock()
            .map(|g| g.clone())
            .map_err(|_| "ClinicalStore PHI cipher lock poisoned".to_owned())
    }

    fn set_cipher(&self, cipher: Option<PhiDataCipher>) -> Result<(), String> {
        let mut guard = self
            .phi_cipher
            .lock()
            .map_err(|_| "ClinicalStore PHI cipher lock poisoned".to_owned())?;
        *guard = cipher;
        Ok(())
    }

    fn has_any_encrypted_phi_rows(&self) -> Result<bool, String> {
        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read encrypted check failed: {e}"))?;
        let audit_len = read_txn
            .open_table(AUDIT_ENC_TABLE)
            .map_err(|e| format!("redb open audit_enc failed: {e}"))?
            .len()
            .map_err(|e| format!("redb len audit_enc failed: {e}"))?;
        let alerts_len = read_txn
            .open_table(ALERTS_ENC_TABLE)
            .map_err(|e| format!("redb open alerts_enc failed: {e}"))?
            .len()
            .map_err(|e| format!("redb len alerts_enc failed: {e}"))?;
        let fhir_len = read_txn
            .open_table(FHIR_ENC_TABLE)
            .map_err(|e| format!("redb open fhir_enc failed: {e}"))?
            .len()
            .map_err(|e| format!("redb len fhir_enc failed: {e}"))?;
        let idemp_len = read_txn
            .open_table(IDEMPOTENCY_ENC_TABLE)
            .map_err(|e| format!("redb open idemp_enc failed: {e}"))?
            .len()
            .map_err(|e| format!("redb len idemp_enc failed: {e}"))?;
        let hist_len = read_txn
            .open_table(HISTORY_ENC_TABLE)
            .map_err(|e| format!("redb open hist_enc failed: {e}"))?
            .len()
            .map_err(|e| format!("redb len hist_enc failed: {e}"))?;
        Ok(audit_len > 0 || alerts_len > 0 || fhir_len > 0 || idemp_len > 0 || hist_len > 0)
    }

    fn activate_phi_encryption(&self, kek_bytes: &[u8; 32]) -> Result<(), String> {
        let stored_data_salt = {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read data salt failed: {e}"))?;
            let table = read_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| format!("redb open keystore for data salt failed: {e}"))?;
            table
                .get(DATA_KDF_SALT_KEY)
                .map_err(|e| format!("redb get data salt failed: {e}"))?
                .map(|g| g.value().to_vec())
        };

        let (data_salt, salt_is_new) = if let Some(raw) = stored_data_salt {
            let arr: [u8; 32] = raw
                .try_into()
                .map_err(|_| "Corrupted PHI HKDF salt length in keystore".to_owned())?;
            (arr, false)
        } else {
            let mut arr = [0_u8; 32];
            getrandom::fill(&mut arr)
                .map_err(|_| "OS CSPRNG PHI HKDF salt generation failed".to_owned())?;
            (arr, true)
        };

        let cipher = PhiDataCipher::derive_from_kek(kek_bytes, &data_salt)?;

        // Check if any legacy plaintext clinical rows exist and migrate + purge them atomically.
        let (plain_audit, plain_alerts, plain_fhir, plain_idemp, plain_hist) = {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read legacy tables failed: {e}"))?;

            let mut audits = Vec::new();
            let t_audit = read_txn
                .open_table(AUDIT_TABLE)
                .map_err(|e| format!("redb open legacy audit failed: {e}"))?;
            for item in t_audit
                .iter()
                .map_err(|e| format!("redb iter legacy audit failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb row legacy audit failed: {e}"))?;
                let parsed: AuditEntry = serde_json::from_str(v.value())
                    .map_err(|e| format!("Corrupted legacy audit JSON during migration: {e}"))?;
                audits.push((k.value(), parsed));
            }

            let mut alerts = Vec::new();
            let t_alerts = read_txn
                .open_table(ALERTS_TABLE)
                .map_err(|e| format!("redb open legacy alerts failed: {e}"))?;
            for item in t_alerts
                .iter()
                .map_err(|e| format!("redb iter legacy alerts failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb row legacy alerts failed: {e}"))?;
                alerts.push((k.value().to_owned(), v.value()));
            }

            let mut fhirs = Vec::new();
            let t_fhir = read_txn
                .open_table(FHIR_TABLE)
                .map_err(|e| format!("redb open legacy fhir failed: {e}"))?;
            for item in t_fhir
                .iter()
                .map_err(|e| format!("redb iter legacy fhir failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb row legacy fhir failed: {e}"))?;
                let parsed: Value = serde_json::from_str(v.value())
                    .map_err(|e| format!("Corrupted legacy FHIR JSON during migration: {e}"))?;
                fhirs.push((k.value().to_owned(), parsed));
            }

            let mut idemps = Vec::new();
            let t_idemp = read_txn
                .open_table(IDEMPOTENCY_TABLE)
                .map_err(|e| format!("redb open legacy idemp failed: {e}"))?;
            for item in t_idemp
                .iter()
                .map_err(|e| format!("redb iter legacy idemp failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb row legacy idemp failed: {e}"))?;
                let parsed: IdempotencyRecord = serde_json::from_str(v.value())
                    .map_err(|e| format!("Corrupted legacy idemp JSON during migration: {e}"))?;
                idemps.push((k.value().to_owned(), parsed));
            }

            let mut hists = Vec::new();
            let t_hist = read_txn
                .open_table(HISTORY_TABLE)
                .map_err(|e| format!("redb open legacy hist failed: {e}"))?;
            for item in t_hist
                .iter()
                .map_err(|e| format!("redb iter legacy hist failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb row legacy hist failed: {e}"))?;
                let parsed: PatientAssessmentRecord = serde_json::from_str(v.value())
                    .map_err(|e| format!("Corrupted legacy history JSON during migration: {e}"))?;
                hists.push((k.value(), parsed));
            }

            (audits, alerts, fhirs, idemps, hists)
        };

        let needs_migration = !plain_audit.is_empty()
            || !plain_alerts.is_empty()
            || !plain_fhir.is_empty()
            || !plain_idemp.is_empty()
            || !plain_hist.is_empty();

        if salt_is_new || needs_migration {
            let write_txn = self
                .db
                .begin_write()
                .map_err(|e| format!("redb begin PHI encryption init txn failed: {e}"))?;
            {
                if salt_is_new {
                    let mut ks = write_txn
                        .open_table(KEYSTORE_TABLE)
                        .map_err(|e| format!("redb open keystore write data salt failed: {e}"))?;
                    ks.insert(DATA_KDF_SALT_KEY, data_salt.as_slice())
                        .map_err(|e| format!("redb insert data salt failed: {e}"))?;
                }
                if needs_migration {
                    {
                        let mut enc = write_txn
                            .open_table(AUDIT_ENC_TABLE)
                            .map_err(|e| format!("redb open audit_enc migrate failed: {e}"))?;
                        let mut old = write_txn
                            .open_table(AUDIT_TABLE)
                            .map_err(|e| format!("redb open audit purge failed: {e}"))?;
                        for (seq, entry) in &plain_audit {
                            let ct =
                                cipher.seal_json("audit_entries", &seq.to_be_bytes(), entry)?;
                            enc.insert(*seq, ct.as_slice()).map_err(|e| {
                                format!("redb insert audit_enc migrate failed: {e}")
                            })?;
                            let _ = old
                                .remove(*seq)
                                .map_err(|e| format!("redb remove legacy audit failed: {e}"))?;
                        }
                    }
                    {
                        let mut enc = write_txn
                            .open_table(ALERTS_ENC_TABLE)
                            .map_err(|e| format!("redb open alerts_enc migrate failed: {e}"))?;
                        let mut old = write_txn
                            .open_table(ALERTS_TABLE)
                            .map_err(|e| format!("redb open alerts purge failed: {e}"))?;
                        for (pid, count) in &plain_alerts {
                            let idx = cipher.blind_index("open_alerts", pid)?;
                            let row = SealedAlertRow {
                                patient_id: pid.clone(),
                                open_alerts: *count,
                            };
                            let ct = cipher.seal_json("open_alerts", &idx, &row)?;
                            enc.insert(idx.as_slice(), ct.as_slice()).map_err(|e| {
                                format!("redb insert alerts_enc migrate failed: {e}")
                            })?;
                            let _ = old
                                .remove(pid.as_str())
                                .map_err(|e| format!("redb remove legacy alert failed: {e}"))?;
                        }
                    }
                    {
                        let mut enc = write_txn
                            .open_table(FHIR_ENC_TABLE)
                            .map_err(|e| format!("redb open fhir_enc migrate failed: {e}"))?;
                        let mut old = write_txn
                            .open_table(FHIR_TABLE)
                            .map_err(|e| format!("redb open fhir purge failed: {e}"))?;
                        for (pid, bundle) in &plain_fhir {
                            let idx = cipher.blind_index("fhir_bundles", pid)?;
                            let row = SealedFhirRow {
                                patient_id: pid.clone(),
                                bundle: bundle.clone(),
                            };
                            let ct = cipher.seal_json("fhir_bundles", &idx, &row)?;
                            enc.insert(idx.as_slice(), ct.as_slice())
                                .map_err(|e| format!("redb insert fhir_enc migrate failed: {e}"))?;
                            let _ = old
                                .remove(pid.as_str())
                                .map_err(|e| format!("redb remove legacy fhir failed: {e}"))?;
                        }
                    }
                    {
                        let mut enc = write_txn
                            .open_table(IDEMPOTENCY_ENC_TABLE)
                            .map_err(|e| format!("redb open idemp_enc migrate failed: {e}"))?;
                        let mut old = write_txn
                            .open_table(IDEMPOTENCY_TABLE)
                            .map_err(|e| format!("redb open idemp purge failed: {e}"))?;
                        for (k, rec) in &plain_idemp {
                            let idx = cipher.blind_index("idempotency_keys", k)?;
                            let row = SealedIdempotencyRow {
                                key: k.clone(),
                                record: rec.clone(),
                            };
                            let ct = cipher.seal_json("idempotency_keys", &idx, &row)?;
                            enc.insert(idx.as_slice(), ct.as_slice()).map_err(|e| {
                                format!("redb insert idemp_enc migrate failed: {e}")
                            })?;
                            let _ = old
                                .remove(k.as_str())
                                .map_err(|e| format!("redb remove legacy idemp failed: {e}"))?;
                        }
                    }
                    {
                        let mut enc = write_txn
                            .open_table(HISTORY_ENC_TABLE)
                            .map_err(|e| format!("redb open hist_enc migrate failed: {e}"))?;
                        let mut old = write_txn
                            .open_table(HISTORY_TABLE)
                            .map_err(|e| format!("redb open hist purge failed: {e}"))?;
                        for (seq, rec) in &plain_hist {
                            let ct =
                                cipher.seal_json("patient_history", &seq.to_be_bytes(), rec)?;
                            enc.insert(*seq, ct.as_slice())
                                .map_err(|e| format!("redb insert hist_enc migrate failed: {e}"))?;
                            let _ = old
                                .remove(*seq)
                                .map_err(|e| format!("redb remove legacy hist failed: {e}"))?;
                        }
                    }
                }
            }
            write_txn
                .commit()
                .map_err(|e| format!("redb commit PHI encryption init failed: {e}"))?;
        }

        self.set_cipher(Some(cipher))
    }

    /// Commits audit entry, open alert count, FHIR R4 bundle, longitudinal patient history,
    /// idempotency record, and expired key pruning in ONE atomic B+tree transaction.
    /// When a KEK/passphrase is configured, all keys and values are encrypted with AES-256-GCM
    /// and keyed HMAC-SHA-512 blind indexes before writing to disk.
    pub fn commit_atomic(&self, batch: AtomicClinicalCommit<'_>) -> Result<(), String> {
        if let Some(cipher) = self.current_cipher()? {
            let audit_ct = batch
                .audit_entry
                .map(|e| cipher.seal_json("audit_entries", &e.seq.to_be_bytes(), e))
                .transpose()?;
            let alert_sealed = batch
                .open_alerts
                .map(|(pid, count)| {
                    let idx = cipher.blind_index("open_alerts", pid)?;
                    let row = SealedAlertRow {
                        patient_id: pid.to_owned(),
                        open_alerts: count,
                    };
                    let ct = cipher.seal_json("open_alerts", &idx, &row)?;
                    Ok::<([u8; 32], Vec<u8>), String>((idx, ct))
                })
                .transpose()?;
            let fhir_sealed = batch
                .fhir_bundle
                .map(|(pid, b)| {
                    let idx = cipher.blind_index("fhir_bundles", pid)?;
                    let row = SealedFhirRow {
                        patient_id: pid.to_owned(),
                        bundle: b.clone(),
                    };
                    let ct = cipher.seal_json("fhir_bundles", &idx, &row)?;
                    Ok::<([u8; 32], Vec<u8>), String>((idx, ct))
                })
                .transpose()?;
            let hist_ct = batch
                .history_record
                .map(|h| cipher.seal_json("patient_history", &h.audit_seq.to_be_bytes(), h))
                .transpose()?;
            let idemp_sealed = batch
                .idempotency
                .map(|(k, r)| {
                    let idx = cipher.blind_index("idempotency_keys", k)?;
                    let row = SealedIdempotencyRow {
                        key: k.to_owned(),
                        record: r.clone(),
                    };
                    let ct = cipher.seal_json("idempotency_keys", &idx, &row)?;
                    Ok::<([u8; 32], Vec<u8>), String>((idx, ct))
                })
                .transpose()?;
            let mut expired_indices = Vec::with_capacity(batch.expired_idempotency_keys.len());
            for expired in batch.expired_idempotency_keys {
                expired_indices.push(cipher.blind_index("idempotency_keys", expired)?);
            }

            let write_txn = self
                .db
                .begin_write()
                .map_err(|e| format!("redb encrypted atomic begin_write failed: {e}"))?;
            {
                if let (Some(entry), Some(ct)) = (batch.audit_entry, audit_ct.as_deref()) {
                    let mut table = write_txn
                        .open_table(AUDIT_ENC_TABLE)
                        .map_err(|e| format!("redb open audit_enc write failed: {e}"))?;
                    table
                        .insert(entry.seq, ct)
                        .map_err(|e| format!("redb insert audit_enc failed: {e}"))?;
                }
                if let Some((idx, ct)) = alert_sealed.as_ref() {
                    let mut table = write_txn
                        .open_table(ALERTS_ENC_TABLE)
                        .map_err(|e| format!("redb open alerts_enc write failed: {e}"))?;
                    table
                        .insert(idx.as_slice(), ct.as_slice())
                        .map_err(|e| format!("redb insert alerts_enc failed: {e}"))?;
                }
                if let Some((idx, ct)) = fhir_sealed.as_ref() {
                    let mut table = write_txn
                        .open_table(FHIR_ENC_TABLE)
                        .map_err(|e| format!("redb open fhir_enc write failed: {e}"))?;
                    table
                        .insert(idx.as_slice(), ct.as_slice())
                        .map_err(|e| format!("redb insert fhir_enc failed: {e}"))?;
                }
                if let (Some(hist), Some(ct)) = (batch.history_record, hist_ct.as_deref()) {
                    let mut table = write_txn
                        .open_table(HISTORY_ENC_TABLE)
                        .map_err(|e| format!("redb open history_enc write failed: {e}"))?;
                    table
                        .insert(hist.audit_seq, ct)
                        .map_err(|e| format!("redb insert history_enc failed: {e}"))?;
                }
                if idemp_sealed.is_some() || !expired_indices.is_empty() {
                    let mut table = write_txn
                        .open_table(IDEMPOTENCY_ENC_TABLE)
                        .map_err(|e| format!("redb open idempotency_enc write failed: {e}"))?;
                    for exp_idx in &expired_indices {
                        let _ = table
                            .remove(exp_idx.as_slice())
                            .map_err(|e| format!("redb prune idempotency_enc failed: {e}"))?;
                    }
                    if let Some((idx, ct)) = idemp_sealed.as_ref() {
                        table
                            .insert(idx.as_slice(), ct.as_slice())
                            .map_err(|e| format!("redb insert idempotency_enc failed: {e}"))?;
                    }
                }
            }
            write_txn
                .commit()
                .map_err(|e| format!("redb encrypted atomic commit failed: {e}"))?;
            return Ok(());
        }

        // Loopback local-dev plaintext path
        let audit_json = batch
            .audit_entry
            .map(|e| {
                serde_json::to_string(e).map_err(|err| format!("Audit serialize failed: {err}"))
            })
            .transpose()?;
        let fhir_json = batch
            .fhir_bundle
            .map(|(_, b)| {
                serde_json::to_string(b).map_err(|err| format!("FHIR serialize failed: {err}"))
            })
            .transpose()?;
        let hist_json = batch
            .history_record
            .map(|h| {
                serde_json::to_string(h).map_err(|err| format!("History serialize failed: {err}"))
            })
            .transpose()?;
        let idemp_json = batch
            .idempotency
            .map(|(_, r)| {
                serde_json::to_string(r)
                    .map_err(|err| format!("Idempotency serialize failed: {err}"))
            })
            .transpose()?;

        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb atomic begin_write failed: {e}"))?;
        {
            if let (Some(entry), Some(encoded)) = (batch.audit_entry, audit_json.as_deref()) {
                let mut table = write_txn
                    .open_table(AUDIT_TABLE)
                    .map_err(|e| format!("redb open audit write failed: {e}"))?;
                table
                    .insert(entry.seq, encoded)
                    .map_err(|e| format!("redb insert audit failed: {e}"))?;
            }
            if let Some((patient_id, count)) = batch.open_alerts {
                let mut table = write_txn
                    .open_table(ALERTS_TABLE)
                    .map_err(|e| format!("redb open alerts write failed: {e}"))?;
                table
                    .insert(patient_id, count)
                    .map_err(|e| format!("redb insert alerts failed: {e}"))?;
            }
            if let (Some((patient_id, _)), Some(encoded)) =
                (batch.fhir_bundle, fhir_json.as_deref())
            {
                let mut table = write_txn
                    .open_table(FHIR_TABLE)
                    .map_err(|e| format!("redb open fhir write failed: {e}"))?;
                table
                    .insert(patient_id, encoded)
                    .map_err(|e| format!("redb insert fhir failed: {e}"))?;
            }
            if let (Some(hist), Some(encoded)) = (batch.history_record, hist_json.as_deref()) {
                let mut table = write_txn
                    .open_table(HISTORY_TABLE)
                    .map_err(|e| format!("redb open history write failed: {e}"))?;
                table
                    .insert(hist.audit_seq, encoded)
                    .map_err(|e| format!("redb insert history failed: {e}"))?;
            }
            if batch.idempotency.is_some() || !batch.expired_idempotency_keys.is_empty() {
                let mut table = write_txn
                    .open_table(IDEMPOTENCY_TABLE)
                    .map_err(|e| format!("redb open idempotency write failed: {e}"))?;
                for expired in batch.expired_idempotency_keys {
                    let _ = table
                        .remove(expired.as_str())
                        .map_err(|e| format!("redb prune idempotency failed: {e}"))?;
                }
                if let (Some((key, _)), Some(encoded)) = (batch.idempotency, idemp_json.as_deref())
                {
                    table
                        .insert(key, encoded)
                        .map_err(|e| format!("redb insert idempotency failed: {e}"))?;
                }
            }
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb atomic commit failed: {e}"))?;
        Ok(())
    }

    pub fn load_or_create_keys(&self, kek: &KeystoreKek) -> Result<AuditKeyMaterial, String> {
        let (sealed_opt, legacy_opt, salt_opt) = {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read keys failed: {e}"))?;
            let table = read_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| format!("redb open keystore failed: {e}"))?;
            let sealed = table
                .get(AUDIT_KEYS_SEALED_KEY)
                .map_err(|e| format!("redb get sealed keys failed: {e}"))?
                .map(|g| g.value().to_vec());
            let legacy = table
                .get(AUDIT_KEYS_LEGACY_KEY)
                .map_err(|e| format!("redb get legacy keys failed: {e}"))?
                .map(|g| g.value().to_vec());
            let salt = table
                .get(ARGON2_SALT_KEY)
                .map_err(|e| format!("redb get argon2 salt failed: {e}"))?
                .map(|g| g.value().to_vec());
            (sealed, legacy, salt)
        };

        if let Some(sealed_blob) = sealed_opt {
            let (maybe_key, _) = resolve_effective_kek(kek, salt_opt.as_deref())?;
            return match maybe_key {
                Some(key) => {
                    let keys = unseal_key_material(&sealed_blob, &key)?;
                    self.activate_phi_encryption(&key)?;
                    Ok(keys)
                }
                None => Err(
                    "Database keystore is AES-256-GCM sealed; set FLAPGUARD_KEY_KEK_HEX or FLAPGUARD_KEY_PASSPHRASE to open it."
                        .to_owned(),
                ),
            };
        }

        if let Some(legacy_raw) = legacy_opt {
            let legacy_zero = Zeroizing::new(legacy_raw);
            let keys: AuditKeyMaterial = serde_json::from_slice(legacy_zero.as_slice())
                .map_err(|e| format!("Corrupted legacy keystore JSON: {e}"))?;
            let (maybe_key, new_salt) = resolve_effective_kek(kek, salt_opt.as_deref())?;
            if let Some(kek_bytes) = maybe_key {
                let sealed = seal_key_material(&keys, &kek_bytes)?;
                let write_txn = self
                    .db
                    .begin_write()
                    .map_err(|e| format!("redb migrate keystore txn failed: {e}"))?;
                {
                    let mut table = write_txn
                        .open_table(KEYSTORE_TABLE)
                        .map_err(|e| format!("redb open keystore migrate failed: {e}"))?;
                    if let Some(s) = new_salt {
                        table
                            .insert(ARGON2_SALT_KEY, s.as_slice())
                            .map_err(|e| format!("redb insert argon2 salt failed: {e}"))?;
                    }
                    table
                        .insert(AUDIT_KEYS_SEALED_KEY, sealed.as_slice())
                        .map_err(|e| format!("redb insert sealed keys failed: {e}"))?;
                    let _ = table
                        .remove(AUDIT_KEYS_LEGACY_KEY)
                        .map_err(|e| format!("redb remove legacy keys failed: {e}"))?;
                }
                write_txn
                    .commit()
                    .map_err(|e| format!("redb commit keystore migration failed: {e}"))?;
                self.activate_phi_encryption(&kek_bytes)?;
            } else if self.has_any_encrypted_phi_rows()? {
                return Err(
                    "Database contains AES-256-GCM encrypted clinical PHI; set FLAPGUARD_KEY_KEK_HEX or FLAPGUARD_KEY_PASSPHRASE."
                        .to_owned(),
                );
            }
            return Ok(keys);
        }

        let keys = AuditKeyMaterial::generate()
            .map_err(|e| format!("PQC/Ed25519 keygen failed: {e:?}"))?;
        let (maybe_key, new_salt) = resolve_effective_kek(kek, salt_opt.as_deref())?;
        if maybe_key.is_none() && self.has_any_encrypted_phi_rows()? {
            return Err(
                "Database contains AES-256-GCM encrypted clinical PHI; set FLAPGUARD_KEY_KEK_HEX or FLAPGUARD_KEY_PASSPHRASE."
                    .to_owned(),
            );
        }
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write keys txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| format!("redb open keystore write failed: {e}"))?;
            match maybe_key.as_ref() {
                Some(kek_bytes) => {
                    if let Some(s) = new_salt {
                        table
                            .insert(ARGON2_SALT_KEY, s.as_slice())
                            .map_err(|e| format!("redb insert argon2 salt failed: {e}"))?;
                    }
                    let sealed = seal_key_material(&keys, kek_bytes)?;
                    table
                        .insert(AUDIT_KEYS_SEALED_KEY, sealed.as_slice())
                        .map_err(|e| format!("redb insert sealed keys failed: {e}"))?;
                }
                None => {
                    let encoded = Zeroizing::new(
                        serde_json::to_vec(&keys)
                            .map_err(|e| format!("Key serialization failed: {e}"))?,
                    );
                    table
                        .insert(AUDIT_KEYS_LEGACY_KEY, encoded.as_slice())
                        .map_err(|e| format!("redb insert dev keys failed: {e}"))?;
                }
            }
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb commit keys failed: {e}"))?;
        if let Some(kek_bytes) = maybe_key {
            self.activate_phi_encryption(&kek_bytes)?;
        }
        Ok(keys)
    }

    pub fn load_audit_entries(&self) -> Result<Vec<AuditEntry>, String> {
        if let Some(cipher) = self.current_cipher()? {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read encrypted audit failed: {e}"))?;
            let table = read_txn
                .open_table(AUDIT_ENC_TABLE)
                .map_err(|e| format!("redb open audit_enc table failed: {e}"))?;
            let mut entries = Vec::new();
            for item in table
                .iter()
                .map_err(|e| format!("redb audit_enc iter failed: {e}"))?
            {
                let (seq_guard, val) =
                    item.map_err(|e| format!("redb audit_enc row failed: {e}"))?;
                let seq = seq_guard.value();
                let entry: AuditEntry =
                    cipher.unseal_json("audit_entries", &seq.to_be_bytes(), val.value())?;
                if entry.seq != seq {
                    return Err(format!(
                        "Encrypted audit entry seq mismatch: key={seq}, body={}",
                        entry.seq
                    ));
                }
                entries.push(entry);
            }
            return Ok(entries);
        }

        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read audit failed: {e}"))?;
        let table = read_txn
            .open_table(AUDIT_TABLE)
            .map_err(|e| format!("redb open audit table failed: {e}"))?;
        let mut entries = Vec::new();
        for item in table
            .iter()
            .map_err(|e| format!("redb audit iter failed: {e}"))?
        {
            let (_seq, val) = item.map_err(|e| format!("redb audit row failed: {e}"))?;
            let entry: AuditEntry = serde_json::from_str(val.value())
                .map_err(|e| format!("Corrupted audit entry JSON: {e}"))?;
            entries.push(entry);
        }
        Ok(entries)
    }

    pub fn persist_audit_entry(&self, entry: &AuditEntry) -> Result<(), String> {
        self.commit_atomic(AtomicClinicalCommit {
            audit_entry: Some(entry),
            ..AtomicClinicalCommit::default()
        })
    }

    pub fn load_open_alerts(&self) -> Result<HashMap<String, u32>, String> {
        if let Some(cipher) = self.current_cipher()? {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read encrypted alerts failed: {e}"))?;
            let table = read_txn
                .open_table(ALERTS_ENC_TABLE)
                .map_err(|e| format!("redb open alerts_enc failed: {e}"))?;
            let mut out = HashMap::new();
            for item in table
                .iter()
                .map_err(|e| format!("redb alerts_enc iter failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb alerts_enc row failed: {e}"))?;
                let row: SealedAlertRow =
                    cipher.unseal_json("open_alerts", k.value(), v.value())?;
                let expected_idx = cipher.blind_index("open_alerts", &row.patient_id)?;
                if k.value() != expected_idx.as_slice() {
                    return Err("Encrypted open_alerts row blind-index mismatch".to_owned());
                }
                out.insert(row.patient_id, row.open_alerts);
            }
            return Ok(out);
        }

        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read alerts failed: {e}"))?;
        let table = read_txn
            .open_table(ALERTS_TABLE)
            .map_err(|e| format!("redb open alerts failed: {e}"))?;
        let mut out = HashMap::new();
        for item in table
            .iter()
            .map_err(|e| format!("redb alerts iter failed: {e}"))?
        {
            let (k, v) = item.map_err(|e| format!("redb alert row failed: {e}"))?;
            out.insert(k.value().to_owned(), v.value());
        }
        Ok(out)
    }

    pub fn load_fhir_bundles(&self) -> Result<HashMap<String, Value>, String> {
        if let Some(cipher) = self.current_cipher()? {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read encrypted fhir failed: {e}"))?;
            let table = read_txn
                .open_table(FHIR_ENC_TABLE)
                .map_err(|e| format!("redb open fhir_enc failed: {e}"))?;
            let mut out = HashMap::new();
            for item in table
                .iter()
                .map_err(|e| format!("redb fhir_enc iter failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb fhir_enc row failed: {e}"))?;
                let row: SealedFhirRow =
                    cipher.unseal_json("fhir_bundles", k.value(), v.value())?;
                let expected_idx = cipher.blind_index("fhir_bundles", &row.patient_id)?;
                if k.value() != expected_idx.as_slice() {
                    return Err("Encrypted fhir_bundles row blind-index mismatch".to_owned());
                }
                out.insert(row.patient_id, row.bundle);
            }
            return Ok(out);
        }

        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read fhir failed: {e}"))?;
        let table = read_txn
            .open_table(FHIR_TABLE)
            .map_err(|e| format!("redb open fhir failed: {e}"))?;
        let mut out = HashMap::new();
        for item in table
            .iter()
            .map_err(|e| format!("redb fhir iter failed: {e}"))?
        {
            let (k, v) = item.map_err(|e| format!("redb fhir row failed: {e}"))?;
            let bundle: Value = serde_json::from_str(v.value())
                .map_err(|e| format!("Corrupted FHIR bundle JSON: {e}"))?;
            out.insert(k.value().to_owned(), bundle);
        }
        Ok(out)
    }

    pub fn load_patient_history(
        &self,
    ) -> Result<HashMap<String, Vec<PatientAssessmentRecord>>, String> {
        if let Some(cipher) = self.current_cipher()? {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read encrypted history failed: {e}"))?;
            let table = read_txn
                .open_table(HISTORY_ENC_TABLE)
                .map_err(|e| format!("redb open history_enc failed: {e}"))?;
            let mut out: HashMap<String, Vec<PatientAssessmentRecord>> = HashMap::new();
            for item in table
                .iter()
                .map_err(|e| format!("redb history_enc iter failed: {e}"))?
            {
                let (seq_guard, v) =
                    item.map_err(|e| format!("redb history_enc row failed: {e}"))?;
                let seq = seq_guard.value();
                let rec: PatientAssessmentRecord =
                    cipher.unseal_json("patient_history", &seq.to_be_bytes(), v.value())?;
                if rec.audit_seq != seq {
                    return Err(format!(
                        "Encrypted patient_history seq mismatch: key={seq}, body={}",
                        rec.audit_seq
                    ));
                }
                out.entry(rec.patient_id.clone()).or_default().push(rec);
            }
            return Ok(out);
        }

        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read history failed: {e}"))?;
        let table = read_txn
            .open_table(HISTORY_TABLE)
            .map_err(|e| format!("redb open history failed: {e}"))?;
        let mut out: HashMap<String, Vec<PatientAssessmentRecord>> = HashMap::new();
        for item in table
            .iter()
            .map_err(|e| format!("redb history iter failed: {e}"))?
        {
            let (_seq, v) = item.map_err(|e| format!("redb history row failed: {e}"))?;
            let rec: PatientAssessmentRecord = serde_json::from_str(v.value())
                .map_err(|e| format!("Corrupted patient history JSON: {e}"))?;
            out.entry(rec.patient_id.clone()).or_default().push(rec);
        }
        Ok(out)
    }

    pub fn load_idempotency_records(&self) -> Result<HashMap<String, IdempotencyRecord>, String> {
        if let Some(cipher) = self.current_cipher()? {
            let read_txn = self
                .db
                .begin_read()
                .map_err(|e| format!("redb read encrypted idempotency failed: {e}"))?;
            let table = read_txn
                .open_table(IDEMPOTENCY_ENC_TABLE)
                .map_err(|e| format!("redb open idempotency_enc failed: {e}"))?;
            let mut out = HashMap::new();
            for item in table
                .iter()
                .map_err(|e| format!("redb idempotency_enc iter failed: {e}"))?
            {
                let (k, v) = item.map_err(|e| format!("redb idempotency_enc row failed: {e}"))?;
                let row: SealedIdempotencyRow =
                    cipher.unseal_json("idempotency_keys", k.value(), v.value())?;
                let expected_idx = cipher.blind_index("idempotency_keys", &row.key)?;
                if k.value() != expected_idx.as_slice() {
                    return Err("Encrypted idempotency_keys row blind-index mismatch".to_owned());
                }
                out.insert(row.key, row.record);
            }
            return Ok(out);
        }

        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read idempotency failed: {e}"))?;
        let table = read_txn
            .open_table(IDEMPOTENCY_TABLE)
            .map_err(|e| format!("redb open idempotency failed: {e}"))?;
        let mut out = HashMap::new();
        for item in table
            .iter()
            .map_err(|e| format!("redb idempotency iter failed: {e}"))?
        {
            let (k, v) = item.map_err(|e| format!("redb idempotency row failed: {e}"))?;
            let rec: IdempotencyRecord = serde_json::from_str(v.value())
                .map_err(|e| format!("Corrupted idempotency JSON: {e}"))?;
            out.insert(k.value().to_owned(), rec);
        }
        Ok(out)
    }

    pub fn prune_idempotency_keys(&self, keys: &[String]) -> Result<(), String> {
        if keys.is_empty() {
            return Ok(());
        }
        self.commit_atomic(AtomicClinicalCommit {
            expired_idempotency_keys: keys,
            ..AtomicClinicalCommit::default()
        })
    }

    #[cfg(test)]
    pub(crate) fn tamper_sealed_keystore_for_test(&self) -> Result<(), String> {
        let sealed = {
            let read_txn = self.db.begin_read().map_err(|e| e.to_string())?;
            let table = read_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| e.to_string())?;
            table
                .get(AUDIT_KEYS_SEALED_KEY)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "no sealed keystore".to_owned())?
                .value()
                .to_vec()
        };
        let mut corrupted = sealed;
        if let Some(last) = corrupted.last_mut() {
            *last ^= 0xFF;
        }
        let write_txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = write_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| e.to_string())?;
            table
                .insert(AUDIT_KEYS_SEALED_KEY, corrupted.as_slice())
                .map_err(|e| e.to_string())?;
        }
        write_txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn tamper_sealed_audit_row_for_test(&self, seq: u64) -> Result<(), String> {
        let mut blob = {
            let read_txn = self.db.begin_read().map_err(|e| e.to_string())?;
            let table = read_txn
                .open_table(AUDIT_ENC_TABLE)
                .map_err(|e| e.to_string())?;
            table
                .get(seq)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("missing encrypted audit row {seq}"))?
                .value()
                .to_vec()
        };
        if let Some(last) = blob.last_mut() {
            *last ^= 0x01;
        }
        let write_txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = write_txn
                .open_table(AUDIT_ENC_TABLE)
                .map_err(|e| e.to_string())?;
            table
                .insert(seq, blob.as_slice())
                .map_err(|e| e.to_string())?;
        }
        write_txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn swap_first_two_sealed_fhir_rows_for_test(&self) -> Result<(), String> {
        let rows: Vec<(Vec<u8>, Vec<u8>)> = {
            let read_txn = self.db.begin_read().map_err(|e| e.to_string())?;
            let table = read_txn
                .open_table(FHIR_ENC_TABLE)
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for item in table.iter().map_err(|e| e.to_string())? {
                let (k, v) = item.map_err(|e| e.to_string())?;
                out.push((k.value().to_vec(), v.value().to_vec()));
            }
            out
        };
        if rows.len() < 2 {
            return Err("need at least 2 encrypted FHIR rows to swap".to_owned());
        }
        let write_txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = write_txn
                .open_table(FHIR_ENC_TABLE)
                .map_err(|e| e.to_string())?;
            table
                .insert(rows[0].0.as_slice(), rows[1].1.as_slice())
                .map_err(|e| e.to_string())?;
            table
                .insert(rows[1].0.as_slice(), rows[0].1.as_slice())
                .map_err(|e| e.to_string())?;
        }
        write_txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }
}
