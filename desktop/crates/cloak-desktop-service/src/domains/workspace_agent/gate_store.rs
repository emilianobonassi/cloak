//! Host-backed encrypted `GateStore` (`PRD §11.1`):
//! single-writer per session, monotonic `seq`, atomic `epoch` CAS, OS-key AEAD with session AAD,
//! strict RAM-only cap with zero disk spill for unsaved sessions, refcounted blobs, and tombstones.

use chrono::Utc;
use cloak_core::storage::{SecretBacking, SecretStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const MAX_UNSAVED_SESSION_RAM_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateRecordKind {
    Event,
    Record,
    Summary,
    Snapshot,
    Attachment,
    Title,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateSessionRetention {
    SavedEncrypted,
    UnsavedRamOnly,
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SealedSessionPayload {
    session_id: String,
    epoch: u64,
    last_seq: u64,
    records: Vec<GateRecordEntry>,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportedSessionOutcome {
    Inserted,
    AlreadyPresent,
    SkippedTombstoned,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct LegacyGateMetaPayload {
    chat_saving_enabled: Option<bool>,
    #[serde(default)]
    chat_saving_imported: bool,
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

pub struct HostGateStore {
    workspace_root: PathBuf,
    root_dir: PathBuf,
    secret_store: SecretStore,
    sessions: BTreeMap<String, GateSessionBucket>,
    tombstoned_sessions: BTreeSet<String>,
    tombstones_loaded_ok: bool,
    legacy_meta_loaded_ok: bool,
    session_scan_failed: bool,
    unreadable_session_ids: BTreeSet<String>,
    shared_blobs: BTreeMap<String, (Vec<u8>, usize)>,
    load_errors: Vec<String>,
    legacy_chat_saving: Option<bool>,
    legacy_chat_saving_imported: bool,
}

impl HostGateStore {
    pub fn new(workspace_root: &Path) -> Self {
        let mut store = Self::empty(workspace_root);
        store.reload_sealed_sessions();
        store
    }

    fn empty(workspace_root: &Path) -> Self {
        Self {
            workspace_root: workspace_root.to_path_buf(),
            root_dir: workspace_root.join("gate_store"),
            secret_store: SecretStore::new(workspace_root),
            sessions: BTreeMap::new(),
            tombstoned_sessions: BTreeSet::new(),
            tombstones_loaded_ok: true,
            legacy_meta_loaded_ok: true,
            session_scan_failed: false,
            unreadable_session_ids: BTreeSet::new(),
            shared_blobs: BTreeMap::new(),
            load_errors: Vec::new(),
            legacy_chat_saving: None,
            legacy_chat_saving_imported: false,
        }
    }

    // The caller owns this session's write slot. Draft-only writes never copy the transcript.
    pub(super) fn writer(&self, id: &str, transcript: bool) -> Self {
        let mut io = Self::empty(&self.workspace_root);
        io.tombstones_loaded_ok = self.tombstones_loaded_ok;
        io.session_scan_failed = self.session_scan_failed;
        let safe = Self::sanitize_session_id(id);
        if self.unreadable_session_ids.contains(&safe) {
            io.unreadable_session_ids.insert(safe);
        }
        if self.is_tombstoned(id) {
            io.tombstoned_sessions.insert(id.to_owned());
        }
        if transcript && let Some(bucket) = self.sessions.get(id) {
            io.sessions.insert(id.to_owned(), bucket.clone());
        }
        io
    }

    pub(super) fn sidecar_absent(&self, id: &str, suffix: &str) -> bool {
        let path = self.sidecar_path(&Self::sanitize_session_id(id), suffix);
        matches!(path.try_exists(), Ok(false))
    }

    pub(super) fn session_error(&self, id: &str) -> Option<String> {
        self.sessions.get(id)?.last_error.clone()
    }

    pub(super) fn commit_writer(&mut self, io: Self) {
        self.sessions.extend(io.sessions);
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn legacy_chat_saving(&self) -> Option<bool> {
        self.legacy_chat_saving
    }

    pub fn legacy_chat_saving_imported(&self) -> bool {
        self.legacy_chat_saving_imported
    }

    /// Persists the legacy `chat_saving` preference ONLY on first-time import.
    /// Returns `Ok(true)` if applied on first import, `Ok(false)` if already imported so
    /// repeat/resume imports never overwrite the user's live GPUI preference.
    pub fn import_legacy_chat_saving_once(
        &mut self,
        enabled: bool,
    ) -> Result<bool, GateStoreError> {
        if !self.legacy_meta_loaded_ok {
            return Err(GateStoreError::Storage(
                "Could not read previous import preferences. The saved preference was left untouched.".into(),
            ));
        }
        if self.legacy_chat_saving_imported || self.legacy_chat_saving.is_some() {
            return Ok(false);
        }
        let payload = LegacyGateMetaPayload {
            chat_saving_enabled: Some(enabled),
            chat_saving_imported: true,
        };
        let path = self.legacy_meta_path();
        fs::create_dir_all(&self.root_dir)
            .map_err(|e| GateStoreError::Storage(format!("create gate_store dir: {e}")))?;
        self.secret_store
            .save_sealed_json(&path, &payload, Self::legacy_meta_aad().as_bytes())
            .map_err(|e| GateStoreError::Storage(e.to_string()))?;
        self.legacy_chat_saving = Some(enabled);
        self.legacy_chat_saving_imported = true;
        Ok(true)
    }

    pub fn session_records(&self, session_id: &str) -> Option<&[GateRecordEntry]> {
        self.sessions.get(session_id).map(|b| b.records.as_slice())
    }

    /// Inserts an imported legacy session strictly once.
    /// If `session_id` already has persisted/live records in `HostGateStore`, treats the existing
    /// session as authoritative (`AlreadyPresent`) and NEVER replaces `bucket.records` wholesale
    /// or wipes native GPUI events appended after initial import.
    pub fn upsert_imported_session(
        &mut self,
        session_id: &str,
        snapshot_json: String,
        attachment_records_json: Vec<String>,
    ) -> Result<ImportedSessionOutcome, GateStoreError> {
        self.checked_session_id(session_id)?;
        if self.tombstoned_sessions.contains(session_id) {
            return Ok(ImportedSessionOutcome::SkippedTombstoned);
        }
        if self
            .sessions
            .get(session_id)
            .is_some_and(|existing| !existing.records.is_empty())
        {
            return Ok(ImportedSessionOutcome::AlreadyPresent);
        }

        let prev_bucket = self.sessions.get(session_id).cloned();
        self.ensure_session(session_id, GateSessionRetention::SavedEncrypted)?;
        let now = Utc::now().to_rfc3339();
        if let Some(bucket) = self.sessions.get_mut(session_id) {
            bucket.retention = GateSessionRetention::SavedEncrypted;
            let mut next_seq = bucket.last_seq.saturating_add(1);
            let mut next_epoch = bucket.epoch.saturating_add(1);
            bucket.records.push(GateRecordEntry {
                record_id: format!("rec-{session_id}-{next_seq}"),
                session_id: session_id.to_owned(),
                seq: next_seq,
                epoch: next_epoch,
                kind: GateRecordKind::Snapshot,
                payload_json: snapshot_json,
                blob_refs: Vec::new(),
                created_at: now.clone(),
            });
            for att_json in attachment_records_json {
                next_seq = next_seq.saturating_add(1);
                next_epoch = next_epoch.saturating_add(1);
                bucket.records.push(GateRecordEntry {
                    record_id: format!("rec-{session_id}-{next_seq}"),
                    session_id: session_id.to_owned(),
                    seq: next_seq,
                    epoch: next_epoch,
                    kind: GateRecordKind::Attachment,
                    payload_json: att_json,
                    blob_refs: Vec::new(),
                    created_at: now.clone(),
                });
            }
            bucket.last_seq = next_seq;
            bucket.epoch = next_epoch;
            bucket.ram_bytes = bucket
                .records
                .iter()
                .map(|r| r.payload_json.len().saturating_add(128))
                .sum();
        }
        if let Err(err) = self.flush_encrypted_session(session_id) {
            if let Some(prev) = prev_bucket {
                self.sessions.insert(session_id.to_owned(), prev);
            } else {
                self.sessions.remove(session_id);
            }
            return Err(err);
        }
        Ok(ImportedSessionOutcome::Inserted)
    }

    fn reload_sealed_sessions(&mut self) {
        // The loader distinguishes a missing file from inaccessible or corrupt data.
        match self.secret_store.load_sealed_json::<LegacyGateMetaPayload>(
            &self.legacy_meta_path(),
            Self::legacy_meta_aad().as_bytes(),
        ) {
            Ok(Some(meta)) => {
                self.legacy_chat_saving = meta.chat_saving_enabled;
                self.legacy_chat_saving_imported =
                    meta.chat_saving_imported || meta.chat_saving_enabled.is_some();
            }
            Ok(None) => {}
            Err(e) => {
                self.legacy_meta_loaded_ok = false;
                self.load_errors.push(format!(
                    "Could not read saved legacy import preferences: {e}"
                ));
            }
        }
        match self.secret_store.load_sealed_json::<BTreeSet<String>>(
            &self.tombstones_path(),
            Self::tombstones_aad().as_bytes(),
        ) {
            Ok(Some(ids)) => self.tombstoned_sessions = ids,
            Ok(None) => {}
            Err(e) => {
                self.tombstones_loaded_ok = false;
                self.load_errors
                    .push(format!("Could not read deleted-chat history: {e}"));
                // A deleted chat may still have files on disk pending cleanup.
                return;
            }
        }
        let entries = match fs::read_dir(&self.root_dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.session_scan_failed = true;
                self.load_errors
                    .push(format!("Could not read encrypted chat store: {e}"));
                return;
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    if entry
                        .file_name()
                        .as_encoded_bytes()
                        .ends_with(b".gatestore.sealed")
                    {
                        paths.push(entry.path());
                    }
                }
                Err(e) => {
                    self.session_scan_failed = true;
                    self.load_errors
                        .push(format!("Could not list encrypted chats: {e}"));
                    return;
                }
            }
        }
        paths.sort();

        for path in paths {
            let Some(safe_id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".gatestore.sealed"))
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let aad = Self::session_aad(safe_id);
            match self
                .secret_store
                .load_sealed_json::<SealedSessionPayload>(&path, aad.as_bytes())
            {
                Ok(Some(payload)) => {
                    if self.tombstoned_sessions.contains(&payload.session_id) {
                        continue;
                    }
                    if Self::sanitize_session_id(&payload.session_id) != safe_id {
                        self.unreadable_session_ids.insert(safe_id.to_owned());
                        self.load_errors.push(format!(
                            "Ignored sealed chat '{safe_id}': session ID mismatch."
                        ));
                        continue;
                    }
                    let mut prev_seq = 0u64;
                    let valid = payload.records.iter().all(|rec| {
                        let ok = rec.session_id == payload.session_id && rec.seq > prev_seq;
                        prev_seq = rec.seq;
                        ok
                    });
                    if !valid || prev_seq > payload.last_seq {
                        self.unreadable_session_ids.insert(safe_id.to_owned());
                        self.load_errors.push(format!(
                            "Ignored sealed chat '{safe_id}': corrupted sequence order."
                        ));
                        continue;
                    }
                    let ram_bytes = payload
                        .records
                        .iter()
                        .map(|r| r.payload_json.len().saturating_add(128))
                        .sum();
                    let disk_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let sid = payload.session_id;
                    self.sessions.insert(
                        sid.clone(),
                        GateSessionBucket {
                            retention: GateSessionRetention::SavedEncrypted,
                            writer_token: format!("writer-{sid}"),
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
                    self.unreadable_session_ids.insert(safe_id.to_owned());
                    self.load_errors
                        .push(format!("Could not decrypt saved chat '{safe_id}': {e}"));
                }
            }
        }
    }

    pub fn loaded_sessions(&self) -> Vec<(&str, u64, u64, &[GateRecordEntry])> {
        self.sessions
            .iter()
            .filter(|(_, b)| b.retention == GateSessionRetention::SavedEncrypted)
            .map(|(id, b)| (id.as_str(), b.last_seq, b.epoch, b.records.as_slice()))
            .collect()
    }

    pub fn loaded_session(&self, session_id: &str) -> Option<(&str, u64, u64, &[GateRecordEntry])> {
        let (id, b) = self.sessions.get_key_value(session_id)?;
        (b.retention == GateSessionRetention::SavedEncrypted).then_some((
            id.as_str(),
            b.last_seq,
            b.epoch,
            b.records.as_slice(),
        ))
    }

    pub fn load_errors(&self) -> &[String] {
        &self.load_errors
    }

    fn checked_session_id(&self, session_id: &str) -> Result<String, GateStoreError> {
        if !self.tombstones_loaded_ok {
            return Err(GateStoreError::Storage(
                "Could not read the list of deleted chats. Saved history is unavailable.".into(),
            ));
        }
        if self.session_scan_failed {
            return Err(GateStoreError::Storage(
                "Could not list saved chats. Saved history is unavailable.".into(),
            ));
        }
        let safe_id = Self::sanitize_session_id(session_id);
        if self.unreadable_session_ids.contains(&safe_id) {
            return Err(GateStoreError::Storage(format!(
                "Could not read saved chat '{safe_id}'. Its files were left untouched."
            )));
        }
        Ok(safe_id)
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

    pub(crate) fn ensure_session(
        &mut self,
        session_id: &str,
        retention: GateSessionRetention,
    ) -> Result<(String, u64), GateStoreError> {
        if self.tombstoned_sessions.contains(session_id) {
            return Err(GateStoreError::SessionTombstoned(session_id.to_owned()));
        }
        let b = self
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
        Ok((b.writer_token.clone(), b.epoch))
    }

    pub(crate) fn set_session_retention(
        &mut self,
        session_id: &str,
        retention: GateSessionRetention,
    ) -> Result<(), GateStoreError> {
        self.checked_session_id(session_id)?;
        self.ensure_session(session_id, retention)?;
        if retention == GateSessionRetention::UnsavedRamOnly {
            match fs::remove_file(self.sealed_path(session_id)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    let msg = format!("Could not remove encrypted history file: {e}");
                    if let Some(b) = self.sessions.get_mut(session_id) {
                        b.last_error = Some(msg.clone());
                    }
                    return Err(GateStoreError::Storage(msg));
                }
            }
            if let Err(err) = self.remove_sealed_sidecar(session_id, "draft") {
                let msg = err.to_string();
                if let Some(b) = self.sessions.get_mut(session_id) {
                    b.last_error = Some(msg);
                }
                return Err(err);
            }
            if let Some(b) = self.sessions.get_mut(session_id) {
                b.retention = GateSessionRetention::UnsavedRamOnly;
                b.disk_bytes = 0;
                b.last_error = None;
            }
            return Ok(());
        }
        let prev = self.sessions.get_mut(session_id).map(|b| {
            let prev_ret =
                std::mem::replace(&mut b.retention, GateSessionRetention::SavedEncrypted);
            (prev_ret, !b.records.is_empty())
        });
        if let Some((prev_ret, true)) = prev
            && let Err(err) = self.flush_encrypted_session(session_id)
        {
            if let Some(b) = self.sessions.get_mut(session_id) {
                b.retention = prev_ret;
            }
            return Err(err);
        }
        Ok(())
    }

    pub(crate) fn retain_shared_blob(&mut self, bytes: &[u8]) -> String {
        let digest = hex::encode(Sha256::digest(bytes));
        let entry = self
            .shared_blobs
            .entry(digest.clone())
            .or_insert_with(|| (bytes.to_vec(), 0));
        entry.1 = entry.1.saturating_add(1);
        digest
    }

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
        let (token, expected_epoch) = self.ensure_session(session_id, retention)?;
        let bucket = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| GateStoreError::WriterConflict(session_id.to_owned()))?;
        if !saved && bucket.retention == GateSessionRetention::SavedEncrypted {
            bucket.retention = GateSessionRetention::UnsavedRamOnly;
        }
        if bucket.writer_token != token {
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
        let prev_seq = bucket.last_seq;
        let prev_epoch = bucket.epoch;
        let prev_ram = bucket.ram_bytes;
        let next_seq = prev_seq.saturating_add(1);
        let next_epoch = prev_epoch.saturating_add(1);
        bucket.records.push(GateRecordEntry {
            record_id: format!("rec-{session_id}-{next_seq}"),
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
        bucket.ram_bytes = prev_ram.saturating_add(entry_bytes);
        if bucket.retention == GateSessionRetention::SavedEncrypted
            && let Err(err) = self.flush_encrypted_session(session_id)
        {
            if let Some(b) = self.sessions.get_mut(session_id) {
                b.records.pop();
                b.last_seq = prev_seq;
                b.epoch = prev_epoch;
                b.ram_bytes = prev_ram;
            }
            return Err(err);
        }
        Ok((next_seq, next_epoch))
    }

    pub(crate) fn tombstone_delete_session(
        &mut self,
        session_id: &str,
    ) -> Result<(), GateStoreError> {
        self.checked_session_id(session_id)?;
        // Record deletion before removing either file. A failed cleanup can be retried
        // without letting a restart or legacy import restore the conversation.
        let mut next_tombstones = self.tombstoned_sessions.clone();
        next_tombstones.insert(session_id.to_owned());
        let tombstones_path = self.tombstones_path();
        if let Err(err) = fs::create_dir_all(&self.root_dir)
            .map_err(|e| format!("create gate_store dir: {e}"))
            .and_then(|()| {
                self.secret_store
                    .save_sealed_json(
                        &tombstones_path,
                        &next_tombstones,
                        Self::tombstones_aad().as_bytes(),
                    )
                    .map_err(|e| e.to_string())
            })
        {
            if let Some(b) = self.sessions.get_mut(session_id) {
                b.last_error = Some(err.clone());
            }
            return Err(GateStoreError::Storage(err));
        }
        self.tombstoned_sessions = next_tombstones;
        match fs::remove_file(self.sealed_path(session_id)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let msg = format!("Could not delete encrypted chat file: {e}");
                if let Some(b) = self.sessions.get_mut(session_id) {
                    b.last_error = Some(msg.clone());
                }
                return Err(GateStoreError::Storage(msg));
            }
        }
        if let Err(err) = self.remove_sealed_sidecar(session_id, "draft") {
            let msg = err.to_string();
            if let Some(b) = self.sessions.get_mut(session_id) {
                b.last_error = Some(msg);
            }
            return Err(err);
        }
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

    pub(crate) fn tombstoned_sessions(&self) -> &BTreeSet<String> {
        &self.tombstoned_sessions
    }

    pub(crate) fn safe_id_matches(session_id: &str, safe_id: &str) -> bool {
        !safe_id.is_empty() && Self::sanitize_session_id(session_id) == safe_id
    }

    pub(crate) fn save_sealed_sidecar<T: Serialize>(
        &self,
        session_id: &str,
        suffix: &str,
        value: &T,
    ) -> Result<(), GateStoreError> {
        let safe_id = self.checked_session_id(session_id)?;
        if self.is_tombstoned(session_id) {
            return Err(GateStoreError::SessionTombstoned(session_id.to_owned()));
        }
        if safe_id.is_empty() {
            return Err(GateStoreError::Storage("Invalid empty session ID.".into()));
        }
        let path = self.sidecar_path(&safe_id, suffix);
        let aad = Self::sidecar_aad(&safe_id, suffix);
        fs::create_dir_all(&self.root_dir)
            .map_err(|e| GateStoreError::Storage(format!("create gate_store dir: {e}")))?;
        self.secret_store
            .save_sealed_json(&path, value, aad.as_bytes())
            .map_err(|e| GateStoreError::Storage(e.to_string()))
    }

    pub(crate) fn load_sealed_sidecar<T: serde::de::DeserializeOwned>(
        &self,
        session_id: &str,
        suffix: &str,
    ) -> Result<Option<T>, GateStoreError> {
        let safe_id = self.checked_session_id(session_id)?;
        if safe_id.is_empty() || self.is_tombstoned(session_id) {
            return Ok(None);
        }
        let path = self.sidecar_path(&safe_id, suffix);
        let aad = Self::sidecar_aad(&safe_id, suffix);
        self.secret_store
            .load_sealed_json(&path, aad.as_bytes())
            .map_err(|e| GateStoreError::Storage(e.to_string()))
    }

    pub(crate) fn remove_sealed_sidecar(
        &self,
        session_id: &str,
        suffix: &str,
    ) -> Result<(), GateStoreError> {
        let safe_id = self.checked_session_id(session_id)?;
        if safe_id.is_empty() {
            return Ok(());
        }
        let path = self.sidecar_path(&safe_id, suffix);
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(GateStoreError::Storage(format!(
                "Could not remove encrypted sidecar file: {e}"
            ))),
        }
    }

    pub(crate) fn list_sidecar_safe_ids(&self, suffix: &str) -> Vec<String> {
        let tail = format!(".{suffix}.sealed");
        let Ok(entries) = fs::read_dir(&self.root_dir) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|name| name.strip_suffix(&tail).map(str::to_owned))
            .filter(|id| !id.is_empty())
            .collect();
        ids.sort();
        ids
    }

    pub(crate) fn status_for(&self, session_id: &str, default_saved: bool) -> GateStoreStatus {
        let tombstoned = self.tombstoned_sessions.contains(session_id);
        if let Some(b) = self.sessions.get(session_id) {
            let last_error = b.last_error.clone();
            GateStoreStatus {
                session_id: session_id.to_owned(),
                retention: b.retention,
                backing_label: if last_error.is_some() {
                    "Save error · kept in RAM only".into()
                } else {
                    self.backing_label(b.retention)
                },
                record_count: b.records.len(),
                last_seq: b.last_seq,
                epoch: b.epoch,
                ram_bytes_used: b.ram_bytes,
                ram_cap_bytes: MAX_UNSAVED_SESSION_RAM_BYTES,
                disk_bytes_written: b.disk_bytes,
                tombstoned,
                writer_locked: true,
                near_ram_limit: b.retention == GateSessionRetention::UnsavedRamOnly
                    && b.ram_bytes >= (MAX_UNSAVED_SESSION_RAM_BYTES * 8 / 10),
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

    fn legacy_meta_aad() -> &'static str {
        "cloak.gatestore.v1|legacy_meta"
    }

    fn legacy_meta_path(&self) -> PathBuf {
        self.root_dir.join("legacy-import-meta.sealed")
    }

    fn tombstones_aad() -> &'static str {
        "cloak.gatestore.v1|tombstones"
    }

    fn tombstones_path(&self) -> PathBuf {
        self.root_dir.join("tombstones.sealed")
    }

    fn sidecar_aad(safe_session_id: &str, suffix: &str) -> String {
        format!("cloak.gatestore.v1|{safe_session_id}|{suffix}")
    }

    fn sidecar_path(&self, safe_session_id: &str, suffix: &str) -> PathBuf {
        self.root_dir
            .join(format!("{safe_session_id}.{suffix}.sealed"))
    }

    fn sealed_path(&self, session_id: &str) -> PathBuf {
        self.root_dir.join(format!(
            "{}.gatestore.sealed",
            Self::sanitize_session_id(session_id)
        ))
    }

    fn flush_encrypted_session(&mut self, session_id: &str) -> Result<(), GateStoreError> {
        let Some(bucket) = self.sessions.get(session_id) else {
            return Ok(());
        };
        if bucket.retention != GateSessionRetention::SavedEncrypted {
            return Ok(());
        }
        let safe_id = self.checked_session_id(session_id)?;
        if safe_id.is_empty() {
            return Err(GateStoreError::Storage("Invalid empty session ID.".into()));
        }
        let payload = SealedSessionPayload {
            session_id: session_id.to_owned(),
            epoch: bucket.epoch,
            last_seq: bucket.last_seq,
            records: bucket.records.clone(),
        };
        let path = self.sealed_path(session_id);
        let aad = Self::session_aad(&safe_id);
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
