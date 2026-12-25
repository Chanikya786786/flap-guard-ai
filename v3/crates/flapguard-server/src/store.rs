use std::collections::HashMap;
use std::fs;
use std::path::Path;

use aes_gcm::aead::{Aead, Nonce as AeadNonce, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use flapguard_audit::{AuditEntry, AuditKeyMaterial};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::security::{KeystoreKek, derive_kek_argon2id};

const KEYSTORE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("keystore");
const AUDIT_TABLE: TableDefinition<u64, &str> = TableDefinition::new("audit_entries");
const ALERTS_TABLE: TableDefinition<&str, u32> = TableDefinition::new("open_alerts");
const FHIR_TABLE: TableDefinition<&str, &str> = TableDefinition::new("fhir_bundles");
const IDEMPOTENCY_TABLE: TableDefinition<&str, &str> = TableDefinition::new("idempotency_keys");
const HISTORY_TABLE: TableDefinition<u64, &str> = TableDefinition::new("patient_history");

const AUDIT_KEYS_LEGACY_KEY: &str = "audit_keys_v3_cnsa2_dev";
const AUDIT_KEYS_SEALED_KEY: &str = "audit_keys_v3_cnsa2_aead";
const ARGON2_SALT_KEY: &str = "audit_kek_argon2_salt_v1";
const SEALED_MAGIC: &[u8; 8] = b"FGAEAD2\0";
const KEYSTORE_AAD: &[u8] = b"flapguard-v3-cnsa2-keystore-v3";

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
    if blob.len() < SEALED_MAGIC.len() + 12 + 16 || &blob[..8] != SEALED_MAGIC {
        return Err("Corrupted sealed keystore envelope header".to_owned());
    }
    let nonce_arr: [u8; 12] = blob[8..20]
        .try_into()
        .map_err(|_| "Invalid sealed keystore nonce length".to_owned())?;
    let nonce = AeadNonce::<Aes256Gcm>::from(nonce_arr);
    let cipher =
        Aes256Gcm::new_from_slice(kek).map_err(|_| "Invalid AES-256-GCM KEK length".to_owned())?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &blob[20..],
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
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb init commit failed: {e}"))?;

        Ok(Self { db })
    }

    /// Commits audit entry, open alert count, FHIR R4 bundle, longitudinal patient history,
    /// idempotency record, and expired key pruning in ONE atomic B+tree transaction.
    pub fn commit_atomic(&self, batch: AtomicClinicalCommit<'_>) -> Result<(), String> {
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
                Some(key) => unseal_key_material(&sealed_blob, &key),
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
            }
            return Ok(keys);
        }

        let keys = AuditKeyMaterial::generate()
            .map_err(|e| format!("PQC/Ed25519 keygen failed: {e:?}"))?;
        let (maybe_key, new_salt) = resolve_effective_kek(kek, salt_opt.as_deref())?;
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write keys txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| format!("redb open keystore write failed: {e}"))?;
            match maybe_key {
                Some(kek_bytes) => {
                    if let Some(s) = new_salt {
                        table
                            .insert(ARGON2_SALT_KEY, s.as_slice())
                            .map_err(|e| format!("redb insert argon2 salt failed: {e}"))?;
                    }
                    let sealed = seal_key_material(&keys, &kek_bytes)?;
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
        Ok(keys)
    }

    pub fn load_audit_entries(&self) -> Result<Vec<AuditEntry>, String> {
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
}
