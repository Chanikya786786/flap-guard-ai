#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::{Signature as EdSignature, Signer as _, SigningKey, VerifyingKey};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes as _, Signer as _, Verifier as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const PQC_AUDIT_CONTEXT: &[u8] = b"flapguard-v3-clinical-audit";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditError {
    KeyGenerationFailed,
    SigningFailed,
    SequenceGap { expected: u64, found: u64 },
    BrokenHashChain { seq: u64 },
    HashMismatch { seq: u64 },
    InvalidSignatureEncoding { seq: u64 },
    Ed25519SignatureInvalid { seq: u64 },
    MlDsa65SignatureInvalid { seq: u64 },
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct AuditKeyMaterial {
    pub ed25519_sk_bytes: Vec<u8>,
    pub ml_dsa_65_sk_bytes: Vec<u8>,
}

impl std::fmt::Debug for AuditKeyMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditKeyMaterial")
            .field("ed25519_sk_len", &self.ed25519_sk_bytes.len())
            .field("ml_dsa_65_sk_len", &self.ml_dsa_65_sk_bytes.len())
            .finish()
    }
}

impl AuditKeyMaterial {
    pub fn generate() -> Result<Self, AuditError> {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).map_err(|_| AuditError::KeyGenerationFailed)?;
        let ed_sk = SigningKey::from_bytes(&seed);
        seed.zeroize();
        let (_pqc_pk, pqc_sk) =
            ml_dsa_65::try_keygen().map_err(|_| AuditError::KeyGenerationFailed)?;
        Ok(Self {
            ed25519_sk_bytes: ed_sk.to_bytes().to_vec(),
            ml_dsa_65_sk_bytes: pqc_sk.into_bytes().to_vec(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditEntry {
    pub seq: u64,
    pub timestamp_epoch_ms: u64,
    pub event_type: String,
    pub actor_id: String,
    pub payload_sha256: String,
    pub prev_entry_sha256: String,
    pub entry_sha256: String,
    pub ed25519_sig_hex: String,
    pub ml_dsa_65_sig_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationSummary {
    pub intact: bool,
    pub checked_entries: usize,
    pub algorithms: String,
    pub ed25519_public_key_hex: String,
    pub ml_dsa_65_public_key_sha256: String,
}

pub struct DualSignedLedger {
    ed_sk: SigningKey,
    ed_pk: VerifyingKey,
    pqc_sk: ml_dsa_65::PrivateKey,
    pqc_pk: ml_dsa_65::PublicKey,
    pqc_pk_sha256: String,
    entries: Vec<AuditEntry>,
}

impl DualSignedLedger {
    pub fn new() -> Result<Self, AuditError> {
        let keys = AuditKeyMaterial::generate()?;
        Self::from_key_material_and_entries(keys, Vec::new())
    }

    /// Restores a persistent dual-signed ledger from stored key material and ordered entries,
    /// immediately verifying every SHA-256 link, Ed25519 signature, and ML-DSA-65 signature.
    /// Fails closed if any entry was tampered with offline.
    pub fn from_key_material_and_entries(
        keys: AuditKeyMaterial,
        entries: Vec<AuditEntry>,
    ) -> Result<Self, AuditError> {
        let mut ed_arr: [u8; 32] = keys
            .ed25519_sk_bytes
            .as_slice()
            .try_into()
            .map_err(|_| AuditError::KeyGenerationFailed)?;
        let ed_sk = SigningKey::from_bytes(&ed_arr);
        ed_arr.zeroize();
        let ed_pk = ed_sk.verifying_key();

        let mut pqc_arr: [u8; ml_dsa_65::SK_LEN] = keys
            .ml_dsa_65_sk_bytes
            .as_slice()
            .try_into()
            .map_err(|_| AuditError::KeyGenerationFailed)?;
        let pqc_sk = ml_dsa_65::PrivateKey::try_from_bytes(pqc_arr)
            .map_err(|_| AuditError::KeyGenerationFailed)?;
        pqc_arr.zeroize();
        let pqc_pk_sha256 = sha256_hex(&pqc_sk.get_public_key().into_bytes());
        let pqc_pk = pqc_sk.get_public_key();

        let ledger = Self {
            ed_sk,
            ed_pk,
            pqc_sk,
            pqc_pk,
            pqc_pk_sha256,
            entries,
        };
        ledger.verify_chain()?;
        Ok(ledger)
    }

    /// Signs the next hash-chained audit entry WITHOUT mutating in-memory state yet,
    /// enabling atomic external ACID persistence (`redb`) before committing in memory.
    pub fn prepare_entry(
        &self,
        event_type: impl Into<String>,
        actor_id: impl Into<String>,
        canonical_payload: &[u8],
    ) -> Result<AuditEntry, AuditError> {
        let seq = (self.entries.len() as u64).saturating_add(1);
        let timestamp_epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let event_type = event_type.into();
        let actor_id = actor_id.into();
        let payload_sha256 = sha256_hex(canonical_payload);
        let prev_entry_sha256 = self
            .entries
            .last()
            .map_or_else(|| GENESIS_HASH.to_owned(), |e| e.entry_sha256.clone());

        let digest_bytes = compute_entry_digest(
            seq,
            timestamp_epoch_ms,
            &event_type,
            &actor_id,
            &payload_sha256,
            &prev_entry_sha256,
        );
        let entry_sha256 = hex::encode(digest_bytes);

        let ed_sig = self.ed_sk.sign(&digest_bytes);
        let pqc_sig = self
            .pqc_sk
            .try_sign(&digest_bytes, PQC_AUDIT_CONTEXT)
            .map_err(|_| AuditError::SigningFailed)?;

        Ok(AuditEntry {
            seq,
            timestamp_epoch_ms,
            event_type,
            actor_id,
            payload_sha256,
            prev_entry_sha256,
            entry_sha256,
            ed25519_sig_hex: hex::encode(ed_sig.to_bytes()),
            ml_dsa_65_sig_hex: hex::encode(pqc_sig),
        })
    }

    /// Commits a previously prepared entry after verifying sequence and chain-link continuity.
    pub fn commit_prepared(&mut self, entry: AuditEntry) -> Result<(), AuditError> {
        let expected_seq = (self.entries.len() as u64).saturating_add(1);
        if entry.seq != expected_seq {
            return Err(AuditError::SequenceGap {
                expected: expected_seq,
                found: entry.seq,
            });
        }
        let expected_prev = self
            .entries
            .last()
            .map_or_else(|| GENESIS_HASH.to_owned(), |e| e.entry_sha256.clone());
        if entry.prev_entry_sha256 != expected_prev {
            return Err(AuditError::BrokenHashChain { seq: entry.seq });
        }
        self.entries.push(entry);
        Ok(())
    }

    pub fn append(
        &mut self,
        event_type: impl Into<String>,
        actor_id: impl Into<String>,
        canonical_payload: &[u8],
    ) -> Result<AuditEntry, AuditError> {
        let entry = self.prepare_entry(event_type, actor_id, canonical_payload)?;
        self.commit_prepared(entry.clone())?;
        Ok(entry)
    }

    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    /// Returns a bounded page of audit entries with `seq > after_seq`.
    pub fn entries_page(&self, after_seq: u64, limit: usize) -> Vec<AuditEntry> {
        let capped = limit.clamp(1, 500);
        let start_idx = usize::try_from(after_seq).unwrap_or(usize::MAX);
        if start_idx >= self.entries.len() {
            return Vec::new();
        }
        self.entries[start_idx..]
            .iter()
            .take(capped)
            .cloned()
            .collect()
    }

    /// Constant-time O(1) head integrity check suitable for high-frequency `/health` probes.
    /// Because the entire historical chain is verified cryptographically at boot and every new
    /// entry is signed and sequence-checked on commit, `/health` avoids O(N) ML-DSA-65 stalls.
    pub fn head_integrity_o1(&self) -> (usize, bool) {
        let len = self.entries.len();
        let Some(head) = self.entries.last() else {
            return (0, true);
        };
        if head.seq != len as u64 {
            return (len, false);
        }
        let expected_prev = if len >= 2 {
            self.entries[len - 2].entry_sha256.as_str()
        } else {
            GENESIS_HASH
        };
        if head.prev_entry_sha256 != expected_prev {
            return (len, false);
        }
        let digest = compute_entry_digest(
            head.seq,
            head.timestamp_epoch_ms,
            &head.event_type,
            &head.actor_id,
            &head.payload_sha256,
            &head.prev_entry_sha256,
        );
        (len, hex::encode(digest) == head.entry_sha256)
    }

    pub fn public_key_metadata(&self) -> (String, String) {
        (
            hex::encode(self.ed_pk.to_bytes()),
            self.pqc_pk_sha256.clone(),
        )
    }

    #[cfg(test)]
    pub(crate) fn entries_mut(&mut self) -> &mut Vec<AuditEntry> {
        &mut self.entries
    }

    pub fn verify_chain(&self) -> Result<VerificationSummary, AuditError> {
        let mut expected_prev = GENESIS_HASH.to_owned();
        for (idx, entry) in self.entries.iter().enumerate() {
            let expected_seq = (idx as u64).saturating_add(1);
            if entry.seq != expected_seq {
                return Err(AuditError::SequenceGap {
                    expected: expected_seq,
                    found: entry.seq,
                });
            }
            if entry.prev_entry_sha256 != expected_prev {
                return Err(AuditError::BrokenHashChain { seq: entry.seq });
            }

            let digest_bytes = compute_entry_digest(
                entry.seq,
                entry.timestamp_epoch_ms,
                &entry.event_type,
                &entry.actor_id,
                &entry.payload_sha256,
                &entry.prev_entry_sha256,
            );
            let expected_hash = hex::encode(digest_bytes);
            if entry.entry_sha256 != expected_hash {
                return Err(AuditError::HashMismatch { seq: entry.seq });
            }

            let ed_bytes = hex::decode(&entry.ed25519_sig_hex)
                .map_err(|_| AuditError::InvalidSignatureEncoding { seq: entry.seq })?;
            let ed_sig = EdSignature::try_from(ed_bytes.as_slice())
                .map_err(|_| AuditError::InvalidSignatureEncoding { seq: entry.seq })?;
            self.ed_pk
                .verify_strict(&digest_bytes, &ed_sig)
                .map_err(|_| AuditError::Ed25519SignatureInvalid { seq: entry.seq })?;

            let pqc_bytes = hex::decode(&entry.ml_dsa_65_sig_hex)
                .map_err(|_| AuditError::InvalidSignatureEncoding { seq: entry.seq })?;
            let pqc_sig: [u8; ml_dsa_65::SIG_LEN] = pqc_bytes
                .try_into()
                .map_err(|_| AuditError::InvalidSignatureEncoding { seq: entry.seq })?;
            if !self
                .pqc_pk
                .verify(&digest_bytes, &pqc_sig, PQC_AUDIT_CONTEXT)
            {
                return Err(AuditError::MlDsa65SignatureInvalid { seq: entry.seq });
            }

            expected_prev = entry.entry_sha256.clone();
        }

        Ok(VerificationSummary {
            intact: true,
            checked_entries: self.entries.len(),
            algorithms: "SHA-256 + Ed25519 + NIST-FIPS-204-ML-DSA-65".to_owned(),
            ed25519_public_key_hex: hex::encode(self.ed_pk.to_bytes()),
            ml_dsa_65_public_key_sha256: self.pqc_pk_sha256.clone(),
        })
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn compute_entry_digest(
    seq: u64,
    timestamp_epoch_ms: u64,
    event_type: &str,
    actor_id: &str,
    payload_sha256: &str,
    prev_entry_sha256: &str,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(seq.to_be_bytes());
    hasher.update(b"|");
    hasher.update(timestamp_epoch_ms.to_be_bytes());
    hasher.update(b"|");
    hasher.update(event_type.as_bytes());
    hasher.update(b"|");
    hasher.update(actor_id.as_bytes());
    hasher.update(b"|");
    hasher.update(payload_sha256.as_bytes());
    hasher.update(b"|");
    hasher.update(prev_entry_sha256.as_bytes());
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_signed_chain_verifies_intact_and_o1_head_matches() {
        let mut ledger = DualSignedLedger::new().expect("keygen");
        assert_eq!(ledger.head_integrity_o1(), (0, true));
        ledger
            .append("assessment_evaluated", "dr-alden", br#"{"mrn":"SBX-102"}"#)
            .expect("entry 1");
        ledger
            .append("sensor_artifact_suppressed", "dr-alden", br#"{"spo2":9.0}"#)
            .expect("entry 2");
        ledger
            .append("discharge_blocked", "dr-alden", br#"{"open_alerts":1}"#)
            .expect("entry 3");

        assert_eq!(ledger.head_integrity_o1(), (3, true));
        assert_eq!(ledger.entries_page(1, 2).len(), 2);
        assert_eq!(ledger.entries_page(1, 2)[0].seq, 2);

        let summary = ledger.verify_chain().expect("chain must verify");
        assert!(summary.intact);
        assert_eq!(summary.checked_entries, 3);
        assert_eq!(
            ledger.entries()[0].ml_dsa_65_sig_hex.len(),
            ml_dsa_65::SIG_LEN * 2
        );
    }

    #[test]
    fn restore_from_persisted_keys_and_entries_rejects_offline_tampering() {
        let keys = AuditKeyMaterial::generate().expect("keys");
        let mut ledger = DualSignedLedger::from_key_material_and_entries(keys.clone(), Vec::new())
            .expect("init");
        ledger.append("assessment", "dr-alden", b"ok").expect("e1");
        let mut saved = ledger.entries().to_vec();

        let restored = DualSignedLedger::from_key_material_and_entries(keys.clone(), saved.clone())
            .expect("valid restore");
        assert_eq!(restored.entries().len(), 1);

        saved[0].actor_id = "attacker".to_owned();
        assert_eq!(
            DualSignedLedger::from_key_material_and_entries(keys, saved).err(),
            Some(AuditError::HashMismatch { seq: 1 })
        );
    }

    #[test]
    fn tampering_payload_breaks_hash_verification() {
        let mut ledger = DualSignedLedger::new().expect("keygen");
        ledger
            .append("assessment", "dr-alden", b"ok")
            .expect("entry");
        ledger.entries_mut()[0].event_type = "forged".to_owned();
        assert_eq!(ledger.head_integrity_o1(), (1, false));
        assert_eq!(
            ledger.verify_chain(),
            Err(AuditError::HashMismatch { seq: 1 })
        );
    }

    #[test]
    fn tampering_ed25519_sig_fails_even_if_pqc_intact() {
        let mut ledger = DualSignedLedger::new().expect("keygen");
        ledger
            .append("assessment", "dr-alden", b"ok")
            .expect("entry");
        let flipped = flip_first_hex_nibble(&ledger.entries()[0].ed25519_sig_hex);
        ledger.entries_mut()[0].ed25519_sig_hex = flipped;
        assert_eq!(
            ledger.verify_chain(),
            Err(AuditError::Ed25519SignatureInvalid { seq: 1 })
        );
    }

    #[test]
    fn tampering_ml_dsa_65_sig_fails_even_if_ed25519_intact() {
        let mut ledger = DualSignedLedger::new().expect("keygen");
        ledger
            .append("assessment", "dr-alden", b"ok")
            .expect("entry");
        let flipped = flip_first_hex_nibble(&ledger.entries()[0].ml_dsa_65_sig_hex);
        ledger.entries_mut()[0].ml_dsa_65_sig_hex = flipped;
        assert_eq!(
            ledger.verify_chain(),
            Err(AuditError::MlDsa65SignatureInvalid { seq: 1 })
        );
    }

    #[test]
    fn deleting_middle_entry_breaks_chain_continuity() {
        let mut ledger = DualSignedLedger::new().expect("keygen");
        ledger.append("e1", "dr-alden", b"1").expect("e1");
        ledger.append("e2", "dr-alden", b"2").expect("e2");
        ledger.append("e3", "dr-alden", b"3").expect("e3");
        ledger.entries_mut().remove(1);
        assert_eq!(
            ledger.verify_chain(),
            Err(AuditError::SequenceGap {
                expected: 2,
                found: 3
            })
        );
    }

    fn flip_first_hex_nibble(hex_str: &str) -> String {
        let mut chars: Vec<char> = hex_str.chars().collect();
        chars[0] = if chars[0] == '0' { '1' } else { '0' };
        chars.into_iter().collect()
    }
}
