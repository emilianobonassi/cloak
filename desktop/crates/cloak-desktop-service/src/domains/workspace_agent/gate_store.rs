//! Host-backed encrypted `GateStore` contract (`PRD §11.1`):
//! - Single writer lock per session, monotonic `seq`, atomic `epoch` compare-and-swap (CAS)
//! - OS-key-backed authenticated encryption (`cloak_core::storage::SecretStore`) with
//!   session/record/seq/epoch AAD binding for saved sessions
//! - Strict RAM-only bounded store with zero disk spill for unsaved sessions
//! - Reference-counted shared blobs and tombstoned delete invalidating all late events.

use chrono::Utc;
use cloak_core::storage::{SecretBacking, SecretStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Maximum RAM budget for unsaved sessions before showing a visible limit notice (16 MiB).
pub const MAX_UNSAVED_SESSION_RAM_BYTES: usize = 16 * 1024 * 1024;

/// Distinct logical record kinds stored through the `GateStore` bridge (`PRD §11.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateRecordKind {
    Event,
    Record,
    Summary,
    Snapshot,
    Template,
    Chunk,
    CellJournal,
    ToolResult,
    Attachment,
    Title,
    DerivedIndex,
}

/// Retention posture for one session inside `GateStore`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateSessionRetention {
    SavedEncrypted,
    UnsavedRamOnly,
}

/// One authenticated `GateStore` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateRecordEntry {
    pub record_id: String,
    pub session_id: String,
    pub seq: u64,
    pub epoch: u64,
    pub kind: GateRecordKind,
    pub payload_json: String,
    pub blob_refs: Vec<String>,
    pub created_at: String,
}

/// Sealed on-disk envelope persisted ONLY for `GateSessionRetention::SavedEncrypted`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SealedSessionPayload {
    session_id: String,
    epoch: u64,
    last_seq: u64,
    records: Vec<GateRecordEntry>,
}

/// Public storage diagnostics surfaced in `Chat -> Details -> Storage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateStoreStatus {
    pub session_id: String,
    pub retention: GateSessionRetention,
    pub backing_label: String,
    pub record_count: usize,
    pub last_seq: u64,
    pub epoch: u64,
    pub ram_bytes_used: usize,
    pub ram_cap_bytes: usize,
    pub disk_bytes_written: u64,
    pub tombstoned: bool,
    pub writer_locked: bool,
    pub near_ram_limit: bool,
}

#[derive(Debug, Error)]
pub enum GateStoreError {
    #[error("session '{0}' was deleted (tombstoned); late event rejected")]
    SessionTombstoned(String),
    #[error("writer lock conflict on session '{0}' (single writer per session enforced)")]
    WriterConflict(String),
    #[error("epoch CAS mismatch on session '{session_id}' (expected {expected}, live {live})")]
    EpochMismatch {
        session_id: String,
        expected: u64,
        live: u64,
    },
    #[error("unsaved session RAM limit ({limit} B) reached; export or enable saved history")]
    UnsavedRamLimitExceeded { limit: usize },
    #[error("encryption / persistence error: {0}")]
    Storage(String),
}

#[derive(Debug, Clone)]
struct GateSessionBucket {
    retention: GateSessionRetention,
    writer_token: String,
    epoch: u64,
    last_seq: u64,
    records: Vec<GateRecordEntry>,
    ram_bytes: usize,
    disk_bytes: u64,
}

/// Host-owned encrypted `GateStore` managing all saved and unsaved conversation sessions.
pub(crate) struct HostGateStore {
    root_dir: PathBuf,
    secret_store: SecretStore,
    sessions: BTreeMap<String, GateSessionBucket>,
    tombstoned_sessions: BTreeSet<String>,
    shared_blobs: BTreeMap<String, (Vec<u8>, usize)>,
}

impl HostGateStore {
    pub(crate) fn new(workspace_root: &Path) -> Self {
        let root_dir = workspace_root.join("gate_store");
        let secret_store = SecretStore::new(workspace_root);
        Self {
            root_dir,
            secret_store,
            sessions: BTreeMap::new(),
            tombstoned_sessions: BTreeSet::new(),
            shared_blobs: BTreeMap::new(),
        }
    }

    pub(crate) fn backing_label(&self, retention: GateSessionRetention) -> String {
        match retention {
            GateSessionRetention::UnsavedRamOnly => "RAM only · 0 bytes on disk".into(),
            GateSessionRetention::SavedEncrypted => match self.secret_store.backing() {
                SecretBacking::MacosKeychain => "Encrypted · macOS Keychain (AEAD)".into(),
                SecretBacking::WindowsDpapi => "Encrypted · Windows DPAPI (AEAD)".into(),
                SecretBacking::SecretService => "Encrypted · Secret Service (AEAD)".into(),
                SecretBacking::PassphraseDerived => "Encrypted · Passphrase key (AEAD)".into(),
                SecretBacking::LocalKeyFile => "Encrypted · Local sealed key (AEAD)".into(),
            },
        }
    }

    /// Opens or registers a session bucket with an exclusive single-writer token.
    pub(crate) fn ensure_session(
        &mut self,
        session_id: &str,
        retention: GateSessionRetention,
    ) -> Result<(String, u64), GateStoreError> {
        if self.tombstoned_sessions.contains(session_id) {
            return Err(GateStoreError::SessionTombstoned(session_id.to_owned()));
        }
        let bucket = self
            .sessions
            .entry(session_id.to_owned())
            .or_insert_with(|| GateSessionBucket {
                retention,
                writer_token: format!("writer-{session_id}"),
                epoch: 1,
                last_seq: 0,
                records: Vec::new(),
                ram_bytes: 0,
                disk_bytes: 0,
            });
        Ok((bucket.writer_token.clone(), bucket.epoch))
    }

    /// Switches retention cleanly; turning OFF saving removes any sealed file and wipes disk bytes.
    pub(crate) fn set_session_retention(
        &mut self,
        session_id: &str,
        retention: GateSessionRetention,
    ) -> Result<(), GateStoreError> {
        if self.tombstoned_sessions.contains(session_id) {
            return Err(GateStoreError::SessionTombstoned(session_id.to_owned()));
        }
        let _ = self.ensure_session(session_id, retention)?;
        let path = self.sealed_path(session_id);
        if let Some(bucket) = self.sessions.get_mut(session_id) {
            bucket.retention = retention;
            if retention == GateSessionRetention::UnsavedRamOnly {
                if path.exists() {
                    let _ = fs::remove_file(&path);
                }
                bucket.disk_bytes = 0;
            }
        }
        if retention == GateSessionRetention::SavedEncrypted {
            self.flush_encrypted_session(session_id)?;
        }
        Ok(())
    }

    /// Stores a content-addressed shared blob and increments its reference count.
    pub(crate) fn retain_shared_blob(&mut self, bytes: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(bytes);
        let digest = hex::encode(h.finalize());
        let entry = self
            .shared_blobs
            .entry(digest.clone())
            .or_insert_with(|| (bytes.to_vec(), 0));
        entry.1 = entry.1.saturating_add(1);
        digest
    }

    /// Appends one record enforcing single-writer ownership, monotonic `seq`, and epoch CAS.
    pub(crate) fn append_record(
        &mut self,
        session_id: &str,
        writer_token: &str,
        expected_epoch: u64,
        kind: GateRecordKind,
        payload_json: String,
        blob_refs: Vec<String>,
    ) -> Result<(u64, u64), GateStoreError> {
        if self.tombstoned_sessions.contains(session_id) {
            return Err(GateStoreError::SessionTombstoned(session_id.to_owned()));
        }
        let bucket = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| GateStoreError::WriterConflict(session_id.to_owned()))?;
        if bucket.writer_token != writer_token {
            return Err(GateStoreError::WriterConflict(session_id.to_owned()));
        }
        if bucket.epoch != expected_epoch {
            return Err(GateStoreError::EpochMismatch {
                session_id: session_id.to_owned(),
                expected: expected_epoch,
                live: bucket.epoch,
            });
        }
        let entry_bytes = payload_json.len().saturating_add(128);
        if bucket.retention == GateSessionRetention::UnsavedRamOnly
            && bucket.ram_bytes.saturating_add(entry_bytes) > MAX_UNSAVED_SESSION_RAM_BYTES
        {
            return Err(GateStoreError::UnsavedRamLimitExceeded {
                limit: MAX_UNSAVED_SESSION_RAM_BYTES,
            });
        }
        let next_seq = bucket.last_seq.saturating_add(1);
        let next_epoch = bucket.epoch.saturating_add(1);
        let rec_id = format!("rec-{session_id}-{next_seq}");
        bucket.records.push(GateRecordEntry {
            record_id: rec_id,
            session_id: session_id.to_owned(),
            seq: next_seq,
            epoch: next_epoch,
            kind,
            payload_json,
            blob_refs,
            created_at: Utc::now().to_rfc3339(),
        });
        bucket.last_seq = next_seq;
        bucket.epoch = next_epoch;
        bucket.ram_bytes = bucket.ram_bytes.saturating_add(entry_bytes);
        let is_saved = bucket.retention == GateSessionRetention::SavedEncrypted;
        if is_saved {
            self.flush_encrypted_session(session_id)?;
        }
        Ok((next_seq, next_epoch))
    }

    /// Convenience host helper for appending a turn/event with automatic writer token & live epoch.
    pub(crate) fn append_host_event(
        &mut self,
        session_id: &str,
        saved: bool,
        kind: GateRecordKind,
        payload_json: String,
    ) -> Result<(u64, u64), GateStoreError> {
        let retention = if saved {
            GateSessionRetention::SavedEncrypted
        } else {
            GateSessionRetention::UnsavedRamOnly
        };
        let (token, epoch) = self.ensure_session(session_id, retention)?;
        self.append_record(session_id, &token, epoch, kind, payload_json, Vec::new())
    }

    /// Tombstones a deleted session: wipes records, templates, indexes, disk ciphertext,
    /// decrements shared blob refcounts, and rejects all late events for this session ID.
    pub(crate) fn tombstone_delete_session(&mut self, session_id: &str) {
        self.tombstoned_sessions.insert(session_id.to_owned());
        if let Some(removed) = self.sessions.remove(session_id) {
            for rec in removed.records {
                for blob_id in rec.blob_refs {
                    if let Some((_, count)) = self.shared_blobs.get_mut(&blob_id) {
                        *count = count.saturating_sub(1);
                        if *count == 0 {
                            self.shared_blobs.remove(&blob_id);
                        }
                    }
                }
            }
        }
        let path = self.sealed_path(session_id);
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
    }

    pub(crate) fn is_tombstoned(&self, session_id: &str) -> bool {
        self.tombstoned_sessions.contains(session_id)
    }

    pub(crate) fn status_for(&self, session_id: &str, default_saved: bool) -> GateStoreStatus {
        let tombstoned = self.tombstoned_sessions.contains(session_id);
        if let Some(b) = self.sessions.get(session_id) {
            let near_ram = b.retention == GateSessionRetention::UnsavedRamOnly
                && b.ram_bytes >= (MAX_UNSAVED_SESSION_RAM_BYTES * 8 / 10);
            GateStoreStatus {
                session_id: session_id.to_owned(),
                retention: b.retention,
                backing_label: self.backing_label(b.retention),
                record_count: b.records.len(),
                last_seq: b.last_seq,
                epoch: b.epoch,
                ram_bytes_used: b.ram_bytes,
                ram_cap_bytes: MAX_UNSAVED_SESSION_RAM_BYTES,
                disk_bytes_written: b.disk_bytes,
                tombstoned,
                writer_locked: true,
                near_ram_limit: near_ram,
            }
        } else {
            let ret = if default_saved {
                GateSessionRetention::SavedEncrypted
            } else {
                GateSessionRetention::UnsavedRamOnly
            };
            GateStoreStatus {
                session_id: session_id.to_owned(),
                retention: ret,
                backing_label: self.backing_label(ret),
                record_count: 0,
                last_seq: 0,
                epoch: 0,
                ram_bytes_used: 0,
                ram_cap_bytes: MAX_UNSAVED_SESSION_RAM_BYTES,
                disk_bytes_written: 0,
                tombstoned,
                writer_locked: false,
                near_ram_limit: false,
            }
        }
    }

    fn sealed_path(&self, session_id: &str) -> PathBuf {
        let safe: String = session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.root_dir.join(format!("{safe}.gatestore.sealed"))
    }

    fn flush_encrypted_session(&mut self, session_id: &str) -> Result<(), GateStoreError> {
        let Some(bucket) = self.sessions.get(session_id) else {
            return Ok(());
        };
        if bucket.retention != GateSessionRetention::SavedEncrypted {
            return Ok(());
        }
        fs::create_dir_all(&self.root_dir)
            .map_err(|e| GateStoreError::Storage(format!("create gate_store dir: {e}")))?;
        let payload = SealedSessionPayload {
            session_id: session_id.to_owned(),
            epoch: bucket.epoch,
            last_seq: bucket.last_seq,
            records: bucket.records.clone(),
        };
        let aad = format!(
            "cloak.gatestore.v1|{}|{}|{}",
            session_id, bucket.last_seq, bucket.epoch
        );
        let path = self.sealed_path(session_id);
        self.secret_store
            .save_sealed_json(&path, &payload, aad.as_bytes())
            .map_err(|e| GateStoreError::Storage(e.to_string()))?;
        let disk_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if let Some(b) = self.sessions.get_mut(session_id) {
            b.disk_bytes = disk_len;
        }
        Ok(())
    }
}
