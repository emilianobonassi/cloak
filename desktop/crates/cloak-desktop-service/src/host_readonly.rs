//! Change D: Read-only host projections, single-owner instance lock, deep-link router,
//! tray/menu action model, update policy gate, redacted notifications, and OS RSS probe.
//!
//! Boundary invariant: `inspect_readonly_host_dir` NEVER creates directories, writes files,
//! quarantines host configs, touches keychains, or opens listeners on the inspected host dir.

use chrono::Utc;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::models::{OFFLINE_DATASETS_JSON, scan_installed_models};
use cloak_core::provider_catalog::SignedCatalog;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::CloakConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

static ACTIVATION_SPOOL_SEQ: AtomicU64 = AtomicU64::new(1);

pub const MAX_DEEP_LINK_BYTES: usize = 2048;

#[derive(Debug, Error)]
pub enum HostReadOnlyError {
    #[error("invalid deep link: {0}")]
    InvalidDeepLink(String),
    #[error("another Cloak desktop instance is already active (pid {owner_pid:?})")]
    AlreadyRunning { owner_pid: Option<u32> },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInventoryEntry {
    pub id: String,
    pub display_name: String,
    pub role_title: String,
    pub engine: String,
    pub installed: bool,
    pub installed_bytes: u64,
    pub total_bytes: u64,
    pub has_partials: bool,
    pub memory_gib_tenths: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflinePackStatus {
    pub id: String,
    pub name: String,
    pub searchable: bool,
    pub active_level: u8,
    pub installed_files: usize,
    pub total_files: usize,
    pub installed_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSummary {
    pub id: String,
    pub display_name: String,
    pub model_count: usize,
    pub allowed_in_active_profile: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateChannelProjection {
    pub auto_check_enabled: bool,
    pub check_allowed: bool,
    pub requires_tor: bool,
    pub status_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadOnlyHostSnapshot {
    pub host_dir_attached: bool,
    pub config_found: bool,
    pub read_only_enforced: bool,
    pub security_profile: SecurityProfile,
    pub effective_profile: SecurityProfile,
    pub offline_session_enforced: bool,
    pub door_paused: bool,
    pub door_port: u16,
    pub default_model: String,
    pub quick_bar_shortcut: Option<String>,
    pub catalog_revision: String,
    pub provider_count: usize,
    pub catalog_model_count: usize,
    pub providers: Vec<ProviderSummary>,
    pub local_models: Vec<ModelInventoryEntry>,
    pub offline_packs: Vec<OfflinePackStatus>,
    pub update_channel: UpdateChannelProjection,
    pub redacted_diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrayMenuAction {
    ShowChat,
    ShowLocal,
    ShowCloud,
    ShowApps,
    ShowPrivateFunds,
    ShowWork,
    ShowRegents,
    ShowSettings,
    TogglePause,
    LockNow,
    CheckUpdates,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayStatusProjection {
    pub profile_label: String,
    pub apps_paused: bool,
    pub locked: bool,
    pub pending_inbox_count: usize,
    pub installed_model_count: usize,
    pub installed_pack_count: usize,
    pub update_check_allowed: bool,
    pub available_actions: Vec<TrayMenuAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationIntent {
    pub id: String,
    pub category: String,
    pub title: String,
    pub body: String,
    pub suppressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DeepLinkAction {
    OpenSphere {
        sphere: String,
        sub_route: Option<String>,
    },
    OAuthCallbackRedacted {
        provider: String,
    },
}

/// In-memory-only OAuth PKCE callback parameters extracted from a validated callback URL.
///
/// Intentionally does NOT implement `Serialize` or `Deserialize`, and redacts all query
/// values in `fmt::Debug` so OAuth codes and state tokens can never leak into logs,
/// snapshots, diagnostics, or SQLite persistence.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthCallbackParams {
    provider: String,
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

impl OAuthCallbackParams {
    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn state(&self) -> Option<&str> {
        self.state.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn error_description(&self) -> Option<&str> {
        self.error_description.as_deref()
    }
}

impl fmt::Debug for OAuthCallbackParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthCallbackParams")
            .field("provider", &self.provider)
            .field("code", &self.code.as_ref().map(|_| "[REDACTED]"))
            .field("state", &self.state.as_ref().map(|_| "[REDACTED]"))
            .field("error", &self.error.as_ref().map(|_| "[REDACTED]"))
            .field(
                "error_description",
                &self.error_description.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMemorySample {
    pub phys_footprint_mib: Option<f64>,
    pub rss_mib: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationSignal {
    pub requested_url: Option<String>,
    pub requested_sphere: Option<String>,
    pub timestamp_rfc3339: String,
}

/// Exclusive non-blocking OS single-instance lock for the desktop shell.
pub struct SingleInstanceLock {
    lock_file: File,
    lock_dir: PathBuf,
    pid: u32,
}

impl SingleInstanceLock {
    pub fn acquire(lock_dir: &Path) -> Result<Self, HostReadOnlyError> {
        fs::create_dir_all(lock_dir)?;
        let path = lock_dir.join("cloak-desktop.instance.lock");
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)?;
        if file.try_lock().is_err() {
            let mut raw = String::new();
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.read_to_string(&mut raw);
            let owner_pid = raw.trim().parse::<u32>().ok();
            return Err(HostReadOnlyError::AlreadyRunning { owner_pid });
        }
        let pid = std::process::id();
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        writeln!(file, "{pid}")?;
        file.flush()?;
        Ok(Self {
            lock_file: file,
            lock_dir: lock_dir.to_path_buf(),
            pid,
        })
    }

    pub fn owner_pid(&self) -> u32 {
        self.pid
    }

    pub fn lock_dir(&self) -> &Path {
        &self.lock_dir
    }

    /// Returns true if any queued activation spool file is waiting to be consumed.
    pub fn has_pending_activation_signals(&self) -> bool {
        let Ok(rd) = fs::read_dir(&self.lock_dir) else {
            return false;
        };
        rd.flatten().any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(is_activation_spool_file)
        })
    }

    /// Consumes and deletes the oldest pending activation signal in FIFO order.
    pub fn take_activation_signal(&self) -> Option<ActivationSignal> {
        let rd = fs::read_dir(&self.lock_dir).ok()?;
        let mut files: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                is_activation_spool_file(&name).then(|| (name, entry.path()))
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, path) in files {
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let _ = fs::remove_file(&path);
            if let Ok(sig) = serde_json::from_slice::<ActivationSignal>(&bytes) {
                return Some(sig);
            }
        }
        None
    }

    /// Atomically enqueues a sequenced activation handoff signal in FIFO spool order so
    /// concurrent second-instance launches never overwrite each other's deep links.
    pub fn post_activation_signal(
        lock_dir: &Path,
        requested_url: Option<String>,
        requested_sphere: Option<String>,
    ) -> Result<(), HostReadOnlyError> {
        fs::create_dir_all(lock_dir)?;
        let sig = ActivationSignal {
            requested_url,
            requested_sphere,
            timestamp_rfc3339: Utc::now().to_rfc3339(),
        };
        let bytes = serde_json::to_vec_pretty(&sig)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let ts_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0u128, |d| d.as_nanos());
        let seq = ACTIVATION_SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let final_name = format!("activate-{ts_nanos:020}-{seq:08}-{pid:08}.json");
        let tmp_name = format!(".activate-tmp-{pid}-{seq}-{ts_nanos}.json");
        let tmp_path = lock_dir.join(tmp_name);
        let final_path = lock_dir.join(final_name);
        if let Err(err) = fs::write(&tmp_path, &bytes) {
            let _ = fs::remove_file(&tmp_path);
            return Err(HostReadOnlyError::Io(err));
        }
        if let Err(err) = fs::rename(&tmp_path, &final_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(HostReadOnlyError::Io(err));
        }
        Ok(())
    }
}

fn is_activation_spool_file(name: &str) -> bool {
    name == "cloak-desktop.activate.json"
        || (name.starts_with("activate-") && name.ends_with(".json"))
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        let _ = self.lock_file.unlock();
    }
}

/// Strictly validates and parses `cloak://` and `cloak-dev://` deep links without echoing secrets.
///
/// Any OAuth PKCE query parameters are dropped before returning `DeepLinkAction`.
/// Call [`parse_deep_link_with_oauth_params`] when the caller needs the in-memory-only
/// [`OAuthCallbackParams`] for live PKCE exchange (Orbio, Monerium, OpenRouter).
pub fn parse_deep_link_url(raw: &str) -> Result<DeepLinkAction, HostReadOnlyError> {
    parse_deep_link_with_oauth_params(raw).map(|(action, _)| action)
}

/// Validates and parses a `cloak://` or `cloak-dev://` deep link, returning both the
/// strictly redacted [`DeepLinkAction`] (safe for UI/audit logs) and optional in-memory-only
/// [`OAuthCallbackParams`] for PKCE callbacks.
pub fn parse_deep_link_with_oauth_params(
    raw: &str,
) -> Result<(DeepLinkAction, Option<OAuthCallbackParams>), HostReadOnlyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DEEP_LINK_BYTES {
        return Err(HostReadOnlyError::InvalidDeepLink(
            "empty or oversized deep link URL".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) || trimmed.contains("..") {
        return Err(HostReadOnlyError::InvalidDeepLink(
            "disallowed characters in deep link URL".into(),
        ));
    }
    let rest = trimmed
        .strip_prefix("cloak://")
        .or_else(|| trimmed.strip_prefix("cloak-dev://"))
        .ok_or_else(|| {
            HostReadOnlyError::InvalidDeepLink(
                "only cloak:// and cloak-dev:// schemes are accepted".into(),
            )
        })?;
    let without_fragment = rest.split('#').next().unwrap_or("");
    let (route_only, query_opt) = match without_fragment.split_once('?') {
        Some((route, q)) => (route, Some(q)),
        None => (without_fragment, None),
    };
    let cleaned = route_only.trim_matches('/');
    let mut parts = cleaned.split('/');
    let host = parts.next().unwrap_or("").to_ascii_lowercase();
    let tail: Vec<String> = parts
        .filter(|p| !p.is_empty())
        .map(|p| p.to_ascii_lowercase())
        .collect();

    match host.as_str() {
        "" | "chat" => Ok((
            DeepLinkAction::OpenSphere {
                sphere: "chat".into(),
                sub_route: None,
            },
            None,
        )),
        "local" | "local-models" | "library" | "profile" | "offline" => {
            let sub = if host == "local" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "local".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "cloud" | "credits" | "zkapi" | "malibu" => {
            let sub = if host == "cloud" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "cloud".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "apps" | "agent-home" | "proposals" | "activity" | "permissions" => {
            let sub = if host == "apps" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "apps".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "private-funds" | "privatefunds" | "shieldedwallet" | "private" => Ok((
            DeepLinkAction::OpenSphere {
                sphere: "privateFunds".into(),
                sub_route: tail.first().cloned(),
            },
            None,
        )),
        "work" | "local-work" | "taskmarket" | "arkhai" | "antseed" | "darkbloom" | "yukon"
        | "pearl" | "poidh" | "imd" => {
            let sub = if host == "work" || host == "local-work" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "work".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "regents" => Ok((
            DeepLinkAction::OpenSphere {
                sphere: "regents".into(),
                sub_route: tail.first().cloned(),
            },
            None,
        )),
        "settings" | "updates" | "status" => {
            let sub = if host == "settings" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok((
                DeepLinkAction::OpenSphere {
                    sphere: "settings".into(),
                    sub_route: sub,
                },
                None,
            ))
        }
        "oauth"
            if tail.len() >= 2
                && matches!(tail[0].as_str(), "orbio" | "monerium" | "openrouter")
                && tail[1] == "callback" =>
        {
            let provider = tail[0].clone();
            let params = parse_oauth_query_params(&provider, query_opt.unwrap_or(""));
            Ok((
                DeepLinkAction::OAuthCallbackRedacted { provider },
                Some(params),
            ))
        }
        other => Err(HostReadOnlyError::InvalidDeepLink(format!(
            "unsupported route '{other}'"
        ))),
    }
}

fn parse_oauth_query_params(provider: &str, query: &str) -> OAuthCallbackParams {
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut error_description = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (raw_k, raw_v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        let key = percent_decode_query(raw_k).to_ascii_lowercase();
        let val = percent_decode_query(raw_v);
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "code" if code.is_none() => code = Some(val),
            "state" if state.is_none() => state = Some(val),
            "error" if error.is_none() => error = Some(val),
            "error_description" if error_description.is_none() => error_description = Some(val),
            _ => {}
        }
    }
    OAuthCallbackParams {
        provider: provider.to_owned(),
        code,
        state,
        error,
        error_description,
    }
}

fn percent_decode_query(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Evaluates update policy strictly according to `SecurityProfile` and `offline_session_enforced`.
///
/// Matches `0.11.4` `require_clearnet_session` 1:1: signed update checks use direct clearnet
/// connections and are paused under Offline Session, `LocalOnly`, AND `AnonCloud`.
pub fn evaluate_update_channel(
    profile: SecurityProfile,
    offline_session_enforced: bool,
    auto_check_enabled: bool,
) -> UpdateChannelProjection {
    if offline_session_enforced {
        return UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary: "Signed update checks are paused while Offline Session is enabled."
                .into(),
        };
    }
    match profile {
        SecurityProfile::LocalOnly => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary: "Signed update checks are paused under Local only.".into(),
        },
        SecurityProfile::AnonCloud => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary:
                "Signed update checks use direct clearnet connections and are paused under Anonymous cloud."
                    .into(),
        },
        SecurityProfile::PrivateCloud => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: true,
            requires_tor: false,
            status_summary: if auto_check_enabled {
                "Signed update checks enabled (automatic).".into()
            } else {
                "Signed update checks allowed on request.".into()
            },
        },
    }
}

/// Inspects an existing Cloak host data directory strictly READ-ONLY.
/// Writes ZERO bytes, creates ZERO files or directories, and opens NO network sockets.
pub fn inspect_readonly_host_dir(host_dir: Option<&Path>) -> ReadOnlyHostSnapshot {
    let mut diagnostics = Vec::new();
    let (config, config_found) = match host_dir {
        Some(dir) => {
            let cfg_path = dir.join("config.json");
            match fs::read(&cfg_path) {
                Ok(bytes) => match serde_json::from_slice::<CloakConfig>(&bytes) {
                    Ok(cfg) => {
                        diagnostics.push(redact_diagnostic_text(&format!(
                            "Loaded read-only host config from {}",
                            cfg_path.display()
                        )));
                        (cfg, true)
                    }
                    Err(err) => {
                        diagnostics.push(redact_diagnostic_text(&format!(
                            "Host config unreadable (left untouched): {err}"
                        )));
                        (CloakConfig::default(), false)
                    }
                },
                Err(_) => {
                    diagnostics.push(redact_diagnostic_text(&format!(
                        "No config.json found in {} (using safe defaults; read-only).",
                        dir.display()
                    )));
                    (CloakConfig::default(), false)
                }
            }
        }
        None => {
            diagnostics
                .push("No external host directory attached; showing bundled catalogs.".into());
            (CloakConfig::default(), false)
        }
    };

    let security_profile = config.firewall_snapshot.security_profile;
    let effective_profile = if config.offline_session_enforced {
        SecurityProfile::LocalOnly
    } else {
        security_profile
    };

    // Bundled Ed25519-reviewed provider catalog (strictly offline, zero network calls).
    let catalog = SignedCatalog::bundled();
    let mut model_counts_by_provider: BTreeMap<&str, usize> = BTreeMap::new();
    for m in &catalog.models {
        *model_counts_by_provider
            .entry(m.provider_id.as_str())
            .or_insert(0) += 1;
    }
    let providers: Vec<ProviderSummary> = catalog
        .providers
        .iter()
        .map(|p| {
            let allowed = match effective_profile {
                SecurityProfile::LocalOnly => p.id.eq_ignore_ascii_case("local"),
                SecurityProfile::AnonCloud => {
                    p.id.eq_ignore_ascii_case("local") || p.id.eq_ignore_ascii_case("zkapi")
                }
                SecurityProfile::PrivateCloud => true,
            };
            ProviderSummary {
                id: p.id.clone(),
                display_name: p.display_name.clone(),
                model_count: model_counts_by_provider
                    .get(p.id.as_str())
                    .copied()
                    .unwrap_or(0),
                allowed_in_active_profile: allowed,
            }
        })
        .collect();

    // Local model scan (strictly read-only metadata check on `<host_dir>/models`).
    let models_dir = host_dir
        .map(|d| d.join("models"))
        .unwrap_or_else(|| PathBuf::from("/nonexistent-cloak-readonly-models"));
    let local_models = scan_installed_models(&models_dir, None)
        .unwrap_or_default()
        .into_iter()
        .map(|st| ModelInventoryEntry {
            id: st.spec.id,
            display_name: st.spec.display_name,
            role_title: st.spec.role_title,
            engine: st.spec.engine,
            installed: st.installed,
            installed_bytes: st.installed_bytes,
            total_bytes: st.spec.total_bytes,
            has_partials: st.has_partials,
            memory_gib_tenths: (st.spec.memory_gib * 10.0).round().max(0.0) as u32,
        })
        .collect();

    // Offline datasets / packs status (strictly read-only against `<host_dir>/offline-data`).
    let offline_packs = scan_offline_packs_readonly(host_dir, &config.offline_data_levels);

    let update_channel = evaluate_update_channel(
        effective_profile,
        config.offline_session_enforced,
        config.check_updates_automatically,
    );

    ReadOnlyHostSnapshot {
        host_dir_attached: host_dir.is_some(),
        config_found,
        read_only_enforced: true,
        security_profile,
        effective_profile,
        offline_session_enforced: config.offline_session_enforced,
        door_paused: config.door_paused,
        door_port: config.door_port,
        default_model: config.default_model,
        quick_bar_shortcut: config.quick_bar_shortcut,
        catalog_revision: catalog.catalog_revision,
        provider_count: catalog.providers.len(),
        catalog_model_count: catalog.models.len(),
        providers,
        local_models,
        offline_packs,
        update_channel,
        redacted_diagnostics: diagnostics,
    }
}

/// Builds a strictly redacted OS notification intent (zero secrets, addresses, or amounts).
pub fn build_redacted_notification(
    id: impl Into<String>,
    category: impl Into<String>,
    raw_title: &str,
    raw_body: &str,
    suppressed: bool,
) -> NotificationIntent {
    NotificationIntent {
        id: id.into(),
        category: category.into(),
        title: redact_diagnostic_text(raw_title),
        body: redact_diagnostic_text(raw_body),
        suppressed,
    }
}

/// Samples current process memory footprint and resident set size (MiB) natively on
/// macOS (`task_vm_info`), Linux (`/proc/self/status`), and Windows (`K32GetProcessMemoryInfo`)
/// without spawning any external subprocess.
pub fn sample_process_memory_mib() -> ProcessMemorySample {
    let (phys_footprint_mib, rss_mib) = read_native_process_memory_mib();
    ProcessMemorySample {
        phys_footprint_mib: phys_footprint_mib.map(round_mib_2),
        rss_mib: rss_mib.map(round_mib_2),
    }
}

/// Returns current process resident memory (RSS) in MiB using native OS inspection
/// (zero subprocess spawns across macOS, Linux, and Windows).
pub fn current_process_rss_mib() -> Option<f64> {
    let sample = sample_process_memory_mib();
    sample.rss_mib.or(sample.phys_footprint_mib)
}

fn round_mib_2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

#[cfg(target_os = "macos")]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    #[repr(C)]
    struct TaskVmInfoData {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
        min_address: u64,
        max_address: u64,
        ledger_phys_footprint_peak: i64,
        ledger_purgeable_nonvolatile: i64,
        ledger_purgeable_nonvolatile_compressed: i64,
        ledger_purgeable_volatile: i64,
        ledger_purgeable_volatile_compressed: i64,
        ledger_tag_network_nonvolatile: i64,
        ledger_tag_network_nonvolatile_compressed: i64,
        ledger_tag_network_volatile: i64,
        ledger_tag_network_volatile_compressed: i64,
        ledger_tag_media_footprint: i64,
        ledger_tag_media_footprint_compressed: i64,
        ledger_tag_media_nofootprint: i64,
        ledger_tag_media_nofootprint_compressed: i64,
        ledger_tag_graphics_footprint: i64,
        ledger_tag_graphics_footprint_compressed: i64,
        ledger_tag_graphics_nofootprint: i64,
        ledger_tag_graphics_nofootprint_compressed: i64,
        ledger_tag_neural_footprint: i64,
        ledger_tag_neural_footprint_compressed: i64,
        ledger_tag_neural_nofootprint: i64,
        ledger_tag_neural_nofootprint_compressed: i64,
        limit_bytes_remaining: u64,
        decompressions: i32,
        ledger_swapins: i64,
        ledger_tag_neural_footprint_total: i64,
        ledger_tag_neural_footprint_total_peak: i64,
    }
    const TASK_VM_INFO: u32 = 22;
    unsafe extern "C" {
        fn mach_task_self() -> u32;
        fn task_info(
            target_task: u32,
            flavor: u32,
            task_info_out: *mut std::ffi::c_void,
            task_info_out_cnt: *mut u32,
        ) -> i32;
    }
    let mut info: TaskVmInfoData = unsafe { std::mem::zeroed() };
    let mut count = (std::mem::size_of::<TaskVmInfoData>() / std::mem::size_of::<u32>()) as u32;
    let kr = unsafe {
        task_info(
            mach_task_self(),
            TASK_VM_INFO,
            (&mut info as *mut TaskVmInfoData).cast(),
            &mut count,
        )
    };
    if kr == 0 {
        let mib = 1024.0 * 1024.0;
        (
            Some(info.phys_footprint as f64 / mib),
            Some(info.resident_size as f64 / mib),
        )
    } else {
        (None, None)
    }
}

#[cfg(target_os = "linux")]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    let Ok(status) = fs::read_to_string("/proc/self/status") else {
        return (None, None);
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:")
            && let Some(kib_str) = rest.split_whitespace().next()
            && let Ok(kib) = kib_str.parse::<f64>()
        {
            return (None, Some(kib / 1024.0));
        }
    }
    (None, None)
}

#[cfg(target_os = "windows")]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            ppsmem_counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }
    let mut counters: ProcessMemoryCountersEx = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok != 0 {
        let mib = 1024.0 * 1024.0;
        (
            Some(counters.private_usage as f64 / mib),
            Some(counters.working_set_size as f64 / mib),
        )
    } else {
        (None, None)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn read_native_process_memory_mib() -> (Option<f64>, Option<f64>) {
    (None, None)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineDataset {
    id: String,
    name: String,
    #[serde(default)]
    searchable: bool,
    #[serde(default)]
    files: Vec<RawOfflineFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineFile {
    installed_name: String,
    #[serde(default)]
    bytes: u64,
}

fn scan_offline_packs_readonly(
    host_dir: Option<&Path>,
    levels: &BTreeMap<String, u8>,
) -> Vec<OfflinePackStatus> {
    let Ok(datasets) = serde_json::from_str::<Vec<RawOfflineDataset>>(OFFLINE_DATASETS_JSON) else {
        return Vec::new();
    };
    let root = host_dir.map(|d| d.join("offline-data"));
    datasets
        .into_iter()
        .map(|ds| {
            let mut installed_files = 0usize;
            let mut installed_bytes = 0u64;
            let mut total_bytes = 0u64;
            for f in &ds.files {
                total_bytes = total_bytes.saturating_add(f.bytes);
                if let Some(ref base) = root {
                    let candidate = base.join(&ds.id).join(&f.installed_name);
                    if let Ok(meta) = fs::metadata(&candidate) {
                        installed_files += 1;
                        installed_bytes = installed_bytes.saturating_add(if meta.is_file() {
                            meta.len()
                        } else {
                            f.bytes
                        });
                    }
                }
            }
            OfflinePackStatus {
                active_level: levels.get(&ds.id).copied().unwrap_or(0),
                id: ds.id,
                name: ds.name,
                searchable: ds.searchable,
                installed_files,
                total_files: ds.files.len(),
                installed_bytes,
                total_bytes,
            }
        })
        .collect()
}
