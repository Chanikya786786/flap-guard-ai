use std::collections::HashMap;
use std::fs;
use std::path::Path;

use flapguard_audit::{AuditEntry, AuditKeyMaterial};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const KEYSTORE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("keystore");
const AUDIT_TABLE: TableDefinition<u64, &str> = TableDefinition::new("audit_entries");
const ALERTS_TABLE: TableDefinition<&str, u32> = TableDefinition::new("open_alerts");
const FHIR_TABLE: TableDefinition<&str, &str> = TableDefinition::new("fhir_bundles");
const IDEMPOTENCY_TABLE: TableDefinition<&str, &str> = TableDefinition::new("idempotency_keys");
const AUDIT_KEYS_KEY: &str = "audit_keys_v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdempotencyRecord {
    pub payload_sha256: String,
    pub status_code: u16,
    pub response_json: String,
}

/// All-or-nothing clinical mutation persisted in a single redb 5.0 ACID transaction.
#[derive(Debug, Clone, Copy, Default)]
pub struct AtomicClinicalCommit<'a> {
    pub audit_entry: Option<&'a AuditEntry>,
    pub open_alerts: Option<(&'a str, u32)>,
    pub fhir_bundle: Option<(&'a str, &'a Value)>,
    pub idempotency: Option<(&'a str, &'a IdempotencyRecord)>,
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
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb init commit failed: {e}"))?;

        Ok(Self { db })
    }

    /// Commits audit entry, open alert count, FHIR R4 bundle, and idempotency record
    /// in ONE atomic copy-on-write B+tree transaction (zero torn-write window).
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
            if let (Some((key, _)), Some(encoded)) = (batch.idempotency, idemp_json.as_deref()) {
                let mut table = write_txn
                    .open_table(IDEMPOTENCY_TABLE)
                    .map_err(|e| format!("redb open idempotency write failed: {e}"))?;
                table
                    .insert(key, encoded)
                    .map_err(|e| format!("redb insert idempotency failed: {e}"))?;
            }
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb atomic commit failed: {e}"))?;
        Ok(())
    }

    pub fn load_or_create_keys(&self) -> Result<AuditKeyMaterial, String> {
        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| format!("redb read keys failed: {e}"))?;
        let table = read_txn
            .open_table(KEYSTORE_TABLE)
            .map_err(|e| format!("redb open keystore failed: {e}"))?;
        if let Some(guard) = table
            .get(AUDIT_KEYS_KEY)
            .map_err(|e| format!("redb get keys failed: {e}"))?
        {
            let keys: AuditKeyMaterial = serde_json::from_slice(guard.value())
                .map_err(|e| format!("Corrupted keystore JSON: {e}"))?;
            return Ok(keys);
        }
        drop(table);
        drop(read_txn);

        let keys = AuditKeyMaterial::generate()
            .map_err(|e| format!("PQC/Ed25519 keygen failed: {e:?}"))?;
        let encoded =
            serde_json::to_vec(&keys).map_err(|e| format!("Key serialization failed: {e}"))?;
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write keys txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(KEYSTORE_TABLE)
                .map_err(|e| format!("redb open keystore write failed: {e}"))?;
            table
                .insert(AUDIT_KEYS_KEY, encoded.as_slice())
                .map_err(|e| format!("redb insert keys failed: {e}"))?;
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
}
