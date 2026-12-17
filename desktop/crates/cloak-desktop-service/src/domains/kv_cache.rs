//! Authoritative runtime owner for:
//! - Encrypted KV prefix cache (`XChaCha20-Poly1305`), requested vs. active mode, and honest shred
//! - Single-source `LocalInferencePolicy` (thinking budget, repetition guard, speculative preference)
//! - Persistent ordinary user-imported local model pins (`<data_dir>/imported-local-models.json`)
//! - Real owner-only `SecretsBroker` socket lifecycle with Lock / `LocalOnly` / `OfflineSession` teardown
//! - `0.11.5` Document-Recipe shelf (`<data_dir>/recipes.sqlite3`), clause matching, comparison,
//!   offline readiness, local/cloud brief drafting, and atomic owner-only report export.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use chrono::Utc;
use cloak_core::encrypted_kv_cache::{
    DEFAULT_KV_CACHE_MAX_BYTES, EncryptedKvCache, KvCacheKeyMode, ShredReport,
};
use cloak_core::local_ai_wave2::{
    RepetitionGuardResult, apply_thinking_budget_to_request, detect_and_trim_repetition_loop,
    guard_completion_json_loops,
};
use cloak_core::local_models_studio::{
    ArtifactFormat, ArtifactProvenance, CompatibilityVerdict, ExecutionProfile, ModelArtifact,
    PinnedArtifactStore, PinnedArtifactStoreData, inspect_local_gguf_file, inspect_local_mlx_dir,
    is_apple_silicon_host,
};
use cloak_core::models::detect_system_memory_gib;
use cloak_core::privacy_shield::PrivacyShield;
use cloak_core::rag::{LocalFolderRagIndex, RagError};
use cloak_core::secrets_broker::{
    ApproverFn, SecretsBroker, SecretsBrokerApprovalSnapshot, SecretsBrokerAuditEntry,
    SecretsBrokerPolicy, resolve_op_path,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::{
    SecretStore, make_owner_only_dir, read_bounded_regular_file_if_present, reject_symlink_path,
    set_owner_only_file_permissions, write_owner_only_atomically,
};
use cloak_platform::OwnerPresenceAuth;
use rand::RngCore;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::domains::model_share::{
    AdoptedLocalModelEntry, available_volume_bytes, compute_imported_model_key,
    load_valid_adopted_local_models_readonly,
};
use crate::domains::workspace_agent::runtime::{imported_model_labels, inspect_imported_model};
use crate::domains::workspace_agent::sha256_hex;
use crate::service::{DesktopService, ServiceInner, wire_to_profile};

const KV_MODE_FILE: &str = "kv-cache-mode.txt";
const KV_SEALED_KEY_FILE: &str = "kv-cache.key.sealed";
const MAX_SEALED_KEY_BYTES: u64 = 16 * 1024;
const KV_SEALED_KEY_AAD: &[u8] = b"regents-cloak/kv-cache-key/v1";
const INFERENCE_POLICY_FILE: &str = "local-inference-policy.json";
const IMPORTED_MODELS_FILE: &str = "imported-local-models.json";
const MAX_IMPORTED_MODELS_BYTES: u64 = 16 * 1024 * 1024;
const RECIPES_DB_FILE: &str = "recipes.sqlite3";

// ============================================================================
// Per-DesktopService isolated runtime registry (zero edits to `service.rs`)
// ============================================================================

struct KvCacheOwnerState {
    data_dir: PathBuf,
    requested_sealed_persist: bool,
    active_mode: KvCacheMode,
    cache: Option<Arc<EncryptedKvCache>>,
    session_key_generation: u64,
    last_error: Option<String>,
}

struct SecretsBrokerSlot {
    broker: Arc<SecretsBroker>,
    base_dir: PathBuf,
    last_error: Option<String>,
}

impl Drop for SecretsBrokerSlot {
    fn drop(&mut self) {
        self.broker.stop();
    }
}

struct ServiceKvSlot {
    kv: Arc<Mutex<KvCacheOwnerState>>,
    kv_op_lock: Arc<Mutex<()>>,
    shred_in_flight: Arc<AtomicBool>,
    inference_policy_lock: Arc<Mutex<()>>,
    inference_policy: Arc<Mutex<Option<LocalInferencePolicy>>>,
    import_lock: Arc<Mutex<()>>,
    secrets_broker: Arc<Mutex<Option<SecretsBrokerSlot>>>,
}

static SERVICE_KV_SLOTS: crate::service::ServiceSlotMap<Arc<ServiceKvSlot>> =
    crate::service::ServiceSlotMap::new();

fn prune_dead_service_kv_slots() {
    SERVICE_KV_SLOTS.prune();
}

fn kv_slot_for_service(svc: &DesktopService) -> Arc<ServiceKvSlot> {
    if let Some(slot) = SERVICE_KV_SLOTS.get(svc) {
        return slot;
    }
    // Do disk I/O before taking the registry lock shared with other profiles.
    let requested = read_requested_kv_sealed_readonly(&svc.data_dir());
    SERVICE_KV_SLOTS.get_or_init(svc, |data_dir| {
        Arc::new(ServiceKvSlot {
            kv: Arc::new(Mutex::new(KvCacheOwnerState {
                data_dir: data_dir.to_path_buf(),
                requested_sealed_persist: requested,
                active_mode: KvCacheMode::Ephemeral,
                cache: None,
                session_key_generation: 1,
                last_error: None,
            })),
            kv_op_lock: Arc::new(Mutex::new(())),
            shred_in_flight: Arc::new(AtomicBool::new(false)),
            inference_policy_lock: Arc::new(Mutex::new(())),
            inference_policy: Arc::new(Mutex::new(None)),
            import_lock: Arc::new(Mutex::new(())),
            secrets_broker: Arc::new(Mutex::new(None)),
        })
    })
}

// ============================================================================
// 1. Encrypted KV Cache Runtime Owner
// ============================================================================

/// Actual live encryption key mode of the KV cache runtime owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KvCacheMode {
    Ephemeral,
    Sealed,
}

impl KvCacheMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ephemeral => "ephemeral",
            Self::Sealed => "sealed",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ephemeral => "Ephemeral session key",
            Self::Sealed => "Sealed (persists across restarts)",
        }
    }
}

/// Authoritative snapshot of the encrypted KV cache runtime owner.
/// Keeps `requested_sealed_persist` strictly distinct from `active_mode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvCacheRuntimeSnapshot {
    pub directory: String,
    pub requested_sealed_persist: bool,
    pub active_mode: KvCacheMode,
    pub entry_count: usize,
    pub used_bytes: u64,
    pub max_bytes: u64,
    pub session_key_generation: u64,
    pub shred_in_flight: bool,
    pub last_error: Option<String>,
}

/// Complete outcome returned by an off-UI-thread KV cache shred.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvCacheShredOutcome {
    pub report: ShredReport,
    pub snapshot: KvCacheRuntimeSnapshot,
}

fn read_requested_kv_sealed_readonly(data_dir: &Path) -> bool {
    let mode_path = data_dir.join(KV_MODE_FILE);
    if reject_symlink_path(&mode_path).is_err() {
        return false;
    }
    read_bounded_regular_file_if_present(&mode_path, 64, "KV cache mode")
        .ok()
        .flatten()
        .and_then(|raw| String::from_utf8(raw).ok())
        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("sealed"))
}

fn scan_kv_dir_readonly(kv_dir: &Path) -> (usize, u64) {
    if reject_symlink_path(kv_dir).is_err() {
        return (0, 0);
    }
    let Ok(rd) = fs::read_dir(kv_dir) else {
        return (0, 0);
    };
    let (mut count, mut bytes) = (0usize, 0u64);
    for ent in rd.flatten().take(4_096) {
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()) == Some("ekv")
            && let Ok(meta) = fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && meta.is_file()
        {
            count += 1;
            bytes = bytes.saturating_add(meta.len());
        }
    }
    (count, bytes)
}

fn load_or_create_sealed_kv_key(data_dir: &Path) -> Result<[u8; 32], String> {
    let key_path = data_dir.join(KV_SEALED_KEY_FILE);
    reject_symlink_path(&key_path).map_err(|e| format!("Refusing unsafe KV key path: {e}"))?;
    let store = SecretStore::new(data_dir);
    if let Some(raw) =
        read_bounded_regular_file_if_present(&key_path, MAX_SEALED_KEY_BYTES, "sealed KV key")
            .map_err(|e| format!("Could not read the sealed cache key: {e}"))?
    {
        let plain = store
            .unprotect(&raw, KV_SEALED_KEY_AAD)
            .map_err(|e| format!("Could not unseal KV cache key: {e}"))?;
        if plain.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&plain);
            return Ok(key);
        }
        return Err("Sealed KV cache key has invalid length; shred to re-initialize.".into());
    }
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    let sealed = store
        .protect(&key, KV_SEALED_KEY_AAD)
        .map_err(|e| format!("Could not seal KV cache key with OS secret store: {e}"))?;
    write_owner_only_atomically(&key_path, &sealed)
        .map_err(|e| format!("Could not save sealed KV key: {e}"))?;
    Ok(key)
}

fn remove_sealed_kv_key(data_dir: &Path) -> Result<(), String> {
    let key_path = data_dir.join(KV_SEALED_KEY_FILE);
    reject_symlink_path(&key_path)
        .map_err(|e| format!("Could not access the sealed cache key: {e}"))?;
    let mut options = fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let mut file = match options.open(&key_path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(format!(
                "Could not open the sealed cache key for removal: {e}"
            ));
        }
    };
    let meta = file
        .metadata()
        .map_err(|e| format!("Could not inspect the sealed cache key: {e}"))?;
    if !meta.is_file() {
        return Err("The sealed cache key is not a regular file.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(
                "The sealed cache key has another file link. It was left unchanged.".into(),
            );
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("The sealed cache key path is redirected. It was left unchanged.".into());
        }
    }
    let len = meta.len().min(MAX_SEALED_KEY_BYTES) as usize;
    file.write_all(&vec![0; len])
        .map_err(|e| format!("Could not clear the sealed cache key: {e}"))?;
    drop(file);
    fs::remove_file(&key_path).map_err(|e| format!("Could not remove the sealed cache key: {e}"))
}

fn snapshot_from_kv_state(st: &KvCacheOwnerState, shred_in_flight: bool) -> KvCacheRuntimeSnapshot {
    let kv_dir = EncryptedKvCache::default_dir(&st.data_dir);
    if let Some(cache) = st.cache.as_ref() {
        let live = cache.status();
        let active_mode = if live.mode == "sealed" {
            KvCacheMode::Sealed
        } else {
            KvCacheMode::Ephemeral
        };
        return KvCacheRuntimeSnapshot {
            directory: live.directory,
            requested_sealed_persist: st.requested_sealed_persist,
            active_mode,
            entry_count: live.entry_count,
            used_bytes: live.used_bytes,
            max_bytes: live.max_bytes,
            session_key_generation: st.session_key_generation,
            shred_in_flight,
            last_error: st.last_error.clone(),
        };
    }
    let (entry_count, used_bytes) = scan_kv_dir_readonly(&kv_dir);
    KvCacheRuntimeSnapshot {
        directory: kv_dir.to_string_lossy().into_owned(),
        requested_sealed_persist: st.requested_sealed_persist,
        active_mode: st.active_mode,
        entry_count,
        used_bytes,
        max_bytes: DEFAULT_KV_CACHE_MAX_BYTES,
        session_key_generation: st.session_key_generation,
        shred_in_flight,
        last_error: st.last_error.clone(),
    }
}

// ============================================================================
// 2. Local Inference Policy (`thinking_budget`, `repetition_guard`, `speculative`)
// ============================================================================

/// Stored speculative decoding preference (backend-dependent; applied at next server load).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalSpeculativeStrategy {
    #[default]
    DflashMtp,
    ExternalDraft,
    Off,
}

impl LocalSpeculativeStrategy {
    pub const fn label(self) -> &'static str {
        match self {
            Self::DflashMtp => "DFlash 2 / MTP",
            Self::ExternalDraft => "External Draft",
            Self::Off => "Off",
        }
    }

    pub fn from_label(label: &str) -> Self {
        match label.trim() {
            "External Draft" => Self::ExternalDraft,
            "Off" => Self::Off,
            _ => Self::DflashMtp,
        }
    }
}

/// Single authoritative local inference policy stored on `DesktopService` and persisted to
/// `<data_dir>/local-inference-policy.json` (`0600` atomic) so `cloak-door` and local chat
/// read the exact same settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalInferencePolicy {
    /// Request-level cap injected via `apply_thinking_budget_to_request` (`0` = disabled).
    pub thinking_budget_tokens: u32,
    /// Post-response guard enforced via `detect_and_trim_repetition_loop`.
    pub repetition_guard_enabled: bool,
    /// Backend-dependent preference (requires compatible draft head on next engine load).
    pub speculative_mode: LocalSpeculativeStrategy,
    /// Backend-dependent preference (requires pinned adapter on next engine load).
    pub lora_unfiltered_enabled: bool,
    /// Backend-dependent preference (requires Nemotron-3.5-Decision-8B installed on disk).
    pub staged_decision_enabled: bool,
}

impl Default for LocalInferencePolicy {
    fn default() -> Self {
        Self {
            thinking_budget_tokens: 2048,
            repetition_guard_enabled: true,
            speculative_mode: LocalSpeculativeStrategy::DflashMtp,
            lora_unfiltered_enabled: false,
            staged_decision_enabled: false,
        }
    }
}

fn load_inference_policy_readonly(data_dir: &Path) -> LocalInferencePolicy {
    let path = data_dir.join(INFERENCE_POLICY_FILE);
    if reject_symlink_path(&path).is_err() {
        return LocalInferencePolicy::default();
    }
    read_bounded_regular_file_if_present(&path, 64 * 1024, "local inference settings")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn save_inference_policy(data_dir: &Path, policy: &LocalInferencePolicy) -> Result<(), String> {
    let path = data_dir.join(INFERENCE_POLICY_FILE);
    reject_symlink_path(&path).map_err(|e| format!("Refusing unsafe policy path: {e}"))?;
    let bytes = serde_json::to_vec_pretty(policy)
        .map_err(|e| format!("Could not serialize local inference policy: {e}"))?;
    write_owner_only_atomically(&path, &bytes)
        .map_err(|e| format!("Could not save local inference policy: {e}"))
}

// ============================================================================
// 3. Persistent Ordinary User-Imported Local Model Pins
// ============================================================================

/// Persisted ordinary user-imported local model entry stored in
/// `<data_dir>/imported-local-models.json` (`0600` atomic) so it survives restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedImportedModel {
    pub model_id: String,
    #[serde(default)]
    pub artifact_id: Option<String>,
    pub display_name: String,
    pub path: String,
    pub format: String,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub quant_label: Option<String>,
    #[serde(default)]
    pub context_length: Option<u32>,
    pub total_bytes: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    pub compatibility: String,
    pub imported_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedImportedModelsFile {
    #[serde(default = "default_import_schema_v1")]
    version: u32,
    models: Vec<PersistedImportedModel>,
}

fn default_import_schema_v1() -> u32 {
    1
}

/// Strictly side-effect-free loader for `<data_dir>/imported-local-models.json`.
/// Never creates files or directories on blank profiles and refuses symlinks.
pub fn load_persisted_imported_models_readonly(data_dir: &Path) -> Vec<PersistedImportedModel> {
    load_persisted_imported_models_checked(data_dir).unwrap_or_default()
}

fn load_persisted_imported_models_checked(
    data_dir: &Path,
) -> Result<Vec<PersistedImportedModel>, String> {
    let path = data_dir.join(IMPORTED_MODELS_FILE);
    reject_symlink_path(&path)
        .map_err(|e| format!("Could not access the imported model list: {e}"))?;
    let Some(bytes) = read_bounded_regular_file_if_present(
        &path,
        MAX_IMPORTED_MODELS_BYTES,
        "imported model list",
    )
    .map_err(|e| format!("Could not read the imported model list: {e}"))?
    else {
        return Ok(Vec::new());
    };
    let invalid = |_: serde_json::Error| {
        "The imported model list is damaged or incomplete. Cloak left the file unchanged."
            .to_owned()
    };
    if bytes.trim_ascii_start().starts_with(b"[") {
        return serde_json::from_slice(&bytes).map_err(invalid);
    }
    let file: PersistedImportedModelsFile = serde_json::from_slice(&bytes).map_err(invalid)?;
    if file.version != 1 {
        return Err(format!(
            "Imported model list version {} is unsupported. The file was left unchanged.",
            file.version
        ));
    }
    Ok(file.models)
}

fn save_persisted_imported_models(
    data_dir: &Path,
    models: &[PersistedImportedModel],
) -> Result<(), String> {
    let path = data_dir.join(IMPORTED_MODELS_FILE);
    reject_symlink_path(&path).map_err(|e| format!("Refusing unsafe imported models path: {e}"))?;
    let payload = PersistedImportedModelsFile {
        version: 1,
        models: models.to_vec(),
    };
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("Could not serialize imported local models: {e}"))?;
    if bytes.len() as u64 > MAX_IMPORTED_MODELS_BYTES {
        return Err(
            "The imported model list would exceed 16 MiB. The file was left unchanged.".into(),
        );
    }
    write_owner_only_atomically(&path, &bytes)
        .map_err(|e| format!("Could not persist imported local models: {e}"))
}

/// Strictly read-only validator used by `model_share::load_valid_adopted_local_models_readonly`
/// so ordinary user-imported local models hydrate cleanly on cold relaunch.
pub(crate) fn load_valid_persisted_imported_entries_readonly(
    data_dir: &Path,
    assigned: &mut BTreeMap<String, PathBuf>,
) -> Vec<AdoptedLocalModelEntry> {
    let saved = load_persisted_imported_models_readonly(data_dir);
    let mut entries = Vec::new();
    for item in saved {
        let raw_path = PathBuf::from(&item.path);
        let Ok(raw_meta) = fs::symlink_metadata(&raw_path) else {
            continue;
        };
        if raw_meta.file_type().is_symlink() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&raw_path) else {
            continue;
        };
        if assigned.values().any(|p| p == &canon) {
            continue;
        }
        let insp = inspect_imported_model(&canon);
        if !insp.installed {
            continue;
        }
        let model_id = if !item.model_id.trim().is_empty() && !assigned.contains_key(&item.model_id)
        {
            item.model_id.clone()
        } else {
            compute_imported_model_key(assigned, &canon)
        };
        assigned.insert(model_id.clone(), canon.clone());
        let (_, fallback_name) = imported_model_labels(&model_id, &canon);
        let display_name = if item.display_name.trim().is_empty() {
            fallback_name
        } else {
            item.display_name
        };
        entries.push(AdoptedLocalModelEntry {
            model_id,
            display_name,
            file_path: canon,
            size_bytes: if item.total_bytes > 0 {
                item.total_bytes
            } else {
                insp.total_bytes
            },
            sha256: item.sha256,
        });
    }
    entries
}

fn read_pinned_artifacts_readonly(data_dir: &Path) -> PinnedArtifactStoreData {
    let path = PinnedArtifactStore::default_path(data_dir);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return PinnedArtifactStoreData::default();
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return PinnedArtifactStoreData::default();
    }
    PinnedArtifactStore::open(data_dir).data
}

fn host_memory_bytes() -> u64 {
    detect_system_memory_gib()
        .unwrap_or(16)
        .saturating_mul(1_073_741_824)
}

// ============================================================================
// 4. Real Secrets & SSH Broker Runtime Snapshot
// ============================================================================

/// Honest live status snapshot for the real `cloak_core::secrets_broker::SecretsBroker`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretsBrokerRuntimeSnapshot {
    pub is_running: bool,
    pub pid: Option<u32>,
    pub base_dir: String,
    pub secrets_socket_path: String,
    pub agent_socket_path: String,
    pub op_cli_path: Option<String>,
    pub upstream_agent_path: String,
    pub upstream_agent_available: bool,
    pub known_hosts_path: String,
    pub known_hosts_count: usize,
    pub configured_ssh_keys_count: usize,
    pub policy_present: bool,
    pub policy_error: Option<String>,
    pub git_signing_only: bool,
    pub active_approvals: Vec<SecretsBrokerApprovalSnapshot>,
    pub recent_audit: Vec<SecretsBrokerAuditEntry>,
    pub last_error: Option<String>,
}

fn broker_base_dir_for_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("op-broker")
}

fn broker_socket_dir_for_data_dir(data_dir: &Path) -> Option<PathBuf> {
    let preferred = broker_base_dir_for_data_dir(data_dir);
    // Keep persistent policy/known_hosts/audit in `data_dir/op-broker`; shorten only the socket
    // directory when `sun_path` (~104-108 bytes) would overflow.
    if preferred.join("secrets.sock.tmp.9999999").as_os_str().len() < 96 {
        return None;
    }
    let tag = &sha256_hex(data_dir.to_string_lossy().as_bytes())[..12];
    #[cfg(unix)]
    let suffix = {
        use std::os::unix::fs::MetadataExt as _;
        let uid = std::fs::metadata(data_dir)
            .or_else(|_| std::fs::metadata(std::env::temp_dir()))
            .map(|m| m.uid())
            .unwrap_or(0);
        format!("ckb-{uid}-{tag}")
    };
    #[cfg(not(unix))]
    let suffix = format!("ckb-{tag}");
    let temp_cand = std::env::temp_dir().join(&suffix);
    #[cfg(unix)]
    if temp_cand.join("secrets.sock.tmp.9999999").as_os_str().len() >= 96 {
        return Some(PathBuf::from("/tmp").join(suffix));
    }
    Some(temp_cand)
}

fn user_home_dir() -> PathBuf {
    cloak_core::storage::user_home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn policy_has_git_signing_only(policy: &SecretsBrokerPolicy) -> bool {
    if policy.ssh_keys.is_empty() {
        return false;
    }
    policy.ssh_keys.iter().all(|k| {
        policy
            .key_settings
            .get(k)
            .is_some_and(|ks| ks.git_signing_only)
    })
}

struct WeakAuthFlagGuard {
    svc_weak: Weak<Mutex<ServiceInner>>,
    armed: bool,
}

impl Drop for WeakAuthFlagGuard {
    fn drop(&mut self) {
        if self.armed
            && let Some(arc) = self.svc_weak.upgrade()
            && let Ok(mut g) = arc.lock()
        {
            g.os_auth_in_progress = false;
        }
    }
}

fn verify_broker_owner_presence(
    svc_weak: &Weak<Mutex<ServiceInner>>,
    owner_presence_auth: &Arc<dyn OwnerPresenceAuth>,
    owner_principal_id: Uuid,
    device_id: &str,
    reason: &str,
) -> (bool, String) {
    let Some(arc) = svc_weak.upgrade() else {
        return (false, "Cloak desktop service stopped.".into());
    };
    let (live_gen, start_lock_epoch) = {
        let mut g = arc.lock().unwrap_or_else(|e| e.into_inner());
        if g.meta.locked {
            return (false, "Cloak session is locked.".into());
        }
        if g.fixture_mode {
            return (
                false,
                "Fixture mode blocks live 1Password/SSH secret approvals.".into(),
            );
        }
        if g.meta.offline_session_enforced {
            return (false, "Offline Session blocks broker approvals.".into());
        }
        if wire_to_profile(&g.meta.security_profile) == SecurityProfile::LocalOnly {
            return (false, "Local only blocks broker approvals.".into());
        }
        if g.os_auth_in_progress {
            return (false, "Owner authentication is already in progress.".into());
        }
        g.os_auth_in_progress = true;
        (g.meta.service_generation, g.presence_lock_epoch)
    };
    let mut guard = WeakAuthFlagGuard {
        svc_weak: Weak::clone(svc_weak),
        armed: true,
    };
    let nonce = Uuid::new_v4().to_string();
    let principal = owner_principal_id.to_string();
    let auth_res = owner_presence_auth
        .verify_presence_evidence(&principal, device_id, reason, live_gen, &nonce);
    guard.armed = false;
    let Some(arc_after) = svc_weak.upgrade() else {
        return (false, "Cloak desktop service stopped.".into());
    };
    let mut g = arc_after.lock().unwrap_or_else(|e| e.into_inner());
    g.os_auth_in_progress = false;
    if g.meta.locked
        || g.meta.offline_session_enforced
        || wire_to_profile(&g.meta.security_profile) == SecurityProfile::LocalOnly
    {
        return (
            false,
            "Cloak posture locked or tightened during approval.".into(),
        );
    }
    match auth_res {
        Ok(payload)
            if payload.verified
                && payload.auth_generation == g.meta.service_generation
                && g.presence_lock_epoch == start_lock_epoch
                && payload.nonce == nonce =>
        {
            (true, "approved".into())
        }
        Ok(_) => (
            false,
            "Owner presence evidence was stale or invalid.".into(),
        ),
        Err(err) => (false, err.to_string()),
    }
}

fn build_secrets_broker(svc: &DesktopService, data_dir: &Path) -> Arc<SecretsBroker> {
    // Capture ONLY Weak<Mutex<ServiceInner>> (NEVER strong DesktopService!) to avoid Arc cycles
    // that would leak ServiceInner and live Unix sockets past DesktopService drop.
    let svc_weak = Arc::downgrade(&svc.inner);
    let owner_presence_auth = Arc::clone(&svc.owner_presence_auth);
    let owner_principal_id = svc.owner_principal_id;
    let device_id = svc.device_id.clone();
    let approver: ApproverFn = Arc::new(move |reason, _timeout_secs| {
        verify_broker_owner_presence(
            &svc_weak,
            &owner_presence_auth,
            owner_principal_id,
            &device_id,
            reason,
        )
    });
    let home = user_home_dir();
    let mut broker = SecretsBroker::new(&home, approver, None);
    broker.base_dir = broker_base_dir_for_data_dir(data_dir);
    broker.socket_dir = broker_socket_dir_for_data_dir(data_dir);
    Arc::new(broker)
}

fn spawn_broker_lifecycle_watchdog(
    svc_weak: Weak<Mutex<ServiceInner>>,
    broker_weak: Weak<SecretsBroker>,
) {
    let _ = std::thread::Builder::new()
        .name("cloak-broker-watchdog".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let Some(broker) = broker_weak.upgrade() else {
                    break;
                };
                if !broker.is_running() {
                    break;
                }
                let should_stop = match svc_weak.upgrade() {
                    None => true,
                    Some(arc) => {
                        let g = arc.lock().unwrap_or_else(|e| e.into_inner());
                        g.meta.locked
                            || g.meta.offline_session_enforced
                            || wire_to_profile(&g.meta.security_profile)
                                == SecurityProfile::LocalOnly
                    }
                };
                if should_stop {
                    broker.stop();
                    if svc_weak.strong_count() == 0 {
                        prune_dead_service_kv_slots();
                    }
                    break;
                }
            }
        });
}

fn snapshot_from_broker(
    broker: &SecretsBroker,
    last_error: Option<String>,
) -> SecretsBrokerRuntimeSnapshot {
    let running = broker.is_running();
    let policy_present = broker.policy_path().is_file();
    let policy = if policy_present {
        broker.load_policy()
    } else {
        SecretsBrokerPolicy::starter("local-desktop")
    };
    let known_hosts_count = if broker.known_hosts_path().is_file() {
        broker.list_known_hosts().len()
    } else {
        0
    };
    let active_approvals = if running {
        broker.active_timed_approvals()
    } else {
        Vec::new()
    };
    let recent_audit = if broker.audit_path().is_file() {
        broker.recent_audit_entries(12)
    } else {
        Vec::new()
    };
    let op_cli_path = resolve_op_path(&policy.op_path);
    let upstream_agent_available = Path::new(&broker.upstream_agent_path).exists();
    SecretsBrokerRuntimeSnapshot {
        is_running: running,
        pid: running.then(std::process::id),
        base_dir: broker.base_dir.to_string_lossy().into_owned(),
        secrets_socket_path: broker.secrets_socket_path().to_string_lossy().into_owned(),
        agent_socket_path: broker.agent_socket_path().to_string_lossy().into_owned(),
        op_cli_path,
        upstream_agent_path: broker.upstream_agent_path.clone(),
        upstream_agent_available,
        known_hosts_path: broker.known_hosts_path().to_string_lossy().into_owned(),
        known_hosts_count,
        configured_ssh_keys_count: policy.ssh_keys.len(),
        policy_present,
        policy_error: policy.error.clone(),
        git_signing_only: policy_has_git_signing_only(&policy),
        active_approvals,
        recent_audit,
        last_error,
    }
}

fn readonly_stopped_broker_snapshot(
    data_dir: &Path,
    last_error: Option<String>,
) -> SecretsBrokerRuntimeSnapshot {
    let base_dir = broker_base_dir_for_data_dir(data_dir);
    let home = user_home_dir();
    let dummy_approver: ApproverFn = Arc::new(|_, _| (false, "stopped".into()));
    let mut broker = SecretsBroker::new(&home, dummy_approver, None);
    broker.base_dir = base_dir;
    broker.socket_dir = broker_socket_dir_for_data_dir(data_dir);
    snapshot_from_broker(&broker, last_error)
}

// ============================================================================
// 5. 0.11.5 Document-Recipe Shelf (`recipes.sqlite3`), Matcher & Reports
// ============================================================================

pub const BUILTIN_RENEWAL_RECIPE_ID: &str = "renewal review";

/// Sample fictional briefs matching `RenewalRecipe.swift:19-23`.
pub const SAMPLE_RECIPE_BRIEFS: &[(&str, &str)] = &[
    (
        "Renewal deadlines",
        "Find auto-renewal clauses, renewal notice windows, and cancellation deadlines across \
         sample residential leases and policies.",
    ),
    (
        "Fees & deductibles",
        "Find monthly rent, late fee terms, deductible amounts, and price increase clauses in \
         fictional service agreements.",
    ),
    (
        "Termination & liability",
        "Find early termination penalties, indemnification, and liability caps across sample \
         vendor contracts.",
    ),
];

/// Saved `0.11.5` document-review recipe persisted in `<data_dir>/recipes.sqlite3`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRecipe {
    #[serde(default)]
    pub id: String,
    pub title: String,
    pub phrases: Vec<String>,
    #[serde(default)]
    pub built_in: bool,
}

/// Wire-compatible SQLite JSON record matching `windows/src-tauri/src/recipes.rs`
/// (`#[serde(deny_unknown_fields)] struct Recipe { title, phrases }`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRecipeWire {
    title: String,
    phrases: Vec<String>,
}

impl DocumentRecipe {
    pub fn built_in_renewal_review() -> Self {
        Self {
            id: BUILTIN_RENEWAL_RECIPE_ID.into(),
            title: "Renewal Review".into(),
            phrases: vec![
                "renew".into(),
                "notice of nonrenewal".into(),
                "roll over".into(),
                "rolls over".into(),
                "extends automatically".into(),
                "automatically extends".into(),
                "successive terms".into(),
                "notice of cancellation".into(),
            ],
            built_in: true,
        }
    }

    pub fn canonical_id(title: &str) -> String {
        fold_match_text(title.trim())
    }

    pub fn validate(title: &str, phrases: Vec<String>) -> Result<Self, String> {
        let clean_title = title.trim();
        let valid_text = |s: &str, max_chars: usize| {
            !s.is_empty() && s.chars().count() <= max_chars && !s.chars().any(char::is_control)
        };
        if !valid_text(clean_title, 80) {
            return Err("Use a recipe title (1–80 characters, no control characters).".into());
        }
        let mut seen = BTreeSet::new();
        let mut clean_phrases = Vec::new();
        for raw in phrases {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !valid_text(trimmed, 100) {
                return Err(
                    "Each search phrase must be 1–100 characters with no control characters."
                        .into(),
                );
            }
            let key = fold_match_text(trimmed);
            if seen.insert(key) {
                clean_phrases.push(trimmed.to_owned());
            }
        }
        if !(1..=12).contains(&clean_phrases.len()) {
            return Err("Use 1–12 non-empty search phrases.".into());
        }
        let id = Self::canonical_id(clean_title);
        Ok(Self {
            built_in: id == BUILTIN_RENEWAL_RECIPE_ID,
            id,
            title: clean_title.to_owned(),
            phrases: clean_phrases,
        })
    }

    pub fn drafting_prompt(brief: &str) -> String {
        format!(
            "Draft a local document-review recipe for this brief.\n{brief}\n\n\
             Fictional example: \"This sample agreement renews annually. Written notice of \
             nonrenewal is due 30 days before expiry.\"\n\
             Return one JSON object containing exactly \"title\" (a short name) and \"phrases\" \
             (1–12 short literal search phrases for relevant clauses). Supply no executable \
             code, file paths, URLs, or other fields."
        )
    }
}

/// Normalizes text case-insensitively and diacritic-insensitively (NFKD + strip combining marks).
fn fold_match_text(input: &str) -> String {
    input
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeClauseHit {
    pub relative_path: String,
    pub citation: String,
    pub passage: String,
    pub matched_phrases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeDocumentMatch {
    pub relative_path: String,
    pub had_text: bool,
    pub hits: Vec<RecipeClauseHit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeRunResult {
    pub folder_root: PathBuf,
    pub folder_name: String,
    pub recipe_id: String,
    pub recipe_title: String,
    pub phrases: Vec<String>,
    pub total_docs: usize,
    pub matched_docs: usize,
    pub total_hits: usize,
    pub sources: Vec<RecipeDocumentMatch>,
    pub ran_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeComparisonEntry {
    pub citation_index: usize,
    pub relative_path: String,
    pub citation: String,
    pub passage: String,
    pub matched_phrases: Vec<String>,
    pub extracted_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipePhraseCoverage {
    pub phrase: String,
    pub matched_documents: Vec<String>,
    pub missing_documents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeComparisonReport {
    pub recipe_title: String,
    pub folder_name: String,
    pub summary: String,
    pub coverage: Vec<RecipePhraseCoverage>,
    pub missing_clause_docs: Vec<String>,
    pub grounded_findings: Vec<RecipeComparisonEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRecipeBriefPreview {
    pub source_brief: String,
    pub destination: String,
    pub privacy_profile: String,
    pub scrubbed_brief: String,
    pub secrets_scrubbed: usize,
    pub request_prompt: String,
    pub wire_preview_json: String,
    pub zero_library_attached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeReadinessCheckItem {
    pub id: &'static str,
    pub label: &'static str,
    pub ready: bool,
    pub detail: String,
}

#[cfg(windows)]
fn reject_reparse_points_in_service(path: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt as _;
    let mut acc = PathBuf::new();
    for comp in path.components() {
        acc.push(comp.as_os_str());
        if matches!(comp, std::path::Component::Normal(_))
            && fs::symlink_metadata(&acc).is_ok_and(|m| m.file_attributes() & 0x400 != 0)
        {
            return Err("Approved folder contains a Windows reparse point and was skipped.".into());
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn reject_reparse_points_in_service(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn open_recipes_db_readonly(data_dir: &Path) -> Result<Option<Connection>, String> {
    let db_path = data_dir.join(RECIPES_DB_FILE);
    if !db_path.exists() {
        return Ok(None);
    }
    reject_symlink_path(&db_path).map_err(|e| format!("Refusing unsafe recipes database: {e}"))?;
    let db = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("Could not open recipes.sqlite3: {e}"))?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("Could not configure recipes.sqlite3 timeout: {e}"))?;
    let has_table: bool = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='recipes'",
            [],
            |_| Ok(true),
        )
        .optional()
        .map_err(|e| format!("Could not inspect recipes.sqlite3 schema: {e}"))?
        .unwrap_or(false);
    Ok(has_table.then_some(db))
}

fn open_recipes_db_for_write(data_dir: &Path) -> Result<Connection, String> {
    make_owner_only_dir(data_dir).map_err(|e| format!("Could not create data dir: {e}"))?;
    let db_path = data_dir.join(RECIPES_DB_FILE);
    reject_symlink_path(&db_path).map_err(|e| format!("Refusing unsafe recipes database: {e}"))?;
    let db = Connection::open(&db_path)
        .map_err(|e| format!("Could not open recipes.sqlite3 for writing: {e}"))?;
    let _ = set_owner_only_file_permissions(&db_path);
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("Could not configure recipes.sqlite3 timeout: {e}"))?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA secure_delete = ON;
         CREATE TABLE IF NOT EXISTS recipes (
             name TEXT PRIMARY KEY,
             document TEXT NOT NULL
         );",
    )
    .map_err(|e| format!("Could not initialize recipes.sqlite3 schema: {e}"))?;
    Ok(db)
}

fn find_matching_recipe_db_keys(
    tx: &rusqlite::Transaction<'_>,
    canonical_id: &str,
) -> Result<Vec<(String, Option<DocumentRecipe>)>, String> {
    let mut stmt = tx
        .prepare("SELECT name, document FROM recipes")
        .map_err(|e| format!("Could not inspect saved recipes: {e}"))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| format!("Could not read saved recipes: {e}"))?;
    let mut matches = Vec::new();
    for row in rows {
        let (db_key, doc) = row.map_err(|e| format!("Could not read recipe row: {e}"))?;
        let parsed = parse_recipe_row(&doc).ok();
        let key_folded = fold_match_text(db_key.trim());
        let matches_id = db_key == canonical_id
            || key_folded == canonical_id
            || parsed.as_ref().is_some_and(|rec| rec.id == canonical_id);
        if matches_id {
            matches.push((db_key, parsed));
        }
    }
    Ok(matches)
}

fn parse_recipe_row(doc: &str) -> Result<DocumentRecipe, String> {
    let mut rec: DocumentRecipe =
        serde_json::from_str(doc).map_err(|e| format!("Invalid saved recipe record: {e}"))?;
    if rec.id.trim().is_empty() {
        rec.id = DocumentRecipe::canonical_id(&rec.title);
    }
    rec.built_in = rec.id == BUILTIN_RENEWAL_RECIPE_ID;
    DocumentRecipe::validate(&rec.title, rec.phrases)
}

/// Strictly side-effect-free reader for `<data_dir>/recipes.sqlite3`.
/// Always returns the built-in **Renewal Review** recipe first, followed by saved custom recipes.
pub fn list_document_recipes_readonly(data_dir: &Path) -> Result<Vec<DocumentRecipe>, String> {
    let builtin = DocumentRecipe::built_in_renewal_review();
    let Some(db) = open_recipes_db_readonly(data_dir)? else {
        return Ok(vec![builtin]);
    };
    let mut stmt = db
        .prepare("SELECT document FROM recipes ORDER BY name ASC")
        .map_err(|e| format!("Could not query recipes.sqlite3: {e}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("Could not read recipes.sqlite3 rows: {e}"))?;
    let mut custom = Vec::new();
    for row in rows {
        let raw = row.map_err(|e| format!("Could not read recipe row: {e}"))?;
        if let Ok(rec) = parse_recipe_row(&raw)
            && rec.id != BUILTIN_RENEWAL_RECIPE_ID
        {
            custom.push(rec);
        }
    }
    let mut all = Vec::with_capacity(custom.len() + 1);
    all.push(builtin);
    all.extend(custom);
    Ok(all)
}

/// Creates or updates a validated custom recipe in `<data_dir>/recipes.sqlite3`.
pub fn save_document_recipe(
    data_dir: &Path,
    title: &str,
    phrases: Vec<String>,
    replacing_id: Option<&str>,
) -> Result<DocumentRecipe, String> {
    let recipe = DocumentRecipe::validate(title, phrases)?;
    if recipe.id == BUILTIN_RENEWAL_RECIPE_ID {
        return Err("Choose a name different from the built-in Renewal Review recipe.".into());
    }
    let replacing_folded = replacing_id.map(DocumentRecipe::canonical_id);
    if replacing_folded.as_deref() == Some(BUILTIN_RENEWAL_RECIPE_ID) {
        return Err("The built-in Renewal Review recipe cannot be modified.".into());
    }
    let mut db = open_recipes_db_for_write(data_dir)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("Could not begin recipe save transaction: {e}"))?;

    let existing_same = find_matching_recipe_db_keys(&tx, &recipe.id)?;
    let is_replacing_same = replacing_folded.as_deref() == Some(recipe.id.as_str());
    if !is_replacing_same
        && existing_same
            .iter()
            .any(|(_, prev)| prev.as_ref() != Some(&recipe))
    {
        return Err("A different saved recipe already uses that name.".into());
    }

    if let Some(old_id) = replacing_folded.as_deref() {
        for (db_key, _) in find_matching_recipe_db_keys(&tx, old_id)? {
            tx.execute("DELETE FROM recipes WHERE name = ?1", params![db_key])
                .map_err(|e| format!("Could not replace prior recipe entry: {e}"))?;
        }
    }
    for (db_key, _) in existing_same {
        if db_key != recipe.id {
            tx.execute("DELETE FROM recipes WHERE name = ?1", params![db_key])
                .map_err(|e| format!("Could not normalize existing recipe key: {e}"))?;
        }
    }

    let wire = StoredRecipeWire {
        title: recipe.title.clone(),
        phrases: recipe.phrases.clone(),
    };
    let doc = serde_json::to_string(&wire)
        .map_err(|e| format!("Could not serialize recipe JSON: {e}"))?;
    tx.execute(
        "INSERT INTO recipes(name, document) VALUES(?1, ?2) \
         ON CONFLICT(name) DO UPDATE SET document = excluded.document",
        params![&recipe.id, &doc],
    )
    .map_err(|e| format!("Could not save recipe to recipes.sqlite3: {e}"))?;
    tx.commit()
        .map_err(|e| format!("Could not commit recipe save transaction: {e}"))?;
    Ok(recipe)
}

/// Deletes a custom recipe from `<data_dir>/recipes.sqlite3`.
pub fn delete_document_recipe(data_dir: &Path, id: &str) -> Result<bool, String> {
    let target = DocumentRecipe::canonical_id(id);
    if target.is_empty() {
        return Ok(false);
    }
    if target == BUILTIN_RENEWAL_RECIPE_ID {
        return Err("The built-in Renewal Review recipe cannot be deleted.".into());
    }
    let mut db = open_recipes_db_for_write(data_dir)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("Could not begin recipe delete transaction: {e}"))?;
    let matching_keys = find_matching_recipe_db_keys(&tx, &target)?;
    let mut deleted = 0usize;
    for (db_key, _) in matching_keys {
        deleted += tx
            .execute("DELETE FROM recipes WHERE name = ?1", params![db_key])
            .map_err(|e| format!("Could not delete recipe: {e}"))?;
    }
    tx.commit()
        .map_err(|e| format!("Could not commit recipe delete transaction: {e}"))?;
    Ok(deleted > 0)
}

/// Runs a `DocumentRecipe` across an approved collection folder using `LocalFolderRagIndex`.
pub fn run_document_recipe_on_folder(
    folder_root: &Path,
    recipe: &DocumentRecipe,
) -> Result<RecipeRunResult, String> {
    if !folder_root.is_absolute() {
        return Err("Approved collection path must be an absolute directory path.".into());
    }
    reject_symlink_path(folder_root)
        .map_err(|_| "Approved folder contains a symbolic link or parent traversal.".to_owned())?;
    reject_reparse_points_in_service(folder_root)?;
    let meta = fs::symlink_metadata(folder_root).map_err(|_| {
        format!(
            "Approved folder is unavailable ({}).",
            folder_root.display()
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("Approved folder is a symbolic link or not a regular directory.".into());
    }
    let canon = fs::canonicalize(folder_root).map_err(|_| {
        format!(
            "Could not resolve approved folder ({}).",
            folder_root.display()
        )
    })?;
    let mut index = LocalFolderRagIndex::in_memory()
        .map_err(|e: RagError| format!("Could not open local document index: {e}"))?;
    let summary = index
        .add_and_index_folder(&canon)
        .map_err(|e| format!("Could not index approved collection: {e}"))?;
    let docs = index
        .library_documents(&summary.id)
        .map_err(|e| format!("Could not read indexed collection passages: {e}"))?;

    let folded_phrases: Vec<(String, String)> = recipe
        .phrases
        .iter()
        .map(|p| (p.clone(), fold_match_text(p)))
        .collect();
    let mut sources = Vec::with_capacity(docs.len());
    let (mut matched_docs, mut total_hits) = (0usize, 0usize);
    for doc in docs {
        let had_text = !doc.passages.is_empty();
        let mut hits = Vec::new();
        for p in doc.passages {
            let folded_body = fold_match_text(&p.text);
            let matched_phrases: Vec<String> = folded_phrases
                .iter()
                .filter(|(_, fp)| !fp.is_empty() && folded_body.contains(fp.as_str()))
                .map(|(orig, _)| orig.clone())
                .collect();
            if !matched_phrases.is_empty() {
                hits.push(RecipeClauseHit {
                    relative_path: doc.relative_path.clone(),
                    citation: p.citation,
                    passage: p.text,
                    matched_phrases,
                });
            }
        }
        if !hits.is_empty() {
            matched_docs += 1;
            total_hits = total_hits.saturating_add(hits.len());
        }
        sources.push(RecipeDocumentMatch {
            relative_path: doc.relative_path,
            had_text,
            hits,
        });
    }
    let total_docs = sources.len();
    Ok(RecipeRunResult {
        folder_root: canon,
        folder_name: summary.name,
        recipe_id: recipe.id.clone(),
        recipe_title: recipe.title.clone(),
        phrases: recipe.phrases.clone(),
        total_docs,
        matched_docs,
        total_hits,
        sources,
        ran_at: Utc::now().format("%Y-%m-%d %H:%M UTC").to_string(),
    })
}

fn extract_key_terms_from_passage(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = BTreeSet::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    for (idx, w) in words.iter().enumerate() {
        let cleaned = w.trim_matches([',', '.', ';', ':', '(', ')']);
        if (cleaned.starts_with('$') || cleaned.ends_with('%'))
            && cleaned.chars().any(|c| c.is_ascii_digit())
            && seen.insert(cleaned.to_ascii_lowercase())
        {
            terms.push(cleaned.to_owned());
        } else if cleaned.chars().all(|c| c.is_ascii_digit())
            && !cleaned.is_empty()
            && let Some(next) = words.get(idx + 1)
        {
            let unit = next
                .trim_matches([',', '.', ';', ':', '(', ')'])
                .to_ascii_lowercase();
            if matches!(
                unit.as_str(),
                "day" | "days" | "month" | "months" | "year" | "years" | "week" | "weeks" | "usd"
            ) {
                let phrase = format!("{cleaned} {unit}");
                if seen.insert(phrase.clone()) {
                    terms.push(phrase);
                }
            }
        }
        if terms.len() >= 6 {
            break;
        }
    }
    terms
}

/// Builds a deterministic, grounded cross-document comparison over a `RecipeRunResult`.
pub fn build_recipe_comparison(run: &RecipeRunResult) -> RecipeComparisonReport {
    let all_doc_names: Vec<String> = run
        .sources
        .iter()
        .map(|s| s.relative_path.clone())
        .collect();
    let mut coverage = Vec::with_capacity(run.phrases.len());
    for phrase in &run.phrases {
        let mut matched_documents = Vec::new();
        let mut missing_documents = Vec::new();
        for src in &run.sources {
            let has_phrase = src
                .hits
                .iter()
                .any(|h| h.matched_phrases.iter().any(|mp| mp == phrase));
            if has_phrase {
                matched_documents.push(src.relative_path.clone());
            } else {
                missing_documents.push(src.relative_path.clone());
            }
        }
        coverage.push(RecipePhraseCoverage {
            phrase: phrase.clone(),
            matched_documents,
            missing_documents,
        });
    }
    let missing_clause_docs: Vec<String> = run
        .sources
        .iter()
        .filter(|s| s.hits.is_empty())
        .map(|s| s.relative_path.clone())
        .collect();

    let mut grounded_findings = Vec::new();
    let mut idx = 1usize;
    for src in &run.sources {
        for hit in &src.hits {
            grounded_findings.push(RecipeComparisonEntry {
                citation_index: idx,
                relative_path: hit.relative_path.clone(),
                citation: hit.citation.clone(),
                passage: hit.passage.clone(),
                matched_phrases: hit.matched_phrases.clone(),
                extracted_terms: extract_key_terms_from_passage(&hit.passage),
            });
            idx += 1;
        }
    }

    let summary = if all_doc_names.is_empty() {
        format!(
            "No supported documents were indexed in '{}'.",
            run.folder_name
        )
    } else if grounded_findings.is_empty() {
        format!(
            "Checked {} document(s) in '{}' for '{}': 0 matching clauses found.",
            run.total_docs, run.folder_name, run.recipe_title
        )
    } else {
        format!(
            "Compared {} document(s) in '{}' for '{}': {} matching clause(s) across {} \
             document(s); {} document(s) had no matching clause.",
            run.total_docs,
            run.folder_name,
            run.recipe_title,
            run.total_hits,
            run.matched_docs,
            missing_clause_docs.len()
        )
    };

    RecipeComparisonReport {
        recipe_title: run.recipe_title.clone(),
        folder_name: run.folder_name.clone(),
        summary,
        coverage,
        missing_clause_docs,
        grounded_findings,
    }
}

/// Formats a `RecipeRunResult` + optional cross-document comparison as Markdown.
pub fn format_recipe_report_markdown(
    run: &RecipeRunResult,
    comparison: Option<&RecipeComparisonReport>,
) -> String {
    let mut out = format!(
        "# {} — Cloak Local Recipe Report\n\n\
         - **Collection:** {}\n\
         - **Ran at:** {}\n\
         - **Search phrases:** {}\n\
         - **Documents matched:** {} / {} ({} matching clauses)\n\n",
        run.recipe_title,
        run.folder_name,
        run.ran_at,
        run.phrases.join(" · "),
        run.matched_docs,
        run.total_docs,
        run.total_hits
    );
    if let Some(cmp) = comparison {
        out.push_str("## Cross-Document Comparison\n\n");
        out.push_str(&cmp.summary);
        out.push_str("\n\n");
        if !cmp.missing_clause_docs.is_empty() {
            out.push_str("### Documents Missing Matching Clauses\n");
            for doc in &cmp.missing_clause_docs {
                out.push_str(&format!("- `{doc}`\n"));
            }
            out.push('\n');
        }
        if !cmp.grounded_findings.is_empty() {
            out.push_str("### Cited Findings\n");
            for f in &cmp.grounded_findings {
                let terms = if f.extracted_terms.is_empty() {
                    String::new()
                } else {
                    format!(" · Terms: {}", f.extracted_terms.join(", "))
                };
                out.push_str(&format!(
                    "- **[{}]** `{}` (`{}`) — matched: {}{terms}\n",
                    f.citation_index,
                    f.relative_path,
                    f.citation,
                    f.matched_phrases.join(", ")
                ));
            }
            out.push('\n');
        }
    }
    out.push_str("## Matching Passages by Document\n\n");
    for src in &run.sources {
        out.push_str(&format!("### {}\n\n", src.relative_path));
        if src.hits.is_empty() {
            let note = if src.had_text {
                "No matching clause found in indexed passages. Review the original."
            } else {
                "No readable passages. Review the original."
            };
            out.push_str(&format!("_{note}_\n\n"));
        } else {
            for hit in &src.hits {
                out.push_str(&format!(
                    "**{}** (matched: {})\n\n> {}\n\n",
                    hit.citation,
                    hit.matched_phrases.join(", "),
                    hit.passage.replace('\n', "\n> ")
                ));
            }
        }
    }
    out
}

/// Formats a `RecipeRunResult` + optional cross-document comparison as pretty JSON.
pub fn format_recipe_report_json(
    run: &RecipeRunResult,
    comparison: Option<&RecipeComparisonReport>,
) -> Result<String, String> {
    let payload = serde_json::json!({
        "schemaVersion": 1,
        "run": run,
        "comparison": comparison,
    });
    serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("Could not serialize recipe report JSON: {e}"))
}

/// Atomically writes a recipe report with owner-only (`0600`) permissions, refusing symlinks.
pub fn export_recipe_report_atomic(path: &Path, bytes: &[u8]) -> Result<u64, String> {
    reject_symlink_path(path).map_err(|e| format!("Refusing unsafe export path: {e}"))?;
    write_owner_only_atomically(path, bytes)
        .map_err(|e| format!("Could not write recipe report: {e}"))?;
    Ok(bytes.len() as u64)
}

/// Deterministic 100% offline brief -> validated `DocumentRecipe` drafter (zero network egress).
pub fn draft_recipe_locally_from_brief(brief: &str) -> Result<DocumentRecipe, String> {
    let trimmed = brief.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 2_000 {
        return Err("Describe what clauses to find in 1–2,000 characters first.".into());
    }
    let lower = fold_match_text(trimmed);
    let mut phrases: Vec<String> = Vec::new();
    let domain_rules: &[(&[&str], &[&str])] = &[
        (
            &["renew", "evergreen", "roll over", "auto-renew"],
            &[
                "renew",
                "auto-renew",
                "notice of nonrenewal",
                "roll over",
                "extends automatically",
            ],
        ),
        (
            &["notice", "cancel", "deadline", "window"],
            &["written notice", "notice of cancellation", "days prior"],
        ),
        (
            &["rent", "fee", "late fee", "price", "increase"],
            &["monthly rent", "late fee", "price increase", "fee"],
        ),
        (
            &["deductible", "premium", "coverage", "policy"],
            &["deductible", "premium", "coverage limit"],
        ),
        (
            &["terminat", "penalty", "early termination"],
            &["early termination", "termination fee", "terminate"],
        ),
        (
            &["indemnif", "liability", "cap", "damages"],
            &[
                "indemnify",
                "indemnification",
                "limitation of liability",
                "liability cap",
            ],
        ),
        (
            &["confidential", "nda", "non-disclosure", "secret"],
            &["confidential", "non-disclosure", "proprietary information"],
        ),
        (
            &["arbitrat", "governing law", "jurisdiction", "venue"],
            &["arbitration", "governing law", "jurisdiction"],
        ),
    ];
    for (triggers, candidates) in domain_rules {
        if triggers.iter().any(|t| lower.contains(t)) {
            for cand in *candidates {
                if !phrases.iter().any(|p| p.eq_ignore_ascii_case(cand)) {
                    phrases.push((*cand).to_owned());
                }
            }
        }
    }
    if phrases.is_empty() {
        let stop: BTreeSet<&str> = [
            "find",
            "across",
            "sample",
            "fictional",
            "clauses",
            "clause",
            "document",
            "documents",
            "terms",
            "about",
            "with",
            "that",
            "this",
            "from",
            "into",
            "their",
            "your",
            "check",
            "review",
            "search",
            "agreement",
            "agreements",
            "contract",
            "contracts",
            "policies",
            "policy",
            "leases",
            "lease",
        ]
        .into_iter()
        .collect();
        for seg in trimmed.split([',', ';', '\n']) {
            let words: Vec<&str> = seg
                .split_whitespace()
                .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-'))
                .filter(|w| w.len() >= 3 && !stop.contains(w.to_ascii_lowercase().as_str()))
                .collect();
            if !words.is_empty() {
                let candidate = words.into_iter().take(3).collect::<Vec<_>>().join(" ");
                if !candidate.is_empty()
                    && !phrases.iter().any(|p| p.eq_ignore_ascii_case(&candidate))
                {
                    phrases.push(candidate);
                }
            }
            if phrases.len() >= 6 {
                break;
            }
        }
    }
    phrases.truncate(12);
    if phrases.is_empty() {
        return Err(
            "Could not extract search phrases from this brief; add concrete clause terms.".into(),
        );
    }
    let raw_title = trimmed
        .split(['.', '\n', ','])
        .next()
        .unwrap_or("Custom Recipe")
        .trim();
    let short_title: String = raw_title
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(64)
        .collect();
    let title = if short_title.is_empty()
        || DocumentRecipe::canonical_id(&short_title) == BUILTIN_RENEWAL_RECIPE_ID
    {
        "Custom Clause Review".into()
    } else {
        short_title
    };
    DocumentRecipe::validate(&title, phrases)
}

/// Builds an honest, Privacy-Shield-checked cloud brief preview gated strictly by Security Profile.
/// Blocked in `LocalOnly` and `OfflineSession`; refuses briefs containing unremoved secrets.
pub fn prepare_cloud_recipe_brief_preview(
    brief: &str,
    profile: SecurityProfile,
    offline_session_enforced: bool,
) -> Result<CloudRecipeBriefPreview, String> {
    if offline_session_enforced {
        return Err(
            "Cloud recipe brief preview is blocked while Offline Session is enabled. \
             Use Draft Locally or Write Manually."
                .into(),
        );
    }
    if profile == SecurityProfile::LocalOnly {
        return Err(
            "Local only blocks all cloud recipe drafting. Switch to Anonymous cloud or \
             Private cloud, or use Draft Locally."
                .into(),
        );
    }
    let trimmed = brief.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 2_000 {
        return Err("Describe the recipe brief in 1–2,000 characters.".into());
    }
    let detected = PrivacyShield::detect_secrets(trimmed);
    if !detected.is_empty() {
        let kinds: Vec<String> = detected
            .into_iter()
            .map(|h| h.kind)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        return Err(format!(
            "Secret detected ({}). Remove credentials from this brief before previewing or \
             sending to a cloud model.",
            kinds.join(", ")
        ));
    }
    let (scrubbed_brief, secrets_scrubbed) = PrivacyShield::scrub_secrets(trimmed);
    let request_prompt = DocumentRecipe::drafting_prompt(&scrubbed_brief);
    let wire_payload = serde_json::json!({
        "route": "near",
        "messages": [{ "role": "user", "content": request_prompt }],
        "stream": false,
        "attachments": [],
    });
    let wire_preview_json = serde_json::to_string_pretty(&wire_payload)
        .map_err(|e| format!("Could not build cloud brief preview: {e}"))?;
    let privacy_profile = match profile {
        SecurityProfile::LocalOnly => "Local only",
        SecurityProfile::AnonCloud => "Anonymous cloud (NEAR TEE)",
        SecurityProfile::PrivateCloud => "Private cloud (NEAR TEE)",
    };
    Ok(CloudRecipeBriefPreview {
        source_brief: trimmed.to_owned(),
        destination: "NEAR Cloud (reviewed brief only — zero Library files attached)".into(),
        privacy_profile: privacy_profile.into(),
        scrubbed_brief,
        secrets_scrubbed,
        request_prompt,
        wire_preview_json,
        zero_library_attached: true,
    })
}

// ============================================================================
// DesktopService Domain Methods
// ============================================================================

impl DesktopService {
    fn unlocked_generation_for(&self, action: &str) -> Result<u64, String> {
        let g = self.inner.lock().expect("service lock");
        if g.meta.locked {
            return Err(format!("Unlock Cloak before {action}."));
        }
        Ok(g.meta.service_generation)
    }

    fn require_unlocked_same_gen(&self, expected: u64) -> Result<(), String> {
        let g = self.inner.lock().expect("service lock");
        if g.meta.locked || g.meta.service_generation != expected {
            return Err(
                "Cloak locked or changed sessions. Try again in an unlocked window.".into(),
            );
        }
        Ok(())
    }

    // --- Encrypted KV Cache Runtime Owner ---

    /// Strictly side-effect-free snapshot of the single KV cache runtime owner.
    pub fn kv_cache_snapshot(&self) -> KvCacheRuntimeSnapshot {
        let slot = kv_slot_for_service(self);
        let in_flight = slot.shred_in_flight.load(Ordering::Acquire);
        let st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
        snapshot_from_kv_state(&st, in_flight)
    }

    /// Switches requested KV cache persistence (`Sealed` vs. `Ephemeral`) on the single runtime
    /// owner. Never claims `active_mode == Sealed` unless the OS-sealed key actually initialized.
    pub fn kv_cache_set_sealed_persist(
        &self,
        persist: bool,
    ) -> Result<KvCacheRuntimeSnapshot, String> {
        let expected_gen = self.unlocked_generation_for("changing KV cache persistence")?;
        let slot = kv_slot_for_service(self);
        let _op_guard = slot.kv_op_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.require_unlocked_same_gen(expected_gen)?;
        let data_dir = self.data_dir();
        let kv_dir = EncryptedKvCache::default_dir(&data_dir);
        let mode_path = data_dir.join(KV_MODE_FILE);
        reject_symlink_path(&mode_path)
            .map_err(|e| format!("Refusing unsafe KV cache mode path: {e}"))?;
        reject_symlink_path(&kv_dir)
            .map_err(|e| format!("Refusing unsafe KV cache directory: {e}"))?;

        if persist {
            write_owner_only_atomically(&mode_path, b"sealed")
                .map_err(|e| format!("Could not save KV cache preference: {e}"))?;
            let prior_ephemeral_handle = {
                let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
                st.requested_sealed_persist = true;
                (st.active_mode == KvCacheMode::Ephemeral)
                    .then(|| st.cache.clone())
                    .flatten()
            };
            let key = match load_or_create_sealed_kv_key(&data_dir) {
                Ok(k) => k,
                Err(err) => {
                    let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_mode = KvCacheMode::Ephemeral;
                    st.last_error = Some(err.clone());
                    return Err(err);
                }
            };
            // Shred orphaned ephemeral-key blobs before opening sealed mode so undecryptable
            // blobs from the previous ephemeral key do not remain counted under sealed mode.
            if let Some(prev_eph) = prior_ephemeral_handle {
                let rep = prev_eph.shred_all_detailed();
                if rep.failed > 0 {
                    let err = rep.first_error.unwrap_or_else(|| {
                        format!(
                            "Could not clear {} ephemeral KV cache blob(s) before sealing.",
                            rep.failed
                        )
                    });
                    let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_mode = KvCacheMode::Ephemeral;
                    st.last_error = Some(err.clone());
                    return Err(err);
                }
            }
            let opened = EncryptedKvCache::open(
                &kv_dir,
                DEFAULT_KV_CACHE_MAX_BYTES,
                KvCacheKeyMode::Sealed(key),
            )
            .map_err(|e| format!("Could not open sealed KV cache: {e}"));
            match opened {
                Ok(cache) => {
                    let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
                    st.cache = Some(Arc::new(cache));
                    st.active_mode = KvCacheMode::Sealed;
                    st.requested_sealed_persist = true;
                    st.session_key_generation = st.session_key_generation.saturating_add(1);
                    st.last_error = None;
                    let in_flight = slot.shred_in_flight.load(Ordering::Acquire);
                    Ok(snapshot_from_kv_state(&st, in_flight))
                }
                Err(err) => {
                    let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_mode = KvCacheMode::Ephemeral;
                    st.last_error = Some(err.clone());
                    Err(err)
                }
            }
        } else {
            write_owner_only_atomically(&mode_path, b"ephemeral")
                .map_err(|e| format!("Could not save KV cache preference: {e}"))?;
            let existing_handle = {
                let st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
                st.cache.clone()
            };
            let mut key_err = remove_sealed_kv_key(&data_dir).err();
            let next_cache = if let Some(h) = existing_handle {
                let rep = h.shred_all_detailed();
                if rep.failed > 0 && key_err.is_none() {
                    key_err = rep.first_error.or_else(|| {
                        Some(format!(
                            "{} KV cache file(s) could not be removed.",
                            rep.failed
                        ))
                    });
                }
                Some(h)
            } else if kv_dir.is_dir() {
                match EncryptedKvCache::open(
                    &kv_dir,
                    DEFAULT_KV_CACHE_MAX_BYTES,
                    KvCacheKeyMode::Ephemeral,
                ) {
                    Ok(c) => {
                        let rep = c.shred_all_detailed();
                        if rep.failed > 0 && key_err.is_none() {
                            key_err = rep.first_error;
                        }
                        Some(Arc::new(c))
                    }
                    Err(e) => {
                        if key_err.is_none() {
                            key_err = Some(e.to_string());
                        }
                        None
                    }
                }
            } else {
                None
            };
            let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
            st.requested_sealed_persist = false;
            st.active_mode = KvCacheMode::Ephemeral;
            st.cache = next_cache;
            st.session_key_generation = st.session_key_generation.saturating_add(1);
            st.last_error = key_err.clone();
            let in_flight = slot.shred_in_flight.load(Ordering::Acquire);
            if let Some(err) = key_err {
                return Err(err);
            }
            Ok(snapshot_from_kv_state(&st, in_flight))
        }
    }

    /// Shreds all encrypted KV cache blobs through the single runtime owner (never a throwaway
    /// `Ephemeral` handle), records honest partial failures, rotates the live session key, and
    /// re-reads real remaining disk entries/bytes.
    pub fn kv_cache_shred_all(&self) -> Result<KvCacheShredOutcome, String> {
        let expected_gen = self.unlocked_generation_for("shredding the encrypted KV cache")?;
        let slot = kv_slot_for_service(self);
        if slot
            .shred_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("Encrypted KV cache shred is already in progress.".into());
        }
        let _in_flight_guard = crate::service::AtomicFlagResetGuard(&slot.shred_in_flight);
        let _op_guard = slot.kv_op_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.require_unlocked_same_gen(expected_gen)?;
        let data_dir = self.data_dir();
        let kv_dir = EncryptedKvCache::default_dir(&data_dir);

        let mut kv_dir_err: Option<String> = None;
        let handle = if let Err(err) = reject_symlink_path(&kv_dir) {
            kv_dir_err = Some(format!("kv-cache directory: {err}"));
            None
        } else {
            let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = st.cache.as_ref() {
                Some(Arc::clone(existing))
            } else if fs::symlink_metadata(&kv_dir)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
            {
                let opened = EncryptedKvCache::open(
                    &kv_dir,
                    DEFAULT_KV_CACHE_MAX_BYTES,
                    KvCacheKeyMode::Ephemeral,
                )
                .map_err(|e| format!("Could not open KV cache directory for shred: {e}"))?;
                let arc = Arc::new(opened);
                st.cache = Some(Arc::clone(&arc));
                Some(arc)
            } else {
                None
            }
        };

        let mut report = if let Some(h) = handle.as_ref() {
            h.shred_all_detailed()
        } else {
            ShredReport {
                removed: 0,
                failed: usize::from(kv_dir_err.is_some()),
                remaining_entries: 0,
                remaining_bytes: 0,
                first_error: kv_dir_err,
            }
        };

        if let Err(err) = remove_sealed_kv_key(&data_dir) {
            report.failed = report.failed.saturating_add(1);
            if report.first_error.is_none() {
                report.first_error = Some(err);
            }
        }
        let mode_path = data_dir.join(KV_MODE_FILE);
        match fs::symlink_metadata(&mode_path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                report.failed = report.failed.saturating_add(1);
                if report.first_error.is_none() {
                    report.first_error =
                        Some("kv-cache-mode.txt: refusing symlinked preference file.".into());
                }
            }
            Ok(_) => {
                if let Err(err) = reject_symlink_path(&mode_path)
                    .and_then(|()| write_owner_only_atomically(&mode_path, b"ephemeral"))
                {
                    report.failed = report.failed.saturating_add(1);
                    if report.first_error.is_none() {
                        report.first_error = Some(format!("kv-cache-mode.txt: {err}"));
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                report.failed = report.failed.saturating_add(1);
                if report.first_error.is_none() {
                    report.first_error = Some(format!("kv-cache-mode.txt: {err}"));
                }
            }
        }

        let actual_requested_sealed = read_requested_kv_sealed_readonly(&data_dir);
        let snapshot = {
            let mut st = slot.kv.lock().unwrap_or_else(|e| e.into_inner());
            st.requested_sealed_persist = actual_requested_sealed;
            st.active_mode = KvCacheMode::Ephemeral;
            st.session_key_generation = st.session_key_generation.saturating_add(1);
            st.last_error = report.first_error.clone();
            snapshot_from_kv_state(&st, false)
        };
        Ok(KvCacheShredOutcome { report, snapshot })
    }

    // --- Local Inference Policy ---

    /// Strictly read-only snapshot of the single `LocalInferencePolicy`.
    pub fn local_inference_policy(&self) -> LocalInferencePolicy {
        let slot = kv_slot_for_service(self);
        let mut guard = slot
            .inference_policy
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            return cached.clone();
        }
        let loaded = load_inference_policy_readonly(&self.data_dir());
        *guard = Some(loaded.clone());
        loaded
    }

    /// Serialized, field-scoped update of `LocalInferencePolicy` (Invariant #3: concurrent
    /// control changes never clobber each other).
    pub fn update_local_inference_policy(
        &self,
        mutate: impl FnOnce(&mut LocalInferencePolicy),
    ) -> Result<LocalInferencePolicy, String> {
        let expected_gen = self.unlocked_generation_for("updating local inference settings")?;
        let slot = kv_slot_for_service(self);
        let _lock = slot
            .inference_policy_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.require_unlocked_same_gen(expected_gen)?;
        let data_dir = self.data_dir();
        let mut next = {
            let guard = slot
                .inference_policy
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard
                .clone()
                .unwrap_or_else(|| load_inference_policy_readonly(&data_dir))
        };
        mutate(&mut next);
        self.require_unlocked_same_gen(expected_gen)?;
        save_inference_policy(&data_dir, &next)?;
        let mut guard = slot
            .inference_policy
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = Some(next.clone());
        Ok(next)
    }

    /// Applies the active `thinking_budget_tokens` policy onto an OpenAI/Anthropic local payload.
    pub fn apply_local_inference_request_policy(&self, request_json: &[u8]) -> (Vec<u8>, bool) {
        let policy = self.local_inference_policy();
        apply_thinking_budget_to_request(request_json, Some(policy.thinking_budget_tokens))
    }

    /// Applies the active `repetition_guard_enabled` policy onto a local completion reply string.
    pub fn guard_local_completion_text(&self, text: &str) -> RepetitionGuardResult {
        let policy = self.local_inference_policy();
        if policy.repetition_guard_enabled {
            detect_and_trim_repetition_loop(text)
        } else {
            RepetitionGuardResult {
                loop_detected: false,
                cleaned_text: text.to_owned(),
                trimmed_tokens: 0,
                reason: None,
                suggested_presence_penalty: None,
            }
        }
    }

    /// Applies the active `repetition_guard_enabled` policy onto a local JSON completion response.
    pub fn guard_local_completion_json(&self, response_json: &[u8]) -> (Vec<u8>, usize) {
        let policy = self.local_inference_policy();
        if policy.repetition_guard_enabled {
            guard_completion_json_loops(response_json)
        } else {
            (response_json.to_vec(), 0)
        }
    }

    // --- Model Studio Inspector & Persistent Local Imports ---

    /// Strictly offline inspection of a local GGUF file or MLX snapshot directory.
    /// Completely independent of the active Chat conversation.
    pub fn studio_inspect_local_model(
        &self,
        path: &Path,
        is_mlx: bool,
    ) -> Result<ModelArtifact, String> {
        let data_dir = self.data_dir();
        let ram_bytes = host_memory_bytes();
        let free_disk = available_volume_bytes(&data_dir);
        if is_mlx {
            inspect_local_mlx_dir(path, is_apple_silicon_host(), ram_bytes, free_disk)
                .map_err(|e| e.to_string())
        } else {
            inspect_local_gguf_file(path, ram_bytes, free_disk).map_err(|e| e.to_string())
        }
    }

    /// Strictly read-only listing of ordinary persisted local model imports.
    pub fn studio_list_imported_models(&self) -> Vec<PersistedImportedModel> {
        load_persisted_imported_models_readonly(&self.data_dir())
    }

    /// Strictly read-only listing of `PinnedArtifactStore` entries (`local-model-pins.json`).
    pub fn studio_list_pinned_artifacts(&self) -> PinnedArtifactStoreData {
        read_pinned_artifacts_readonly(&self.data_dir())
    }

    /// Shared persist-before-insert import helper backing both Model Studio
    /// (`studio_import_local_artifact`) and Chat (`workspace_import_local_model`).
    ///
    /// Enforces `meta.locked`, rejects symlinks (`fs::symlink_metadata` + `reject_symlink_path`),
    /// serializes on `import_lock`, computes the single-source `compute_imported_model_key`,
    /// deduplicates duplicate paths, persists `<data_dir>/imported-local-models.json` atomically
    /// BEFORE inserting into `WorkspaceAgentState::imported_local_models`, and pins in
    /// `PinnedArtifactStore` when artifact metadata is available.
    pub(crate) fn persist_and_register_local_model_import(
        &self,
        raw_path: &Path,
        explicit_artifact: Option<&ModelArtifact>,
        pin_source: &str,
        expected_service_gen: Option<u64>,
    ) -> Result<(PersistedImportedModel, PathBuf), String> {
        let pinned_gen = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.meta.locked {
                return Err("Unlock Cloak before importing a local model.".into());
            }
            if let Some(exp) = expected_service_gen
                && g.meta.service_generation != exp
            {
                return Err("Session changed before local model import completed.".into());
            }
            expected_service_gen.unwrap_or(g.meta.service_generation)
        };
        let ensure_unlocked_gen = |meta: &crate::ledger::ServiceMeta| -> Result<(), String> {
            if meta.locked {
                return Err("Unlock Cloak before importing a local model.".into());
            }
            if meta.service_generation != pinned_gen {
                return Err("Session changed before local model import completed.".into());
            }
            Ok(())
        };
        let raw_meta = fs::symlink_metadata(raw_path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("path '{}' does not exist on disk.", raw_path.display())
            } else {
                format!(
                    "Local model path '{}' is unavailable: {e}",
                    raw_path.display()
                )
            }
        })?;
        if raw_meta.file_type().is_symlink() || reject_symlink_path(raw_path).is_err() {
            return Err(format!(
                "Refusing symlinked model path '{}'. Select the real file or directory.",
                raw_path.display()
            ));
        }
        let canon = fs::canonicalize(raw_path).map_err(|e| {
            format!(
                "Could not resolve local model path '{}': {e}",
                raw_path.display()
            )
        })?;
        let insp = inspect_imported_model(&canon);
        if !insp.installed {
            return Err(format!(
                "'{}' is not a runnable standalone GGUF weights file or MLX snapshot directory.",
                canon.display()
            ));
        }
        let inspected_artifact = if explicit_artifact.is_none() {
            if !canon.is_dir() || insp.engine == "llama.cpp" {
                let target = insp.weights_path.as_deref().unwrap_or(&canon);
                Some(self.studio_inspect_local_model(target, false)?)
            } else {
                self.studio_inspect_local_model(&canon, true).ok()
            }
        } else {
            None
        };
        let artifact = explicit_artifact.or(inspected_artifact.as_ref());

        let slot = kv_slot_for_service(self);
        let _import_guard = slot.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (data_dir, ro_dir) = {
            let g = self.inner.lock().expect("service lock");
            ensure_unlocked_gen(&g.meta)?;
            let dir = g
                .db_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| g.workspace_agent.workspace_root.clone());
            (dir, g.readonly_host_dir.clone())
        };
        let mut persisted = load_persisted_imported_models_checked(&data_dir)?;
        // Resolve persisted & read-only host entries strictly off-lock so disk I/O never
        // blocks `ServiceInner` and new imports never shadow same-named `readonly_host_dir` keys.
        let mut disk_known: Vec<(String, PathBuf)> = persisted
            .iter()
            .filter(|item| !item.model_id.trim().is_empty())
            .map(|item| {
                let p = fs::canonicalize(&item.path).unwrap_or_else(|_| PathBuf::from(&item.path));
                (item.model_id.clone(), p)
            })
            .collect();
        if let Some(ro) = ro_dir.as_deref().filter(|ro| *ro != data_dir.as_path()) {
            for item in load_valid_adopted_local_models_readonly(ro) {
                if !item.model_id.trim().is_empty() {
                    disk_known.push((item.model_id, item.file_path));
                }
            }
        }
        let model_id = {
            let g = self.inner.lock().expect("service lock");
            ensure_unlocked_gen(&g.meta)?;
            let mut known = g.workspace_agent.imported_local_models.clone();
            for (id, p) in disk_known {
                known.entry(id).or_insert(p);
            }
            compute_imported_model_key(&known, &canon)
        };

        let (_, fallback_display) = imported_model_labels(&model_id, &canon);
        let entry = if let Some(art) = artifact {
            let summed: u64 = art.files.iter().filter_map(|f| f.size_bytes).sum();
            let total_bytes = if summed > 0 { summed } else { insp.total_bytes };
            let sha256 = art
                .files
                .iter()
                .find(|f| f.role == "weights" || f.role == "shard")
                .and_then(|f| f.sha256.clone())
                .or_else(|| art.files.iter().find_map(|f| f.sha256.clone()));
            let architecture = art
                .gguf_metadata
                .as_ref()
                .and_then(|m| m.architecture.clone())
                .or_else(|| art.mlx_metadata.as_ref().and_then(|m| m.model_type.clone()));
            let context_length = art
                .gguf_metadata
                .as_ref()
                .and_then(|m| m.context_length)
                .or_else(|| {
                    art.mlx_metadata
                        .as_ref()
                        .and_then(|m| m.max_position_embeddings)
                });
            let quant_label = art.tensor_encoding.as_ref().map(|e| e.canonical_tag());
            PersistedImportedModel {
                model_id: model_id.clone(),
                artifact_id: Some(art.artifact_id.clone()),
                display_name: art.display_name.clone(),
                path: canon.to_string_lossy().into_owned(),
                format: match art.format {
                    ArtifactFormat::Gguf => "gguf".into(),
                    ArtifactFormat::MlxSnapshot => "mlx".into(),
                },
                architecture,
                quant_label,
                context_length,
                total_bytes,
                sha256,
                compatibility: art.compatibility.label().into(),
                imported_at: Utc::now().format("%Y-%m-%d %H:%M UTC").to_string(),
            }
        } else {
            PersistedImportedModel {
                model_id: model_id.clone(),
                artifact_id: None,
                display_name: fallback_display,
                path: canon.to_string_lossy().into_owned(),
                format: if canon.is_dir() { "mlx" } else { "gguf" }.into(),
                architecture: None,
                quant_label: None,
                context_length: None,
                total_bytes: insp.total_bytes,
                sha256: None,
                compatibility: "Imported".into(),
                imported_at: Utc::now().format("%Y-%m-%d %H:%M UTC").to_string(),
            }
        };

        // Persist to disk FIRST so a disk/symlink failure never pollutes live in-memory state.
        // Deduplicate paths before re-checking lock/generation so canonicalization I/O does not
        // widen the window right before `save_persisted_imported_models`.
        persisted.retain(|m| {
            m.model_id != model_id
                && Path::new(&m.path) != canon
                && fs::canonicalize(&m.path).ok().as_deref() != Some(canon.as_path())
        });
        persisted.push(entry.clone());
        {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            ensure_unlocked_gen(&g.meta)?;
        }
        save_persisted_imported_models(&data_dir, &persisted)?;

        {
            let mut g = self.inner.lock().expect("service lock");
            g.workspace_agent
                .imported_local_models
                .insert(model_id, canon.clone());
            g.workspace_agent.missing_local_model_override = None;
            g.workspace_agent.local_models_refresh_gen =
                g.workspace_agent.local_models_refresh_gen.saturating_add(1);
        }
        if let Some(art) = artifact {
            let pins_path = PinnedArtifactStore::default_path(&data_dir);
            if reject_symlink_path(&pins_path).is_ok() {
                let mut store = PinnedArtifactStore::open(&data_dir);
                let profile = ExecutionProfile::default_for_artifact(
                    art,
                    pin_source,
                    format!("{:?}", cloak_core::models::detect_gpu_backend()).to_ascii_lowercase(),
                );
                let _ = store.pin_side_by_side(art.clone(), profile);
            }
        }
        Ok((entry, canon))
    }

    /// Explicitly imports and pins an inspected local GGUF/MLX artifact into:
    /// 1. `<data_dir>/imported-local-models.json` (`0600` atomic, survives restart)
    /// 2. `<data_dir>/local-model-pins.json` (`PinnedArtifactStore`)
    /// 3. Live `WorkspaceAgentState::imported_local_models` + off-lock picker cache
    ///
    /// Strictly independent of the active Chat conversation (never modifies `active_thread`).
    pub fn studio_import_local_artifact(
        &self,
        artifact: &ModelArtifact,
    ) -> Result<PersistedImportedModel, String> {
        if let CompatibilityVerdict::Unsupported { reason } = &artifact.compatibility {
            return Err(format!("Cannot import incompatible model: {reason}"));
        }
        let raw_path = match &artifact.provenance {
            ArtifactProvenance::LocalFile { path } => PathBuf::from(path),
            ArtifactProvenance::HuggingFace { .. } => {
                return Err(
                    "Remote Hugging Face metadata has no local weights on disk; pin metadata \
                     only or download first."
                        .into(),
                );
            }
        };
        let (entry, _) = self.persist_and_register_local_model_import(
            &raw_path,
            Some(artifact),
            "studio-import",
            None,
        )?;
        let _ = self.workspace_refresh_local_models();
        Ok(entry)
    }

    /// Pins remote Hugging Face metadata into `PinnedArtifactStore` without claiming local files
    /// are installed or verified on disk.
    pub fn studio_pin_remote_artifact(
        &self,
        mut artifact: ModelArtifact,
    ) -> Result<PinnedArtifactStoreData, String> {
        if self.inner.lock().expect("service lock").meta.locked {
            return Err("Unlock Cloak before pinning Hugging Face metadata.".into());
        }
        if let CompatibilityVerdict::Unsupported { reason } = &artifact.compatibility {
            return Err(format!("Cannot pin unsupported repository: {reason}"));
        }
        let slot = kv_slot_for_service(self);
        let _import_guard = slot.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        artifact.files_verified = false;
        artifact.local_dir = None;
        let data_dir = self.data_dir();
        let mut store = PinnedArtifactStore::open(&data_dir);
        let profile = ExecutionProfile::default_for_artifact(
            &artifact,
            "hf-metadata-pin",
            format!("{:?}", cloak_core::models::detect_gpu_backend()).to_ascii_lowercase(),
        );
        store
            .pin_side_by_side(artifact, profile)
            .map_err(|e| e.to_string())?;
        Ok(store.data)
    }

    /// Removes an ordinary imported local model pin from `<data_dir>/imported-local-models.json`,
    /// `PinnedArtifactStore`, and live `WorkspaceAgentState` (original files stay untouched).
    pub fn studio_remove_imported_model(&self, model_id: &str) -> Result<bool, String> {
        if self.inner.lock().expect("service lock").meta.locked {
            return Err("Unlock Cloak before removing an imported model pin.".into());
        }
        let slot = kv_slot_for_service(self);
        let _import_guard = slot.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.studio_remove_imported_model_locked(model_id)
    }

    fn studio_remove_imported_model_locked(&self, model_id: &str) -> Result<bool, String> {
        let data_dir = self.data_dir();
        let mut persisted = load_persisted_imported_models_checked(&data_dir)?;
        let removed_entry = persisted.iter().find(|m| m.model_id == model_id).cloned();
        let before = persisted.len();
        persisted.retain(|m| m.model_id != model_id);
        let removed_from_file = persisted.len() < before;
        if removed_from_file {
            save_persisted_imported_models(&data_dir, &persisted)?;
        }
        if let Some(art_id) = removed_entry
            .as_ref()
            .and_then(|e| e.artifact_id.as_deref())
        {
            let mut store = PinnedArtifactStore::open(&data_dir);
            let _ = store.remove_artifact(art_id);
        }
        let removed_from_mem = {
            let mut g = self.inner.lock().expect("service lock");
            let had = g
                .workspace_agent
                .imported_local_models
                .remove(model_id)
                .is_some();
            if had {
                g.workspace_agent.local_models_refresh_gen =
                    g.workspace_agent.local_models_refresh_gen.saturating_add(1);
            }
            had
        };
        if removed_from_file || removed_from_mem {
            let _ = self.workspace_refresh_local_models();
        }
        Ok(removed_from_file || removed_from_mem)
    }

    /// Removes a metadata-only or local pin from `PinnedArtifactStore`.
    pub fn studio_remove_pinned_artifact(&self, artifact_id: &str) -> Result<bool, String> {
        if self.inner.lock().expect("service lock").meta.locked {
            return Err("Unlock Cloak before removing a pinned artifact.".into());
        }
        let slot = kv_slot_for_service(self);
        let _import_guard = slot.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let data_dir = self.data_dir();
        let mut store = PinnedArtifactStore::open(&data_dir);
        let removed = store
            .remove_artifact(artifact_id)
            .map_err(|e| e.to_string())?;
        let matching_model_id = load_persisted_imported_models_readonly(&data_dir)
            .into_iter()
            .find(|m| m.artifact_id.as_deref() == Some(artifact_id))
            .map(|m| m.model_id);
        if let Some(mid) = matching_model_id {
            let _ = self.studio_remove_imported_model_locked(&mid);
        }
        Ok(removed)
    }

    // --- Real Secrets & SSH Broker Lifecycle ---

    /// Strictly read-only status snapshot of the real `SecretsBroker` instance.
    pub fn secrets_broker_snapshot(&self) -> SecretsBrokerRuntimeSnapshot {
        let slot = kv_slot_for_service(self);
        let guard = slot
            .secrets_broker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(live) = guard.as_ref() {
            return snapshot_from_broker(&live.broker, live.last_error.clone());
        }
        readonly_stopped_broker_snapshot(&self.data_dir(), None)
    }

    /// Starts the real owner-only `SecretsBroker` on `secrets.sock` and `agent.sock`.
    /// Refuses while locked, in `LocalOnly`, or in `OfflineSession`.
    pub fn secrets_broker_start(&self) -> Result<SecretsBrokerRuntimeSnapshot, String> {
        let (locked, expected_gen, profile, offline) = {
            let g = self.inner.lock().expect("service lock");
            (
                g.meta.locked,
                g.meta.service_generation,
                wire_to_profile(&g.meta.security_profile),
                g.meta.offline_session_enforced,
            )
        };
        if locked {
            return Err("Unlock Cloak before starting the Secrets & SSH Broker.".into());
        }
        if offline {
            return Err(
                "Offline Session is enforced: Secrets & SSH Broker sockets remain stopped.".into(),
            );
        }
        if profile == SecurityProfile::LocalOnly {
            return Err(
                "Local only keeps Secrets & SSH Broker sockets stopped. Switch to Anonymous \
                 cloud or Private cloud to start owner-only broker sockets."
                    .into(),
            );
        }

        let slot = kv_slot_for_service(self);
        let mut guard = slot
            .secrets_broker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.require_unlocked_same_gen(expected_gen)?;
        let data_dir = self.data_dir();
        let base_dir = broker_base_dir_for_data_dir(&data_dir);
        if guard.is_none() || guard.as_ref().is_some_and(|s| s.base_dir != base_dir) {
            *guard = Some(SecretsBrokerSlot {
                broker: build_secrets_broker(self, &data_dir),
                base_dir,
                last_error: None,
            });
        }
        let live = guard.as_mut().expect("broker initialized");
        match live.broker.start("local-desktop") {
            Ok(()) => {
                // Re-check live posture AFTER bind to close TOCTOU races with concurrent Lock /
                // LocalOnly / OfflineSession teardown.
                let allowed = {
                    let g = self.inner.lock().expect("service lock");
                    !g.meta.locked
                        && g.meta.service_generation == expected_gen
                        && !g.meta.offline_session_enforced
                        && wire_to_profile(&g.meta.security_profile) != SecurityProfile::LocalOnly
                };
                if !allowed {
                    live.broker.stop();
                    return Err(
                        "Cloak stopped the Secrets & SSH Broker because the session or privacy settings changed."
                            .into(),
                    );
                }
                live.last_error = None;
                spawn_broker_lifecycle_watchdog(
                    Arc::downgrade(&self.inner),
                    Arc::downgrade(&live.broker),
                );
                Ok(snapshot_from_broker(&live.broker, None))
            }
            Err(err) => {
                live.last_error = Some(err.clone());
                Err(format!(
                    "Could not bind Secrets & SSH Broker sockets: {err}"
                ))
            }
        }
    }

    /// Stops the real `SecretsBroker`, unlinks local sockets, and revokes all timed approvals.
    pub fn secrets_broker_stop(&self) -> SecretsBrokerRuntimeSnapshot {
        let slot = kv_slot_for_service(self);
        let mut guard = slot
            .secrets_broker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(live) = guard.as_mut() {
            live.broker.stop();
            live.last_error = None;
            return snapshot_from_broker(&live.broker, None);
        }
        readonly_stopped_broker_snapshot(&self.data_dir(), None)
    }

    /// Revokes all active timed SSH and 1Password approvals immediately on the live broker.
    pub fn secrets_broker_revoke_all(&self) -> SecretsBrokerRuntimeSnapshot {
        let slot = kv_slot_for_service(self);
        let guard = slot
            .secrets_broker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(live) = guard.as_ref() {
            live.broker.revoke_all_approvals();
            return snapshot_from_broker(&live.broker, live.last_error.clone());
        }
        readonly_stopped_broker_snapshot(&self.data_dir(), None)
    }

    /// Updates `git_signing_only` across every configured SSH key in `policy.json` via
    /// `SecretsBroker::save_policy` (which automatically revokes active timed approvals).
    /// Refuses while locked or when `policy.ssh_keys` has no configured keys (never writes a
    /// phantom `"default"` key that `SecretsBroker` ignores).
    pub fn secrets_broker_set_git_signing_only(
        &self,
        enabled: bool,
    ) -> Result<SecretsBrokerRuntimeSnapshot, String> {
        let expected_gen = self.unlocked_generation_for("updating Secrets & SSH Broker policy")?;
        let slot = kv_slot_for_service(self);
        let mut guard = slot
            .secrets_broker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.require_unlocked_same_gen(expected_gen)?;
        let data_dir = self.data_dir();
        let base_dir = broker_base_dir_for_data_dir(&data_dir);
        if guard.is_none() || guard.as_ref().is_some_and(|s| s.base_dir != base_dir) {
            *guard = Some(SecretsBrokerSlot {
                broker: build_secrets_broker(self, &data_dir),
                base_dir,
                last_error: None,
            });
        }
        let live = guard.as_mut().expect("broker initialized");
        let mut policy = if live.broker.policy_path().is_file() {
            live.broker.load_policy()
        } else {
            SecretsBrokerPolicy::starter("local-desktop")
        };
        if let Some(err) = policy.error.as_ref() {
            return Err(format!("Cannot update malformed policy.json: {err}"));
        }
        if policy.ssh_keys.is_empty() {
            return Err(
                "No SSH keys are configured in broker policy.json (all SSH keys are blocked by \
                 default). Add SSH key names to policy.json before toggling Git Signing Only."
                    .into(),
            );
        }
        for key in &policy.ssh_keys {
            policy
                .key_settings
                .entry(key.clone())
                .or_default()
                .git_signing_only = enabled;
        }
        live.broker
            .save_policy(&policy)
            .map_err(|e| format!("Could not save broker policy.json: {e}"))?;
        live.last_error = None;
        Ok(snapshot_from_broker(&live.broker, None))
    }

    /// Unconditionally stops the Secrets & SSH Broker and revokes all timed approvals on
    /// session lock, `LocalOnly`, or `OfflineSession`. Returns `true` if a live broker stopped.
    pub fn secrets_broker_enforce_policy_or_lock(
        &self,
        locked: bool,
        profile: SecurityProfile,
        offline_session_enforced: bool,
    ) -> bool {
        if !locked && profile != SecurityProfile::LocalOnly && !offline_session_enforced {
            return false;
        }
        let slot = kv_slot_for_service(self);
        let mut guard = slot
            .secrets_broker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(live) = guard.as_mut() else {
            return false;
        };
        let was_running = live.broker.is_running();
        live.broker.stop();
        was_running
    }

    // --- 0.11.5 Document-Recipe Shelf (`recipes.sqlite3`) ---

    pub fn recipes_list(&self) -> Result<Vec<DocumentRecipe>, String> {
        list_document_recipes_readonly(&self.data_dir())
    }

    pub fn recipes_save(
        &self,
        title: &str,
        phrases: Vec<String>,
        replacing_id: Option<&str>,
    ) -> Result<DocumentRecipe, String> {
        if self.inner.lock().expect("service lock").meta.locked {
            return Err("Unlock Cloak before saving a recipe.".into());
        }
        save_document_recipe(&self.data_dir(), title, phrases, replacing_id)
    }

    pub fn recipes_delete(&self, id: &str) -> Result<bool, String> {
        if self.inner.lock().expect("service lock").meta.locked {
            return Err("Unlock Cloak before deleting a recipe.".into());
        }
        delete_document_recipe(&self.data_dir(), id)
    }
}
