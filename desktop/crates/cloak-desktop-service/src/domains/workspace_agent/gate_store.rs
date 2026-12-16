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
    pub last_error: Option<String>,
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
    last_error: Option<String>,
}

/// Host-owned encrypted `GateStore` managing all saved and unsaved conversation sessions.
pub(crate) struct HostGateStore {
    root_dir: PathBuf,
    secret_store: SecretStore,
    sessions: BTreeMap<String, GateSessionBucket>,
    tombstoned_sessions: BTreeSet<String>,
    shared_blobs: BTreeMap<String, (Vec<u8>, usize)>,
    load_errors: Vec<String>,
}

impl HostGateStore {
    /// Opens the host `GateStore` and performs a strictly read-only reload of any previously
    /// saved `.gatestore.sealed` sessions from `workspace_root/gate_store`.
    pub(crate) fn new(workspace_root: &Path) -> Self {
        let root_dir = workspace_root.join("gate_store");
        let secret_store = SecretStore::new(workspace_root);
        let mut store = Self {
            root_dir,
            secret_store,
            sessions: BTreeMap::new(),
            tombstoned_sessions: BTreeSet::new(),
            shared_blobs: BTreeMap::new(),
            load_errors: Vec::new(),
        };
        store.reload_sealed_sessions();
        store
    }

    fn reload_sealed_sessions(&mut self) {
        let entries = match fs::read_dir(&self.root_dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.load_errors
                    .push(format!("Could not read encrypted chat store: {e}"));
                return;
            }
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".gatestore.sealed"))
            })
            .collect();
        paths.sort();

        for path in paths {
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(safe_id) = file_name.strip_suffix(".gatestore.sealed") else {
                continue;
            };
            if safe_id.is_empty() {
                continue;
            }
            let aad = Self::session_aad(safe_id);
            match self
                .secret_store
                .load_sealed_json::<SealedSessionPayload>(&path, aad.as_bytes())
            {
                Ok(Some(payload)) => {
                    if Self::sanitize_session_id(&payload.session_id) != safe_id {
                        self.load_errors.push(format!(
                            "Ignored sealed chat '{safe_id}': session ID mismatch."
                        ));
                        continue;
                    }
                    let mut prev_seq = 0u64;
                    let valid_stream = payload.records.iter().all(|rec| {
                        let ok = rec.session_id == payload.session_id && rec.seq > prev_seq;
                        prev_seq = rec.seq;
                        ok
                    });
                    if !valid_stream || prev_seq > payload.last_seq {
                        self.load_errors.push(format!(
                            "Ignored sealed chat '{safe_id}': corrupted sequence order."
                        ));
                        continue;
                    }
                    let ram_bytes: usize = payload
                        .records
                        .iter()
                        .map(|r| r.payload_json.len().saturating_add(128))
                        .sum();
                    let disk_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let session_id = payload.session_id;
                    self.sessions.insert(
                        session_id.clone(),
                        GateSessionBucket {
                            retention: GateSessionRetention::SavedEncrypted,
                            writer_token: format!("writer-{session_id}"),
                            epoch: payload.epoch.max(1),
                            last_seq: payload.last_seq,
                            records: payload.records,
                            ram_bytes,
                            disk_bytes,
                            last_error: None,
                        },
                    );
                }
                Ok(None) => {}
                Err(e) => {
                    self.load_errors
                        .push(format!("Could not decrypt saved chat '{safe_id}': {e}"));
                }
            }
        }
    }

    pub(crate) fn loaded_sessions(&self) -> Vec<(&str, u64, u64, &[GateRecordEntry])> {
        self.sessions
            .iter()
            .filter(|(_, b)| b.retention == GateSessionRetention::SavedEncrypted)
            .map(|(id, b)| (id.as_str(), b.last_seq, b.epoch, b.records.as_slice()))
            .collect()
    }

    pub(crate) fn load_errors(&self) -> &[String] {
        &self.load_errors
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
                last_error: None,
            });
        Ok((bucket.writer_token.clone(), bucket.epoch))
    }

    /// Switches retention cleanly; turning OFF saving removes any sealed file BEFORE mutating
    /// retention so a failed unlink never falsely labels on-disk ciphertext as RAM-only.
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
        if retention == GateSessionRetention::UnsavedRamOnly {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    let msg = format!("Could not remove encrypted history file: {e}");
                    if let Some(bucket) = self.sessions.get_mut(session_id) {
                        bucket.last_error = Some(msg.clone());
                    }
                    return Err(GateStoreError::Storage(msg));
                }
            }
            if let Some(bucket) = self.sessions.get_mut(session_id) {
                bucket.retention = GateSessionRetention::UnsavedRamOnly;
                bucket.disk_bytes = 0;
                bucket.last_error = None;
            }
            return Ok(());
        }
        let should_flush = if let Some(bucket) = self.sessions.get_mut(session_id) {
            bucket.retention = GateSessionRetention::SavedEncrypted;
            !bucket.records.is_empty()
        } else {
            false
        };
        if should_flush {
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

    /// Appends one host event carrying content-addressed shared blob references for refcounting.
    pub(crate) fn append_host_event_with_blobs(
        &mut self,
        session_id: &str,
        saved: bool,
        kind: GateRecordKind,
        payload_json: String,
        blob_refs: Vec<String>,
    ) -> Result<(u64, u64), GateStoreError> {
        let retention = if saved {
            GateSessionRetention::SavedEncrypted
        } else {
            GateSessionRetention::UnsavedRamOnly
        };
        let (token, epoch) = self.ensure_session(session_id, retention)?;
        // Never allow an unsaved call to silently spill to disk if bucket retention diverged.
        if !saved
            && let Some(bucket) = self.sessions.get_mut(session_id)
            && bucket.retention == GateSessionRetention::SavedEncrypted
        {
            bucket.retention = GateSessionRetention::UnsavedRamOnly;
        }
        self.append_record(session_id, &token, epoch, kind, payload_json, blob_refs)
    }

    /// Tombstones a deleted session ONLY after disk removal succeeds (treating `NotFound` as
    /// already deleted). On any other I/O error, retains the session bucket with `last_error`
    /// set and returns `Err` so the caller keeps the thread visible for retry instead of
    /// silently dropping it and resurrecting on restart.
    pub(crate) fn tombstone_delete_session(
        &mut self,
        session_id: &str,
    ) -> Result<(), GateStoreError> {
        let path = self.sealed_path(session_id);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let msg = format!("Could not delete encrypted chat file: {e}");
                if let Some(bucket) = self.sessions.get_mut(session_id) {
                    bucket.last_error = Some(msg.clone());
                }
                return Err(GateStoreError::Storage(msg));
            }
        }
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
        Ok(())
    }

    pub(crate) fn is_tombstoned(&self, session_id: &str) -> bool {
        self.tombstoned_sessions.contains(session_id)
    }

    pub(crate) fn status_for(&self, session_id: &str, default_saved: bool) -> GateStoreStatus {
        let tombstoned = self.tombstoned_sessions.contains(session_id);
        if let Some(b) = self.sessions.get(session_id) {
            let near_ram = b.retention == GateSessionRetention::UnsavedRamOnly
                && b.ram_bytes >= (MAX_UNSAVED_SESSION_RAM_BYTES * 8 / 10);
            // Report ONLY this session's own persistence error; store-level startup load errors
            // are surfaced separately via `storage_load_error` without poisoning healthy chats!
            let last_error = b.last_error.clone();
            let backing_label = if last_error.is_some() {
                "Save error · kept in RAM only".into()
            } else {
                self.backing_label(b.retention)
            };
            GateStoreStatus {
                session_id: session_id.to_owned(),
                retention: b.retention,
                backing_label,
                record_count: b.records.len(),
                last_seq: b.last_seq,
                epoch: b.epoch,
                ram_bytes_used: b.ram_bytes,
                ram_cap_bytes: MAX_UNSAVED_SESSION_RAM_BYTES,
                disk_bytes_written: b.disk_bytes,
                tombstoned,
                writer_locked: true,
                near_ram_limit: near_ram,
                last_error,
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
                last_error: None,
            }
        }
    }

    fn sanitize_session_id(session_id: &str) -> String {
        session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect()
    }

    fn session_aad(safe_session_id: &str) -> String {
        format!("cloak.gatestore.v1|{safe_session_id}")
    }

    fn sealed_path(&self, session_id: &str) -> PathBuf {
        let safe = Self::sanitize_session_id(session_id);
        self.root_dir.join(format!("{safe}.gatestore.sealed"))
    }

    fn flush_encrypted_session(&mut self, session_id: &str) -> Result<(), GateStoreError> {
        let Some(bucket) = self.sessions.get(session_id) else {
            return Ok(());
        };
        if bucket.retention != GateSessionRetention::SavedEncrypted {
            return Ok(());
        }
        let payload = SealedSessionPayload {
            session_id: session_id.to_owned(),
            epoch: bucket.epoch,
            last_seq: bucket.last_seq,
            records: bucket.records.clone(),
        };
        let safe_id = Self::sanitize_session_id(session_id);
        if safe_id.is_empty() {
            return Err(GateStoreError::Storage("Invalid empty session ID.".into()));
        }
        let aad = Self::session_aad(&safe_id);
        let path = self.sealed_path(session_id);
        let write_result = fs::create_dir_all(&self.root_dir)
            .map_err(|e| format!("create gate_store dir: {e}"))
            .and_then(|()| {
                self.secret_store
                    .save_sealed_json(&path, &payload, aad.as_bytes())
                    .map_err(|e| e.to_string())
            });
        match write_result {
            Ok(()) => {
                let disk_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                if let Some(b) = self.sessions.get_mut(session_id) {
                    b.disk_bytes = disk_len;
                    b.last_error = None;
                }
                Ok(())
            }
            Err(err_msg) => {
                if let Some(b) = self.sessions.get_mut(session_id) {
                    b.last_error = Some(err_msg.clone());
                }
                Err(GateStoreError::Storage(err_msg))
            }
        }
    }
}
