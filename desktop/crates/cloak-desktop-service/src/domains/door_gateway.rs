//! Persistent localhost-only `CloakDoor` (`127.0.0.1:8742`) gateway lifecycle,
//! shared `door-gateway-policy.json` persistence, Paranoid Mode evaluation & posture
//! snapshot/restore, bounded single-worker Tor cover traffic, and local grammar-constrained
//! prompt rewriter wiring.

use std::fs;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cloak_core::models::{
    default_models_dir, detect_system_memory_gib, inspect_rewording_model, rewording_model,
    verify_rewording_model,
};
use cloak_core::security_profile::{DoorRoute, PlatformKind, SecurityProfile};
use cloak_core::state::CloakConfig;
use cloak_core::storage::{
    SecretStore, read_bounded_regular_file_if_present, reject_symlink_path,
    write_owner_only_atomically,
};
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_core::{
    CoverLiveState, CoverSessionController, CoverTrafficPolicy, EncryptedCredentialStore,
    FirewallRewriteMode, FirewallRulePatch, ParanoidReadinessInput, SpendLedger, TorSocksResolver,
    evaluate_paranoid_status, is_allowed_cover_url, zkapi_supported_on_platform,
};
use cloak_door::{
    BoxFuture, ChatTemplate, CloudRouteSettings, CompositeUpstreamAdapter, CoverLog, DoorFailure,
    DoorServer, DoorState, LiveParanoidReadiness, LoopbackUpstreamAdapter, ManagedLlamaConfig,
    ManagedLlamaRuntime, Reworder, RewriteStop, StreamEvent, UpstreamAdapter, cover_fetch_wait,
    cover_idle_wait, fetch_cover_page, locate_llama_server, pick_cover_page, pick_cover_pages,
    rewrite,
};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};

pub use crate::domains::types::{
    DOOR_GATEWAY_POLICY_FILE, DOOR_GATEWAY_POLICY_VERSION, DoorCoverSnapshot, DoorGatewayConfig,
    DoorGatewayPolicy, DoorGatewaySnapshot, DoorParanoidSnapshot, DoorRewriteSnapshot,
    MAX_DOOR_PORT, MIN_DOOR_PORT,
};
use crate::domains::types::{ServiceEvent, ServiceEventKind};
use crate::service::{
    DesktopService, ServiceInner, broadcast_event, broadcast_workspace_update, wire_to_profile,
};

const POLICY_MAX_BYTES: u64 = 64 * 1024;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const REWRITER_PROBE_TTL: Duration = Duration::from_secs(5);
const TOR_PROBE_TTL: Duration = Duration::from_secs(2);
const COVER_WORKER_ID: &str = "gpui-host-cover";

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
}

struct MutableDoorState {
    enabled: bool,
    paused: bool,
    configured_port: u16,
    bound_port: Option<u16>,
    running: bool,
    suspended_by_lock: bool,
    offline: bool,
    tor_available_flag: bool,
    security_profile: SecurityProfile,
    policy: DoorGatewayPolicy,
    rewrite_mode: FirewallRewriteMode,
    saved_save_history: Option<bool>,
    last_error: Option<String>,
    policy_error: Option<String>,
    paranoid_notice: Option<String>,
    server: Option<DoorServer>,
    configured_local_url: Option<String>,
}

pub(crate) struct DoorGatewayRuntime {
    data_dir: PathBuf,
    readonly_host_dir: Option<PathBuf>,
    has_external_readonly_host: bool,
    runtime_handle: Handle,
    inner_weak: Weak<Mutex<ServiceInner>>,
    local_adapter: Arc<LoopbackUpstreamAdapter>,
    composite: Arc<CompositeUpstreamAdapter>,
    door_state: DoorState,
    requests_handled: Arc<AtomicU64>,
    generation: AtomicU64,
    server_gen: AtomicU64,
    cover_gen: AtomicU64,
    paranoid_enabled_atomic: AtomicBool,
    zkapi_client_attached: AtomicBool,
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
    pub(crate) fn is_paranoid_locked_against(&self, profile: SecurityProfile) -> bool {
        profile != SecurityProfile::AnonCloud
            && self
                .rt
                .get()
                .is_some_and(|rt| rt.paranoid_enabled_atomic.load(Ordering::Acquire))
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
    fallback_local_url: Option<String>,
    requests_handled: Arc<AtomicU64>,
}

impl CountingDoorUpstream {
    fn sync_local_url(&self) {
        let live = self
            .managed_llama
            .base_url()
            .or_else(|| self.fallback_local_url.clone());
        let _ = self.local.set_local_server_url(live);
    }
}

impl UpstreamAdapter for CountingDoorUpstream {
    fn list_models<'a>(&'a self, route: DoorRoute) -> BoxFuture<'a, Result<Vec<u8>, DoorFailure>> {
        if route == DoorRoute::Local {
            self.sync_local_url();
        }
        self.requests_handled.fetch_add(1, Ordering::Relaxed);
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

/// Performs a symlink-checked, field-scoped atomic merge into `<data_dir>/door-gateway-policy.json`
/// (`0600` on Unix, owner-only DACL on Windows). Preserves any unknown keys owned by sibling lanes.
fn persist_policy_fields(
    data_dir: &Path,
    patch: PolicyFieldPatch,
) -> Result<DoorGatewayPolicy, String> {
    let path = policy_path(data_dir);
    reject_symlink_path(&path).map_err(|e| format!("Refused {DOOR_GATEWAY_POLICY_FILE}: {e}"))?;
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
                return Err(format!(
                    "{DOOR_GATEWAY_POLICY_FILE} is not a JSON object; refusing to overwrite."
                ));
            }
            Err(err) => {
                return Err(format!(
                    "{DOOR_GATEWAY_POLICY_FILE} could not be parsed ({err}); refusing to overwrite."
                ));
            }
        },
        Err(err) => {
            return Err(format!(
                "Could not inspect {DOOR_GATEWAY_POLICY_FILE} ({err}); refusing to overwrite."
            ));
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
    let mut parsed: DoorGatewayPolicy = serde_json::from_value(val.clone())
        .map_err(|e| format!("Invalid {DOOR_GATEWAY_POLICY_FILE} schema: {e}"))?;
    parsed.version = DOOR_GATEWAY_POLICY_VERSION;
    let mut bytes = serde_json::to_vec_pretty(&val)
        .map_err(|e| format!("Could not encode {DOOR_GATEWAY_POLICY_FILE}: {e}"))?;
    bytes.push(b'\n');
    write_owner_only_atomically(&path, &bytes)
        .map_err(|e| format!("Could not write {DOOR_GATEWAY_POLICY_FILE}: {e}"))?;
    Ok(parsed)
}

fn load_readonly_cloak_config(data_dir: &Path, readonly_host_dir: Option<&Path>) -> CloakConfig {
    let ro_dedup = readonly_host_dir.filter(|ro| *ro != data_dir);
    for dir in [Some(data_dir), ro_dedup].into_iter().flatten() {
        let path = dir.join("config.json");
        if let Ok(Some(bytes)) =
            read_bounded_regular_file_if_present(&path, 2 * 1024 * 1024, "config.json")
            && let Ok(cfg) = serde_json::from_slice::<CloakConfig>(&bytes)
        {
            return cfg;
        }
    }
    CloakConfig::default()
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
    let is_regular = fs::symlink_metadata(&cred_path)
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

/// Discovers a genuinely live managed Tor SOCKS5 proxy (TCP env or Unix domain socket).
/// Unconditionally returns `None` when `tor_available == false` and never hardcodes port `9050`.
fn discover_live_tor_proxy(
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
            .filter(|s| {
                let p = Path::new(s);
                !s.is_empty() && p.exists() && reject_symlink_path(p).is_ok()
            })
        {
            return Some(unix);
        }
        let ro_dedup = readonly_host_dir.filter(|ro| *ro != data_dir);
        for dir in [Some(data_dir), ro_dedup].into_iter().flatten() {
            let sock = default_tor_unix_socket_path(dir);
            if sock.exists()
                && reject_symlink_path(&sock).is_ok()
                && let Some(s) = sock.to_str()
            {
                return Some(s.to_owned());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (data_dir, readonly_host_dir);
    None
}

fn resolve_tor_socket_addr(proxy: &str) -> Result<(TorSocksResolver, SocketAddr), String> {
    let resolver = TorSocksResolver::new(Some(proxy.to_owned()));
    let url = resolver.resolve_proxy_url("Managed Tor SOCKS5 proxy is not active.")?;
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
        let (policy, policy_error) = load_policy_readonly(&data_dir);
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
        let rewrite_mode = if policy.rewrite_enabled {
            if cfg.firewall_snapshot.rewrite_mode == FirewallRewriteMode::Off {
                FirewallRewriteMode::Review
            } else {
                cfg.firewall_snapshot.rewrite_mode
            }
        } else if initial_profile.enforces_prompt_rewriting() {
            FirewallRewriteMode::Review
        } else {
            FirewallRewriteMode::Off
        };
        cfg.firewall_snapshot.rewrite_mode = rewrite_mode;
        cfg.paranoid_mode_enabled = false;
        cfg.paranoid_saved_posture = None;

        let local_adapter = Arc::new(
            LoopbackUpstreamAdapter::new(configured_local_url.clone())
                .unwrap_or_else(|_| LoopbackUpstreamAdapter::new(None).expect("empty loopback")),
        );
        let creds = Arc::new(Mutex::new(open_credentials_non_mutating(
            &data_dir,
            fixture_mode,
        )));
        let route_settings = Arc::new(Mutex::new(CloudRouteSettings::from_config(&cfg)));
        let composite_tor_holder: Arc<Mutex<Weak<Self>>> = Arc::new(Mutex::new(Weak::new()));
        let tor_ref = Arc::clone(&composite_tor_holder);
        let composite = Arc::new(
            CompositeUpstreamAdapter::new(Arc::clone(&local_adapter), creds, route_settings)
                .with_data_dir(data_dir.clone())
                .with_cloak_tor(Arc::new(move || {
                    let rt = lock_unpoison(&tor_ref).upgrade()?;
                    rt.cached_tor_socket_addr()
                })),
        );
        let requests_handled = Arc::new(AtomicU64::new(0));
        let upstream = Arc::new(CountingDoorUpstream {
            inner: Arc::clone(&composite),
            local: Arc::clone(&local_adapter),
            managed_llama: Arc::clone(&managed_llama),
            fallback_local_url: configured_local_url.clone(),
            requests_handled: Arc::clone(&requests_handled),
        });
        let apps_path = data_dir.join("connected-apps.json");
        let door_state =
            DoorState::new(cfg, SpendLedger::in_memory(), upstream).with_apps_path(apps_path);
        let (cover_nudge_tx, _) = watch::channel(0u64);
        let (rewriter_stop_tx, _) = watch::channel(0u64);

        let rt = Arc::new(Self {
            data_dir,
            readonly_host_dir,
            has_external_readonly_host,
            runtime_handle,
            inner_weak,
            local_adapter,
            composite,
            door_state,
            requests_handled,
            generation: AtomicU64::new(1),
            server_gen: AtomicU64::new(1),
            cover_gen: AtomicU64::new(0),
            paranoid_enabled_atomic: AtomicBool::new(false),
            zkapi_client_attached: AtomicBool::new(false),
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
                offline: initial_offline,
                tor_available_flag: initial_tor_available,
                security_profile: initial_profile,
                policy,
                rewrite_mode,
                saved_save_history: None,
                last_error: None,
                policy_error,
                paranoid_notice: None,
                server: None,
                configured_local_url,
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
        });
        *lock_unpoison(&composite_tor_holder) = Arc::downgrade(&rt);
        rt.install_reworder();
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

    async fn reword_texts_for_door(&self, texts: Vec<String>) -> Result<Vec<String>, DoorFailure> {
        if self.closed.load(Ordering::Acquire) {
            return Err(RewriteStop::Stopped.into());
        }
        let cfg = self.door_state.config();
        let eff = cfg.effective_security_profile();
        let mandatory = cfg.paranoid_mode_enabled || eff.enforces_prompt_rewriting();
        let mode = lock_unpoison(&self.state).rewrite_mode;
        if !mandatory && mode == FirewallRewriteMode::Off {
            return Ok(texts);
        }
        let probe = self.rewriter_probe_cached(false);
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
        let mut stop_rx = self.rewriter_stop_tx.subscribe();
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
        if let Some(base) = self.rewriter_worker.base_url() {
            return Some(base);
        }
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        let pin = rewording_model().ok()?;
        let data_dir = self.data_dir.clone();
        let ro_dir = self.readonly_host_dir.clone();
        let spec = pin.clone();
        let (models_dir, weights) = tokio::task::spawn_blocking(move || {
            let ro_dedup = ro_dir.as_deref().filter(|ro| *ro != data_dir.as_path());
            for dir in [Some(data_dir.as_path()), ro_dedup].into_iter().flatten() {
                let mdir = default_models_dir(dir);
                if let Ok(w) = verify_rewording_model(&mdir, &spec) {
                    return Some((mdir, w));
                }
            }
            None
        })
        .await
        .ok()
        .flatten()?;
        let _worker_bin = locate_llama_server()?;
        let mut cfg = ManagedLlamaConfig::new(&pin.name, &pin.label, weights);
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

    fn discovered_tor_proxy(
        &self,
        force: bool,
        tor_available: bool,
        offline: bool,
    ) -> Option<String> {
        if offline || !tor_available || self.closed.load(Ordering::Acquire) {
            *lock_unpoison(&self.tor_cache) = None;
            return None;
        }
        if !force
            && let Some(cached) = lock_unpoison(&self.tor_probe).as_ref()
            && cached.checked_at.elapsed() < TOR_PROBE_TTL
        {
            return cached.discovered.clone();
        }
        let found = discover_live_tor_proxy(
            &self.data_dir,
            self.readonly_host_dir.as_deref(),
            tor_available,
        );
        if found.is_none() {
            *lock_unpoison(&self.tor_cache) = None;
        }
        *lock_unpoison(&self.tor_probe) = Some(TorProbeCache {
            checked_at: Instant::now(),
            discovered: found.clone(),
        });
        found
    }

    fn cached_tor_socket_addr(&self) -> Option<SocketAddr> {
        let (tor_avail, offline) = {
            let st = lock_unpoison(&self.state);
            (st.tor_available_flag, st.offline)
        };
        if offline || !tor_avail {
            *lock_unpoison(&self.tor_cache) = None;
            return None;
        }
        lock_unpoison(&self.tor_cache).as_ref().map(|c| c.addr)
    }

    fn resolve_live_tor_addr(&self, force: bool) -> Option<SocketAddr> {
        let (tor_avail, offline) = {
            let st = lock_unpoison(&self.state);
            (st.tor_available_flag, st.offline)
        };
        let raw = self.discovered_tor_proxy(force, tor_avail, offline)?;
        {
            let cache = lock_unpoison(&self.tor_cache);
            if let Some(entry) = cache.as_ref()
                && entry.raw == raw
            {
                return Some(entry.addr);
            }
        }
        match resolve_tor_socket_addr(&raw) {
            Ok((resolver, addr)) => {
                *lock_unpoison(&self.tor_cache) = Some(CachedTorProxy {
                    raw,
                    _resolver: resolver,
                    addr,
                });
                Some(addr)
            }
            Err(_) => {
                *lock_unpoison(&self.tor_cache) = None;
                None
            }
        }
    }

    fn drop_tor_cache(&self) {
        *lock_unpoison(&self.tor_cache) = None;
        *lock_unpoison(&self.tor_probe) = None;
    }

    fn notify_ui(&self) {
        if let Some(arc) = self.inner_weak.upgrade()
            && let Ok(mut g) = arc.lock()
        {
            broadcast_workspace_update(&mut g, None);
        }
    }

    fn sync_door_config_and_readiness(&self) {
        let (cfg_clone, tor_ready) = {
            let st = lock_unpoison(&self.state);
            let tor_avail = st.tor_available_flag && !st.offline;
            let raw = self.discovered_tor_proxy(false, tor_avail, st.offline);
            let tor_ready = raw.is_some();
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
            if ctrl.state == CoverLiveState::Active {
                ctrl.state = CoverLiveState::Off;
            }
        }
    }

    fn reconcile_server(self: &Arc<Self>, force_restart: bool, suspend_reason: Option<String>) {
        if Handle::try_current().is_err() {
            let _op = lock_unpoison(&self.server_op_lock);
            self.runtime_handle
                .block_on(self.reconcile_server_locked_async(force_restart, suspend_reason));
        } else {
            let rt = Arc::clone(self);
            self.runtime_handle.spawn(async move {
                let res = tokio::task::spawn_blocking(move || {
                    {
                        let _op = lock_unpoison(&rt.server_op_lock);
                        rt.runtime_handle.block_on(
                            rt.reconcile_server_locked_async(force_restart, suspend_reason),
                        );
                    }
                    rt.notify_ui();
                })
                .await;
                let _ = res;
            });
        }
    }

    async fn reconcile_server_locked_async(
        &self,
        force_restart: bool,
        suspend_reason: Option<String>,
    ) {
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
                if let Some(reason) = suspend_reason {
                    st.last_error = Some(reason);
                } else if st.paused || !st.enabled || st.offline {
                    st.last_error = None;
                }
            }
            return;
        }

        if already_bound_same {
            let mut st = lock_unpoison(&self.state);
            if self.server_gen.load(Ordering::SeqCst) == target_gen {
                st.running = true;
                st.bound_port = Some(target_port);
                st.last_error = None;
            }
            return;
        }

        if !(MIN_DOOR_PORT..=MAX_DOOR_PORT).contains(&target_port) {
            let mut st = lock_unpoison(&self.state);
            if self.server_gen.load(Ordering::SeqCst) == target_gen {
                st.running = false;
                st.bound_port = None;
                st.last_error = Some(format!(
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
                        st.last_error = None;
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
                    st.last_error = Some(msg);
                }
            }
        }
    }

    fn shutdown_sync(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.server_gen.fetch_add(1, Ordering::SeqCst);
        self.stop_cover_worker(true);
        self.drop_tor_cache();
        self.stop_rewriter_worker();
        let prev = {
            let mut st = lock_unpoison(&self.state);
            st.running = false;
            st.bound_port = None;
            st.server.take()
        };
        if let Some(srv) = prev {
            if Handle::try_current().is_err() {
                let _ = self.runtime_handle.block_on(async {
                    tokio::time::timeout(SHUTDOWN_TIMEOUT, srv.shutdown()).await
                });
            } else {
                self.runtime_handle.spawn(async move {
                    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, srv.shutdown()).await;
                });
            }
        }
    }

    fn build_snapshot(
        &self,
        local_model_ready: bool,
        installed_model_label: Option<String>,
    ) -> DoorGatewaySnapshot {
        let (
            enabled,
            paused,
            running,
            bound_port,
            configured_port,
            policy,
            rewrite_mode,
            last_error,
            policy_error,
            paranoid_notice,
            offline,
            tor_available_flag,
            security_profile,
        ) = {
            let st = lock_unpoison(&self.state);
            (
                st.enabled,
                st.paused,
                st.running,
                st.bound_port,
                st.configured_port,
                st.policy,
                st.rewrite_mode,
                st.last_error.clone(),
                st.policy_error.clone(),
                st.paranoid_notice.clone(),
                st.offline,
                st.tor_available_flag,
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
        let tor_discovered = self.discovered_tor_proxy(false, tor_available_flag, offline);
        let tor_ready = tor_discovered.is_some();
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
                    "{} is verified on disk and starts on demand for outbound cloud prompts.",
                    rprobe.model_label
                ),
            )
        };

        let platform = PlatformKind::current();
        let zkapi_ready = zkapi_supported_on_platform(platform)
            && self.zkapi_client_attached.load(Ordering::Acquire);
        let paranoid_status = evaluate_paranoid_status(&ParanoidReadinessInput {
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
        });

        let app_reqs: u64 = self.door_state.list_apps().iter().map(|a| a.requests).sum();
        let act_reqs = self.door_state.list_recent_activity().len() as u64;
        let requests_handled = self
            .requests_handled
            .load(Ordering::Relaxed)
            .max(app_reqs)
            .max(act_reqs);

        let _ = &self.local_adapter;
        let _ = &self.state;
        DoorGatewaySnapshot {
            enabled,
            running,
            paused,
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
                last_notice: paranoid_notice,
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
        let Some(tor_addr) = rt.resolve_live_tor_addr(true) else {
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
            ctrl.record_fetch(entry.bytes, entry.error.is_some())
        };
        rt.sync_door_config_and_readiness();
        if !rt.has_external_readonly_host {
            let log = rt
                .cover_log
                .get_or_init(|| Arc::new(CoverLog::open(rt.data_dir.join("cover-log.jsonl"))));
            let _ = log.append(entry);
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
        self.inner
            .lock()
            .expect("service lock")
            .door_gateway
            .attach(rt);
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

    fn local_model_readiness(&self) -> (bool, Option<String>) {
        let g = self.inner.lock().expect("service lock");
        let running = g.workspace_agent.managed_llama.status().running;
        let label = g
            .workspace_agent
            .cached_local_models
            .iter()
            .find(|m| m.installed && m.runnable_on_host)
            .map(|m| m.display_name.clone());
        let ready = running || !g.workspace_agent.cached_missing_local_model || label.is_some();
        (ready, label)
    }

    /// Returns an `O(1)` live snapshot of `CloakDoor`, Paranoid Mode, Tor cover traffic, and the prompt rewriter.
    pub fn door_gateway_snapshot(&self) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        let (local_ready, label) = self.local_model_readiness();
        rt.build_snapshot(local_ready, label)
    }

    /// One-time production startup bootstrap called by the desktop shell when not in
    /// `fixture-pilot`, headless smoke/bench, unit test, or external `read-only-host` mode.
    pub fn door_gateway_bootstrap(
        &self,
        port: u16,
        spend_guard_enabled: bool,
        daily_cap_micro_usd: u64,
        rewrite_mode: FirewallRewriteMode,
    ) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        if rt.bootstrapped.swap(true, Ordering::SeqCst) {
            return self.door_gateway_snapshot();
        }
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
        {
            let mut st = lock_unpoison(&rt.state);
            st.configured_port = safe_port;
            st.rewrite_mode = mode_to_sync;
            st.paused = paused;
            st.offline = offline;
            st.suspended_by_lock = locked;
            st.enabled = true;
            rt.generation.fetch_add(1, Ordering::SeqCst);
            rt.server_gen.fetch_add(1, Ordering::SeqCst);
        }
        rt.door_state.update_config(|c| {
            c.spend_policy.enabled = spend_guard_enabled;
            c.spend_policy.daily_limit_micro_usd = daily_cap_micro_usd;
        });
        rt.sync_door_config_and_readiness();
        if !paused && !offline && !locked {
            rt.reconcile_server(false, None);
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
        if let Some(port) = cfg.port
            && !(MIN_DOOR_PORT..=MAX_DOOR_PORT).contains(&port)
        {
            let mut st = lock_unpoison(&rt.state);
            st.last_error = Some(format!(
                "CloakDoor port must be between {MIN_DOOR_PORT} and {MAX_DOOR_PORT} (loopback 127.0.0.1 only)."
            ));
            drop(st);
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
            let mut st = lock_unpoison(&rt.state);
            st.last_error = Some(msg.to_owned());
            drop(st);
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        let eff_profile = door_cfg.effective_security_profile();
        if eff_profile.enforces_tor_and_cover() && cfg.cover_traffic == Some(false) {
            let mut st = lock_unpoison(&rt.state);
            st.last_error = Some("Cover traffic stays on under Anonymous cloud (Tor).".to_owned());
            drop(st);
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }
        if eff_profile.enforces_prompt_rewriting()
            && matches!(desired_rewrite_mode, Some(FirewallRewriteMode::Off))
        {
            let mut st = lock_unpoison(&rt.state);
            st.last_error =
                Some("Prompt rewriting stays on under Anonymous cloud (Tor).".to_owned());
            drop(st);
            rt.notify_ui();
            return self.door_gateway_snapshot();
        }

        let policy_patch = PolicyFieldPatch {
            block_secrets: cfg.block_secrets,
            mask_entities: cfg.mask_entities,
            neural_pii_enabled: cfg.neural_pii_enabled,
            cover_traffic: cfg.cover_traffic,
            rewrite_enabled: desired_rewrite_mode
                .map(|m| m != FirewallRewriteMode::Off)
                .or(cfg.rewrite_enabled),
        };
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
                    st.last_error = Some(err);
                    drop(st);
                    rt.notify_ui();
                    return self.door_gateway_snapshot();
                }
            }
        }

        let mut paused_changed = None;
        let mut need_server_reconcile = cfg.restart;
        {
            let mut st = lock_unpoison(&rt.state);
            if let Some(enabled) = cfg.enabled {
                if st.enabled != enabled {
                    need_server_reconcile = true;
                }
                st.enabled = enabled;
                if enabled {
                    st.suspended_by_lock = false;
                }
            }
            if let Some(paused) = cfg.paused {
                if st.paused != paused {
                    need_server_reconcile = true;
                    paused_changed = Some(paused);
                }
                st.paused = paused;
                if !paused {
                    st.suspended_by_lock = false;
                }
            }
            if let Some(port) = cfg.port {
                if st.configured_port != port || !st.running {
                    need_server_reconcile = true;
                }
                st.configured_port = port;
                st.last_error = None;
            }
            if let Some(mode) = desired_rewrite_mode {
                st.rewrite_mode = mode;
            }
            if cfg.restart {
                st.suspended_by_lock = false;
                st.last_error = None;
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

        rt.invalidate_probes();
        rt.sync_door_config_and_readiness();
        if need_server_reconcile {
            rt.reconcile_server(cfg.restart, None);
        }
        rt.reconcile_cover_worker(false);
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

    /// Enables or disables 1-click Paranoid Mode via `CloakConfig::set_paranoid_mode` and
    /// `cloak_core::evaluate_paranoid_status`, saving the prior non-paranoid posture on enable
    /// and restoring it cleanly on disable.
    pub fn door_gateway_set_paranoid_mode(&self, enabled: bool) -> DoorGatewaySnapshot {
        let rt = self.door_rt();
        let _paranoid_guard = lock_unpoison(&rt.paranoid_op_lock);
        let already = rt.paranoid_enabled_atomic.load(Ordering::Acquire);
        if already == enabled {
            rt.invalidate_probes();
            rt.sync_door_config_and_readiness();
            return self.door_gateway_snapshot();
        }
        let (cur_profile, cur_offline, cur_save_history) = {
            let g = self.inner.lock().expect("service lock");
            (
                wire_to_profile(&g.meta.security_profile),
                g.meta.offline_session_enforced,
                g.workspace_agent.save_history_enabled,
            )
        };

        if enabled {
            let updated_cfg = rt.door_state.update_config(|c| {
                c.firewall_snapshot.security_profile = cur_profile;
                c.offline_session_enforced = cur_offline;
                c.set_paranoid_mode(true);
            });
            rt.paranoid_enabled_atomic.store(true, Ordering::Release);
            {
                let mut st = lock_unpoison(&rt.state);
                st.saved_save_history = Some(cur_save_history);
                st.security_profile = SecurityProfile::AnonCloud;
                st.rewrite_mode = FirewallRewriteMode::Review;
                st.policy.cover_traffic = true;
                st.policy.rewrite_enabled = true;
                st.last_error = None;
                st.paranoid_notice = None;
                rt.generation.fetch_add(1, Ordering::SeqCst);
            }
            {
                let _io = lock_unpoison(&rt.policy_io_lock);
                if let Err(err) = persist_policy_fields(
                    &rt.data_dir,
                    PolicyFieldPatch {
                        cover_traffic: Some(true),
                        rewrite_enabled: Some(true),
                        ..PolicyFieldPatch::default()
                    },
                ) {
                    lock_unpoison(&rt.state).policy_error = Some(err);
                }
            }
            if cur_profile != SecurityProfile::AnonCloud {
                let _ = self.handle_lifecycle_event(
                    crate::domains::types::LifecycleEvent::SecurityProfileChanged(
                        SecurityProfile::AnonCloud,
                    ),
                );
            }
            let _ = self.workspace_set_default_save_history(false);
            {
                let mut g = self.inner.lock().expect("service lock");
                g.workspace_agent.paranoid_mode = true;
                g.workspace_agent.save_history_enabled = false;
            }
            let _ = updated_cfg;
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
                st.last_error = None;
                st.paranoid_notice = Some(format!(
                    "Paranoid Mode turned off; restored {} posture.",
                    saved_profile.short_title()
                ));
                rt.generation.fetch_add(1, Ordering::SeqCst);
                st.saved_save_history.take()
            };
            {
                let _io = lock_unpoison(&rt.policy_io_lock);
                if let Err(err) = persist_policy_fields(
                    &rt.data_dir,
                    PolicyFieldPatch {
                        cover_traffic: Some(restored_cover),
                        rewrite_enabled: Some(restored_rewrite_enabled),
                        ..PolicyFieldPatch::default()
                    },
                ) {
                    lock_unpoison(&rt.state).policy_error = Some(err);
                }
            }
            if cur_profile != saved_profile {
                let _ = self.handle_lifecycle_event(
                    crate::domains::types::LifecycleEvent::SecurityProfileChanged(saved_profile),
                );
            }
            if let Some(prev_hist) = restored_history {
                let _ = self.workspace_set_default_save_history(prev_hist);
            }
            {
                let mut g = self.inner.lock().expect("service lock");
                g.workspace_agent.paranoid_mode = false;
            }
        }

        rt.invalidate_probes();
        rt.sync_door_config_and_readiness();
        rt.reconcile_cover_worker(false);
        let snap = self.door_gateway_snapshot();
        if enabled {
            let notice = snap
                .paranoid
                .status
                .missing_prerequisite
                .clone()
                .unwrap_or_else(|| snap.paranoid.status.live_readiness.clone());
            lock_unpoison(&rt.state).paranoid_notice = Some(notice);
        }
        rt.notify_ui();
        self.door_gateway_snapshot()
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
                    rt.generation.fetch_add(1, Ordering::SeqCst);
                    rt.server_gen.fetch_add(1, Ordering::SeqCst);
                }
                rt.stop_cover_worker(true);
                rt.drop_tor_cache();
                rt.stop_rewriter_worker();
                rt.sync_door_config_and_readiness();
                let note = lock_unpoison(&rt.state).enabled.then(|| reason.to_owned());
                rt.reconcile_server(false, note);
            }
            DoorLifecycleAction::DoorPaused(paused) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.paused = paused;
                    if !paused {
                        st.suspended_by_lock = false;
                    }
                    rt.generation.fetch_add(1, Ordering::SeqCst);
                    rt.server_gen.fetch_add(1, Ordering::SeqCst);
                }
                if paused {
                    rt.stop_cover_worker(false);
                }
                rt.sync_door_config_and_readiness();
                rt.reconcile_server(false, None);
                if !paused {
                    rt.reconcile_cover_worker(false);
                }
            }
            DoorLifecycleAction::ProfileChanged(profile) => {
                {
                    let mut st = lock_unpoison(&rt.state);
                    st.security_profile = profile;
                    if !profile.allows_any_cloud() {
                        rt.drop_tor_cache();
                    }
                    if profile.enforces_prompt_rewriting()
                        && st.rewrite_mode == FirewallRewriteMode::Off
                    {
                        st.rewrite_mode = FirewallRewriteMode::Review;
                    }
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
                    rt.drop_tor_cache();
                    rt.stop_rewriter_worker();
                } else {
                    rt.invalidate_probes();
                }
                rt.sync_door_config_and_readiness();
                rt.reconcile_server(false, None);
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
                    rt.drop_tor_cache();
                } else {
                    rt.invalidate_probes();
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
                    if was_suspended {
                        st.last_error = None;
                        rt.generation.fetch_add(1, Ordering::SeqCst);
                        rt.server_gen.fetch_add(1, Ordering::SeqCst);
                    }
                    was_suspended && st.enabled && !st.paused && !st.offline
                };
                if should_resume {
                    rt.invalidate_probes();
                    rt.sync_door_config_and_readiness();
                    rt.reconcile_server(false, None);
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
            st.security_profile = profile;
            st.paused = paused;
            st.offline = offline;
            st.tor_available_flag = tor;
            if let Some(ro) = ro_dir.as_deref() {
                let host_cfg = load_readonly_cloak_config(&rt.data_dir, Some(ro));
                if host_cfg.door_port >= MIN_DOOR_PORT {
                    st.configured_port = host_cfg.door_port;
                }
                st.configured_local_url = host_cfg.local_server_url;
                let _ = rt
                    .local_adapter
                    .set_local_server_url(st.configured_local_url.clone());
            }
        }
        rt.sync_door_config_and_readiness();
    }
}
