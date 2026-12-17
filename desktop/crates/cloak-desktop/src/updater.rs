//! Live signed auto-updater executing against pinned `regents-ai/cloak` release feeds.
//!
//! - Reuses `cloak_platform::evaluate_signed_updater_gate` (strictly blocking `LocalOnly`,
//!   `OfflineSession`, and `AnonCloud`, plus locked sessions, `BreakUiMode != Normal`,
//!   `fixture-pilot`, and headless CLI probes).
//! - Routes all HTTP requests through `cloak_core::TorSocksResolver::build_http_client`
//!   (`no_proxy`, `Policy::none()`, manual HTTPS redirect allowlist, zero `reqwest::Client::new()`).
//! - Verifies pinned Ed25519 (macOS Sparkle) or Minisign Ed25519 (Windows/Linux Tauri)
//!   signatures via `cloak_core::trust_bundle::verify_minisign_signature` (plus SHA-256 when
//!   published) before staging any archive; discards temp files immediately on any failure.

use crate::workspace::{WorkspaceWindow, is_headless_cli_probe};
use cloak_core::TorSocksResolver;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::constant_time_eq;
use cloak_core::storage::{
    make_owner_only_dir, reject_symlink_path, set_owner_only_file_permissions,
};
use cloak_core::trust_bundle::{
    PINNED_TAURI_UPDATER_PUBKEY, read_capped, sha256_file_hex, sha256_hex,
    verify_minisign_signature, verify_minisign_signature_with_trusted_comment,
};
use cloak_platform::evaluate_signed_updater_gate;
use cloak_ui_kit::format_bytes;
use gpui_kit::*;
use serde::Deserialize;
use std::cmp::Ordering as CmpOrdering;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use uuid::Uuid;

pub const MACOS_STABLE_APPCAST_URL: &str =
    "https://github.com/regents-ai/cloak/releases/latest/download/appcast.xml";
pub const MACOS_BETA_APPCAST_URL: &str =
    "https://raw.githubusercontent.com/regents-ai/cloak/main/app/beta-appcast.xml";
/// Pinned Sparkle Ed25519 public key from `app/release.json` (`update_key`).
pub const PINNED_MACOS_SPARKLE_PUBKEY: &str = "Dw2edhocMd1y+8c+Q5Lm0kG15miKI4TX+zj7tYuomjk=";
pub const WINDOWS_STABLE_FEED_URL: &str =
    "https://github.com/regents-ai/cloak/releases/latest/download/latest.json";
pub const WINDOWS_BETA_FEED_URL: &str =
    "https://raw.githubusercontent.com/regents-ai/cloak/main/windows/beta-update.json";
pub const RELEASES_PAGE_URL: &str = "https://github.com/regents-ai/cloak/releases";

const MAX_FEED_BYTES: usize = 1_048_576;
const MAX_UPDATE_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const PROGRESS_STEP_BYTES: u64 = 128 * 1024;
const MAX_REDIRECTS: usize = 6;
const RELEASE_DOWNLOAD_PREFIX: &str = "https://github.com/regents-ai/cloak/releases/download/";

const ALLOWED_FEED_HOSTS: &[&str] = &[
    "github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Launch-time bundle identity published by `main.rs` as a GPUI `Global`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppBundleIdentity {
    pub bundle_id: String,
    pub display_name: String,
    pub dev_letter: Option<char>,
    pub is_dev: bool,
    pub short_version: String,
    pub build_version: String,
}

impl Global for AppBundleIdentity {}

impl AppBundleIdentity {
    pub fn display_version(&self) -> String {
        if self.build_version.is_empty() || self.build_version == self.short_version {
            self.short_version.clone()
        } else {
            format!("{} ({})", self.short_version, self.build_version)
        }
    }

    pub fn fallback_from_env() -> Self {
        let is_dev = cfg!(debug_assertions)
            || std::env::var("CLOAK_CHANNEL")
                .ok()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("dev"));
        let version = option_env!("CLOAK_APP_VERSION")
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        Self {
            bundle_id: if is_dev {
                "sh.regents.cloak.dev"
            } else {
                "sh.regents.cloak"
            }
            .into(),
            display_name: if is_dev { "Cloak Dev" } else { "Regents Cloak" }.into(),
            dev_letter: None,
            is_dev,
            short_version: version.into(),
            build_version: version.into(),
        }
    }
}

pub fn current_bundle_identity(cx: &App) -> AppBundleIdentity {
    cx.try_global::<AppBundleIdentity>()
        .cloned()
        .unwrap_or_else(AppBundleIdentity::fallback_from_env)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateChannel {
    Stable,
    Beta,
}

impl UpdateChannel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Beta => "Beta",
        }
    }

    pub fn default_for(identity: &AppBundleIdentity) -> Self {
        if identity.is_dev || identity.short_version.contains('-') || cfg!(target_os = "windows") {
            Self::Beta
        } else {
            Self::Stable
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureKind {
    SparkleEd25519,
    TauriMinisign,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRelease {
    pub version: String,
    pub build: Option<String>,
    pub notes_url: Option<String>,
    pub download_url: String,
    pub signature: String,
    pub sha256: Option<String>,
    pub expected_bytes: Option<u64>,
    pub signature_kind: SignatureKind,
}

impl UpdateRelease {
    pub fn display_version(&self) -> String {
        match self.build.as_deref() {
            Some(b) if !b.is_empty() && b != self.version => format!("{} ({b})", self.version),
            _ => self.version.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdaterState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        installed: String,
        latest: String,
    },
    UpdateAvailable(UpdateRelease),
    Downloading {
        release: UpdateRelease,
        bytes_done: u64,
        total_bytes: u64,
    },
    Verifying {
        release: UpdateRelease,
    },
    Verified {
        release: UpdateRelease,
        path: PathBuf,
        sha256: String,
    },
    Error(String),
}

impl UpdaterState {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Verifying { .. }
        )
    }

    pub fn available_version(&self) -> Option<String> {
        match self {
            Self::UpdateAvailable(r)
            | Self::Downloading { release: r, .. }
            | Self::Verifying { release: r }
            | Self::Verified { release: r, .. } => Some(r.version.clone()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdaterSnapshot {
    pub channel: UpdateChannel,
    pub state: UpdaterState,
    pub status_notice: Option<String>,
}

struct UpdaterGlobal {
    channel: UpdateChannel,
    state: UpdaterState,
    op_gen: u64,
    active_cancel: Option<Arc<AtomicBool>>,
    active_abort: Option<Box<dyn FnOnce()>>,
    status_notice: Option<String>,
    last_notified_version: Option<String>,
}

impl Global for UpdaterGlobal {}

impl UpdaterGlobal {
    fn ensure(cx: &mut App) {
        if !cx.has_global::<Self>() {
            let ident = current_bundle_identity(cx);
            cx.set_global(Self {
                channel: UpdateChannel::default_for(&ident),
                state: UpdaterState::Idle,
                op_gen: 1,
                active_cancel: None,
                active_abort: None,
                status_notice: None,
                last_notified_version: None,
            });
        }
    }

    fn cancel_active_locked(&mut self, notice: Option<String>) -> bool {
        let was_busy =
            self.state.is_busy() || self.active_cancel.is_some() || self.active_abort.is_some();
        self.op_gen = self.op_gen.saturating_add(1);
        if let Some(flag) = self.active_cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(abort) = self.active_abort.take() {
            abort();
        }
        if self.state.is_busy() {
            self.state = UpdaterState::Idle;
        }
        if let Some(msg) = notice {
            self.status_notice = Some(msg);
        }
        was_busy
    }
}

pub fn updater_snapshot(cx: &App) -> UpdaterSnapshot {
    if let Some(g) = cx.try_global::<UpdaterGlobal>() {
        UpdaterSnapshot {
            channel: g.channel,
            state: g.state.clone(),
            status_notice: g.status_notice.clone(),
        }
    } else {
        let ident = current_bundle_identity(cx);
        UpdaterSnapshot {
            channel: UpdateChannel::default_for(&ident),
            state: UpdaterState::Idle,
            status_notice: None,
        }
    }
}

pub fn updater_available_version(cx: &App) -> Option<String> {
    cx.try_global::<UpdaterGlobal>()
        .and_then(|g| g.state.available_version())
}

pub fn set_updater_channel(channel: UpdateChannel, cx: &mut App) {
    UpdaterGlobal::ensure(cx);
    cx.update_global::<UpdaterGlobal, _>(|g, _| {
        if g.channel != channel {
            g.cancel_active_locked(None);
            g.channel = channel;
            if !matches!(g.state, UpdaterState::Verified { .. }) {
                g.state = UpdaterState::Idle;
            }
            g.status_notice = Some(format!("Update channel set to {}.", channel.label()));
        }
    });
}

pub fn cancel_active_update(reason: Option<String>, cx: &mut App) -> bool {
    if !cx.has_global::<UpdaterGlobal>() {
        return false;
    }
    cx.update_global::<UpdaterGlobal, bool>(|g, _| g.cancel_active_locked(reason))
}

/// Cancels only when a check/download/verification is actively running; never clobbers idle
/// notices or local verified-installer re-verification on routine `refresh_all_stores` calls.
/// When `fence_pending_install` is true (e.g. session locked), bumps `op_gen` even while idle.
pub fn cancel_active_update_if_busy(
    reason: String,
    fence_pending_install: bool,
    cx: &mut App,
) -> bool {
    if !cx.has_global::<UpdaterGlobal>() {
        return false;
    }
    cx.update_global::<UpdaterGlobal, bool>(|g, _| {
        let busy = g.state.is_busy() || g.active_cancel.is_some() || g.active_abort.is_some();
        if busy {
            g.cancel_active_locked(Some(reason))
        } else {
            if fence_pending_install {
                g.op_gen = g.op_gen.saturating_add(1);
            }
            false
        }
    })
}

fn profile_wire(profile: SecurityProfile) -> &'static str {
    match profile {
        SecurityProfile::LocalOnly => "localOnly",
        SecurityProfile::AnonCloud => "anonCloud",
        SecurityProfile::PrivateCloud => "privateCloud",
    }
}

enum DownloadEvent {
    Progress { bytes_done: u64, total_bytes: u64 },
    Verifying,
    Finished(Result<(PathBuf, String), String>),
}

impl WorkspaceWindow {
    fn updater_policy_block_reason(&self, cx: &mut App) -> Option<String> {
        if cfg!(test) || self.service.is_fixture_mode() || is_headless_cli_probe() {
            return Some("Signed updates are disabled in fixture and probe sessions.".into());
        }
        if self.is_any_break_ui_active(cx) {
            return Some("Signed updates are blocked while BreakUI preview is active.".into());
        }
        let sess = self.session.read(cx);
        if sess.locked {
            return Some("Unlock Regents Cloak before checking or installing updates.".into());
        }
        let gate = evaluate_signed_updater_gate(
            profile_wire(sess.security_profile),
            sess.offline_session_enforced,
            false,
        );
        if !gate.check_allowed {
            return Some(gate.paused_reason.unwrap_or_else(|| {
                "Signed updates are paused by the active privacy profile.".into()
            }));
        }
        None
    }

    pub(crate) fn sync_updater_posture(&self, cx: &mut Context<Self>) {
        if !cx.has_global::<UpdaterGlobal>() {
            return;
        }
        let sess = self.session.read(cx).clone();
        let gate = evaluate_signed_updater_gate(
            profile_wire(sess.security_profile),
            sess.offline_session_enforced,
            false,
        );
        if sess.locked || !gate.check_allowed {
            let reason = if sess.locked {
                "Cancelled update operation because Cloak locked.".into()
            } else {
                gate.paused_reason
                    .unwrap_or_else(|| "Cancelled update due to privacy profile change.".into())
            };
            if cancel_active_update_if_busy(reason, sess.locked, cx) {
                self.sync_native_tray_state(cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn trigger_live_update_check(&mut self, cx: &mut Context<Self>) {
        UpdaterGlobal::ensure(cx);
        if let Some(reason) = self.updater_policy_block_reason(cx) {
            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                g.status_notice = Some(reason);
            });
            cx.notify();
            return;
        }
        let identity = current_bundle_identity(cx);
        let channel = cx.global::<UpdaterGlobal>().channel;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = smol::channel::bounded::<Result<UpdaterState, String>>(1);
        let ident_worker = identity.clone();
        let join = self.service.runtime_bridge().spawn(async move {
            let res = fetch_and_compare_updates(channel, &ident_worker, &cancel_worker).await;
            let _ = tx.send(res).await;
        });
        let op_gen = cx.update_global::<UpdaterGlobal, u64>(|g, _| {
            g.cancel_active_locked(None);
            g.state = UpdaterState::Checking;
            g.status_notice = Some(format!("Checking {} signed release feed…", channel.label()));
            g.active_cancel = Some(cancel);
            g.active_abort = Some(Box::new(move || join.abort()));
            g.op_gen
        });
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let outcome = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err("Update check stopped before completing.".into()));
            cx.update(|cx| {
                let current_gen = cx
                    .try_global::<UpdaterGlobal>()
                    .map(|g| g.op_gen)
                    .unwrap_or(0);
                if current_gen != op_gen {
                    return;
                }
                let Some(host) = weak
                    .upgrade()
                    .or_else(|| crate::workspace::any_workspace_entity(cx))
                else {
                    cancel_active_update(None, cx);
                    return;
                };
                let block_reason = host.update(cx, |this, cx| this.updater_policy_block_reason(cx));
                if let Some(reason) = block_reason {
                    cancel_active_update(Some(reason), cx);
                    cx.refresh_windows();
                    return;
                }
                let mut should_notify = false;
                cx.update_global::<UpdaterGlobal, _>(|g, _| {
                    g.active_cancel = None;
                    g.active_abort = None;
                    match outcome {
                        Ok(next_state) => {
                            if let UpdaterState::UpdateAvailable(ref rel) = next_state {
                                let key = rel.display_version();
                                if g.last_notified_version.as_deref() != Some(key.as_str()) {
                                    g.last_notified_version = Some(key);
                                    should_notify = true;
                                }
                            }
                            g.status_notice = match &next_state {
                                UpdaterState::UpToDate { latest, .. } => Some(format!(
                                    "Up to date (latest {}: {latest}).",
                                    channel.label()
                                )),
                                UpdaterState::UpdateAvailable(rel) => Some(format!(
                                    "Signed release {} is available.",
                                    rel.display_version()
                                )),
                                _ => None,
                            };
                            g.state = next_state;
                        }
                        Err(err) => {
                            let safe = redact_diagnostic_text(&err);
                            g.state = UpdaterState::Error(safe.clone());
                            g.status_notice = Some(safe);
                        }
                    }
                });
                host.update(cx, |this, cx| {
                    if should_notify {
                        this.post_redacted_os_notification(
                            "sh.regents.cloak.update",
                            "updates",
                            "Cloak",
                            "Update available",
                            false,
                            cx,
                        );
                    }
                    this.sync_native_tray_state(cx);
                });
                cx.refresh_windows();
            });
        })
        .detach();
    }

    pub(crate) fn trigger_update_download_and_verify(
        &mut self,
        release: UpdateRelease,
        cx: &mut Context<Self>,
    ) {
        UpdaterGlobal::ensure(cx);
        if let Some(reason) = self.updater_policy_block_reason(cx) {
            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                g.status_notice = Some(reason);
            });
            cx.notify();
            return;
        }
        let data_dir = self.service.data_dir();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = smol::channel::bounded::<DownloadEvent>(16);
        let tx_done = tx.clone();
        let rel_worker = release.clone();
        let rt_bridge = self.service.runtime_bridge().clone();
        let join = self.service.runtime_bridge().spawn(async move {
            let res = download_and_verify_release(
                &rel_worker,
                &data_dir,
                &cancel_worker,
                &tx,
                &rt_bridge,
            )
            .await;
            let _ = tx_done.send(DownloadEvent::Finished(res)).await;
        });
        let total = release.expected_bytes.unwrap_or(0);
        let rel_state = release.clone();
        let op_gen = cx.update_global::<UpdaterGlobal, u64>(|g, _| {
            g.cancel_active_locked(None);
            g.state = UpdaterState::Downloading {
                release: rel_state,
                bytes_done: 0,
                total_bytes: total,
            };
            g.status_notice = Some(format!(
                "Downloading release {}…",
                release.display_version()
            ));
            g.active_cancel = Some(cancel);
            g.active_abort = Some(Box::new(move || join.abort()));
            g.op_gen
        });
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let mut finished = false;
            while let Ok(ev) = rx.recv().await {
                let mut done = false;
                cx.update(|cx| {
                    let cur = cx
                        .try_global::<UpdaterGlobal>()
                        .map(|g| g.op_gen)
                        .unwrap_or(0);
                    if cur != op_gen {
                        done = true;
                        finished = true;
                        return;
                    }
                    let Some(host) = weak
                        .upgrade()
                        .or_else(|| crate::workspace::any_workspace_entity(cx))
                    else {
                        cancel_active_update(None, cx);
                        done = true;
                        finished = true;
                        return;
                    };
                    let block_reason =
                        host.update(cx, |this, cx| this.updater_policy_block_reason(cx));
                    if let Some(reason) = block_reason {
                        cancel_active_update(Some(reason), cx);
                        cx.refresh_windows();
                        done = true;
                        finished = true;
                        return;
                    }
                    match ev {
                        DownloadEvent::Progress {
                            bytes_done,
                            total_bytes,
                        } => {
                            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                                if let UpdaterState::Downloading {
                                    bytes_done: bd,
                                    total_bytes: tb,
                                    ..
                                } = &mut g.state
                                {
                                    *bd = bytes_done;
                                    *tb = total_bytes;
                                }
                            });
                            cx.refresh_windows();
                        }
                        DownloadEvent::Verifying => {
                            let rel_c = release.clone();
                            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                                g.state = UpdaterState::Verifying { release: rel_c };
                                g.status_notice =
                                    Some("Verifying cryptographic signature and SHA-256…".into());
                            });
                            cx.refresh_windows();
                        }
                        DownloadEvent::Finished(res) => {
                            done = true;
                            finished = true;
                            let rel_c = release.clone();
                            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                                g.active_cancel = None;
                                g.active_abort = None;
                                match res {
                                    Ok((path, sha256)) => {
                                        let prefix: String = sha256.chars().take(12).collect();
                                        g.status_notice = Some(format!(
                                            "Signature verified for {} (sha256:{prefix}…).",
                                            rel_c.display_version()
                                        ));
                                        g.state = UpdaterState::Verified {
                                            release: rel_c,
                                            path,
                                            sha256,
                                        };
                                    }
                                    Err(err) => {
                                        let safe = redact_diagnostic_text(&err);
                                        g.state = UpdaterState::Error(safe.clone());
                                        g.status_notice = Some(safe);
                                    }
                                }
                            });
                            host.update(cx, |this, cx| this.sync_native_tray_state(cx));
                            cx.refresh_windows();
                        }
                    }
                });
                if done {
                    break;
                }
            }
            if !finished {
                cx.update(|cx| {
                    let cur = cx
                        .try_global::<UpdaterGlobal>()
                        .map(|g| g.op_gen)
                        .unwrap_or(0);
                    if cur == op_gen {
                        cancel_active_update(
                            Some("Update download stopped unexpectedly.".into()),
                            cx,
                        );
                        if let Some(host) = weak
                            .upgrade()
                            .or_else(|| crate::workspace::any_workspace_entity(cx))
                        {
                            host.update(cx, |this, cx| this.sync_native_tray_state(cx));
                        }
                        cx.refresh_windows();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn install_verified_update(&mut self, cx: &mut Context<Self>) {
        UpdaterGlobal::ensure(cx);
        if cfg!(test)
            || self.service.is_fixture_mode()
            || is_headless_cli_probe()
            || self.is_any_break_ui_active(cx)
            || self.session.read(cx).locked
        {
            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                g.status_notice = Some(
                    "Installer launch is blocked while locked, previewing, or probing.".into(),
                );
            });
            cx.notify();
            return;
        }
        let verified = match &cx.global::<UpdaterGlobal>().state {
            UpdaterState::Verified {
                release,
                path,
                sha256,
            } => (release.clone(), path.clone(), sha256.clone()),
            _ => return,
        };
        let (release, path, expected_sha) = verified;
        let updates_dir = self.service.data_dir().join("updates");
        if !path.starts_with(&updates_dir) || reject_symlink_path(&path).is_err() {
            cx.update_global::<UpdaterGlobal, _>(|g, _| {
                g.state = UpdaterState::Error(
                    "Refused to open staged update outside the verified updates folder.".into(),
                );
            });
            cx.notify();
            return;
        }
        let identity = current_bundle_identity(cx);
        let op_gen = cx.update_global::<UpdaterGlobal, u64>(|g, _| {
            g.op_gen = g.op_gen.saturating_add(1);
            g.status_notice = Some("Re-verifying staged update digest before opening…".into());
            g.op_gen
        });
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let check = cx
                .background_executor()
                .spawn(async move {
                    reject_symlink_path(&path).map_err(|_| {
                        "Refused to open staged update symlink — deleted nothing.".to_owned()
                    })?;
                    let meta = fs::symlink_metadata(&path).map_err(|_| {
                        "Staged update file is missing; download again.".to_owned()
                    })?;
                    if !meta.is_file() || meta.len() > MAX_UPDATE_ARCHIVE_BYTES {
                        return Err(
                            "Refused to open non-regular or oversized staged update file."
                                .to_owned(),
                        );
                    }
                    let actual = sha256_file_hex(&path)
                        .map(|h| h.to_ascii_lowercase())
                        .map_err(|_| {
                            "Staged update file could not be read; download again.".to_owned()
                        })?;
                    if !constant_time_eq(actual.as_bytes(), expected_sha.as_bytes()) {
                        let _ = fs::remove_file(&path);
                        return Err(
                            "Staged update digest changed on disk — deleted unverified file."
                                .to_owned(),
                        );
                    }
                    Ok((path, identity, release))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let cur = cx
                    .try_global::<UpdaterGlobal>()
                    .map(|g| g.op_gen)
                    .unwrap_or(0);
                if cur != op_gen
                    || this.session.read(cx).locked
                    || this.is_any_break_ui_active(cx)
                {
                    return;
                }
                match check {
                    Err(err) => {
                        cx.update_global::<UpdaterGlobal, _>(|g, _| {
                            g.state = UpdaterState::Error(err.clone());
                            g.status_notice = Some(err);
                        });
                    }
                    Ok((path, identity, release)) => {
                        let msg = if identity.is_dev {
                            format!(
                                "Dev build ({}): open verified release manually at {} (production Cloak is untouched).",
                                identity.display_name,
                                path.display()
                            )
                        } else {
                            launch_verified_installer(&path, &release)
                        };
                        cx.update_global::<UpdaterGlobal, _>(|g, _| {
                            g.status_notice = Some(msg);
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn launch_verified_installer(path: &Path, release: &UpdateRelease) -> String {
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        let _ = release;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("dmg" | "pkg")) {
            return format!(
                "Verified & staged at {} — open manually to install.",
                path.display()
            );
        }
        match Command::new("/usr/bin/open")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => format!(
                "Opened verified installer ({}). Drag Cloak to Applications to finish updating.",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("DMG")
            ),
            Err(e) => format!(
                "Could not open verified installer automatically ({e}); staged at {}.",
                path.display()
            ),
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::process::{Command, Stdio};
        let _ = release;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let spawned = match ext.as_deref() {
            Some("msi") => {
                let sys_root = std::env::var_os("SystemRoot")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .filter(|p| {
                        p.is_absolute()
                            && matches!(
                                p.components().next(),
                                Some(std::path::Component::Prefix(pref))
                                    if matches!(
                                        pref.kind(),
                                        std::path::Prefix::Disk(_)
                                            | std::path::Prefix::VerbatimDisk(_)
                                    )
                            )
                    })
                    .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
                Command::new(sys_root.join("System32").join("msiexec.exe"))
                    .arg("/i")
                    .arg(path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
            }
            Some("exe") => Command::new(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            _ => {
                return format!("Verified & staged at {} — launch to apply.", path.display());
            }
        };
        match spawned {
            Ok(_) => format!("Launched verified installer at {}.", path.display()),
            Err(e) => format!(
                "Could not launch verified installer ({e}); staged at {}.",
                path.display()
            ),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        format!(
            "Verified {} & staged at {} — launch to apply.",
            release.display_version(),
            path.display()
        )
    }
}

struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = fs::remove_file(p);
        }
    }
}

fn feed_url_for_host(channel: UpdateChannel) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        Some(match channel {
            UpdateChannel::Stable => MACOS_STABLE_APPCAST_URL,
            UpdateChannel::Beta => MACOS_BETA_APPCAST_URL,
        })
    }
    #[cfg(target_os = "windows")]
    {
        Some(match channel {
            UpdateChannel::Stable => WINDOWS_STABLE_FEED_URL,
            UpdateChannel::Beta => WINDOWS_BETA_FEED_URL,
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = channel;
        None
    }
}

async fn fetch_and_compare_updates(
    channel: UpdateChannel,
    identity: &AppBundleIdentity,
    cancel: &Arc<AtomicBool>,
) -> Result<UpdaterState, String> {
    let Some(feed_url) = feed_url_for_host(channel) else {
        return Err(
            "No signed automatic update feed is configured for this OS; check GitHub Releases."
                .into(),
        );
    };
    validate_https_url(feed_url, ALLOWED_FEED_HOSTS, None)?;
    // Keep resolver alive across the full request lifetime.
    let resolver = TorSocksResolver::new(None);
    let client = resolver
        .build_http_client(
            false,
            Duration::from_secs(20),
            Some("regents-cloak-updater/1.0"),
            "Tor proxy is required and unavailable.",
            |e| e,
            |e| e,
        )
        .map_err(|e| format!("Could not initialize update HTTP client: {e}"))?;

    let mut current_url = feed_url.to_owned();
    let mut final_resp = None;
    for _ in 0..MAX_REDIRECTS {
        if cancel.load(Ordering::SeqCst) {
            return Err("Update check cancelled.".into());
        }
        let resp = client
            .get(&current_url)
            .send()
            .await
            .map_err(|e| format!("Could not fetch signed update feed: {e}"))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Blocked update feed redirect without Location header.".to_owned()
                })?;
            let resolved = resolve_redirect_url(&current_url, loc)?;
            validate_https_url(&resolved, ALLOWED_FEED_HOSTS, None)?;
            current_url = resolved;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("Update feed returned HTTP {status}."));
        }
        final_resp = Some(resp);
        break;
    }
    let mut resp =
        final_resp.ok_or_else(|| "Too many redirects fetching update feed.".to_owned())?;
    if resp
        .content_length()
        .is_some_and(|n| n > MAX_FEED_BYTES as u64)
    {
        return Err("Update feed exceeded 1 MiB safety limit.".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Interrupted reading update feed: {e}"))?
    {
        if cancel.load(Ordering::SeqCst) {
            return Err("Update check cancelled.".into());
        }
        if body.len().saturating_add(chunk.len()) > MAX_FEED_BYTES {
            return Err("Update feed exceeded 1 MiB safety limit.".into());
        }
        body.extend_from_slice(chunk.as_ref());
    }
    let text = String::from_utf8(body).map_err(|_| "Update feed is not valid UTF-8.".to_owned())?;
    let latest = if cfg!(target_os = "macos") {
        parse_appcast_xml(&text, channel)?
    } else {
        parse_tauri_update_json(&text, std::env::consts::OS, std::env::consts::ARCH)?
    };
    if is_newer_release(
        &identity.short_version,
        &identity.build_version,
        &latest.version,
        latest.build.as_deref(),
    ) {
        Ok(UpdaterState::UpdateAvailable(latest))
    } else {
        Ok(UpdaterState::UpToDate {
            installed: identity.display_version(),
            latest: latest.display_version(),
        })
    }
}

async fn download_and_verify_release(
    release: &UpdateRelease,
    data_dir: &Path,
    cancel: &Arc<AtomicBool>,
    tx: &smol::channel::Sender<DownloadEvent>,
    rt_bridge: &cloak_desktop_service::RuntimeBridge,
) -> Result<(PathBuf, String), String> {
    validate_https_url(
        &release.download_url,
        ALLOWED_DOWNLOAD_HOSTS,
        Some(RELEASE_DOWNLOAD_PREFIX),
    )?;
    if let Some(exp) = release.expected_bytes
        && (exp == 0 || exp > MAX_UPDATE_ARCHIVE_BYTES)
    {
        return Err("Update archive size is outside allowed safety limits.".into());
    }
    let updates_dir = data_dir.join("updates");
    reject_symlink_path(data_dir).map_err(|e| format!("Refused symlink data directory: {e}"))?;
    make_owner_only_dir(&updates_dir)
        .map_err(|e| format!("Could not create updates staging folder: {e}"))?;
    reject_symlink_path(&updates_dir)
        .map_err(|e| format!("Refused symlink updates staging folder: {e}"))?;

    let filename = safe_release_filename(&release.download_url)?;
    let part_path = updates_dir.join(format!("update-{}-{}.part", Uuid::new_v4(), filename));
    let final_path = updates_dir.join(&filename);
    reject_symlink_path(&part_path).map_err(|e| format!("Refused symlink temp path: {e}"))?;
    reject_symlink_path(&final_path).map_err(|e| format!("Refused symlink target path: {e}"))?;

    let resolver = TorSocksResolver::new(None);
    let client = resolver
        .build_http_client(
            false,
            Duration::from_secs(300),
            Some("regents-cloak-updater/1.0"),
            "Tor proxy is required and unavailable.",
            |e| e,
            |e| e,
        )
        .map_err(|e| format!("Could not initialize download client: {e}"))?;

    let mut current_url = release.download_url.clone();
    let mut final_resp = None;
    for _ in 0..MAX_REDIRECTS {
        if cancel.load(Ordering::SeqCst) {
            return Err("Update download cancelled.".into());
        }
        let resp = client
            .get(&current_url)
            .send()
            .await
            .map_err(|e| format!("Update download failed: {e}"))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Blocked download redirect without Location header.".to_owned())?;
            let resolved = resolve_redirect_url(&current_url, loc)?;
            validate_https_url(&resolved, ALLOWED_DOWNLOAD_HOSTS, None)?;
            current_url = resolved;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("Update server returned HTTP {status}."));
        }
        final_resp = Some(resp);
        break;
    }
    let mut resp = final_resp.ok_or_else(|| "Too many redirects downloading update.".to_owned())?;
    let expected_total = release
        .expected_bytes
        .or_else(|| resp.content_length())
        .unwrap_or(0);
    let size_limit = release
        .expected_bytes
        .map_or(MAX_UPDATE_ARCHIVE_BYTES, |n| {
            n.min(MAX_UPDATE_ARCHIVE_BYTES)
        });
    if resp.content_length().is_some_and(|n| n > size_limit) {
        return Err("Update archive exceeds pinned size cap.".into());
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&part_path)
        .map_err(|e| format!("Could not create temp update file: {e}"))?;
    let _ = set_owner_only_file_permissions(&part_path);
    let mut guard = TempFileGuard::new(part_path.clone());

    let mut written = 0u64;
    let mut last_reported = 0u64;
    let _ = tx.try_send(DownloadEvent::Progress {
        bytes_done: 0,
        total_bytes: expected_total,
    });
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Download stream interrupted: {e}"))?
    {
        if cancel.load(Ordering::SeqCst) {
            return Err("Update download cancelled.".into());
        }
        written = written.saturating_add(chunk.len() as u64);
        if written > size_limit {
            return Err("Update archive exceeded maximum allowed size — discarded.".into());
        }
        file.write_all(chunk.as_ref())
            .map_err(|e| format!("Failed writing staged update file: {e}"))?;
        if written.saturating_sub(last_reported) >= PROGRESS_STEP_BYTES {
            last_reported = written;
            let _ = tx.try_send(DownloadEvent::Progress {
                bytes_done: written,
                total_bytes: expected_total,
            });
        }
    }
    file.flush()
        .map_err(|e| format!("Failed flushing staged update file: {e}"))?;
    drop(file);
    let _ = tx.try_send(DownloadEvent::Progress {
        bytes_done: written,
        total_bytes: expected_total,
    });
    if let Some(exp) = release.expected_bytes
        && written != exp
    {
        return Err(format!(
            "Downloaded size mismatch (expected {}, got {}) — discarded.",
            format_bytes(exp),
            format_bytes(written)
        ));
    }
    let _ = tx.send(DownloadEvent::Verifying).await;

    let part_c = part_path.clone();
    let sig_kind = release.signature_kind;
    let sig_c = release.signature.clone();
    let expected_sha = release.sha256.clone();
    let expected_file = filename.clone();
    let expected_ver = release.version.clone();
    let expected_url = release.download_url.clone();
    let cancel_v = Arc::clone(cancel);
    let actual_sha = rt_bridge
        .handle()
        .spawn_blocking(move || -> Result<String, String> {
            let verify_inner = || -> Result<String, String> {
                if cancel_v.load(Ordering::SeqCst) {
                    return Err("Update verification cancelled.".into());
                }
                reject_symlink_path(&part_c)
                    .map_err(|e| format!("Refused symlink during verification: {e}"))?;
                let meta = fs::symlink_metadata(&part_c)
                    .map_err(|e| format!("Could not stat downloaded archive: {e}"))?;
                if !meta.is_file() {
                    return Err("Refused non-regular file during verification.".into());
                }
                let f = File::open(&part_c)
                    .map_err(|e| format!("Could not reopen downloaded archive: {e}"))?;
                if !f.metadata().is_ok_and(|m| m.is_file()) {
                    return Err("Refused non-regular file during verification.".into());
                }
                let Some(bytes) = read_capped(f, MAX_UPDATE_ARCHIVE_BYTES)
                    .map_err(|e| format!("Could not read downloaded archive: {e}"))?
                else {
                    return Err("Downloaded archive exceeded safety cap — discarded.".into());
                };
                if cancel_v.load(Ordering::SeqCst) {
                    return Err("Update verification cancelled.".into());
                }
                let digest = sha256_hex(&bytes).to_ascii_lowercase();
                if let Some(ref exp) = expected_sha {
                    let norm = exp.trim().to_ascii_lowercase();
                    if norm.len() != 64 || !norm.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err("Manifest published malformed SHA-256 — discarded.".into());
                    }
                    if !constant_time_eq(digest.as_bytes(), norm.as_bytes()) {
                        return Err(
                            "SHA-256 checksum mismatch — discarded unverified update.".into()
                        );
                    }
                }
                verify_release_signature_for_release(
                    sig_kind,
                    &sig_c,
                    &bytes,
                    &expected_file,
                    &expected_ver,
                    &expected_url,
                )?;
                Ok(digest)
            };
            let res = verify_inner();
            if res.is_err() || cancel_v.load(Ordering::SeqCst) {
                let _ = fs::remove_file(&part_c);
            }
            res
        })
        .await
        .map_err(|_| "Verification worker stopped unexpectedly.".to_owned())??;

    if cancel.load(Ordering::SeqCst) {
        return Err("Update cancelled before staging.".into());
    }
    reject_symlink_path(&final_path).map_err(|e| format!("Refused symlink target path: {e}"))?;
    // On Unix `fs::rename` replaces `final_path` atomically; only remove upfront on Windows.
    #[cfg(windows)]
    if fs::symlink_metadata(&final_path).is_ok() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path)
        .map_err(|e| format!("Could not finalize verified update file: {e}"))?;
    guard.disarm();
    let _ = set_owner_only_file_permissions(&final_path);
    Ok((final_path, actual_sha))
}

/// Verifies a release archive signature using `cloak_core::trust_bundle::verify_minisign_signature`.
pub fn verify_release_signature(
    kind: SignatureKind,
    signature_b64: &str,
    data: &[u8],
) -> Result<(), String> {
    if signature_b64.trim().is_empty() {
        return Err("Release entry is missing a cryptographic signature.".into());
    }
    match kind {
        SignatureKind::TauriMinisign => verify_minisign_signature_with_trusted_comment(
            PINNED_TAURI_UPDATER_PUBKEY,
            signature_b64,
            data,
        )
        .map(drop),
        SignatureKind::SparkleEd25519 => {
            verify_sparkle_ed25519_with_key(PINNED_MACOS_SPARKLE_PUBKEY, signature_b64, data)
        }
    }
}

fn verify_release_signature_for_release(
    kind: SignatureKind,
    signature_b64: &str,
    data: &[u8],
    expected_file: &str,
    expected_version: &str,
    download_url: &str,
) -> Result<(), String> {
    if signature_b64.trim().is_empty() {
        return Err("Release entry is missing a cryptographic signature.".into());
    }
    let clean_ver = expected_version.trim().trim_start_matches('v');
    if !clean_ver.is_empty()
        && !download_url.contains(clean_ver)
        && !expected_file.contains(clean_ver)
    {
        return Err("Release download URL does not match the declared version.".into());
    }
    match kind {
        SignatureKind::TauriMinisign => {
            let tc = verify_minisign_signature_with_trusted_comment(
                PINNED_TAURI_UPDATER_PUBKEY,
                signature_b64,
                data,
            )?;
            let mut saw_file = None;
            let mut saw_version = None;
            for tok in tc.split('\t') {
                if let Some(f) = tok.strip_prefix("file:") {
                    saw_file = Some(f.trim());
                } else if let Some(v) = tok.strip_prefix("version:") {
                    saw_version = Some(v.trim().trim_start_matches('v'));
                }
            }
            if saw_file != Some(expected_file) {
                return Err(
                    "Minisign trusted comment filename does not match release file.".into(),
                );
            }
            if let Some(v) = saw_version
                && !clean_ver.is_empty()
                && v != clean_ver
            {
                return Err("Minisign trusted comment version does not match release.".into());
            }
            Ok(())
        }
        SignatureKind::SparkleEd25519 => {
            verify_sparkle_ed25519_with_key(PINNED_MACOS_SPARKLE_PUBKEY, signature_b64, data)
        }
    }
}

/// Verifies a raw 64-byte Sparkle Ed25519 signature against a raw 32-byte Ed25519 public key
/// by framing both in pure-Ed25519 Minisign envelopes (`"Ed"`) and delegating to `trust_bundle`.
pub fn verify_sparkle_ed25519_with_key(
    pubkey_b64: &str,
    signature_b64: &str,
    data: &[u8],
) -> Result<(), String> {
    let pk_raw = b64_decode(pubkey_b64)?;
    if pk_raw.len() != 32 {
        return Err("Pinned Sparkle Ed25519 public key must be 32 bytes.".into());
    }
    let sig_raw = b64_decode(signature_b64)?;
    if sig_raw.len() != 64 {
        return Err("Sparkle Ed25519 signature must be 64 bytes.".into());
    }
    let mut wrapped_pk = [0u8; 42];
    wrapped_pk[..2].copy_from_slice(b"Ed");
    wrapped_pk[10..42].copy_from_slice(&pk_raw);
    let mut wrapped_sig = [0u8; 74];
    wrapped_sig[..2].copy_from_slice(b"Ed");
    wrapped_sig[10..74].copy_from_slice(&sig_raw);
    verify_minisign_signature(&b64_encode(&wrapped_pk), &b64_encode(&wrapped_sig), data)
}

/// Validates an `https://` URL against an exact lowercase host allowlist (and optional prefix).
pub fn validate_https_url(
    raw: &str,
    allowed_hosts: &[&str],
    required_prefix: Option<&str>,
) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || !trimmed.starts_with("https://")
    {
        return Err("Blocked non-HTTPS or malformed update URL.".into());
    }
    let rest = &trimmed["https://".len()..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err("Blocked update URL containing userinfo or empty host.".into());
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if authority.contains(':') && !authority.eq_ignore_ascii_case(&format!("{host}:443")) {
        return Err("Blocked update URL using a non-standard port.".into());
    }
    if !allowed_hosts.iter().any(|h| *h == host) {
        return Err(format!("Blocked untrusted update host '{host}'."));
    }
    let path_and_more = &rest[authority_end..];
    let path_only = path_and_more.split(['?', '#']).next().unwrap_or("");
    let lower_path = path_only.to_ascii_lowercase();
    if path_only.split('/').any(|seg| seg == "..")
        || lower_path.contains("%2e%2e")
        || lower_path.contains("%5c")
    {
        return Err("Blocked update URL containing parent path traversal.".into());
    }
    if let Some(prefix) = required_prefix
        && (!trimmed.starts_with(prefix)
            || path_and_more.contains(['?', '#'])
            || path_only.split('/').any(|seg| seg == ".")
            || lower_path.contains("%2e")
            || lower_path.contains("%2f"))
    {
        return Err("Blocked update download URL outside regents-ai/cloak releases.".into());
    }
    Ok(())
}

fn resolve_redirect_url(base: &str, location: &str) -> Result<String, String> {
    if location.starts_with("https://") || location.starts_with("http://") {
        return Ok(location.to_owned());
    }
    if location.starts_with("//") {
        return Ok(format!("https:{location}"));
    }
    if location.starts_with('/') {
        let rest = base
            .strip_prefix("https://")
            .ok_or_else(|| "Invalid redirect base URL.".to_owned())?;
        let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        return Ok(format!("https://{}{location}", &rest[..auth_end]));
    }
    Err("Blocked relative update redirect URL.".into())
}

fn safe_release_filename(url: &str) -> Result<String, String> {
    let without_q = url.split(['?', '#']).next().unwrap_or(url);
    let raw = without_q.rsplit('/').next().unwrap_or("");
    let ok = !raw.is_empty()
        && raw.len() <= 160
        && !raw.contains("..")
        && !raw.starts_with('.')
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !ok {
        return Err("Release URL contains an unsafe filename.".into());
    }
    Ok(raw.to_owned())
}

/// Parses a Sparkle 2 appcast XML document (no external entities) and returns the newest
/// full enclosure matching `channel`.
pub fn parse_appcast_xml(xml: &str, channel: UpdateChannel) -> Result<UpdateRelease, String> {
    let upper = xml.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err("Rejected appcast XML containing DOCTYPE or ENTITY declarations.".into());
    }
    let cleaned = sanitize_xml_comments_and_cdata(xml);
    let mut best: Option<UpdateRelease> = None;
    let mut rest = cleaned.as_str();
    while let Some(start) = rest.find("<item") {
        let after_tag = &rest[start + 5..];
        let Some(first_ch) = after_tag.chars().next() else {
            break;
        };
        if first_ch != '>' && !first_ch.is_ascii_whitespace() {
            rest = after_tag;
            continue;
        }
        let Some(open_end) = after_tag.find('>') else {
            break;
        };
        let body_start = &after_tag[open_end + 1..];
        let Some(close_idx) = body_start.find("</item>") else {
            break;
        };
        let item_raw = &body_start[..close_idx];
        rest = &body_start[close_idx + 7..];

        let item_no_deltas = strip_xml_block(item_raw, "sparkle:deltas");
        let item = strip_xml_block(&item_no_deltas, "description");
        let item_channel = xml_tag_text(&item, "sparkle:channel").unwrap_or_default();
        if channel == UpdateChannel::Stable && !item_channel.is_empty() {
            continue;
        }
        if !item_channel.is_empty() && !item_channel.eq_ignore_ascii_case("beta") {
            continue;
        }
        let Some(enc_tag) = find_opening_tag(&item, "enclosure") else {
            continue;
        };
        if let Some(os) = xml_attr(enc_tag, "sparkle:os")
            && !os.eq_ignore_ascii_case("macos")
        {
            continue;
        }
        let Some(download_url) = xml_attr(enc_tag, "url") else {
            continue;
        };
        let Some(signature) = xml_attr(enc_tag, "sparkle:edSignature") else {
            continue;
        };
        if validate_https_url(
            &download_url,
            ALLOWED_DOWNLOAD_HOSTS,
            Some(RELEASE_DOWNLOAD_PREFIX),
        )
        .is_err()
        {
            continue;
        }
        let build =
            xml_tag_text(&item, "sparkle:version").or_else(|| xml_attr(enc_tag, "sparkle:version"));
        let version = xml_tag_text(&item, "sparkle:shortVersionString")
            .or_else(|| xml_attr(enc_tag, "sparkle:shortVersionString"))
            .or_else(|| xml_tag_text(&item, "title"))
            .or_else(|| build.clone());
        let Some(version) = version else {
            continue;
        };
        let notes_url = xml_tag_text(&item, "sparkle:fullReleaseNotesLink")
            .or_else(|| xml_tag_text(&item, "link"))
            .filter(|u| validate_https_url(u, &["github.com", "regents.sh"], None).is_ok());
        let expected_bytes = xml_attr(enc_tag, "length").and_then(|s| s.parse::<u64>().ok());
        let candidate = UpdateRelease {
            version,
            build,
            notes_url,
            download_url,
            signature,
            sha256: None,
            expected_bytes,
            signature_kind: SignatureKind::SparkleEd25519,
        };
        let replace = match &best {
            None => true,
            Some(cur) => is_newer_release(
                &cur.version,
                cur.build.as_deref().unwrap_or(""),
                &candidate.version,
                candidate.build.as_deref(),
            ),
        };
        if replace {
            best = Some(candidate);
        }
    }
    best.ok_or_else(|| {
        format!(
            "No signed macOS release found in {} appcast.",
            channel.label()
        )
    })
}

#[derive(Deserialize)]
struct TauriManifest {
    version: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    signature: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    platforms: BTreeMap<String, TauriPlatformEntry>,
}

#[derive(Deserialize)]
struct TauriPlatformEntry {
    url: String,
    signature: String,
    #[serde(default)]
    sha256: Option<String>,
}

/// Parses a Tauri v2 updater JSON manifest (`beta-update.json` / `latest.json`).
pub fn parse_tauri_update_json(raw: &str, os: &str, arch: &str) -> Result<UpdateRelease, String> {
    let manifest: TauriManifest =
        serde_json::from_str(raw).map_err(|_| "Malformed JSON in update manifest.".to_owned())?;
    let keys: &[&str] = match (os, arch) {
        ("windows", "x86_64") => &[
            "windows-x86_64-nsis",
            "windows-x86_64-msi",
            "windows-x86_64",
        ],
        ("windows", "aarch64") => &[
            "windows-aarch64-nsis",
            "windows-aarch64-msi",
            "windows-aarch64",
        ],
        ("linux", "x86_64") => &["linux-x86_64-appimage", "linux-x86_64"],
        ("linux", "aarch64") => &["linux-aarch64-appimage", "linux-aarch64"],
        _ => &[],
    };
    let (download_url, signature, sha256) =
        if let Some(entry) = keys.iter().find_map(|k| manifest.platforms.get(*k)) {
            (
                entry.url.trim().to_owned(),
                entry.signature.trim().to_owned(),
                entry.sha256.clone(),
            )
        } else if manifest.platforms.is_empty()
            && let (Some(u), Some(s)) = (manifest.url, manifest.signature)
        {
            (u.trim().to_owned(), s.trim().to_owned(), manifest.sha256)
        } else {
            return Err(format!("No signed update artifact listed for {os}/{arch}."));
        };
    validate_https_url(
        &download_url,
        ALLOWED_DOWNLOAD_HOSTS,
        Some(RELEASE_DOWNLOAD_PREFIX),
    )?;
    if signature.is_empty() {
        return Err("Update manifest entry is missing a Minisign signature.".into());
    }
    let version = manifest.version.trim().to_owned();
    if version.is_empty() {
        return Err("Update manifest is missing a version string.".into());
    }
    Ok(UpdateRelease {
        version,
        build: None,
        notes_url: Some(RELEASES_PAGE_URL.into()),
        download_url,
        signature,
        sha256,
        expected_bytes: None,
        signature_kind: SignatureKind::TauriMinisign,
    })
}

/// Returns `true` when `(cand_ver, cand_build)` is strictly newer than `(cur_ver, cur_build)`.
pub fn is_newer_release(
    cur_ver: &str,
    cur_build: &str,
    cand_ver: &str,
    cand_build: Option<&str>,
) -> bool {
    let parse_ver = |raw: &str| -> ([u64; 3], Option<String>) {
        let trimmed = raw.trim().trim_start_matches('v');
        let main = trimmed.split('+').next().unwrap_or(trimmed);
        let (core, pre) = match main.split_once('-') {
            Some((c, p)) => (c, (!p.is_empty()).then(|| p.to_owned())),
            None => (main, None),
        };
        let mut nums = [0u64; 3];
        for (slot, part) in nums.iter_mut().zip(core.split('.')) {
            *slot = part.parse::<u64>().unwrap_or(0);
        }
        (nums, pre)
    };
    let (cur_n, cur_pre) = parse_ver(cur_ver);
    let (cand_n, cand_pre) = parse_ver(cand_ver);
    match cand_n.cmp(&cur_n) {
        CmpOrdering::Greater => return true,
        CmpOrdering::Less => return false,
        CmpOrdering::Equal => {}
    }
    match (&cur_pre, &cand_pre) {
        (Some(_), None) => return true,
        (None, Some(_)) => return false,
        (Some(a), Some(b)) if a != b => return compare_prerelease(b, a) == CmpOrdering::Greater,
        _ => {}
    }
    if let Some(cb) = cand_build.and_then(|s| s.trim().parse::<u64>().ok())
        && let Ok(cur_b) = cur_build.trim().parse::<u64>()
    {
        return cb > cur_b;
    }
    false
}

fn compare_prerelease(a: &str, b: &str) -> CmpOrdering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return CmpOrdering::Equal,
            (None, Some(_)) => return CmpOrdering::Less,
            (Some(_), None) => return CmpOrdering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => CmpOrdering::Less,
                    (Err(_), Ok(_)) => CmpOrdering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != CmpOrdering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn sanitize_xml_comments_and_cdata(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while !rest.is_empty() {
        let next_comment = rest.find("<!--");
        let next_cdata = rest.find("<![CDATA[");
        match (next_comment, next_cdata) {
            (Some(ci), Some(di)) if ci <= di => {
                out.push_str(&rest[..ci]);
                rest = match rest[ci + 4..].find("-->") {
                    Some(end) => &rest[ci + 4 + end + 3..],
                    None => "",
                };
            }
            (Some(ci), None) => {
                out.push_str(&rest[..ci]);
                rest = match rest[ci + 4..].find("-->") {
                    Some(end) => &rest[ci + 4 + end + 3..],
                    None => "",
                };
            }
            (_, Some(di)) => {
                out.push_str(&rest[..di]);
                let body = &rest[di + 9..];
                let (inner, after) = match body.find("]]>") {
                    Some(end) => (&body[..end], &body[end + 3..]),
                    None => (body, ""),
                };
                for ch in inner.chars() {
                    match ch {
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        _ => out.push(ch),
                    }
                }
                rest = after;
            }
            (None, None) => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

fn strip_xml_block(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(idx) = rest.find(&open) {
        out.push_str(&rest[..idx]);
        if let Some(end) = rest[idx..].find(&close) {
            rest = &rest[idx + end + close.len()..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn find_opening_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let needle = format!("<{tag}");
    let mut rest = xml;
    while let Some(idx) = rest.find(&needle) {
        let after = &rest[idx + needle.len()..];
        if after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace() || c == '>' || c == '/')
        {
            let mut quote: Option<u8> = None;
            for (pos, b) in after.bytes().enumerate() {
                match quote {
                    Some(q) if b == q => quote = None,
                    Some(_) => {}
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    None if b == b'>' => return Some(&rest[idx..idx + needle.len() + pos + 1]),
                    None => {}
                }
            }
            return None;
        }
        rest = after;
    }
    None
}

fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = find_opening_tag(xml, tag)?;
    if open.ends_with("/>") {
        return None;
    }
    let start = xml.find(open)? + open.len();
    let close = format!("</{tag}>");
    let end = xml[start..].find(&close)?;
    let mut inner = xml[start..start + end].trim();
    if let Some(stripped) = inner
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        inner = stripped.trim();
    }
    let decoded = decode_xml_entities(inner);
    (!decoded.is_empty()).then_some(decoded)
}

fn xml_attr(tag: &str, attr: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let needle = attr.as_bytes();
    let mut i = 1usize;
    while i + needle.len() < bytes.len() {
        if bytes[i - 1].is_ascii_whitespace() && &bytes[i..i + needle.len()] == needle {
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let quote = bytes[j];
                    let val_start = j + 1;
                    if let Some(rel_end) = bytes[val_start..].iter().position(|b| *b == quote) {
                        let raw = &tag[val_start..val_start + rel_end];
                        let decoded = decode_xml_entities(raw.trim());
                        return (!decoded.is_empty()).then_some(decoded);
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn decode_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn b64_encode(bytes: &[u8]) -> String {
    cloak_core::trust_bundle::encode_standard_base64(bytes)
}

fn b64_decode(raw: &str) -> Result<Vec<u8>, String> {
    cloak_core::trust_bundle::decode_standard_base64(raw)
        .map_err(|e| format!("Invalid base64 in release signature: {e}"))
}
