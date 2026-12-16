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
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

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

    /// Consumes and deletes a pending single-instance activation signal if one arrived.
    pub fn take_activation_signal(&self) -> Option<ActivationSignal> {
        let sig_path = self.lock_dir.join("cloak-desktop.activate.json");
        let bytes = fs::read(&sig_path).ok()?;
        let _ = fs::remove_file(&sig_path);
        serde_json::from_slice(&bytes).ok()
    }

    /// Writes an activation handoff signal for an already-running owner instance.
    pub fn post_activation_signal(
        lock_dir: &Path,
        requested_url: Option<String>,
        requested_sphere: Option<String>,
    ) -> Result<(), HostReadOnlyError> {
        let sig = ActivationSignal {
            requested_url,
            requested_sphere,
            timestamp_rfc3339: Utc::now().to_rfc3339(),
        };
        let bytes = serde_json::to_vec_pretty(&sig)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(lock_dir.join("cloak-desktop.activate.json"), bytes)?;
        Ok(())
    }
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        let _ = self.lock_file.unlock();
    }
}

/// Strictly validates and parses `cloak://` and `cloak-dev://` deep links without echoing secrets.
pub fn parse_deep_link_url(raw: &str) -> Result<DeepLinkAction, HostReadOnlyError> {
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
    // Strip query & fragment immediately so OAuth tokens or secrets never enter route payloads!
    let route_only = rest.split(['?', '#']).next().unwrap_or("");
    let cleaned = route_only.trim_matches('/');
    let mut parts = cleaned.split('/');
    let host = parts.next().unwrap_or("").to_ascii_lowercase();
    let tail: Vec<String> = parts
        .filter(|p| !p.is_empty())
        .map(|p| p.to_ascii_lowercase())
        .collect();

    match host.as_str() {
        "" | "chat" => Ok(DeepLinkAction::OpenSphere {
            sphere: "chat".into(),
            sub_route: None,
        }),
        "local" | "local-models" | "library" | "profile" | "offline" => {
            let sub = if host == "local" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok(DeepLinkAction::OpenSphere {
                sphere: "local".into(),
                sub_route: sub,
            })
        }
        "cloud" | "credits" | "zkapi" | "malibu" => {
            let sub = if host == "cloud" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok(DeepLinkAction::OpenSphere {
                sphere: "cloud".into(),
                sub_route: sub,
            })
        }
        "apps" | "agent-home" | "proposals" | "activity" | "permissions" => {
            let sub = if host == "apps" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok(DeepLinkAction::OpenSphere {
                sphere: "apps".into(),
                sub_route: sub,
            })
        }
        "private-funds" | "privatefunds" | "shieldedwallet" | "private" => {
            Ok(DeepLinkAction::OpenSphere {
                sphere: "privateFunds".into(),
                sub_route: tail.first().cloned(),
            })
        }
        "work" | "local-work" | "taskmarket" | "arkhai" | "antseed" | "darkbloom" | "yukon"
        | "pearl" | "poidh" | "imd" => {
            let sub = if host == "work" || host == "local-work" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok(DeepLinkAction::OpenSphere {
                sphere: "work".into(),
                sub_route: sub,
            })
        }
        "regents" => Ok(DeepLinkAction::OpenSphere {
            sphere: "regents".into(),
            sub_route: tail.first().cloned(),
        }),
        "settings" | "updates" | "status" => {
            let sub = if host == "settings" {
                tail.first().cloned()
            } else {
                Some(host)
            };
            Ok(DeepLinkAction::OpenSphere {
                sphere: "settings".into(),
                sub_route: sub,
            })
        }
        "oauth" if tail.len() >= 2 && tail[0] == "orbio" && tail[1] == "callback" => {
            Ok(DeepLinkAction::OAuthCallbackRedacted {
                provider: "orbio".into(),
            })
        }
        other => Err(HostReadOnlyError::InvalidDeepLink(format!(
            "unsupported route '{other}'"
        ))),
    }
}

/// Evaluates update policy strictly according to `SecurityProfile` and `offline_session_enforced`.
pub fn evaluate_update_channel(
    profile: SecurityProfile,
    offline_session_enforced: bool,
    auto_check_enabled: bool,
) -> UpdateChannelProjection {
    if offline_session_enforced || profile == SecurityProfile::LocalOnly {
        return UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: false,
            requires_tor: false,
            status_summary: "Updates paused in Local only / Offline session.".into(),
        };
    }
    match profile {
        SecurityProfile::LocalOnly => unreachable!(),
        SecurityProfile::AnonCloud => UpdateChannelProjection {
            auto_check_enabled,
            check_allowed: true,
            requires_tor: true,
            status_summary: "Signed update checks route over Tor only (Anonymous cloud).".into(),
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

/// Returns current process resident memory (RSS) in MiB using safe OS process inspection.
pub fn current_process_rss_mib() -> Option<f64> {
    #[cfg(unix)]
    {
        let pid = std::process::id().to_string();
        let output = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &pid])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let kib = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<f64>()
            .ok()?;
        Some((kib / 1024.0 * 100.0).round() / 100.0)
    }
    #[cfg(not(unix))]
    {
        None
    }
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
