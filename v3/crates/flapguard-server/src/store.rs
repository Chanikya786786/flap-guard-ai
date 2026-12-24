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
        let encoded = serde_json::to_string(entry)
            .map_err(|e| format!("Audit entry serialize failed: {e}"))?;
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write audit txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(AUDIT_TABLE)
                .map_err(|e| format!("redb open audit write failed: {e}"))?;
            table
                .insert(entry.seq, encoded.as_str())
                .map_err(|e| format!("redb insert audit failed: {e}"))?;
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb commit audit failed: {e}"))?;
        Ok(())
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

    pub fn persist_open_alerts(&self, patient_id: &str, count: u32) -> Result<(), String> {
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write alerts txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(ALERTS_TABLE)
                .map_err(|e| format!("redb open alerts write failed: {e}"))?;
            table
                .insert(patient_id, count)
                .map_err(|e| format!("redb insert alerts failed: {e}"))?;
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb commit alerts failed: {e}"))?;
        Ok(())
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

    pub fn persist_fhir_bundle(&self, patient_id: &str, bundle: &Value) -> Result<(), String> {
        let encoded = serde_json::to_string(bundle)
            .map_err(|e| format!("FHIR bundle serialize failed: {e}"))?;
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write fhir txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(FHIR_TABLE)
                .map_err(|e| format!("redb open fhir write failed: {e}"))?;
            table
                .insert(patient_id, encoded.as_str())
                .map_err(|e| format!("redb insert fhir failed: {e}"))?;
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb commit fhir failed: {e}"))?;
        Ok(())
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

    pub fn persist_idempotency_record(
        &self,
        key: &str,
        record: &IdempotencyRecord,
    ) -> Result<(), String> {
        let encoded = serde_json::to_string(record)
            .map_err(|e| format!("Idempotency serialize failed: {e}"))?;
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| format!("redb write idempotency txn failed: {e}"))?;
        {
            let mut table = write_txn
                .open_table(IDEMPOTENCY_TABLE)
                .map_err(|e| format!("redb open idempotency write failed: {e}"))?;
            table
                .insert(key, encoded.as_str())
                .map_err(|e| format!("redb insert idempotency failed: {e}"))?;
        }
        write_txn
            .commit()
            .map_err(|e| format!("redb commit idempotency failed: {e}"))?;
        Ok(())
    }
}
