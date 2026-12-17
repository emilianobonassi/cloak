//! Persistent localhost-only `CloakDoor` (`127.0.0.1:8742`) gateway lifecycle,
//! shared `door-gateway-policy.json` persistence, Paranoid Mode evaluation & posture
//! snapshot/restore, bounded single-worker Tor cover traffic, and local grammar-constrained
//! prompt rewriter wiring.

use std::fs;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::FileTypeExt;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cloak_core::control::Reason;
use cloak_core::models::{
    default_models_dir, detect_system_memory_gib, inspect_rewording_model, rewording_model,
    verify_rewording_model,
};
use cloak_core::security_profile::{DoorRoute, PlatformKind, SecurityProfile};
use cloak_core::state::{
    ActivityEntryDto, CloakConfig, FreeMemory, ParanoidSavedPosture, ProofFreshness,
};
use cloak_core::storage::{
    SecretStore, read_bounded_regular_file_if_present, reject_symlink_path, with_file_lock,
    write_owner_only_atomically,
};
#[cfg(unix)]
use cloak_core::storage::{default_data_dir, default_runtime_dir, unix_socket_owned_by_self};
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_core::tor::{TorManager, TorState, locate_tor_binary};
use cloak_core::{
    CoverLiveState, CoverSessionController, CoverTrafficPolicy, EncryptedCredentialStore,
    FirewallRewriteMode, FirewallRulePatch, ParanoidReadinessInput, ParanoidStatusSnapshot,
    SpendLedger, TorSocksResolver, evaluate_paranoid_status, is_allowed_cover_url,
    zkapi_supported_on_platform,
};
use cloak_door::{
    BoxFuture, ChatTemplate, CloudRouteSettings, CompositeUpstreamAdapter, CoverLog, DoorFailure,
    DoorServer, DoorState, LiveParanoidReadiness, LoopbackUpstreamAdapter, ManagedLlamaConfig,
    ManagedLlamaRuntime, Reworder, RewriteStop, StreamEvent, UpstreamAdapter, cover_fetch_wait,
    cover_idle_wait, fetch_cover_page, is_loopback_url, locate_llama_server, pick_cover_page,
    pick_cover_pages, rewrite,
};
pub use cloak_door::{CoverEntry, CoverLogClear};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::{mpsc, watch};

pub use crate::domains::types::{
    DOOR_GATEWAY_POLICY_FILE, DOOR_GATEWAY_POLICY_VERSION, DoorCoverSnapshot, DoorGatewayConfig,
    DoorGatewayPolicy, DoorGatewaySnapshot, DoorParanoidSnapshot, DoorRewriteSnapshot,
    MAX_DOOR_PORT, MIN_DOOR_PORT,
};
use crate::domains::types::{ServiceError, ServiceEvent, ServiceEventKind};
use crate::service::{
    DesktopService, ServiceInner, broadcast_event, broadcast_workspace_update, profile_to_wire,
    wire_to_profile,
};

const POLICY_MAX_BYTES: u64 = 64 * 1024;
const PARANOID_STATE_FILE: &str = "door-paranoid-state.json";
const PARANOID_STATE_VERSION: u32 = 1;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const REWRITER_PROBE_TTL: Duration = Duration::from_secs(5);
const TOR_PROBE_TTL: Duration = Duration::from_secs(2);
const TOR_CONNECT_TIMEOUT: Duration = Duration::from_millis(100);
const COVER_WORKER_ID: &str = "gpui-host-cover";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParanoidPersistedState {
    #[serde(default = "default_paranoid_state_version")]
    version: u32,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    saved_posture: Option<ParanoidSavedPosture>,
    #[serde(default)]
    saved_save_history: Option<bool>,
}

const fn default_paranoid_state_version() -> u32 {
    PARANOID_STATE_VERSION
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum DoorLifecycleAction {
    HardSuspend(&'static str),
    DoorPaused(bool),
    ProfileChanged(SecurityProfile),
    OfflineChanged(bool),
    TorChanged(bool),
    Unlocked,
}

#[derive(Debug, Clone)]
struct RewriterProbe {
    checked_at: Instant,
    model_label: String,
    model_installed: bool,
    binary_available: bool,
}

impl RewriterProbe {
    fn ready(&self) -> bool {
        self.model_installed && self.binary_available
    }
}

struct CachedTorProxy {
    raw: String,
    _resolver: TorSocksResolver,
    addr: SocketAddr,
}

struct TorProbeCache {
    checked_at: Instant,
    discovered: Option<String>,
    reachable: bool,
}

struct MutableDoorState {
    enabled: bool,
    paused: bool,
    configured_port: u16,
    bound_port: Option<u16>,
    running: bool,
    suspended_by_lock: bool,
    suspend_reason: Option<String>,
    offline: bool,
    tor_available_flag: bool,
    security_profile: SecurityProfile,
    policy: DoorGatewayPolicy,
    rewrite_mode: FirewallRewriteMode,
    saved_save_history: Option<bool>,
    bind_error: Option<String>,
    action_error: Option<String>,
    policy_error: Option<String>,
    server: Option<DoorServer>,
}

/// Lock ordering (strictly outer -> inner):
/// `paranoid_op_lock` -> `server_op_lock` -> `policy_io_lock` -> `state` ->
/// (`door_state`, `tor_cache`, `tor_probe`, `cover_task` -> `cover_ctrl`, `rewriter_probe`,
/// `paranoid_status_cache`, `fallback_local_url`); `cred_reload_lock` -> `credentials` is
/// independent and strictly leaf-only (never acquires `ServiceInner` or `state`).
/// Callers must never hold `ServiceInner` while acquiring `paranoid_op_lock`, `server_op_lock`,
/// or `cred_reload_lock`.
pub(crate) struct DoorGatewayRuntime {
    data_dir: PathBuf,
    readonly_host_dir: Option<PathBuf>,
    has_external_readonly_host: bool,
    fixture_mode: bool,
    runtime_handle: Handle,
    inner_weak: Weak<Mutex<ServiceInner>>,
    local_adapter: Arc<LoopbackUpstreamAdapter>,
    fallback_local_url: Arc<Mutex<Option<String>>>,
    credentials: Arc<Mutex<EncryptedCredentialStore>>,
    cred_reload_lock: Mutex<()>,
    composite: Arc<CompositeUpstreamAdapter>,
    door_state: DoorState,
    surplus_gate: Arc<tokio::sync::Mutex<()>>,
    requests_handled: Arc<AtomicU64>,
    generation: AtomicU64,
    server_gen: AtomicU64,
    cover_gen: AtomicU64,
    paranoid_enabled_atomic: AtomicBool,
    zkapi_client_attached: AtomicBool,
    tor_probe_inflight: AtomicBool,
    tor_start_inflight: AtomicBool,
    tor_gen: AtomicU64,
    tor_manager: Arc<TorManager>,
    bootstrapped: AtomicBool,
    closed: AtomicBool,
    server_op_lock: Mutex<()>,
    paranoid_op_lock: Mutex<()>,
    policy_io_lock: Mutex<()>,
    state: Mutex<MutableDoorState>,
    cover_ctrl: Mutex<CoverSessionController>,
    cover_log: OnceLock<Arc<CoverLog>>,
    cover_nudge_tx: watch::Sender<u64>,
    cover_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    tor_cache: Mutex<Option<CachedTorProxy>>,
    tor_probe: Mutex<Option<TorProbeCache>>,
    rewriter_worker: Arc<ManagedLlamaRuntime>,
    rewriter_start_lock: tokio::sync::Mutex<()>,
    rewriter_stop_tx: watch::Sender<u64>,
    rewriter_probe: Mutex<Option<RewriterProbe>>,
    paranoid_status_cache: Mutex<Option<(ParanoidReadinessInput, ParanoidStatusSnapshot)>>,
}

/// Owned slot inside `ServiceInner` so dropping the last `DesktopService` deterministically
/// unbinds `DoorServer`, halts cover traffic, and stops any local rewriter worker.
pub(crate) struct DoorGatewaySlot {
    rt: OnceLock<Arc<DoorGatewayRuntime>>,
}

impl DoorGatewaySlot {
    pub(crate) fn new_unattached() -> Self {
        Self {
            rt: OnceLock::new(),
        }
    }

    pub(crate) fn attach(&self, rt: Arc<DoorGatewayRuntime>) {
        let _ = self.rt.set(rt);
    }

    pub(crate) fn get(&self) -> Option<Arc<DoorGatewayRuntime>> {
        self.rt.get().cloned()
    }

    /// Lock-free check called from `lifecycle.rs` while holding `ServiceInner`.
    pub(crate) fn is_paranoid_enabled(&self) -> bool {
        self.rt
            .get()
            .is_some_and(|rt| rt.paranoid_enabled_atomic.load(Ordering::Acquire))
    }

    /// Lock-free check called from `lifecycle.rs` while holding `ServiceInner`.
    pub(crate) fn is_paranoid_locked_against(&self, profile: SecurityProfile) -> bool {
        profile != SecurityProfile::AnonCloud && self.is_paranoid_enabled()
    }
}

impl Drop for DoorGatewaySlot {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.get() {
            rt.shutdown_sync();
        }
    }
}

struct CountingDoorUpstream {
    inner: Arc<CompositeUpstreamAdapter>,
    local: Arc<LoopbackUpstreamAdapter>,
    managed_llama: Arc<ManagedLlamaRuntime>,
    fallback_local_url: Arc<Mutex<Option<String>>>,
    requests_handled: Arc<AtomicU64>,
}

impl CountingDoorUpstream {
    fn sync_local_url(&self) {
        let live = self
            .managed_llama
            .base_url()
            .or_else(|| lock_unpoison(&self.fallback_local_url).clone())
            .or_else(|| {
                std::env::var("CLOAK_LOCAL_SERVER_URL")
                    .ok()
                    .filter(|u| is_loopback_url(u))
            });
        let _ = self.local.set_local_server_url(live);
    }
}

impl UpstreamAdapter for CountingDoorUpstream {
    fn list_models<'a>(&'a self, route: DoorRoute) -> BoxFuture<'a, Result<Vec<u8>, DoorFailure>> {
        if route == DoorRoute::Local {
            self.sync_local_url();
        }
        // Do not increment here: `DoorState` calls `list_models(Local)` internally before every
        // chat completion, while external `GET /v1/models` already increments `app.requests`.
        self.inner.list_models(route)
    }

    fn complete<'a>(
        &'a self,
        route: DoorRoute,
        openai_body: Vec<u8>,
        identity: &'a str,
    ) -> BoxFuture<'a, Result<Vec<u8>, DoorFailure>> {
        if route == DoorRoute::Local {
            self.sync_local_url();
        }
        self.requests_handled.fetch_add(1, Ordering::Relaxed);
        self.inner.complete(route, openai_body, identity)
    }

    fn complete_stream<'a>(
        &'a self,
        route: DoorRoute,
        openai_body: Vec<u8>,
        identity: &'a str,
        redaction_map: Option<cloak_core::RedactionMap>,
    ) -> BoxFuture<'a, Result<mpsc::Receiver<StreamEvent>, DoorFailure>> {
        if route == DoorRoute::Local {
            self.sync_local_url();
        }
        self.requests_handled.fetch_add(1, Ordering::Relaxed);
        self.inner
            .complete_stream(route, openai_body, identity, redaction_map)
    }

    fn embeddings<'a>(
        &'a self,
        route: DoorRoute,
        openai_body: Vec<u8>,
    ) -> BoxFuture<'a, Result<Vec<u8>, DoorFailure>> {
        if route == DoorRoute::Local {
            self.sync_local_url();
        }
        self.requests_handled.fetch_add(1, Ordering::Relaxed);
        self.inner.embeddings(route, openai_body)
    }
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn cached_host_ram_gib() -> u64 {
    static RAM: OnceLock<u64> = OnceLock::new();
    *RAM.get_or_init(|| detect_system_memory_gib().unwrap_or(16))
}

fn policy_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DOOR_GATEWAY_POLICY_FILE)
}

fn load_policy_readonly(data_dir: &Path) -> (DoorGatewayPolicy, Option<String>) {
    let path = policy_path(data_dir);
    match read_bounded_regular_file_if_present(&path, POLICY_MAX_BYTES, DOOR_GATEWAY_POLICY_FILE) {
        Ok(None) => (DoorGatewayPolicy::default(), None),
        Ok(Some(bytes)) => match serde_json::from_slice::<DoorGatewayPolicy>(&bytes) {
            Ok(mut p) => {
                if p.version == 0 {
                    p.version = DOOR_GATEWAY_POLICY_VERSION;
                }
                (p, None)
            }
            Err(err) => (
                DoorGatewayPolicy::default(),
                Some(format!(
                    "Could not parse {DOOR_GATEWAY_POLICY_FILE} ({err}); using safe defaults without overwriting."
                )),
            ),
        },
        Err(err) => (
            DoorGatewayPolicy::default(),
            Some(format!(
                "Could not read {DOOR_GATEWAY_POLICY_FILE} ({err}); using safe defaults without overwriting."
            )),
        ),
    }
}

#[derive(Default, Clone, Copy)]
struct PolicyFieldPatch {
    block_secrets: Option<bool>,
    mask_entities: Option<bool>,
    neural_pii_enabled: Option<bool>,
    cover_traffic: Option<bool>,
    rewrite_enabled: Option<bool>,
}

impl PolicyFieldPatch {
    fn is_empty(self) -> bool {
        self.block_secrets.is_none()
            && self.mask_entities.is_none()
            && self.neural_pii_enabled.is_none()
            && self.cover_traffic.is_none()
            && self.rewrite_enabled.is_none()
    }
}

fn paranoid_state_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PARANOID_STATE_FILE)
}

fn load_paranoid_state(data_dir: &Path) -> (Option<ParanoidPersistedState>, Option<String>) {
    let path = paranoid_state_path(data_dir);
    match read_bounded_regular_file_if_present(&path, POLICY_MAX_BYTES, PARANOID_STATE_FILE) {
        Ok(None) => (None, None),
        Ok(Some(bytes)) => match serde_json::from_slice::<ParanoidPersistedState>(&bytes) {
            Ok(st) => (Some(st), None),
            Err(err) => (
                None,
                Some(format!(
                    "Could not parse {PARANOID_STATE_FILE} ({err}); keeping file intact."
                )),
            ),
        },
        Err(err) => (
            None,
            Some(format!(
                "Could not read {PARANOID_STATE_FILE} ({err}); keeping file intact."
            )),
        ),
    }
}

fn persist_paranoid_state(data_dir: &Path, state: &ParanoidPersistedState) -> Result<(), String> {
    let path = paranoid_state_path(data_dir);
    reject_symlink_path(&path).map_err(|e| format!("Refused {PARANOID_STATE_FILE}: {e}"))?;
    with_file_lock(&path, || {
        reject_symlink_path(&path)?;
        let mut bytes = serde_json::to_vec_pretty(state)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        bytes.push(b'\n');
        write_owner_only_atomically(&path, &bytes)
    })
    .map_err(|e| format!("Could not write {PARANOID_STATE_FILE}: {e}"))
}

fn clear_paranoid_state(data_dir: &Path) -> Result<(), String> {
    let path = paranoid_state_path(data_dir);
    reject_symlink_path(&path).map_err(|e| format!("Refused {PARANOID_STATE_FILE}: {e}"))?;
    if fs::symlink_metadata(&path).is_err() {
        return Ok(());
    }
    with_file_lock(&path, || {
        reject_symlink_path(&path)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    })
    .map_err(|e| format!("Could not remove {PARANOID_STATE_FILE}: {e}"))
}

/// Performs a symlink-checked, field-scoped atomic merge into `<data_dir>/door-gateway-policy.json`
/// (`0600` on Unix, owner-only DACL on Windows). Preserves any unknown keys owned by sibling lanes.
fn persist_policy_fields(
    data_dir: &Path,
    patch: PolicyFieldPatch,
) -> Result<DoorGatewayPolicy, String> {
    let path = policy_path(data_dir);
    reject_symlink_path(&path).map_err(|e| format!("Refused {DOOR_GATEWAY_POLICY_FILE}: {e}"))?;
    with_file_lock(&path, || {
        reject_symlink_path(&path)?;
        let mut obj: Map<String, Value> = match read_bounded_regular_file_if_present(
            &path,
            POLICY_MAX_BYTES,
            DOOR_GATEWAY_POLICY_FILE,
        ) {
            Ok(None) => serde_json::to_value(DoorGatewayPolicy::default())
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default(),
            Ok(Some(bytes)) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(map)) => map,
                Ok(_) => {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        format!(
                            "{DOOR_GATEWAY_POLICY_FILE} is not a JSON object; refusing to overwrite."
                        ),
                    ));
                }
                Err(err) => {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        format!(
                            "{DOOR_GATEWAY_POLICY_FILE} could not be parsed ({err}); refusing to overwrite."
                        ),
                    ));
                }
            },
            Err(err) => {
                return Err(io::Error::other(format!(
                    "Could not inspect {DOOR_GATEWAY_POLICY_FILE} ({err}); refusing to overwrite."
                )));
            }
        };
        obj.insert("version".into(), json!(DOOR_GATEWAY_POLICY_VERSION));
        if let Some(v) = patch.block_secrets {
            obj.insert("block_secrets".into(), Value::Bool(v));
        }
        if let Some(v) = patch.mask_entities {
            obj.insert("mask_entities".into(), Value::Bool(v));
        }
        if let Some(v) = patch.neural_pii_enabled {
            obj.insert("neural_pii_enabled".into(), Value::Bool(v));
        }
        if let Some(v) = patch.cover_traffic {
            obj.insert("cover_traffic".into(), Value::Bool(v));
        }
        if let Some(v) = patch.rewrite_enabled {
            obj.insert("rewrite_enabled".into(), Value::Bool(v));
        }
        let val = Value::Object(obj);
        let mut parsed: DoorGatewayPolicy = serde_json::from_value(val.clone()).map_err(|e| {
            io::Error::new(
                ErrorKind::InvalidData,
                format!("Invalid {DOOR_GATEWAY_POLICY_FILE} schema: {e}"),
            )
        })?;
        parsed.version = DOOR_GATEWAY_POLICY_VERSION;
        let mut bytes = serde_json::to_vec_pretty(&val).map_err(|e| {
            io::Error::new(
                ErrorKind::InvalidData,
                format!("Could not encode {DOOR_GATEWAY_POLICY_FILE}: {e}"),
            )
        })?;
        bytes.push(b'\n');
        write_owner_only_atomically(&path, &bytes).map_err(|e| {
            io::Error::other(format!("Could not write {DOOR_GATEWAY_POLICY_FILE}: {e}"))
        })?;
        Ok(parsed)
    })
    .map_err(|e| e.to_string())
}

/// Only explicit desktop choices override the imported Cloak configuration.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelPreferences {
    pub free_memory: FreeMemory,
    pub proof_freshness: ProofFreshness,
    pub venice_all_tiers: bool,
}

impl ModelPreferences {
    fn apply(self, config: &mut CloakConfig) {
        config.free_memory = self.free_memory;
        config.proof_freshness = self.proof_freshness;
        config.venice_all_tiers = self.venice_all_tiers;
    }
}

pub(crate) fn load_readonly_cloak_config(
    data_dir: &Path,
    readonly_host_dir: Option<&Path>,
) -> CloakConfig {
    let mut cfg = [
        Some(data_dir),
        readonly_host_dir.filter(|dir| *dir != data_dir),
    ]
    .into_iter()
    .flatten()
    .find_map(|dir| {
        let data = read_bounded_regular_file_if_present(
            &dir.join("config.json"),
            2 * 1024 * 1024,
            "config.json",
        )
        .ok()??;
        serde_json::from_slice::<CloakConfig>(&data).ok()
    })
    .unwrap_or_default();
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Settings {
        model_preferences: Option<ModelPreferences>,
    }
    if let Ok(Some(bytes)) = read_bounded_regular_file_if_present(
        &data_dir.join("settings-prefs.json"),
        4 * 1024 * 1024,
        "settings-prefs.json",
    ) && let Ok(Settings {
        model_preferences: Some(models),
    }) = serde_json::from_slice(&bytes)
    {
        models.apply(&mut cfg);
    }
    cfg
}

fn open_credentials_non_mutating(data_dir: &Path, fixture_mode: bool) -> EncryptedCredentialStore {
    let cred_path = data_dir.join("credentials.enc");
    if fixture_mode {
        return EncryptedCredentialStore::open_locked(
            &cred_path,
            SecretStore::new(data_dir),
            "Fixture pilot isolates host cloud credentials.",
        );
    }
    let is_regular = reject_symlink_path(&cred_path).is_ok()
        && fs::symlink_metadata(&cred_path)
            .ok()
            .is_some_and(|m| m.file_type().is_file() && !m.file_type().is_symlink());
    if !is_regular {
        return EncryptedCredentialStore::open_locked(
            &cred_path,
            SecretStore::new(data_dir),
            "No saved cloud credentials store yet.",
        );
    }
    match EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir)) {
        Ok(store) => store,
        Err(err) => EncryptedCredentialStore::open_locked(
            &cred_path,
            SecretStore::new(data_dir),
            format!("Cloud credentials vault is locked ({err})."),
        ),
    }
}

#[cfg(unix)]
fn is_non_symlink_unix_socket(path: &Path) -> bool {
    reject_symlink_path(path).is_ok()
        && unix_socket_owned_by_self(path)
        && fs::symlink_metadata(path)
            .ok()
            .is_some_and(|m| m.file_type().is_socket())
}

#[cfg(unix)]
fn extract_unix_socket_path(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("unix://")
        .or_else(|| {
            trimmed
                .strip_prefix("socks5h://")
                .filter(|rest| rest.starts_with('/'))
        })
        .or_else(|| {
            trimmed
                .strip_prefix("socks5://")
                .filter(|rest| rest.starts_with('/'))
        })
        .or_else(|| trimmed.starts_with('/').then_some(trimmed))
}

/// Discovers a candidate managed Tor SOCKS5 proxy (TCP env or Unix domain socket).
/// Unconditionally returns `None` when `tor_available == false` and never hardcodes port `9050`.
/// Discovers a candidate managed Tor SOCKS5 proxy for background tasks holding only `data_dir`.
pub fn discover_managed_tor_endpoint_in(data_dir: &Path, tor_available: bool) -> Option<String> {
    discover_live_tor_proxy(data_dir, None, tor_available)
}

pub(crate) fn discover_live_tor_proxy(
    data_dir: &Path,
    readonly_host_dir: Option<&Path>,
    tor_available: bool,
) -> Option<String> {
    if !tor_available {
        return None;
    }
    if let Some(port) = std::env::var("CLOAK_TOR_SOCKS_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
    {
        return Some(format!("socks5h://127.0.0.1:{port}"));
    }
    #[cfg(unix)]
    {
        if let Some(unix) = std::env::var("CLOAK_TOR_SOCKS_UNIX")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .and_then(|s| {
                let p = PathBuf::from(&s);
                let abs = if p.is_absolute() {
                    p
                } else {
                    std::env::current_dir().ok()?.join(p)
                };
                is_non_symlink_unix_socket(&abs)
                    .then(|| abs.to_str().map(str::to_owned))
                    .flatten()
            })
        {
            return Some(unix);
        }
        let ro_dedup = readonly_host_dir.filter(|ro| *ro != data_dir);
        for dir in [Some(data_dir), ro_dedup].into_iter().flatten() {
            let mut candidates = vec![
                default_tor_unix_socket_path(&dir.join("run")),
                default_tor_unix_socket_path(dir),
                default_tor_unix_socket_path(&dir.join("tor")),
            ];
            if dir == default_data_dir() {
                candidates.push(default_tor_unix_socket_path(&default_runtime_dir()));
            }
            for sock in candidates {
                if is_non_symlink_unix_socket(&sock)
                    && let Some(s) = sock.to_str()
                {
                    return Some(s.to_owned());
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (data_dir, readonly_host_dir);
    None
}

fn parse_loopback_socks_addr(url: &str) -> Result<SocketAddr, String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("socks5h://")
        .or_else(|| trimmed.strip_prefix("socks5://"))
        .ok_or_else(|| format!("Tor proxy endpoint '{trimmed}' must use socks5 or socks5h."))?;
    let authority = rest.split('/').next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let addr = if let Ok(sa) = host_port.parse::<SocketAddr>() {
        sa
    } else if let Some((host, port_str)) = host_port.rsplit_once(':')
        && host.eq_ignore_ascii_case("localhost")
    {
        let port = port_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| format!("Tor proxy endpoint '{host_port}' is missing a valid port."))?;
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)
    } else {
        return Err(format!(
            "Tor proxy endpoint '{host_port}' is not a valid loopback address."
        ));
    };
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err("Refused non-loopback Tor SOCKS5 proxy address.".into());
    }
    Ok(addr)
}

fn probe_tor_raw_reachable_sync(raw: &str) -> bool {
    #[cfg(unix)]
    if let Some(sock_path) = extract_unix_socket_path(raw) {
        let p = Path::new(sock_path);
        return is_non_symlink_unix_socket(p) && UnixStream::connect(p).is_ok();
    }
    let Ok(addr) = parse_loopback_socks_addr(raw) else {
        return false;
    };
    TcpStream::connect_timeout(&addr, TOR_CONNECT_TIMEOUT).is_ok()
}

fn resolve_tor_socket_addr(proxy: &str) -> Result<(TorSocksResolver, SocketAddr), String> {
    let resolver = TorSocksResolver::new(Some(proxy.to_owned()));
    let url = resolver.resolve_proxy_url("Managed Tor SOCKS5 proxy is not active.")?;
    let addr = parse_loopback_socks_addr(&url)?;
    Ok((resolver, addr))
}

fn probe_rewriter(data_dir: &Path, readonly_host_dir: Option<&Path>) -> RewriterProbe {
    let binary_available = locate_llama_server().is_some();
    let (model_label, model_installed) = match rewording_model() {
        Ok(pin) => {
            let ro_dedup = readonly_host_dir.filter(|ro| *ro != data_dir);
            let installed = [Some(data_dir), ro_dedup]
                .into_iter()
                .flatten()
                .any(|d| inspect_rewording_model(&default_models_dir(d), &pin).installed);
            (pin.label, installed)
        }
        Err(_) => ("Pinned prompt rewriter".into(), false),
    };
    RewriterProbe {
        checked_at: Instant::now(),
        model_label,
        model_installed,
        binary_available,
    }
}

fn rewrite_mode_label(mode: FirewallRewriteMode) -> &'static str {
    match mode {
        FirewallRewriteMode::Review => "Review",
        FirewallRewriteMode::Automatic => "Automatic",
        FirewallRewriteMode::Off => "Off",
    }
}

fn format_bind_error(port: u16, err: &std::io::Error) -> String {
    match err.kind() {
        ErrorKind::AddrInUse => format!(
            concat!(
                "Port {} on 127.0.0.1 is already in use by another app. ",
                "Stop the other listener or pick a port from {} to {}.",
            ),
            port, MIN_DOOR_PORT, MAX_DOOR_PORT,
        ),
        ErrorKind::PermissionDenied => format!(
            "Permission denied binding 127.0.0.1:{port}. Pick a loopback port from {MIN_DOOR_PORT} to {MAX_DOOR_PORT}."
        ),
        _ => format!("Could not start CloakDoor on 127.0.0.1:{port}: {err}"),
    }
}

struct DoorGatewayInit {
    data_dir: PathBuf,
    readonly_host_dir: Option<PathBuf>,
    fixture_mode: bool,
    runtime_handle: Handle,
    inner_weak: Weak<Mutex<ServiceInner>>,
    managed_llama: Arc<ManagedLlamaRuntime>,
    initial_profile: SecurityProfile,
    initial_paused: bool,
    initial_offline: bool,
    initial_tor_available: bool,
}

impl DoorGatewayRuntime {
    fn cover_history(&self) -> &CoverLog {
        self.cover_log
            .get_or_init(|| Arc::new(CoverLog::open(self.data_dir.join("cover-log.jsonl"))))
    }

    fn new(init: DoorGatewayInit) -> Arc<Self> {
        let DoorGatewayInit {
            data_dir,
            readonly_host_dir,
            fixture_mode,
            runtime_handle,
            inner_weak,
            managed_llama,
            initial_profile,
            initial_paused,
            initial_offline,
            initial_tor_available,
        } = init;
        let has_external_readonly_host = readonly_host_dir
            .as_deref()
            .is_some_and(|ro| ro != data_dir);
        let (mut policy, mut policy_error) = load_policy_readonly(&data_dir);
        let (persisted_paranoid, paranoid_err) = load_paranoid_state(&data_dir);
        if let Some(err) = paranoid_err {
            policy_error = Some(match policy_error {
                Some(prev) => format!("{prev} {err}"),
                None => err,
            });
        }
        let mut cfg = load_readonly_cloak_config(&data_dir, readonly_host_dir.as_deref());
        let configured_port = cfg.door_port.clamp(MIN_DOOR_PORT, MAX_DOOR_PORT);
        let configured_local_url = cfg.local_server_url.clone();
        cfg.door_port = configured_port;
        cfg.door_paused = initial_paused;
        cfg.offline_session_enforced = initial_offline;
        cfg.firewall_snapshot.security_profile = initial_profile;
        cfg.firewall_snapshot.block_secrets = policy.block_secrets;
        cfg.firewall_snapshot.mask_entities = policy.mask_entities;
        cfg.neural_pii = policy.neural_pii_enabled;
        cfg.firewall_snapshot.cover =
            policy.cover_traffic || initial_profile.enforces_tor_and_cover();
        if initial_profile.enforces_tor_and_cover() {
            cfg.firewall_snapshot.token_tor = true;
        }
        if !initial_profile.allows_boundless_attribution() {
            cfg.firewall_snapshot.boundless_attribution = false;
        }
        let mut rewrite_mode = if policy.rewrite_enabled {
            if cfg.firewall_snapshot.rewrite_mode == FirewallRewriteMode::Off {
                FirewallRewriteMode::Review
            } else {
                cfg.firewall_snapshot.rewrite_mode
            }
        } else {
            FirewallRewriteMode::Off
        };
        cfg.firewall_snapshot.rewrite_mode = if initial_profile.enforces_prompt_rewriting()
            && rewrite_mode == FirewallRewriteMode::Off
        {
            FirewallRewriteMode::Review
        } else {
            rewrite_mode
        };
        let mut security_profile = initial_profile;
        let mut saved_save_history = None;
        let mut paranoid_enabled = false;
        if let Some(pstate) = persisted_paranoid
            && pstate.enabled
        {
            cfg.paranoid_mode_enabled = true;
            cfg.paranoid_saved_posture = pstate.saved_posture;
            cfg.enforce_paranoid_locks();
            paranoid_enabled = true;
            security_profile = SecurityProfile::AnonCloud;
            rewrite_mode = FirewallRewriteMode::Review;
            policy.cover_traffic = true;
            policy.rewrite_enabled = true;
            saved_save_history = pstate.saved_save_history;
        } else {
            cfg.paranoid_mode_enabled = false;
            cfg.paranoid_saved_posture = None;
        }

        let local_adapter = Arc::new(
            LoopbackUpstreamAdapter::new(configured_local_url.clone())
                .unwrap_or_else(|_| LoopbackUpstreamAdapter::new(None).expect("empty loopback")),
        );
        let fallback_local_url = Arc::new(Mutex::new(configured_local_url));
        let creds = Arc::new(Mutex::new(open_credentials_non_mutating(
            &data_dir,
            fixture_mode,
        )));
        let route_settings = Arc::new(Mutex::new(CloudRouteSettings::from_config(&cfg)));
        let composite_tor_holder: Arc<Mutex<Weak<Self>>> = Arc::new(Mutex::new(Weak::new()));
        let tor_ref = Arc::clone(&composite_tor_holder);
        let surplus_gate = Arc::new(tokio::sync::Mutex::new(()));
        let composite = Arc::new(
            CompositeUpstreamAdapter::new(
                Arc::clone(&local_adapter),
                Arc::clone(&creds),
                route_settings,
            )
            .with_data_dir(data_dir.clone())
            .with_surplus_gate(Arc::clone(&surplus_gate))
            .with_cloak_tor(Arc::new(move || {
                let rt = lock_unpoison(&tor_ref).upgrade()?;
                rt.resolve_live_tor_addr()
            })),
        );
        let requests_handled = Arc::new(AtomicU64::new(0));
        let upstream = Arc::new(CountingDoorUpstream {
            inner: Arc::clone(&composite),
            local: Arc::clone(&local_adapter),
            managed_llama: Arc::clone(&managed_llama),
            fallback_local_url: Arc::clone(&fallback_local_url),
            requests_handled: Arc::clone(&requests_handled),
        });
        let apps_path = data_dir.join("connected-apps.json");
        let spend_ledger = if fixture_mode || has_external_readonly_host {
            SpendLedger::in_memory()
        } else {
            SpendLedger::open_live(Some(data_dir.join("spend-ledger.json")), 200)
        };
        let door_state = DoorState::new(cfg, spend_ledger, upstream).with_apps_path(apps_path);
        let (cover_nudge_tx, _) = watch::channel(0u64);
        let (rewriter_stop_tx, _) = watch::channel(0u64);

        #[cfg(unix)]
        let tor_manager = Arc::new(TorManager::new(&data_dir).with_unix_socket_dir(&data_dir));
        #[cfg(not(unix))]
        let tor_manager = Arc::new(TorManager::new(&data_dir));

        let rt = Arc::new(Self {
            data_dir,
            readonly_host_dir,
            has_external_readonly_host,
            fixture_mode,
            runtime_handle,
            inner_weak,
            local_adapter,
            fallback_local_url,
            credentials: creds,
            cred_reload_lock: Mutex::new(()),
            composite,
            door_state,
            surplus_gate,
            requests_handled,
            generation: AtomicU64::new(1),
            server_gen: AtomicU64::new(1),
            cover_gen: AtomicU64::new(0),
            paranoid_enabled_atomic: AtomicBool::new(paranoid_enabled),
            zkapi_client_attached: AtomicBool::new(false),
            tor_probe_inflight: AtomicBool::new(false),
            tor_start_inflight: AtomicBool::new(false),
            tor_gen: AtomicU64::new(0),
            tor_manager,
            bootstrapped: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            server_op_lock: Mutex::new(()),
            paranoid_op_lock: Mutex::new(()),
            policy_io_lock: Mutex::new(()),
            state: Mutex::new(MutableDoorState {
                enabled: false,
                paused: initial_paused,
                configured_port,
                bound_port: None,
                running: false,
                suspended_by_lock: false,
                suspend_reason: None,
                offline: initial_offline,
                tor_available_flag: initial_tor_available,
                security_profile,
                policy,
                rewrite_mode,
                saved_save_history,
                bind_error: None,
                action_error: None,
                policy_error,
                server: None,
            }),
            cover_ctrl: Mutex::new(CoverSessionController::default()),
            cover_log: OnceLock::new(),
            cover_nudge_tx,
            cover_task: Mutex::new(None),
            tor_cache: Mutex::new(None),
            tor_probe: Mutex::new(None),
            rewriter_worker: Arc::new(ManagedLlamaRuntime::new()),
            rewriter_start_lock: tokio::sync::Mutex::new(()),
            rewriter_stop_tx,
            rewriter_probe: Mutex::new(None),
            paranoid_status_cache: Mutex::new(None),
        });
        *lock_unpoison(&composite_tor_holder) = Arc::downgrade(&rt);
        rt.install_reworder();
        // Door requests do not advance the ledger cursor. Wake the UI without passing request data.
        let mut activity = rt.door_state.watch_activity();
        let weak = Arc::downgrade(&rt);
        rt.runtime_handle.spawn(async move {
            while activity.changed().await.is_ok()
                && let Some(rt) = weak.upgrade()
            {
                rt.notify_ui();
            }
        });
        rt
    }

    fn install_reworder(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let reworder: Reworder = Arc::new(move |texts: Vec<String>| {
            let weak = weak.clone();
            Box::pin(async move {
                let rt = weak
                    .upgrade()
                    .ok_or_else(|| DoorFailure::from(RewriteStop::Stopped))?;
                rt.reword_texts_for_door(texts).await
            })
        });
        self.door_state.set_reworder(reworder);
    }

    fn rewriter_suspended(&self) -> bool {
        let st = lock_unpoison(&self.state);
        self.closed.load(Ordering::Acquire) || st.offline || st.suspended_by_lock || st.paused
    }

    async fn reword_texts_for_door(&self, texts: Vec<String>) -> Result<Vec<String>, DoorFailure> {
        // Subscribe before inspecting the model so a stop during discovery is visible too.
        let mut stop_rx = self.rewriter_stop_tx.subscribe();
        if self.rewriter_suspended() {
            return Err(RewriteStop::Stopped.into());
        }
        let cfg = self.door_state.config();
        let eff = cfg.effective_security_profile();
        let mandatory = cfg.paranoid_mode_enabled || eff.enforces_prompt_rewriting();
        let mode = lock_unpoison(&self.state).rewrite_mode;
        if !mandatory && mode == FirewallRewriteMode::Off {
            return Ok(texts);
        }
        let probe = if let Some(cached) = lock_unpoison(&self.rewriter_probe).clone()
            && cached.checked_at.elapsed() < REWRITER_PROBE_TTL
        {
            cached
        } else {
            let data_dir = self.data_dir.clone();
            let ro_dir = self.readonly_host_dir.clone();
            let fresh =
                tokio::task::spawn_blocking(move || probe_rewriter(&data_dir, ro_dir.as_deref()))
                    .await
                    .map_err(|_| DoorFailure::from(RewriteStop::Stopped))?;
            *lock_unpoison(&self.rewriter_probe) = Some(fresh.clone());
            fresh
        };
        if stop_rx.has_changed().unwrap_or(true) || self.rewriter_suspended() {
            return Err(RewriteStop::Stopped.into());
        }
        if !probe.model_installed {
            let mut err = DoorFailure::from(RewriteStop::Stopped);
            err.code = "rewording_model_missing";
            err.message = format!(
                "Prompt rewriting is on, but {} is not installed yet, so nothing was sent. Download it in Local Models, then try again.",
                probe.model_label
            );
            return Err(err);
        }
        if !probe.binary_available {
            let mut err = DoorFailure::from(RewriteStop::Stopped);
            err.code = "rewording_worker_missing";
            err.message = "Prompt rewriting is on, but llama-server is not available on this device, so nothing was sent."
                .into();
            return Err(err);
        }
        let chars = rewrite::characters(&texts);
        let deadline = rewrite::deadline(chars);
        let outcome = tokio::select! {
            biased;
            _ = stop_rx.changed() => Err(RewriteStop::Stopped),
            res = rewrite::reword(&texts, self.ensure_rewriter_worker(deadline), deadline, std::future::pending()) => res,
        };
        if matches!(
            outcome,
            Err(RewriteStop::Cancelled | RewriteStop::TimedOut | RewriteStop::Stopped)
        ) && let Ok(_guard) = self.rewriter_start_lock.try_lock()
            && self.rewriter_worker.base_url().is_none()
        {
            let worker = Arc::clone(&self.rewriter_worker);
            let _ = tokio::task::spawn_blocking(move || {
                let _ = worker.stop();
            })
            .await;
        }
        outcome.map_err(DoorFailure::from)
    }

    async fn ensure_rewriter_worker(&self, startup: Duration) -> Option<String> {
        let _guard = self.rewriter_start_lock.lock().await;
        if self.rewriter_suspended() {
            return None;
        }
        if let Some(base) = self.rewriter_worker.base_url() {
            return Some(base);
        }
        let pin = rewording_model().ok()?;
        let data_dir = self.data_dir.clone();
        let ro_dir = self.readonly_host_dir.clone();
        let spec = pin.clone();
        let (models_dir, weights, worker_bin) = tokio::task::spawn_blocking(move || {
            let worker_bin = locate_llama_server()?;
            let ro_dedup = ro_dir.as_deref().filter(|ro| *ro != data_dir.as_path());
            for dir in [Some(data_dir.as_path()), ro_dedup].into_iter().flatten() {
                let mdir = default_models_dir(dir);
                if let Ok(w) = verify_rewording_model(&mdir, &spec) {
                    return Some((mdir, w, worker_bin));
                }
            }
            None
        })
        .await
        .ok()
        .flatten()?;
        let mut cfg = ManagedLlamaConfig::new(&pin.name, &pin.label, weights);
        cfg.binary_override = Some(worker_bin);
        cfg.ctx_size = pin.context_tokens;
        cfg.startup_timeout = startup;
        cfg.sleep_idle = self.door_state.config().free_memory.after();
        let tpl = pin.dir(&models_dir).join("chat_template.jinja");
        if tpl.is_file() {
            cfg.chat_template = Some(ChatTemplate {
                file: tpl,
                kwargs: pin.chat_template_kwargs,
            });
        }
        if self.rewriter_suspended() {
            return None;
        }
        self.rewriter_worker.start(cfg).await.ok()?.base_url
    }

    fn stop_rewriter_worker(&self) {
        self.rewriter_stop_tx
            .send_modify(|n| *n = n.wrapping_add(1));
        let _ = self.rewriter_worker.stop();
    }

    fn invalidate_probes(&self) {
        *lock_unpoison(&self.tor_probe) = None;
        *lock_unpoison(&self.rewriter_probe) = None;
    }

    fn rewriter_probe_cached(&self, force: bool) -> RewriterProbe {
        if !force
            && let Some(cached) = lock_unpoison(&self.rewriter_probe).clone()
            && cached.checked_at.elapsed() < REWRITER_PROBE_TTL
        {
            return cached;
        }
        let fresh = probe_rewriter(&self.data_dir, self.readonly_host_dir.as_deref());
        *lock_unpoison(&self.rewriter_probe) = Some(fresh.clone());
        fresh
    }

    fn live_tor_generation(&self, st: &MutableDoorState) -> Option<u64> {
        (st.tor_available_flag
            && !st.offline
            && !st.paused
            && !st.suspended_by_lock
            && st.security_profile.allows_any_cloud()
            && !self.closed.load(Ordering::Acquire))
        .then(|| self.tor_gen.load(Ordering::Acquire))
    }

    fn cached_tor_reachable(&self, st: &MutableDoorState) -> bool {
        self.live_tor_generation(st).is_some()
            && lock_unpoison(&self.tor_probe)
                .as_ref()
                .is_some_and(|c| c.checked_at.elapsed() < TOR_PROBE_TTL && c.reachable)
    }

    /// Returns whether readiness changed, or None if this result was superseded.
    fn record_tor_probe(
        &self,
        generation: u64,
        discovered: Option<String>,
        reachable: bool,
    ) -> Option<bool> {
        let st = lock_unpoison(&self.state);
        if self.live_tor_generation(&st) != Some(generation) {
            return None;
        }
        if !reachable {
            *lock_unpoison(&self.tor_cache) = None;
        }
        let mut cache = lock_unpoison(&self.tor_probe);
        let was = cache.as_ref().is_some_and(|c| c.reachable);
        *cache = Some(TorProbeCache {
            checked_at: Instant::now(),
            discovered,
            reachable,
        });
        Some(was != reachable)
    }

    fn refresh_tor_probe_sync(&self) -> Option<(u64, String)> {
        let generation = self.live_tor_generation(&lock_unpoison(&self.state))?;
        let raw = self.discover_tor_proxy();
        let reachable = raw.as_deref().is_some_and(probe_tor_raw_reachable_sync);
        self.record_tor_probe(generation, raw.clone(), reachable)?;
        raw.filter(|_| reachable).map(|addr| (generation, addr))
    }

    /// Never connect from the UI thread. Read only results for the current session.
    fn probe_tor_snapshot(self: &Arc<Self>, generation: Option<u64>) -> bool {
        let Some(generation) = generation else {
            return false;
        };
        let Some(raw) = self.discover_tor_proxy() else {
            self.record_tor_probe(generation, None, false);
            return false;
        };
        let prev_reachable = {
            let st = lock_unpoison(&self.state);
            if self.live_tor_generation(&st) != Some(generation) {
                return false;
            }
            let cache = lock_unpoison(&self.tor_probe);
            if let Some(entry) = cache.as_ref()
                && entry.discovered.as_deref() == Some(raw.as_str())
            {
                if entry.checked_at.elapsed() < TOR_PROBE_TTL {
                    return entry.reachable;
                }
                entry.reachable
            } else {
                false
            }
        };
        if !self.tor_probe_inflight.swap(true, Ordering::AcqRel) {
            let rt = Arc::clone(self);
            self.runtime_handle.spawn_blocking(move || {
                let current = rt.live_tor_generation(&lock_unpoison(&rt.state));
                let changed = if current == Some(generation) {
                    let reachable = probe_tor_raw_reachable_sync(&raw);
                    rt.record_tor_probe(generation, Some(raw), reachable) == Some(true)
                } else {
                    false
                };
                rt.tor_probe_inflight.store(false, Ordering::Release);
                if changed {
                    rt.sync_door_config_and_readiness();
                    rt.notify_ui();
                }
            });
        }
        prev_reachable
    }

    fn resolve_live_tor_addr(&self) -> Option<SocketAddr> {
        let generation = self.live_tor_generation(&lock_unpoison(&self.state))?;
        let raw = self.discover_tor_proxy()?;
        self.resolve_tor_addr(generation, &raw)
    }

    fn resolve_tor_addr(&self, generation: u64, raw: &str) -> Option<SocketAddr> {
        {
            let st = lock_unpoison(&self.state);
            if self.live_tor_generation(&st) != Some(generation) {
                return None;
            }
            let cache = lock_unpoison(&self.tor_cache);
            if let Some(entry) = cache.as_ref()
                && entry.raw == raw
            {
                return Some(entry.addr);
            }
        }
        // The bridge must be started on Tokio. Keep socket work outside the state lock.
        let _enter = self.runtime_handle.enter();
        let result = resolve_tor_socket_addr(raw);
        let st = lock_unpoison(&self.state);
        if self.live_tor_generation(&st) != Some(generation) {
            return None;
        }
        let mut cache = lock_unpoison(&self.tor_cache);
        *cache = result.ok().map(|(resolver, addr)| CachedTorProxy {
            raw: raw.to_owned(),
            _resolver: resolver,
            addr,
        });
        cache.as_ref().map(|c| c.addr)
    }

    fn discover_tor_proxy(&self) -> Option<String> {
        #[cfg(unix)]
        if let Some(sock) = self.tor_manager.unix_socks_path()
            && is_non_symlink_unix_socket(&sock)
            && let Some(s) = sock.to_str()
        {
            return Some(s.to_owned());
        }
        if let Some(addr) = self.tor_manager.socks_addr() {
            return Some(format!("socks5h://{addr}"));
        }
        discover_live_tor_proxy(&self.data_dir, self.readonly_host_dir.as_deref(), true)
    }

    fn should_run_managed_tor(&self) -> bool {
        if self.fixture_mode
            || self.has_external_readonly_host
            || self.closed.load(Ordering::Acquire)
        {
            return false;
        }
        let st = lock_unpoison(&self.state);
        st.enabled
            && !st.offline
            && !st.suspended_by_lock
            && !st.paused
            && st.security_profile.allows_any_cloud()
            && st.tor_available_flag
    }

    fn has_external_tor_proxy(&self) -> bool {
        let Some(found) =
            discover_live_tor_proxy(&self.data_dir, self.readonly_host_dir.as_deref(), true)
        else {
            return false;
        };
        #[cfg(unix)]
        if default_tor_unix_socket_path(&self.data_dir).to_str() == Some(found.as_str()) {
            // Ignore our own possibly stale socket file when our TorManager is stopped/failed.
            return UnixStream::connect(&found).is_ok();
        }
        #[cfg(not(unix))]
        let _ = found;
        true
    }

    fn reconcile_managed_tor_async(self: &Arc<Self>) {
        if self.should_run_managed_tor() {
            self.ensure_managed_tor_async();
        } else {
            self.stop_managed_tor_async();
        }
    }

    fn ensure_managed_tor_async(self: &Arc<Self>) {
        if !self.should_run_managed_tor()
            || self.tor_manager.status().state == TorState::Bootstrapped
            || self.has_external_tor_proxy()
            || locate_tor_binary().is_none()
        {
            return;
        }
        let my_gen = self.next_tor_generation();
        if self.tor_start_inflight.swap(true, Ordering::AcqRel) {
            return;
        }
        let rt = Arc::clone(self);
        self.runtime_handle.spawn(async move {
            let started = {
                let _guard = crate::service::AtomicFlagResetGuard(&rt.tor_start_inflight);
                let mgr = Arc::clone(&rt.tor_manager);
                let rt_chk = Arc::clone(&rt);
                let ok = tokio::task::spawn_blocking(move || {
                    mgr.start(|_| {
                        if rt_chk.tor_gen.load(Ordering::Acquire) == my_gen
                            && rt_chk.should_run_managed_tor()
                        {
                            Ok(())
                        } else {
                            Err((Reason::TorUnavailable, "Tor start superseded".into()))
                        }
                    })
                })
                .await
                .ok()
                .is_some_and(|r| r.is_ok());
                if !rt.should_run_managed_tor() || rt.tor_gen.load(Ordering::Acquire) != my_gen {
                    if ok {
                        let mgr = Arc::clone(&rt.tor_manager);
                        let _ = tokio::task::spawn_blocking(move || mgr.stop()).await;
                    }
                    false
                } else {
                    ok
                }
            };
            if started {
                rt.invalidate_probes();
                let rt_probe = Arc::clone(&rt);
                let _ =
                    tokio::task::spawn_blocking(move || rt_probe.refresh_tor_probe_sync()).await;
                rt.sync_door_config_and_readiness();
                rt.notify_ui();
            } else if rt.tor_gen.load(Ordering::Acquire) != my_gen && rt.should_run_managed_tor() {
                rt.ensure_managed_tor_async();
            }
        });
    }

    fn stop_managed_tor_async(self: &Arc<Self>) {
        let my_gen = self.next_tor_generation();
        if self.fixture_mode || self.has_external_readonly_host {
            return;
        }
        let rt = Arc::clone(self);
        self.runtime_handle.spawn(async move {
            if rt.tor_gen.load(Ordering::Acquire) != my_gen || rt.should_run_managed_tor() {
                return;
            }
            let mgr = Arc::clone(&rt.tor_manager);
            let _ = tokio::task::spawn_blocking(move || mgr.stop()).await;
        });
    }

    fn next_tor_generation(&self) -> u64 {
        // Serialize invalidation with the final posture check and both cache writes.
        let _state = lock_unpoison(&self.state);
        *lock_unpoison(&self.tor_cache) = None;
        *lock_unpoison(&self.tor_probe) = None;
        self.tor_gen.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn notify_ui(&self) {
        if let Some(arc) = self.inner_weak.upgrade() {
            if let Ok(mut g) = arc.lock() {
                broadcast_workspace_update(&mut g, None);
            }
            if Handle::try_current().is_ok()
                && let Ok(inner) = Arc::try_unwrap(arc)
            {
                let _ = std::thread::Builder::new()
                    .name("cloak-inner-drop".into())
                    .spawn(move || drop(inner));
            }
        }
    }

    fn sync_door_config_and_readiness(&self) {
        let (cfg_clone, tor_ready) = {
            let st = lock_unpoison(&self.state);
            let tor_ready = self.cached_tor_reachable(&st);
            let updated = self.door_state.update_config(|c| {
                c.door_port = st.configured_port;
                c.door_paused = st.paused;
                c.offline_session_enforced = st.offline;
                c.firewall_snapshot.block_secrets = st.policy.block_secrets;
                c.firewall_snapshot.mask_entities = st.policy.mask_entities;
                c.neural_pii = st.policy.neural_pii_enabled;
                if c.paranoid_mode_enabled {
                    c.enforce_paranoid_locks();
                } else {
                    c.firewall_snapshot.security_profile = st.security_profile;
                    c.firewall_snapshot.cover =
                        st.policy.cover_traffic || st.security_profile.enforces_tor_and_cover();
                    c.firewall_snapshot.rewrite_mode =
                        if st.security_profile.enforces_prompt_rewriting()
                            && st.rewrite_mode == FirewallRewriteMode::Off
                        {
                            FirewallRewriteMode::Review
                        } else {
                            st.rewrite_mode
                        };
                    if st.security_profile.enforces_tor_and_cover() {
                        c.firewall_snapshot.token_tor = true;
                    }
                    if !st.security_profile.allows_boundless_attribution() {
                        c.firewall_snapshot.boundless_attribution = false;
                    }
                }
            });
            (updated, tor_ready)
        };
        self.composite.sync_from_config(&cfg_clone);
        let cover_state = lock_unpoison(&self.cover_ctrl).state;
        let zkapi_ready = self.zkapi_client_attached.load(Ordering::Acquire);
        self.door_state
            .set_live_paranoid_readiness(LiveParanoidReadiness {
                tor_ready,
                cover_state: if !tor_ready && cover_state == CoverLiveState::Active {
                    CoverLiveState::PausedTorDown
                } else {
                    cover_state
                },
                zkapi_ready,
            });
    }

    fn want_cover_worker(&self) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        let st = lock_unpoison(&self.state);
        if !st.enabled || st.paused || st.offline || st.suspended_by_lock {
            return false;
        }
        let cfg = self.door_state.config();
        let eff = cfg.effective_security_profile();
        eff.allows_any_cloud()
            && (cfg.paranoid_mode_enabled
                || eff.enforces_tor_and_cover()
                || st.policy.cover_traffic)
    }

    fn reconcile_cover_worker(self: &Arc<Self>, stop_end_session: bool) {
        if !self.want_cover_worker() {
            self.stop_cover_worker(stop_end_session);
            self.sync_door_config_and_readiness();
            return;
        }
        let mut task_slot = lock_unpoison(&self.cover_task);
        if let Some(handle) = task_slot.as_ref()
            && !handle.is_finished()
        {
            self.cover_nudge_tx.send_modify(|n| *n = n.wrapping_add(1));
            drop(task_slot);
            self.sync_door_config_and_readiness();
            return;
        }
        let my_gen = self.cover_gen.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut ctrl = lock_unpoison(&self.cover_ctrl);
            ctrl.resume_protected_session();
        }
        let rt = Arc::clone(self);
        let mut nudge_rx = self.cover_nudge_tx.subscribe();
        let handle = self.runtime_handle.spawn(async move {
            run_cover_worker(rt, my_gen, &mut nudge_rx).await;
        });
        *task_slot = Some(handle);
        drop(task_slot);
        self.sync_door_config_and_readiness();
    }

    fn stop_cover_worker(&self, end_session: bool) {
        self.cover_gen.fetch_add(1, Ordering::SeqCst);
        self.cover_nudge_tx.send_modify(|n| *n = n.wrapping_add(1));
        if let Some(handle) = lock_unpoison(&self.cover_task).take() {
            handle.abort();
        }
        let mut ctrl = lock_unpoison(&self.cover_ctrl);
        if end_session {
            ctrl.end_protected_session();
        } else {
            ctrl.active_worker_id = None;
            if ctrl.state != CoverLiveState::PausedCapReached {
                ctrl.state = CoverLiveState::Off;
            }
        }
    }

    fn run_server_reconcile_sync(&self, force_restart: bool) {
        let _op = lock_unpoison(&self.server_op_lock);
        self.runtime_handle
            .block_on(self.reconcile_server_locked_async(force_restart));
    }

    fn reconcile_server(self: &Arc<Self>, force_restart: bool) {
        match Handle::try_current() {
            Err(_) => self.run_server_reconcile_sync(force_restart),
            Ok(cur) if cur.id() == self.runtime_handle.id() => {
                if cur.runtime_flavor() == RuntimeFlavor::MultiThread {
                    tokio::task::block_in_place(|| self.run_server_reconcile_sync(force_restart));
                } else {
                    let rt = Arc::clone(self);
                    let _ = std::thread::Builder::new()
                        .name("cloak-door-reconcile".into())
                        .spawn(move || {
                            rt.run_server_reconcile_sync(force_restart);
                            rt.notify_ui();
                        });
                }
            }
            Ok(_) => {
                // External Tokio runtime: wait on a plain OS thread driving `self.runtime_handle`
                // so callers synchronously observe the post-bind/post-stop snapshot without
                // nesting `block_on` on the caller's runtime.
                let rt = Arc::clone(self);
                let _ = std::thread::Builder::new()
                    .name("cloak-door-reconcile".into())
                    .spawn(move || rt.run_server_reconcile_sync(force_restart))
                    .and_then(|h| h.join().map_err(|_| io::Error::other("reconcile panic")));
            }
        }
    }

    async fn reconcile_server_locked_async(&self, force_restart: bool) {
        let (target_gen, want_running, target_port, prev_server, already_bound_same) = {
            let mut st = lock_unpoison(&self.state);
            let target_gen = self.server_gen.load(Ordering::SeqCst);
            let want_running = !self.closed.load(Ordering::Acquire)
                && st.enabled
                && !st.paused
                && !st.offline
                && !st.suspended_by_lock;
            let target_port = st.configured_port;
            let already_bound_same = !force_restart
                && st
                    .server
                    .as_ref()
                    .is_some_and(|srv| srv.port() == target_port);
            let prev_server = if !want_running || !already_bound_same {
                st.running = false;
                st.bound_port = None;
                st.server.take()
            } else {
                None
            };
            (
                target_gen,
                want_running,
                target_port,
                prev_server,
                already_bound_same,
            )
        };

        if let Some(prev) = prev_server {
            let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, prev.shutdown()).await;
        }

        if !want_running {
            let mut st = lock_unpoison(&self.state);
            if self.server_gen.load(Ordering::SeqCst) == target_gen {
                st.running = false;
                st.bound_port = None;
                if st.paused || !st.enabled || st.offline || st.suspended_by_lock {
                    st.bind_error = None;
                }
            }
            return;
        }

        if already_bound_same {
            let mut st = lock_unpoison(&self.state);
            if self.server_gen.load(Ordering::SeqCst) == target_gen {
                st.running = true;
                st.bound_port = Some(target_port);
                st.bind_error = None;
            }
            return;
        }

        if !(MIN_DOOR_PORT..=MAX_DOOR_PORT).contains(&target_port) {
            let mut st = lock_unpoison(&self.state);
            if self.server_gen.load(Ordering::SeqCst) == target_gen {
                st.running = false;
                st.bound_port = None;
                st.bind_error = Some(format!(
                    "CloakDoor port must be between {MIN_DOOR_PORT} and {MAX_DOOR_PORT} (loopback 127.0.0.1 only)."
                ));
            }
            return;
        }

        let bind_res = DoorServer::bind(self.door_state.clone(), target_port).await;
        match bind_res {
            Ok(server) => {
                let bound = server.port();
                let stale_server = {
                    let mut st = lock_unpoison(&self.state);
                    let still_current = self.server_gen.load(Ordering::SeqCst) == target_gen
                        && !self.closed.load(Ordering::Acquire)
                        && st.enabled
                        && !st.paused
                        && !st.offline
                        && !st.suspended_by_lock
                        && st.configured_port == target_port;
                    if still_current {
                        st.running = true;
                        st.bound_port = Some(bound);
                        st.bind_error = None;
                        st.server.replace(server)
                    } else {
                        Some(server)
                    }
                };
                if let Some(old) = stale_server {
                    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, old.shutdown()).await;
                }
            }
            Err(err) => {
                let msg = format_bind_error(target_port, &err);
                let mut st = lock_unpoison(&self.state);
                if self.server_gen.load(Ordering::SeqCst) == target_gen {
                    st.running = false;
                    st.bound_port = None;
                    st.bind_error = Some(msg);
                }
            }
        }
    }

    fn shutdown_sync(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.server_gen.fetch_add(1, Ordering::SeqCst);
        self.next_tor_generation();
        self.stop_cover_worker(true);
        let _ = self.tor_manager.stop();
        self.stop_rewriter_worker();
        let prev = {
            let mut st = lock_unpoison(&self.state);
            st.running = false;
            st.bound_port = None;
            st.server.take()
        };
        if let Some(srv) = prev {
            match Handle::try_current() {
                Err(_) => {
                    let _ = self.runtime_handle.block_on(async {
                        tokio::time::timeout(SHUTDOWN_TIMEOUT, srv.shutdown()).await
                    });
                }
                Ok(cur)
                    if cur.id() == self.runtime_handle.id()
                        && cur.runtime_flavor() == RuntimeFlavor::MultiThread =>
                {
                    tokio::task::block_in_place(|| {
                        let _ = self.runtime_handle.block_on(async {
                            tokio::time::timeout(SHUTDOWN_TIMEOUT, srv.shutdown()).await
                        });
                    });
                }
                Ok(_) => {
                    let handle = self.runtime_handle.clone();
                    let _ = std::thread::Builder::new()
                        .name("cloak-door-shutdown".into())
                        .spawn(move || {
                            let _ = handle.block_on(async {
                                tokio::time::timeout(SHUTDOWN_TIMEOUT, srv.shutdown()).await
                            });
                        })
                        .and_then(|h| h.join().map_err(|_| io::Error::other("shutdown panic")));
                }
            }
        }
    }

    fn build_snapshot(
        self: &Arc<Self>,
        local_model_ready: bool,
        installed_model_label: Option<String>,
    ) -> DoorGatewaySnapshot {
        let (
            enabled,
            paused,
            running,
            suspended,
            suspend_reason,
            bound_port,
            configured_port,
            policy,
            rewrite_mode,
            last_error,
            policy_error,
            offline,
            tor_generation,
            security_profile,
        ) = {
            let st = lock_unpoison(&self.state);
            (
                st.enabled,
                st.paused,
                st.running,
                st.suspended_by_lock,
                st.suspend_reason.clone(),
                st.bound_port,
                st.configured_port,
                st.policy,
                st.rewrite_mode,
                st.action_error.clone().or_else(|| st.bind_error.clone()),
                st.policy_error.clone(),
                st.offline,
                self.live_tor_generation(&st),
                st.security_profile,
            )
        };
        let cfg = self.door_state.config();
        let eff_profile = cfg.effective_security_profile();
        let paranoid_enabled = cfg.paranoid_mode_enabled;
        let saved_profile = cfg
            .paranoid_saved_posture
            .as_ref()
            .map(|p| p.security_profile);
        let tor_ready = self.probe_tor_snapshot(tor_generation);
        let ctrl = lock_unpoison(&self.cover_ctrl).clone();
        let effective_cover_state = if !tor_ready && ctrl.state == CoverLiveState::Active {
            CoverLiveState::PausedTorDown
        } else {
            ctrl.state
        };
        let cover_required = paranoid_enabled || eff_profile.enforces_tor_and_cover();
        let cover_effective_enabled = !offline
            && !paused
            && eff_profile.allows_any_cloud()
            && (cover_required || policy.cover_traffic);
        let (cover_status_label, cover_detail) = if offline {
            (
                "Paused · Offline".to_owned(),
                "No background cover traffic runs while Offline Session is enforced.".to_owned(),
            )
        } else if !eff_profile.allows_any_cloud() {
            (
                "Off · Local only".to_owned(),
                "Cover traffic stays off while Local only is active.".to_owned(),
            )
        } else if paused {
            (
                "Paused".to_owned(),
                "Cover traffic pauses while CloakDoor is paused.".to_owned(),
            )
        } else if !cover_effective_enabled {
            (
                "Off".to_owned(),
                "Enable cover traffic to periodically fetch public web pages over isolated Tor circuits."
                    .to_owned(),
            )
        } else if !tor_ready {
            (
                "Tor required".to_owned(),
                "Waiting for a live Tor SOCKS5 proxy. Cloak never sends cover traffic over clearnet."
                    .to_owned(),
            )
        } else {
            match effective_cover_state {
                CoverLiveState::Active => (
                    "Active over Tor".to_owned(),
                    "Fetching random allow-listed public pages over isolated Tor circuits with offline TLS roots."
                        .to_owned(),
                ),
                CoverLiveState::PausedCapReached => (
                    "Paused · Cap reached".to_owned(),
                    "Session byte or request cap reached; resume or start a new session to continue."
                        .to_owned(),
                ),
                CoverLiveState::PausedTorDown => (
                    "Paused · Tor disconnected".to_owned(),
                    "Tor disconnected; cover traffic resumes automatically once Tor reconnects."
                        .to_owned(),
                ),
                CoverLiveState::PausedWorkerStopped => (
                    "Stopped".to_owned(),
                    "Cover worker is stopped. Start or resume CloakDoor to restart it.".to_owned(),
                ),
                CoverLiveState::StoppedSessionEnded => (
                    "Session ended".to_owned(),
                    "Protected cover session ended.".to_owned(),
                ),
                CoverLiveState::Off => (
                    if enabled { "Starting…" } else { "Ready (listener off)" }.to_owned(),
                    if enabled {
                        "Tor SOCKS5 detected; starting single bounded cover-traffic worker."
                            .to_owned()
                    } else {
                        "Start CloakDoor to begin bounded cover-traffic fetches over Tor.".to_owned()
                    },
                ),
            }
        };

        let rprobe = self.rewriter_probe_cached(false);
        let rewriter_ready = rprobe.ready();
        let worker_running = self.rewriter_worker.status().running;
        let effective_rewrite_mode = if paranoid_enabled
            || (eff_profile.enforces_prompt_rewriting() && rewrite_mode == FirewallRewriteMode::Off)
        {
            FirewallRewriteMode::Review
        } else {
            rewrite_mode
        };
        let rewrite_enabled = effective_rewrite_mode != FirewallRewriteMode::Off;
        let (rewrite_status_label, rewrite_detail) = if !rewrite_enabled {
            (
                "Off".to_owned(),
                "Prompts are sent without local grammar-constrained rewording.".to_owned(),
            )
        } else if !rprobe.model_installed {
            (
                "Model missing".to_owned(),
                format!(
                    "{} ({}) is not installed yet. Cloud routes that require rewording will block until downloaded.",
                    rprobe.model_label,
                    rewrite_mode_label(effective_rewrite_mode),
                ),
            )
        } else if !rprobe.binary_available {
            (
                "Worker missing".to_owned(),
                format!(
                    "{} is installed, but llama-server was not found. Rewording-required routes will block.",
                    rprobe.model_label,
                ),
            )
        } else if worker_running {
            (
                format!("Active · {}", rewrite_mode_label(effective_rewrite_mode)),
                format!("{} worker is running on loopback.", rprobe.model_label),
            )
        } else {
            (
                format!("Ready · {}", rewrite_mode_label(effective_rewrite_mode)),
                format!(
                    "{} is installed on disk and verified on startup for outbound cloud prompts.",
                    rprobe.model_label
                ),
            )
        };

        let platform = PlatformKind::current();
        let zkapi_ready = zkapi_supported_on_platform(platform)
            && self.zkapi_client_attached.load(Ordering::Acquire);
        let paranoid_input = ParanoidReadinessInput {
            paranoid_enabled,
            security_profile: eff_profile,
            offline_session_enforced: offline,
            platform,
            local_model_ready,
            installed_model_label,
            host_ram_gb: cached_host_ram_gib(),
            remote_route: if eff_profile.allows_zkapi() {
                DoorRoute::Zkapi
            } else {
                DoorRoute::Local
            },
            tor_ready,
            cover_required: cover_required || policy.cover_traffic,
            cover_state: effective_cover_state,
            zkapi_ready,
            rewriter_ready,
            budget_enforceable: cfg.spend_policy.enabled,
            remaining_budget_micro_usd: cfg.spend_policy.enabled.then(|| {
                self.door_state
                    .spend_snapshot()
                    .remaining_today_micro_usd(cfg.spend_policy.daily_limit_micro_usd)
            }),
            pending_question_review: false,
            caller_requested_remote: false,
        };
        let paranoid_status = {
            let mut cache = lock_unpoison(&self.paranoid_status_cache);
            if let Some((prev_in, prev_out)) = cache.as_ref()
                && *prev_in == paranoid_input
            {
                prev_out.clone()
            } else {
                let computed = evaluate_paranoid_status(&paranoid_input);
                *cache = Some((paranoid_input, computed.clone()));
                computed
            }
        };

        let app_reqs: u64 = self.door_state.list_apps().iter().map(|a| a.requests).sum();
        let act_reqs = self.door_state.list_recent_activity().len() as u64;
        let requests_handled = self
            .requests_handled
            .load(Ordering::Relaxed)
            .max(app_reqs)
            .max(act_reqs);

        DoorGatewaySnapshot {
            enabled,
            running,
            paused,
            suspended,
            suspend_reason,
            bound_port,
            configured_port,
            active_policy: policy,
            last_error,
            policy_error,
            requests_handled,
            generation: self.generation.load(Ordering::Acquire),
            security_profile,
            offline_session_enforced: offline,
            paranoid: DoorParanoidSnapshot {
                enabled: paranoid_enabled,
                saved_profile,
                local_model_ready,
                tor_ready,
                rewriter_ready,
                zkapi_ready,
                // Only the toggle result carries a notice. Later snapshots use live readiness.
                last_notice: None,
                status: paranoid_status,
            },
            cover_traffic: DoorCoverSnapshot {
                configured_enabled: policy.cover_traffic,
                required_by_policy: cover_required,
                effective_enabled: cover_effective_enabled,
                live_state: effective_cover_state,
                status_label: cover_status_label,
                detail: cover_detail,
                tor_available: tor_ready,
                total_requests: ctrl.total_requests,
                total_bytes: ctrl.total_bytes,
                failed_requests: ctrl.failed_requests,
                max_requests_per_session: ctrl.max_requests_per_session,
                max_bytes_per_session: ctrl.max_bytes_per_session,
            },
            rewrite: DoorRewriteSnapshot {
                enabled: rewrite_enabled,
                mode: effective_rewrite_mode,
                locked_by_paranoid: paranoid_enabled,
                model_label: rprobe.model_label,
                model_installed: rprobe.model_installed,
                binary_available: rprobe.binary_available,
                worker_running,
                ready: rewriter_ready,
                status_label: rewrite_status_label,
                detail: rewrite_detail,
            },
        }
    }
}

async fn run_cover_worker(
    rt: Arc<DoorGatewayRuntime>,
    my_gen: u64,
    nudge_rx: &mut watch::Receiver<u64>,
) {
    let pool: Vec<String> = CoverTrafficPolicy::embedded()
        .urls()
        .iter()
        .filter(|u| is_allowed_cover_url(u))
        .cloned()
        .collect();
    let mut pages = Vec::new();
    let mut last_state = lock_unpoison(&rt.cover_ctrl).state;
    loop {
        if rt.cover_gen.load(Ordering::SeqCst) != my_gen || !rt.want_cover_worker() {
            break;
        }
        let rt_probe = Arc::clone(&rt);
        let tor_resolved = tokio::task::spawn_blocking(move || {
            let (generation, raw) = rt_probe.refresh_tor_probe_sync()?;
            let addr = rt_probe.resolve_tor_addr(generation, &raw)?;
            Some((generation, raw, addr))
        })
        .await
        .ok()
        .flatten();
        let Some((tor_generation, tor_raw, tor_addr)) = tor_resolved else {
            pages.clear();
            let next = {
                let mut ctrl = lock_unpoison(&rt.cover_ctrl);
                ctrl.on_tor_disconnected();
                ctrl.state
            };
            rt.sync_door_config_and_readiness();
            if next != last_state {
                last_state = next;
                rt.notify_ui();
            }
            tokio::select! {
                _ = tokio::time::sleep(cover_idle_wait()) => {}
                res = nudge_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                }
            }
            continue;
        };
        let (allowed, st) = {
            let mut ctrl = lock_unpoison(&rt.cover_ctrl);
            if ctrl.state == CoverLiveState::StoppedSessionEnded {
                (false, ctrl.state)
            } else {
                let ok = ctrl.acquire_worker(COVER_WORKER_ID).is_ok() && !ctrl.is_cap_reached();
                (ok, ctrl.state)
            }
        };
        rt.sync_door_config_and_readiness();
        if st != last_state {
            last_state = st;
            rt.notify_ui();
        }
        if !allowed {
            tokio::select! {
                _ = tokio::time::sleep(cover_idle_wait()) => {}
                res = nudge_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                }
            }
            continue;
        }
        if pages.is_empty() {
            pages = pick_cover_pages(&pool);
            tokio::select! {
                _ = tokio::time::sleep(cover_idle_wait()) => {}
                res = nudge_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                }
            }
            continue;
        }
        let Some(url) = pick_cover_page(&pages) else {
            break;
        };
        let entry = tokio::select! {
            biased;
            res = nudge_rx.changed() => {
                if res.is_err() {
                    break;
                }
                continue;
            }
            entry = fetch_cover_page(tor_addr, &url) => entry,
        };
        if rt.cover_gen.load(Ordering::SeqCst) != my_gen || !rt.want_cover_worker() {
            break;
        }
        let next_st = {
            let mut ctrl = lock_unpoison(&rt.cover_ctrl);
            let st = ctrl.record_fetch(entry.bytes, entry.error.is_some());
            if entry.error.as_deref() == Some("unreachable") {
                ctrl.on_tor_disconnected();
                ctrl.state
            } else {
                st
            }
        };
        if entry.error.as_deref() == Some("unreachable") {
            rt.record_tor_probe(tor_generation, Some(tor_raw), false);
        }
        rt.sync_door_config_and_readiness();
        if !rt.has_external_readonly_host {
            let _ = rt.cover_history().append(entry);
        }
        last_state = next_st;
        rt.notify_ui();
        tokio::select! {
            _ = tokio::time::sleep(cover_fetch_wait()) => {}
            res = nudge_rx.changed() => {
                if res.is_err() {
                    break;
                }
            }
        }
    }
}

impl DesktopService {
    pub(crate) fn door_spend_sink(&self) -> Option<DoorState> {
        self.inner
            .lock()
            .expect("service lock")
            .door_gateway
            .get()
            .map(|rt| rt.door_state.clone())
    }

    pub(crate) fn door_surplus_gate(&self) -> Arc<tokio::sync::Mutex<()>> {
        self.inner
            .lock()
            .expect("service lock")
            .door_gateway
            .get()
            .map(|rt| Arc::clone(&rt.surplus_gate))
            .unwrap_or_else(|| Arc::new(tokio::sync::Mutex::new(())))
    }

    pub fn discover_managed_tor_endpoint(&self, tor_available: bool) -> Option<String> {
        if !tor_available {
            return None;
        }
        let (rt, data_dir, ro) = {
            let g = self.inner.lock().expect("service lock");
            (
                g.door_gateway.get(),
                g.db_path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(".")),
                g.readonly_host_dir.clone(),
            )
        };
        match rt {
            Some(rt) => rt.discover_tor_proxy(),
            None => discover_live_tor_proxy(&data_dir, ro.as_deref(), tor_available),
        }
    }

    pub fn settings_firewall(&self) -> cloak_core::FirewallSettingsSnapshot {
        self.door_rt().door_state.config().firewall_snapshot.clone()
    }

    pub fn model_preferences(&self) -> ModelPreferences {
        let cfg = self.door_rt().door_state.config();
        ModelPreferences {
            free_memory: cfg.free_memory,
            proof_freshness: cfg.proof_freshness,
            venice_all_tiers: cfg.venice_all_tiers,
        }
    }

    pub fn apply_model_preferences(&self, prefs: ModelPreferences) {
        let rt = self.door_rt();
        let cfg = rt.door_state.update_config(|cfg| prefs.apply(cfg));
        rt.composite.sync_from_config(&cfg);
    }

    pub fn cover_entries(&self) -> Vec<CoverEntry> {
        self.door_rt().cover_history().entries()
    }

    pub fn clear_cover_entries(&self, which: CoverLogClear) -> Result<(), String> {
        self.door_rt()
            .cover_history()
            .clear(which)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn door_route_settings(&self) -> cloak_door::CloudRouteSettings {
        self.inner
            .lock()
            .expect("service lock")
            .door_gateway
            .get()
            .map(|rt| CloudRouteSettings::from_config(&rt.door_state.config()))
            .unwrap_or_default()
    }

    pub(crate) fn init_door_gateway(&self) {
        let (
            data_dir,
            readonly_host_dir,
            fixture_mode,
            managed_llama,
            profile,
            paused,
            offline,
            tor_available,
        ) = {
            let g = self.inner.lock().expect("service lock");
            let data_dir = g
                .db_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| g.workspace_agent.workspace_root.clone());
            (
                data_dir,
                g.readonly_host_dir.clone(),
                g.fixture_mode,
                Arc::clone(&g.workspace_agent.managed_llama),
                wire_to_profile(&g.meta.security_profile),
                g.meta.apps_paused,
                g.meta.offline_session_enforced,
                g.meta.tor_available,
            )
        };
        let rt = DoorGatewayRuntime::new(DoorGatewayInit {
            data_dir,
            readonly_host_dir,
            fixture_mode,
            runtime_handle: self.runtime_bridge().handle(),
            inner_weak: Arc::downgrade(&self.inner),
            managed_llama,
            initial_profile: profile,
            initial_paused: paused,
            initial_offline: offline,
            initial_tor_available: tor_available,
        });
        let restored_paranoid = rt.paranoid_enabled_atomic.load(Ordering::Acquire);
        let mut g = self.inner.lock().expect("service lock");
        g.door_gateway.attach(rt);
        if restored_paranoid {
            g.workspace_agent.paranoid_mode = true;
            g.workspace_agent.save_history_enabled = false;
            g.workspace_agent.sync_worker_contract_for_active();
            if wire_to_profile(&g.meta.security_profile) != SecurityProfile::AnonCloud {
                g.meta.security_profile = profile_to_wire(SecurityProfile::AnonCloud).to_owned();
                let _ = g.ledger.save_meta(&g.meta);
            }
        }
    }

    fn door_rt(&self) -> Arc<DoorGatewayRuntime> {
        self.inner
            .lock()
            .expect("service lock")
            .door_gateway
            .get()
            .expect("door gateway initialized")
    }

    /// Returns `true` when an external, strictly read-only host directory (`ro != data_dir`) is attached.
    pub fn has_external_readonly_host(&self) -> bool {
        let g = self.inner.lock().expect("service lock");
        let data_dir = g
            .db_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| g.workspace_agent.workspace_root.clone());
        g.readonly_host_dir
            .as_deref()
            .is_some_and(|ro| ro != data_dir.as_path())
    }

    pub fn running_model_worker(&self) -> Option<String> {
        let worker = self
            .inner
            .lock()
            .expect("service lock")
            .workspace_agent
            .managed_llama
            .status();
        worker
            .running
            .then(|| worker.model_name.unwrap_or(worker.summary))
    }

    fn local_model_readiness(&self) -> (bool, Option<String>) {
        let g = self.inner.lock().expect("service lock");
        let llama_st = g.workspace_agent.managed_llama.status();
        let label = g
            .workspace_agent
            .cached_local_models
            .iter()
            .find(|m| m.installed && m.runnable_on_host)
            .map(|m| m.display_name.clone())
            .or_else(|| llama_st.running.then_some(llama_st.model_name).flatten());
        let ready = llama_st.running
            || !g.workspace_agent.effective_missing_local_model()
            || label.is_some();
        (ready, label)
    }

    /// Returns an `O(1)` live snapshot of `CloakDoor`, Paranoid Mode, Tor cover traffic, and the prompt rewriter.
    pub fn door_gateway_snapshot(&self) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        let (local_ready, label) = self.local_model_readiness();
        rt.build_snapshot(local_ready, label)
    }

    /// Read the bounded Door history under the same lock as the session check.
    pub fn door_recent_activity(
        &self,
        expected_generation: u64,
    ) -> Result<Vec<ActivityEntryDto>, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        if g.meta.locked {
            return Err(ServiceError::Locked(
                g.meta.lock_reason.clone().unwrap_or_default(),
            ));
        }
        if g.meta.service_generation != expected_generation {
            return Err(ServiceError::ExecutionBlocked(
                "The session changed.".into(),
            ));
        }
        let rt = g.door_gateway.get().expect("door gateway initialized");
        Ok(rt.door_state.list_recent_activity())
    }

    /// Returns a cloned snapshot of the active `CloakDoor` spend policy.
    pub fn door_gateway_spend_policy(&self) -> cloak_core::spend_guard::SpendPolicy {
        self.door_rt().door_state.config().spend_policy.clone()
    }

    /// One-time production startup bootstrap called by the desktop shell when not in
    /// `fixture-pilot`, headless smoke/bench, unit test, or external `read-only-host` mode.
    pub fn door_gateway_bootstrap(
        &self,
        port: u16,
        spend_guard_enabled: bool,
        daily_cap_micro_usd: u64,
        monthly_cap_micro_usd: u64,
        per_call_cap_micro_usd: u64,
        rewrite_mode: FirewallRewriteMode,
    ) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        if rt.closed.load(Ordering::Acquire) || rt.bootstrapped.swap(true, Ordering::SeqCst) {
            return self.door_gateway_snapshot();
        }
        let start_gen = rt.generation.load(Ordering::SeqCst);
        let (fixture, paused, offline, locked) = {
            let g = self.inner.lock().expect("service lock");
            (
                g.fixture_mode,
                g.meta.apps_paused,
                g.meta.offline_session_enforced,
                g.meta.locked,
            )
        };
        if fixture || self.has_external_readonly_host() {
            return self.door_gateway_snapshot();
        }
        let safe_port = port.clamp(MIN_DOOR_PORT, MAX_DOOR_PORT);
        let policy_rewrite_enabled = lock_unpoison(&rt.state).policy.rewrite_enabled;
        let mode_to_sync = if policy_rewrite_enabled {
            match rewrite_mode {
                FirewallRewriteMode::Off => FirewallRewriteMode::Review,
                other => other,
            }
        } else {
            FirewallRewriteMode::Off
        };
        let (eff_paused, eff_offline, eff_locked) = {
            if rt.closed.load(Ordering::Acquire) {
                return self.door_gateway_snapshot();
            }
            let mut st = lock_unpoison(&rt.state);
            st.configured_port = safe_port;
            if !rt.paranoid_enabled_atomic.load(Ordering::Acquire) {
                st.rewrite_mode = mode_to_sync;
            }
            if rt.generation.load(Ordering::SeqCst) == start_gen {
                st.paused = paused;
                st.offline = offline;
                st.suspended_by_lock = locked;
                st.suspend_reason = locked.then(|| {
                    "CloakDoor is suspended while the session is locked. Unlock to start."
                        .to_owned()
                });
            }
            st.enabled = true;
            rt.generation.fetch_add(1, Ordering::SeqCst);
            rt.server_gen.fetch_add(1, Ordering::SeqCst);
            (st.paused, st.offline, st.suspended_by_lock)
        };
        rt.door_state.update_config(|c| {
            c.spend_policy.enabled = spend_guard_enabled;
            c.spend_policy.daily_limit_micro_usd = daily_cap_micro_usd;
            c.spend_policy.monthly_limit_micro_usd =
                (monthly_cap_micro_usd > 0).then_some(monthly_cap_micro_usd);
            c.spend_policy.per_call_limit_micro_usd = per_call_cap_micro_usd;
        });
        let _ = rt.refresh_tor_probe_sync();
        rt.sync_door_config_and_readiness();
        if !eff_paused && !eff_offline && !eff_locked {
            rt.ensure_managed_tor_async();
            rt.reconcile_server(false);
            rt.reconcile_cover_worker(false);
        }
        rt.notify_ui();
        self.door_gateway_snapshot()
    }

    /// Applies field-scoped configuration changes to `CloakDoor`, persisting any mutated policy
    /// fields into `<data_dir>/door-gateway-policy.json` (symlink-checked, atomic, `0600` on Unix)
    /// and reconciling the loopback `127.0.0.1` listener and Tor cover-traffic worker.
    pub fn door_gateway_apply_config(&self, cfg: DoorGatewayConfig) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        if rt.closed.load(Ordering::Acquire) {
            lock_unpoison(&rt.state).action_error =
                Some("CloakDoor gateway has been shut down.".to_owned());
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        if let Some(port) = cfg.port
            && !(MIN_DOOR_PORT..=MAX_DOOR_PORT).contains(&port)
        {
            let mut st = lock_unpoison(&rt.state);
            st.action_error = Some(format!(
                "CloakDoor port must be between {MIN_DOOR_PORT} and {MAX_DOOR_PORT} (loopback 127.0.0.1 only)."
            ));
            drop(st);
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        let session_locked = self.inner.lock().expect("service lock").meta.locked;
        let only_pause_or_stop = (cfg.enabled.is_none() || cfg.enabled == Some(false))
            && (cfg.paused.is_none() || cfg.paused == Some(true))
            && !cfg.restart
            && cfg.port.is_none()
            && cfg.block_secrets.is_none()
            && cfg.mask_entities.is_none()
            && cfg.neural_pii_enabled.is_none()
            && cfg.cover_traffic.is_none()
            && cfg.rewrite_enabled.is_none()
            && cfg.rewrite_mode.is_none()
            && cfg.spend_guard_enabled.is_none()
            && cfg.daily_cap_micro_usd.is_none();
        if session_locked && !only_pause_or_stop {
            lock_unpoison(&rt.state).action_error = Some(
                "CloakDoor cannot be modified or started while the session is locked. Unlock first."
                    .to_owned(),
            );
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }

        let desired_rewrite_mode = match (cfg.rewrite_mode, cfg.rewrite_enabled) {
            (Some(mode), _) => Some(mode),
            (None, Some(true)) => {
                let cur = lock_unpoison(&rt.state).rewrite_mode;
                Some(if cur == FirewallRewriteMode::Off {
                    FirewallRewriteMode::Review
                } else {
                    cur
                })
            }
            (None, Some(false)) => Some(FirewallRewriteMode::Off),
            (None, None) => None,
        };
        let policy_patch = PolicyFieldPatch {
            block_secrets: cfg.block_secrets,
            mask_entities: cfg.mask_entities,
            neural_pii_enabled: cfg.neural_pii_enabled,
            cover_traffic: cfg.cover_traffic,
            rewrite_enabled: desired_rewrite_mode
                .map(|m| m != FirewallRewriteMode::Off)
                .or(cfg.rewrite_enabled),
        };
        {
            let _paranoid_guard = lock_unpoison(&rt.paranoid_op_lock);
            let door_cfg = rt.door_state.config();
            let fw_patch = FirewallRulePatch {
                block_secrets: cfg.block_secrets,
                mask_entities: cfg.mask_entities,
                neural_pii: cfg.neural_pii_enabled,
                cover: cfg.cover_traffic,
                rewrite_mode: desired_rewrite_mode,
                spend_guard_enabled: cfg.spend_guard_enabled,
                ..FirewallRulePatch::default()
            };
            if let Err(msg) = door_cfg.validate_firewall_patch(&fw_patch) {
                lock_unpoison(&rt.state).action_error = Some(msg.to_owned());
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            let eff_profile = door_cfg.effective_security_profile();
            if eff_profile.enforces_tor_and_cover() && cfg.cover_traffic == Some(false) {
                lock_unpoison(&rt.state).action_error =
                    Some("Cover traffic stays on under Anonymous cloud (Tor).".to_owned());
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            if eff_profile.enforces_prompt_rewriting()
                && matches!(desired_rewrite_mode, Some(FirewallRewriteMode::Off))
            {
                lock_unpoison(&rt.state).action_error =
                    Some("Prompt rewriting stays on under Anonymous cloud (Tor).".to_owned());
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            if !policy_patch.is_empty() {
                let _io = lock_unpoison(&rt.policy_io_lock);
                match persist_policy_fields(&rt.data_dir, policy_patch) {
                    Ok(saved) => {
                        let mut st = lock_unpoison(&rt.state);
                        st.policy = saved;
                        st.policy_error = None;
                    }
                    Err(err) => {
                        let mut st = lock_unpoison(&rt.state);
                        st.policy_error = Some(err.clone());
                        st.action_error = Some(err);
                        drop(st);
                        rt.notify_ui();
                        return self.door_gateway_snapshot();
                    }
                }
            }
        }

        let mut paused_changed = None;
        let mut need_server_reconcile = cfg.restart;
        let mut stop_rewriter = false;
        {
            let mut st = lock_unpoison(&rt.state);
            if st.suspended_by_lock
                && (cfg.enabled == Some(true) || cfg.paused == Some(false) || cfg.restart)
            {
                st.action_error = Some(
                    "CloakDoor is suspended while the session is locked. Unlock first.".to_owned(),
                );
                drop(st);
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            st.action_error = None;
            if let Some(enabled) = cfg.enabled {
                if st.enabled != enabled {
                    need_server_reconcile = true;
                }
                st.enabled = enabled;
                if !enabled {
                    stop_rewriter = true;
                }
            }
            if let Some(paused) = cfg.paused {
                if st.paused != paused {
                    need_server_reconcile = true;
                    paused_changed = Some(paused);
                }
                st.paused = paused;
                if paused {
                    stop_rewriter = true;
                }
            }
            if let Some(port) = cfg.port {
                if st.configured_port != port || !st.running {
                    need_server_reconcile = true;
                }
                st.configured_port = port;
                st.bind_error = None;
            }
            if let Some(mode) = desired_rewrite_mode {
                st.rewrite_mode = mode;
                if mode == FirewallRewriteMode::Off {
                    stop_rewriter = true;
                }
            }
            if cfg.restart {
                st.bind_error = None;
            }
            rt.generation.fetch_add(1, Ordering::SeqCst);
            if need_server_reconcile {
                rt.server_gen.fetch_add(1, Ordering::SeqCst);
            }
        }

        if let Some(paused) = paused_changed {
            let mut g = self.inner.lock().expect("service lock");
            g.meta.apps_paused = paused;
            g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
            let _ = g.ledger.save_meta(&g.meta);
            let seq = g.ledger.last_audit_seq().unwrap_or(0);
            let sgen = g.meta.service_generation;
            let locked = g.meta.locked;
            let reason = g.meta.lock_reason.clone();
            let os_auth = g.os_auth_in_progress;
            broadcast_event(
                &mut g,
                ServiceEvent {
                    seq,
                    service_generation: sgen,
                    kind: ServiceEventKind::LifecycleChanged {
                        locked,
                        reason,
                        os_auth_in_progress: os_auth,
                    },
                },
            );
        }

        if cfg.spend_guard_enabled.is_some() || cfg.daily_cap_micro_usd.is_some() {
            rt.door_state.update_config(|c| {
                if let Some(on) = cfg.spend_guard_enabled {
                    c.spend_policy.enabled = on;
                    c.firewall_snapshot.spend_guard_enabled = on;
                }
                if let Some(cap) = cfg.daily_cap_micro_usd {
                    c.spend_policy.daily_limit_micro_usd = cap;
                }
            });
        }

        if stop_rewriter {
            rt.stop_rewriter_worker();
        }
        rt.invalidate_probes();
        let _ = rt.refresh_tor_probe_sync();
        rt.sync_door_config_and_readiness();
        if need_server_reconcile {
            rt.reconcile_server(cfg.restart);
        }
        rt.reconcile_cover_worker(false);
        rt.reconcile_managed_tor_async();
        rt.notify_ui();
        self.door_gateway_snapshot()
    }

    /// Updates Privacy Shield firewall toggles and performs a field-scoped atomic merge into
    /// `<data_dir>/door-gateway-policy.json` (shared with Wave 8B).
    pub fn door_gateway_set_firewall(
        &self,
        block_secrets: bool,
        mask_entities: bool,
        neural_pii_enabled: bool,
    ) -> DoorGatewaySnapshot {
        self.door_gateway_apply_config(DoorGatewayConfig {
            block_secrets: Some(block_secrets),
            mask_entities: Some(mask_entities),
            neural_pii_enabled: Some(neural_pii_enabled),
            ..DoorGatewayConfig::default()
        })
    }

    /// Reopens `credentials.enc` off-lock and swaps it into `CloakDoor`'s shared
    /// `CompositeUpstreamAdapter` credential handle without restarting the active port bind.
    pub fn door_gateway_reload_credentials(&self) {
        let rt = {
            let g = self.inner.lock().expect("service lock");
            if g.meta.locked {
                return;
            }
            let Some(rt) = g.door_gateway.get() else {
                return;
            };
            rt
        };
        if rt.closed.load(Ordering::Acquire) {
            return;
        }
        let _reload_guard = lock_unpoison(&rt.cred_reload_lock);
        if rt.closed.load(Ordering::Acquire) {
            return;
        }
        let fresh = open_credentials_non_mutating(&rt.data_dir, rt.fixture_mode);
        *lock_unpoison(&rt.credentials) = fresh;
        rt.generation.fetch_add(1, Ordering::SeqCst);
        rt.notify_ui();
    }

    /// Enables or disables 1-click Paranoid Mode via `CloakConfig::set_paranoid_mode` and
    /// `cloak_core::evaluate_paranoid_status`, saving the prior non-paranoid posture on enable
    /// and restoring it cleanly on disable.
    pub fn door_gateway_set_paranoid_mode(&self, enabled: bool) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        if rt.closed.load(Ordering::Acquire) {
            lock_unpoison(&rt.state).action_error =
                Some("CloakDoor gateway has been shut down.".to_owned());
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        let _paranoid_guard = lock_unpoison(&rt.paranoid_op_lock);
        if rt.closed.load(Ordering::Acquire) {
            lock_unpoison(&rt.state).action_error =
                Some("CloakDoor gateway has been shut down.".to_owned());
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        let already = rt.paranoid_enabled_atomic.load(Ordering::Acquire);
        let (session_locked, mut cur_profile) = {
            let g = self.inner.lock().expect("service lock");
            (g.meta.locked, wire_to_profile(&g.meta.security_profile))
        };
        if already == enabled {
            if !session_locked {
                rt.invalidate_probes();
                let _ = rt.refresh_tor_probe_sync();
                rt.sync_door_config_and_readiness();
            }
            return self.door_gateway_snapshot();
        }
        if session_locked {
            lock_unpoison(&rt.state).action_error = Some(if enabled {
                "Unlock Cloak before turning on Paranoid Mode.".to_owned()
            } else {
                "Unlock Cloak before turning off Paranoid Mode.".to_owned()
            });
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        let (prev_cover, prev_rewrite_mode, prev_rewrite_enabled) = {
            let st = lock_unpoison(&rt.state);
            (
                st.policy.cover_traffic,
                st.rewrite_mode,
                st.policy.rewrite_enabled,
            )
        };

        if enabled {
            let _ = self.refresh_local_models_off_lock();
            // Re-check lock & posture after off-lock model discovery to close lock-transition races.
            let (locked_now, cur_save_history) = {
                let g = self.inner.lock().expect("service lock");
                cur_profile = wire_to_profile(&g.meta.security_profile);
                (g.meta.locked, g.workspace_agent.save_history_enabled)
            };
            if locked_now || rt.closed.load(Ordering::Acquire) {
                lock_unpoison(&rt.state).action_error = Some(if locked_now {
                    "Unlock Cloak before turning on Paranoid Mode.".to_owned()
                } else {
                    "CloakDoor gateway has been shut down.".to_owned()
                });
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            // Save the proposed posture without publishing it to other windows before the write succeeds.
            let enable = |c: &mut CloakConfig| {
                c.firewall_snapshot.security_profile = cur_profile;
                c.firewall_snapshot.cover = prev_cover;
                c.firewall_snapshot.rewrite_mode = prev_rewrite_mode;
                c.set_paranoid_mode(true);
            };
            let mut proposed = rt.door_state.config();
            enable(&mut proposed);
            let persisted = ParanoidPersistedState {
                version: PARANOID_STATE_VERSION,
                enabled: true,
                saved_posture: proposed.paranoid_saved_posture,
                saved_save_history: Some(cur_save_history),
            };
            let result = {
                let _io = lock_unpoison(&rt.policy_io_lock);
                persist_paranoid_state(&rt.data_dir, &persisted)
            };
            if let Err(err) = result {
                let mut st = lock_unpoison(&rt.state);
                st.policy_error = Some(err.clone());
                st.action_error = Some(err);
                drop(st);
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            let (prev_cfg, applied_route) = {
                let mut st = lock_unpoison(&rt.state);
                let prev_cfg = rt.door_state.config();
                let applied = rt.door_state.update_config(enable);
                rt.paranoid_enabled_atomic.store(true, Ordering::Release);
                st.saved_save_history = Some(cur_save_history);
                st.security_profile = SecurityProfile::AnonCloud;
                st.rewrite_mode = FirewallRewriteMode::Review;
                st.policy.cover_traffic = true;
                st.policy.rewrite_enabled = true;
                st.action_error = None;
                rt.generation.fetch_add(1, Ordering::SeqCst);
                (prev_cfg, applied.default_route)
            };
            if cur_profile != SecurityProfile::AnonCloud
                && let Err(err) = self.handle_lifecycle_event(
                    crate::domains::types::LifecycleEvent::SecurityProfileChanged(
                        SecurityProfile::AnonCloud,
                    ),
                )
            {
                let mut st = lock_unpoison(&rt.state);
                // Restore only Paranoid Mode's fields. Offline, pause and spend can change independently.
                rt.door_state.update_config(|c| {
                    c.paranoid_mode_enabled = prev_cfg.paranoid_mode_enabled;
                    c.paranoid_saved_posture = prev_cfg.paranoid_saved_posture;
                    if c.default_route == applied_route {
                        c.default_route = prev_cfg.default_route;
                    }
                    let before = prev_cfg.firewall_snapshot;
                    let fw = &mut c.firewall_snapshot;
                    fw.security_profile = before.security_profile;
                    fw.token_tor = before.token_tor;
                    fw.cover = before.cover;
                    fw.rewrite_mode = before.rewrite_mode;
                    fw.boundless_attribution = before.boundless_attribution;
                });
                rt.paranoid_enabled_atomic.store(false, Ordering::Release);
                st.saved_save_history = None;
                st.security_profile = cur_profile;
                st.rewrite_mode = prev_rewrite_mode;
                st.policy.cover_traffic = prev_cover;
                st.policy.rewrite_enabled = prev_rewrite_enabled;
                st.action_error = Some(err.to_string());
                rt.generation.fetch_add(1, Ordering::SeqCst);
                drop(st);
                {
                    let _io = lock_unpoison(&rt.policy_io_lock);
                    if let Err(cleanup_error) = clear_paranoid_state(&rt.data_dir) {
                        lock_unpoison(&rt.state).policy_error = Some(cleanup_error);
                    }
                }
                rt.notify_ui();
                return self.door_gateway_snapshot();
            }
            {
                let _io = lock_unpoison(&rt.policy_io_lock);
                match persist_policy_fields(
                    &rt.data_dir,
                    PolicyFieldPatch {
                        cover_traffic: Some(true),
                        rewrite_enabled: Some(true),
                        ..PolicyFieldPatch::default()
                    },
                ) {
                    Ok(saved) => {
                        let mut st = lock_unpoison(&rt.state);
                        st.policy = saved;
                        st.policy_error = None;
                    }
                    Err(err) => {
                        lock_unpoison(&rt.state).policy_error = Some(err);
                    }
                }
            }
            let _ = self.workspace_set_default_save_history(false);
            {
                let mut g = self.inner.lock().expect("service lock");
                g.workspace_agent.paranoid_mode = true;
                g.workspace_agent.save_history_enabled = false;
                let mut cleared_disclosure = false;
                for thread_arc in &mut g.workspace_agent.threads {
                    if thread_arc.pending_cloud_prompt.is_none()
                        && thread_arc.cloud_inspector.is_none()
                    {
                        continue;
                    }
                    let t = std::sync::Arc::make_mut(thread_arc);
                    let had_prompt = t.pending_cloud_prompt.take().is_some();
                    let had_inspector = t.cloud_inspector.take().is_some();
                    if had_prompt || had_inspector {
                        cleared_disclosure = true;
                        if t.staged_patch.is_none()
                            && matches!(
                                t.run_state,
                                crate::domains::workspace_agent::AgentRunState::AwaitingApproval { .. }
                            )
                        {
                            t.run_state = crate::domains::workspace_agent::AgentRunState::Ready;
                        }
                    }
                }
                g.workspace_agent.sync_worker_contract_for_active();
                if cleared_disclosure {
                    broadcast_workspace_update(&mut g, None);
                }
            }
        } else {
            let saved_profile = rt
                .door_state
                .config()
                .paranoid_saved_posture
                .as_ref()
                .map(|p| p.security_profile)
                .unwrap_or(SecurityProfile::LocalOnly);
            let restored_cfg = rt.door_state.update_config(|c| {
                c.set_paranoid_mode(false);
            });
            rt.paranoid_enabled_atomic.store(false, Ordering::Release);
            let restored_cover = restored_cfg.firewall_snapshot.cover;
            let restored_mode = restored_cfg.firewall_snapshot.rewrite_mode;
            let restored_rewrite_enabled = restored_mode != FirewallRewriteMode::Off;
            let restored_history = {
                let mut st = lock_unpoison(&rt.state);
                st.security_profile = saved_profile;
                st.rewrite_mode = restored_mode;
                st.policy.cover_traffic = restored_cover;
                st.policy.rewrite_enabled = restored_rewrite_enabled;
                st.action_error = None;
                rt.generation.fetch_add(1, Ordering::SeqCst);
                st.saved_save_history.take()
            };
            {
                let _io = lock_unpoison(&rt.policy_io_lock);
                let mut next_err: Option<String> = None;
                match persist_policy_fields(
                    &rt.data_dir,
                    PolicyFieldPatch {
                        cover_traffic: Some(restored_cover),
                        rewrite_enabled: Some(restored_rewrite_enabled),
                        ..PolicyFieldPatch::default()
                    },
                ) {
                    Ok(saved) => {
                        lock_unpoison(&rt.state).policy = saved;
                    }
                    Err(err) => next_err = Some(err),
                }
                if let Err(err) = clear_paranoid_state(&rt.data_dir) {
                    next_err = Some(match next_err {
                        Some(prev) => format!("{prev} {err}"),
                        None => err,
                    });
                }
                lock_unpoison(&rt.state).policy_error = next_err;
            }
            if cur_profile != saved_profile
                && let Err(err) = self.handle_lifecycle_event(
                    crate::domains::types::LifecycleEvent::SecurityProfileChanged(saved_profile),
                )
            {
                lock_unpoison(&rt.state).action_error = Some(err.to_string());
            }
            if let Some(prev_hist) = restored_history {
                let _ = self.workspace_set_default_save_history(prev_hist);
            }
            {
                let mut g = self.inner.lock().expect("service lock");
                g.workspace_agent.paranoid_mode = false;
                g.workspace_agent.sync_worker_contract_for_active();
            }
        }

        rt.invalidate_probes();
        let _ = rt.refresh_tor_probe_sync();
        rt.sync_door_config_and_readiness();
        rt.reconcile_cover_worker(false);
        if enabled {
            rt.ensure_managed_tor_async();
        }
        let mut snap = self.door_gateway_snapshot();
        if snap.last_error.is_none() && snap.policy_error.is_none() {
            snap.paranoid.last_notice = Some(if enabled {
                let status = &snap.paranoid.status;
                status
                    .missing_prerequisite
                    .clone()
                    .unwrap_or_else(|| status.live_readiness.clone())
            } else {
                format!(
                    "Paranoid Mode is off. Restored {}.",
                    snap.security_profile.short_title()
                )
            });
        }
        rt.notify_ui();
        snap
    }

    /// Explicitly shuts down the persistent `CloakDoor` listener, cover-traffic worker, and rewriter worker.
    pub fn door_gateway_shutdown(&self) {
        self.door_rt().shutdown_sync();
    }

    pub(crate) fn door_gateway_handle_lifecycle(&self, action: DoorLifecycleAction) {
        let rt = self.door_rt();
        match action {
            DoorLifecycleAction::HardSuspend(reason) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.suspended_by_lock = true;
                    st.suspend_reason = st.enabled.then(|| reason.to_owned());
                    st.bind_error = None;
                    rt.generation.fetch_add(1, Ordering::SeqCst);
                    rt.server_gen.fetch_add(1, Ordering::SeqCst);
                }
                rt.stop_cover_worker(true);
                rt.stop_managed_tor_async();
                rt.stop_rewriter_worker();
                rt.sync_door_config_and_readiness();
                rt.reconcile_server(false);
            }
            DoorLifecycleAction::DoorPaused(paused) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.paused = paused;
                    rt.generation.fetch_add(1, Ordering::SeqCst);
                    rt.server_gen.fetch_add(1, Ordering::SeqCst);
                }
                if paused {
                    rt.stop_cover_worker(false);
                    rt.stop_managed_tor_async();
                    rt.stop_rewriter_worker();
                } else {
                    rt.ensure_managed_tor_async();
                }
                rt.sync_door_config_and_readiness();
                rt.reconcile_server(false);
                if !paused {
                    rt.reconcile_cover_worker(false);
                }
            }
            DoorLifecycleAction::ProfileChanged(profile) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.security_profile = profile;
                }
                if profile.allows_any_cloud() {
                    rt.ensure_managed_tor_async();
                } else {
                    rt.stop_managed_tor_async();
                    rt.stop_rewriter_worker();
                }
                rt.sync_door_config_and_readiness();
                rt.reconcile_cover_worker(false);
            }
            DoorLifecycleAction::OfflineChanged(offline) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.offline = offline;
                    rt.generation.fetch_add(1, Ordering::SeqCst);
                    rt.server_gen.fetch_add(1, Ordering::SeqCst);
                }
                if offline {
                    rt.stop_cover_worker(true);
                    rt.stop_managed_tor_async();
                    rt.stop_rewriter_worker();
                } else {
                    rt.invalidate_probes();
                    let _ = rt.refresh_tor_probe_sync();
                    rt.ensure_managed_tor_async();
                }
                rt.sync_door_config_and_readiness();
                rt.reconcile_server(false);
                if !offline {
                    rt.reconcile_cover_worker(false);
                }
            }
            DoorLifecycleAction::TorChanged(available) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.tor_available_flag = available;
                }
                if !available {
                    rt.stop_managed_tor_async();
                } else {
                    rt.invalidate_probes();
                    let _ = rt.refresh_tor_probe_sync();
                    rt.ensure_managed_tor_async();
                }
                rt.sync_door_config_and_readiness();
                rt.cover_nudge_tx.send_modify(|n| *n = n.wrapping_add(1));
                rt.reconcile_cover_worker(false);
            }
            DoorLifecycleAction::Unlocked => {
                let should_resume = {
                    let mut st = lock_unpoison(&rt.state);
                    let was_suspended = st.suspended_by_lock;
                    st.suspended_by_lock = false;
                    st.suspend_reason = None;
                    if was_suspended {
                        st.action_error = None;
                        rt.generation.fetch_add(1, Ordering::SeqCst);
                        rt.server_gen.fetch_add(1, Ordering::SeqCst);
                    }
                    was_suspended && st.enabled && !st.paused && !st.offline
                };
                if should_resume {
                    rt.invalidate_probes();
                    let _ = rt.refresh_tor_probe_sync();
                    rt.ensure_managed_tor_async();
                    rt.sync_door_config_and_readiness();
                    rt.reconcile_server(false);
                    rt.reconcile_cover_worker(false);
                }
            }
        }
        rt.notify_ui();
    }

    pub(crate) fn sync_door_gateway_from_meta(&self) {
        let (profile, paused, offline, tor, ro_dir) = {
            let g = self.inner.lock().expect("service lock");
            (
                wire_to_profile(&g.meta.security_profile),
                g.meta.apps_paused,
                g.meta.offline_session_enforced,
                g.meta.tor_available,
                g.readonly_host_dir.clone(),
            )
        };
        let rt = self.door_rt();
        {
            let mut st = lock_unpoison(&rt.state);
            if !rt.paranoid_enabled_atomic.load(Ordering::Acquire) {
                st.security_profile = profile;
            }
            st.paused = paused;
            st.offline = offline;
            st.tor_available_flag = tor;
            if let Some(ro) = ro_dir.as_deref() {
                let host_cfg = load_readonly_cloak_config(&rt.data_dir, Some(ro));
                if host_cfg.door_port >= MIN_DOOR_PORT {
                    st.configured_port = host_cfg.door_port;
                }
                *lock_unpoison(&rt.fallback_local_url) = host_cfg.local_server_url.clone();
                let _ = rt
                    .local_adapter
                    .set_local_server_url(host_cfg.local_server_url);
            }
        }
        rt.sync_door_config_and_readiness();
    }
}
