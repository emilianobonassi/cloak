//! System Settings tabs (7–10): Status & Proofs, Advanced, Developer, Feedback.

use super::schema::{
    RUNTIME_PACK_CATALOG, RuntimePackGroup, RuntimePackSpec, SettingsGlobal, SettingsInputField,
    effective_formal_spec_rows, profile_wire_str, receipt_schema_version_label,
};
use super::tabs_primary::settings_section;
use super::{
    BoolPrefRow, BtnStyle, InputSubmitSpec, enum_seg_btns, md_preview_row, row, seg_btns,
    settings_pane, text_note_row, virtual_two_line_row, wide_row,
};
use crate::router::from_core_profile;
use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;
use cloak_core::TorSocksResolver;
use cloak_core::app_platform::{DEFAULT_JOURNAL_MAX_BYTES, read_bounded_json};
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::locate_bundled_manifest;
use cloak_core::state::constant_time_eq;
#[cfg(unix)]
use cloak_core::storage::{default_runtime_dir, unix_socket_owned_by_self};
use cloak_core::storage::{
    make_owner_only_dir, reject_symlink_path, set_owner_only_file_permissions, spawn_managed_child,
};
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_core::trust_bundle::{formal_verification_catalog, sha256_file_hex};
use cloak_platform::chrome::{
    CommandWheelContext, DoorStatusKind, LocalModelTraySlot, RadialCommandWheelSnapshot,
    ShellCommand, TransientSurfaceKind, TrayPanelInput, TrayPanelModel, TripwireDecision,
    TripwirePrompt, WheelPlatform, WheelSector,
};
use cloak_platform::linux::{LinuxConfinementAdapter, LinuxKsniTrayModel};
use cloak_platform::macos::{
    MACOS_APP_INTENTS, MACOS_APPLESCRIPT_COMMANDS, MacOsConfinementAdapter,
};
use cloak_platform::migration::LegacySourcePlatform;
use cloak_platform::windows::WindowsConfinementAdapter;
use cloak_platform::{ConfinementAdapter, PlatformCapabilities};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, banner, btn_pair, col, format_bytes, format_usd_micros, human_plural,
    metrics_rows, middle_truncate, pick, quiet_value, row_wrap, section_heading_xs, section_sub,
    settings_group, window_mount_hook, wrap_bar,
};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use uuid::Uuid;

const MAX_PACK_ARCHIVE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_PACK_SCAN_ENTRIES: usize = 4096;
const MAX_TAR_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, Deserialize)]
struct RuntimeManifestDoc {
    #[serde(default)]
    pins: Vec<RuntimeManifestPin>,
    #[serde(default, alias = "runtimePacks")]
    runtime_packs: Vec<RuntimeManifestPack>,
}

#[derive(Debug, Clone, Deserialize)]
struct RuntimeManifestPin {
    part: String,
    path: String,
    sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RuntimeManifestPack {
    id: String,
    #[serde(default, alias = "archiveUrl")]
    archive_url: String,
    #[serde(default, alias = "archiveSize")]
    archive_size: u64,
    #[serde(default, alias = "archiveSha256")]
    archive_sha256: String,
    #[serde(default)]
    parts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RuntimePackStatus {
    NotInstalled,
    InstalledUnverified {
        bytes_on_disk: u64,
    },
    InstalledVerified {
        bytes_on_disk: u64,
        sha_prefix: String,
    },
    InstalledNeedsReinstall {
        bytes_on_disk: u64,
        reason: String,
    },
    Checking,
    Downloading {
        bytes_done: u64,
        total_bytes: u64,
        via_tor: bool,
    },
    Error(String),
}

impl RuntimePackStatus {
    fn is_busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. })
    }

    fn status_label(&self) -> String {
        match self {
            Self::NotInstalled => "Not Installed".into(),
            Self::InstalledUnverified { bytes_on_disk } => {
                format!("Installed (Unverified · {})", format_bytes(*bytes_on_disk))
            }
            Self::InstalledVerified {
                bytes_on_disk,
                sha_prefix,
            } => format!(
                "Installed (Verified {}… · {})",
                sha_prefix,
                format_bytes(*bytes_on_disk)
            ),
            Self::InstalledNeedsReinstall { bytes_on_disk, .. } => {
                format!("Needs Reinstall ({})", format_bytes(*bytes_on_disk))
            }
            Self::Checking => "Checking…".into(),
            Self::Downloading {
                bytes_done,
                total_bytes,
                via_tor,
            } => {
                let via = if *via_tor { " over Tor" } else { "" };
                if *total_bytes > 0 {
                    let pct = ((*bytes_done as u128 * 100) / (*total_bytes as u128)).min(100);
                    format!("Downloading… {pct}%{via}")
                } else {
                    format!("Downloading… {}{via}", format_bytes(*bytes_done))
                }
            }
            Self::Error(_) => "Error".into(),
        }
    }
}

struct ActivePackJob {
    pack_gen: u64,
    is_network_download: bool,
    requires_tor: bool,
    via_tor: bool,
    cancel: Arc<AtomicBool>,
    abort: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for ActivePackJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(abort) = self.abort.take() {
            abort();
        }
    }
}

struct WindowRuntimePacksState {
    policy_gen: u64,
    next_pack_gen: u64,
    last_profile: SecurityProfile,
    last_offline: bool,
    last_tor_available: bool,
    last_locked: bool,
    scanned_dir: Option<PathBuf>,
    statuses: BTreeMap<&'static str, RuntimePackStatus>,
    active_jobs: BTreeMap<&'static str, ActivePackJob>,
    bound_window_id: Option<WindowId>,
    _close_sub: Option<Subscription>,
    _session_sub: Option<Subscription>,
}

impl Default for WindowRuntimePacksState {
    fn default() -> Self {
        Self {
            policy_gen: 1,
            next_pack_gen: 1,
            last_profile: SecurityProfile::LocalOnly,
            last_offline: true,
            last_tor_available: false,
            last_locked: false,
            scanned_dir: None,
            statuses: BTreeMap::new(),
            active_jobs: BTreeMap::new(),
            bound_window_id: None,
            _close_sub: None,
            _session_sub: None,
        }
    }
}

#[derive(Default)]
struct RuntimePacksGlobal {
    windows: BTreeMap<String, WindowRuntimePacksState>,
}

impl Global for RuntimePacksGlobal {}

impl RuntimePacksGlobal {
    fn sync_and_snapshot(
        window_id: &str,
        data_dir: &Path,
        profile: SecurityProfile,
        offline: bool,
        tor_available: bool,
        locked: bool,
        cx: &mut App,
    ) -> (BTreeMap<&'static str, RuntimePackStatus>, bool) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.update_global::<Self, (BTreeMap<&'static str, RuntimePackStatus>, bool)>(|g, _| {
            let st = g.windows.entry(window_id.to_owned()).or_default();
            let dir_changed = st.scanned_dir.as_deref() != Some(data_dir);
            let mut cancelled_any = false;
            if dir_changed {
                if !st.active_jobs.is_empty() {
                    cancelled_any = true;
                }
                st.policy_gen = st.policy_gen.saturating_add(1);
                st.active_jobs.clear();
                st.statuses = scan_all_runtime_packs_readonly(data_dir);
                st.scanned_dir = Some(data_dir.to_path_buf());
            }
            let net_blocked = offline || profile == SecurityProfile::LocalOnly;
            let tor_dropped = st.last_tor_available && !tor_available;
            let to_cancel: Vec<&'static str> = st
                .active_jobs
                .iter()
                .filter(|(_, job)| {
                    if locked {
                        return true;
                    }
                    if !job.is_network_download {
                        return false;
                    }
                    net_blocked
                        || (profile == SecurityProfile::AnonCloud
                            && (!tor_available || !job.via_tor))
                        || (job.requires_tor && !tor_available)
                        || (tor_dropped && job.via_tor)
                })
                .map(|(&id, _)| id)
                .collect();
            if !to_cancel.is_empty() {
                cancelled_any = true;
                st.policy_gen = st.policy_gen.saturating_add(1);
                let fresh = scan_all_runtime_packs_readonly(data_dir);
                for id in to_cancel {
                    st.active_jobs.remove(id);
                    st.statuses.insert(
                        id,
                        fresh
                            .get(id)
                            .cloned()
                            .unwrap_or(RuntimePackStatus::NotInstalled),
                    );
                }
            }
            st.last_profile = profile;
            st.last_offline = offline;
            st.last_tor_available = tor_available;
            st.last_locked = locked;
            (st.statuses.clone(), cancelled_any)
        })
    }

    fn bind_window_lifecycle(
        window_id: &str,
        session_entity: &Entity<AppSession>,
        window: &mut Window,
        cx: &mut Context<WorkspaceWindow>,
    ) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        let live_win_id = window.window_handle().window_id();
        let needs_bind = cx
            .global::<Self>()
            .windows
            .get(window_id)
            .is_none_or(|st| st.bound_window_id != Some(live_win_id));
        if !needs_bind {
            return;
        }
        let wid = window_id.to_owned();
        let close_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id == live_win_id && cx.has_global::<Self>() {
                cx.update_global::<Self, _>(|g, _| {
                    if let Some(st) = g.windows.get(&wid)
                        && st.bound_window_id == Some(closed_id)
                    {
                        g.windows.remove(&wid);
                    }
                });
            }
        });
        let session_sub = cx.observe(session_entity, |this, s, cx| {
            let sess = s.read(cx).clone();
            let data_dir = this.service.data_dir();
            let (_, cancelled) = Self::sync_and_snapshot(
                &this.window_id,
                &data_dir,
                sess.security_profile,
                sess.offline_session_enforced,
                sess.tor_available,
                sess.locked,
                cx,
            );
            if cancelled {
                cx.notify();
            }
        });
        cx.update_global::<Self, _>(|g, _| {
            let st = g.windows.entry(window_id.to_owned()).or_default();
            st.bound_window_id = Some(live_win_id);
            st._close_sub = Some(close_sub);
            st._session_sub = Some(session_sub);
        });
    }

    fn rescan_idle_packs(window_id: &str, data_dir: &Path, cx: &mut App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        let fresh = scan_all_runtime_packs_readonly(data_dir);
        cx.update_global::<Self, _>(|g, _| {
            let st = g.windows.entry(window_id.to_owned()).or_default();
            st.scanned_dir = Some(data_dir.to_path_buf());
            for (id, disk_st) in fresh {
                if !st.active_jobs.contains_key(id) {
                    st.statuses.insert(id, disk_st);
                }
            }
        });
    }

    fn cancel_pack(window_id: &str, data_dir: &Path, pack_id: &'static str, cx: &mut App) {
        if !cx.has_global::<Self>() {
            return;
        }
        cx.update_global::<Self, _>(|g, _| {
            if let Some(st) = g.windows.get_mut(window_id) {
                st.active_jobs.remove(pack_id);
                let disk = inspect_single_pack_readonly(data_dir, pack_id);
                st.statuses.insert(pack_id, disk);
            }
        });
    }

    fn is_job_current(
        window_id: &str,
        pack_id: &'static str,
        policy_gen: u64,
        pack_gen: u64,
        cx: &App,
    ) -> bool {
        cx.try_global::<Self>()
            .and_then(|g| g.windows.get(window_id))
            .is_some_and(|st| {
                st.policy_gen == policy_gen
                    && st
                        .active_jobs
                        .get(pack_id)
                        .is_some_and(|job| job.pack_gen == pack_gen)
            })
    }
}

#[derive(Debug, Clone)]
enum PackWorkerEvent {
    Progress {
        bytes_done: u64,
        total_bytes: u64,
        via_tor: bool,
    },
    Finished {
        status: RuntimePackStatus,
        notice: String,
    },
}

fn is_directory_pack(id: &str) -> bool {
    matches!(
        id,
        "orbio_incognito"
            | "anon_funds_ppv2"
            | "anon_funds_zcash"
            | "anon_funds_aztec"
            | "anon_funds_zama"
            | "mlx_serve"
    )
}

#[cfg(unix)]
fn part_install_permissions(part: &str) -> u32 {
    match part {
        "worker" | "vmlx_worker" | "nano_worker" | "nano_engine" | "ppv2_node" | "orbio_node"
        | "zcash_wallet" | "aztec_helper" | "aztec_prover" | "mlx_serve_bin" | "agent_worker"
        | "tor" | "near" | "sender" | "zama_node" => 0o755,
        _ => 0o644,
    }
}

fn default_pack_parts(id: &str) -> &'static [(&'static str, &'static str)] {
    match id {
        "vmlx" => &[
            ("vmlx_worker", "worker/cloak-worker-vmlx"),
            (
                "vmlx_metallib",
                "worker/mlx-swift_Cmlx.bundle/Contents/Resources/default.metallib",
            ),
        ],
        "linux_vm" => &[("kernel", "guest/Image"), ("initrd", "guest/initrd.gz")],
        "orbio_incognito" => &[
            ("orbio_node", "orbio_incognito/node"),
            ("orbio_worker", "orbio_incognito/worker/src/worker.mjs"),
        ],
        "anon_funds_ppv2" => &[
            ("ppv2_node", "anon_funds_ppv2/node"),
            ("ppv2_worker", "anon_funds_ppv2/worker/src/worker.mjs"),
        ],
        "anon_funds_zcash" => &[("zcash_wallet", "anon_funds_zcash/cloak-zcash-wallet")],
        "anon_funds_aztec" => &[
            ("aztec_helper", "anon_funds_aztec/cloak-aztec-helper"),
            ("aztec_prover", "anon_funds_aztec/bb"),
            ("aztec_crs", "anon_funds_aztec/crs/bn254_g1_compressed.dat"),
        ],
        _ => &[],
    }
}

fn is_valid_sha256_hex(raw: &str) -> bool {
    let t = raw.trim();
    t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_safe_rel_path(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.trim().is_empty()
        && !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Loads the signed bundled `manifest.json` read-only. In release builds, a writable
/// `data_dir/manifest.json` is never trusted over the signed bundle; debug builds permit a
/// local `data_dir/manifest.json` fallback only when no bundled manifest exists.
fn load_runtime_manifest_readonly(data_dir: &Path) -> Option<(PathBuf, RuntimeManifestDoc)> {
    let bundled = locate_bundled_manifest(std::env::current_exe().ok().as_deref());
    let mut candidates = Vec::with_capacity(2);
    if let Some(p) = bundled {
        candidates.push(p);
    }
    #[cfg(debug_assertions)]
    candidates.push(data_dir.join("manifest.json"));
    #[cfg(not(debug_assertions))]
    let _ = data_dir;
    for path in candidates {
        if let Ok(Some(doc)) =
            read_bounded_json::<RuntimeManifestDoc>(&path, DEFAULT_JOURNAL_MAX_BYTES)
        {
            return Some((path, doc));
        }
    }
    None
}

fn safe_regular_file_size(path: &Path) -> Option<u64> {
    reject_symlink_path(path).ok()?;
    let meta = fs::symlink_metadata(path).ok()?;
    meta.file_type().is_file().then_some(meta.len())
}

fn directory_regular_bytes(root: &Path) -> u64 {
    if reject_symlink_path(root).is_err() || !root.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_PACK_SCAN_ENTRIES {
                return total;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.file_type().is_dir() {
                stack.push(path);
            } else if meta.file_type().is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn installed_part_path(data_dir: &Path, pack_id: &str, rel_path: &str) -> PathBuf {
    if is_directory_pack(pack_id) {
        data_dir.join("runtime-packs").join(rel_path)
    } else {
        data_dir.join("runtimes").join(rel_path)
    }
}

fn resolve_pack_part_specs(
    pack_id: &str,
    manifest: Option<&RuntimeManifestDoc>,
) -> Vec<(String, String, Option<String>)> {
    if let Some(doc) = manifest {
        let part_names: Vec<String> = doc
            .runtime_packs
            .iter()
            .find(|p| p.id == pack_id)
            .map(|p| p.parts.clone())
            .filter(|parts| !parts.is_empty())
            .unwrap_or_else(|| {
                default_pack_parts(pack_id)
                    .iter()
                    .map(|(name, _)| (*name).to_owned())
                    .collect()
            });
        let pinned: Vec<(String, String, Option<String>)> = part_names
            .iter()
            .filter_map(|part_name| {
                doc.pins
                    .iter()
                    .find(|pin| pin.part == *part_name && is_safe_rel_path(&pin.path))
                    .map(|pin| {
                        let sha = is_valid_sha256_hex(&pin.sha256)
                            .then(|| pin.sha256.trim().to_ascii_lowercase());
                        (pin.part.clone(), pin.path.clone(), sha)
                    })
            })
            .collect();
        if !pinned.is_empty() && pinned.len() == part_names.len() {
            return pinned;
        }
    }
    default_pack_parts(pack_id)
        .iter()
        .map(|(part, rel)| ((*part).to_owned(), (*rel).to_owned(), None))
        .collect()
}

fn locate_existing_part_file(
    data_dir: &Path,
    bundle_dir: Option<&Path>,
    pack_id: &str,
    rel_path: &str,
) -> Option<(PathBuf, u64)> {
    if !is_safe_rel_path(rel_path) {
        return None;
    }
    if let Some(bdir) = bundle_dir {
        let bundled = bdir.join(rel_path);
        if let Some(sz) = safe_regular_file_size(&bundled) {
            return Some((bundled, sz));
        }
    }
    let installed = installed_part_path(data_dir, pack_id, rel_path);
    safe_regular_file_size(&installed).map(|sz| (installed, sz))
}

fn inspect_single_pack_readonly(data_dir: &Path, pack_id: &str) -> RuntimePackStatus {
    let manifest_pair = load_runtime_manifest_readonly(data_dir);
    let bundle_dir = manifest_pair
        .as_ref()
        .and_then(|(p, _)| p.parent())
        .filter(|d| *d != data_dir);
    let parts = resolve_pack_part_specs(pack_id, manifest_pair.as_ref().map(|(_, m)| m));
    if parts.is_empty() {
        return RuntimePackStatus::NotInstalled;
    }
    let mut part_bytes = 0u64;
    for (_, rel, _) in &parts {
        let Some((_, sz)) = locate_existing_part_file(data_dir, bundle_dir, pack_id, rel) else {
            return RuntimePackStatus::NotInstalled;
        };
        part_bytes = part_bytes.saturating_add(sz);
    }
    let dir_bytes = if is_directory_pack(pack_id) {
        directory_regular_bytes(&data_dir.join("runtime-packs").join(pack_id))
    } else {
        0
    };
    RuntimePackStatus::InstalledUnverified {
        bytes_on_disk: part_bytes.max(dir_bytes),
    }
}

fn scan_all_runtime_packs_readonly(data_dir: &Path) -> BTreeMap<&'static str, RuntimePackStatus> {
    RUNTIME_PACK_CATALOG
        .iter()
        .map(|spec| (spec.id, inspect_single_pack_readonly(data_dir, spec.id)))
        .collect()
}

fn pack_err(msg: impl Into<String>) -> (RuntimePackStatus, String) {
    let msg = msg.into();
    (RuntimePackStatus::Error(msg.clone()), msg)
}

#[cfg(unix)]
fn is_valid_owned_unix_socket(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    unix_socket_owned_by_self(path)
        && fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

fn live_tor_socks_proxy(data_dir: &Path) -> Option<String> {
    if let Ok(raw) = std::env::var("CLOAK_TOR_SOCKS_PORT")
        && let Ok(port) = raw.trim().parse::<u16>()
        && port > 0
    {
        return Some(format!("socks5h://127.0.0.1:{port}"));
    }
    if let Ok(raw) = std::env::var("CLOAK_TOR_SOCKS_UNIX") {
        let trimmed = raw.trim();
        let sock = Path::new(trimmed);
        #[cfg(unix)]
        if !trimmed.is_empty() && is_valid_owned_unix_socket(sock) {
            return Some(trimmed.to_owned());
        }
        #[cfg(not(unix))]
        if !trimmed.is_empty() && sock.exists() {
            return Some(trimmed.to_owned());
        }
    }
    #[cfg(unix)]
    {
        for sock in [
            default_tor_unix_socket_path(&data_dir.join("run")),
            default_tor_unix_socket_path(data_dir),
            default_tor_unix_socket_path(&default_runtime_dir()),
        ] {
            if is_valid_owned_unix_socket(&sock)
                && let Some(s) = sock.to_str()
            {
                return Some(s.to_owned());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = data_dir;
    None
}

struct TempPathGuard {
    path: PathBuf,
    is_dir: bool,
}

impl TempPathGuard {
    fn file(path: PathBuf) -> Self {
        Self {
            path,
            is_dir: false,
        }
    }
    fn dir(path: PathBuf) -> Self {
        Self { path, is_dir: true }
    }
}

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        if self.is_dir {
            let _ = fs::remove_dir_all(&self.path);
        } else {
            let _ = fs::remove_file(&self.path);
        }
    }
}

async fn run_blocking_io<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = smol::channel::bounded::<T>(1);
    std::thread::Builder::new()
        .name("cloak-pack-io".into())
        .spawn(move || {
            let out = f();
            let _ = tx.send_blocking(out);
        })
        .map_err(|e| format!("Could not start background pack worker: {e}"))?;
    rx.recv()
        .await
        .map_err(|_| "Background pack worker stopped unexpectedly.".to_string())
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    mut reader: R,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = reader
            .by_ref()
            .take(MAX_TAR_OUTPUT_BYTES)
            .read_to_end(&mut buf);
        let mut drain = [0u8; 512];
        while matches!(reader.read(&mut drain), Ok(n) if n > 0) {}
        buf
    })
}

fn run_tar_checked(args: &[&OsStr], cancel: &Arc<AtomicBool>) -> Result<String, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    let mut cmd = Command::new("tar");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = spawn_managed_child(cmd).map_err(|e| format!("tar launch failed: {e}"))?;
    let stdout_handle = child.stdout.take().map(spawn_bounded_reader);
    let stderr_handle = child.stderr.take().map(spawn_bounded_reader);
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle {
                let _ = h.join();
            }
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            return Err("cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("tar wait failed: {e}"));
            }
        }
    };
    let out_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let err_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let err_msg = String::from_utf8_lossy(&err_bytes).trim().to_owned();
        return Err(if err_msg.is_empty() {
            format!("tar exited with status {status}")
        } else {
            format!("tar failed: {err_msg}")
        });
    }
    Ok(String::from_utf8_lossy(&out_bytes).into_owned())
}

fn validate_tar_archive_before_extract(
    part_path: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let listing = run_tar_checked(&[OsStr::new("-tvzf"), part_path.as_os_str()], cancel)?;
    for line in listing.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !matches!(trimmed.as_bytes().first(), Some(b'-' | b'd')) {
            return Err(format!(
                "Archive contains disallowed non-regular entry: {}",
                middle_truncate(trimmed, 72)
            ));
        }
    }
    let paths = run_tar_checked(&[OsStr::new("-tzf"), part_path.as_os_str()], cancel)?;
    for raw in paths.lines() {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        let has_drive = entry
            .split(['/', '\\'])
            .next()
            .is_some_and(|first| first.contains(':'));
        let has_parent = entry.split(['/', '\\']).any(|seg| seg == "..");
        if entry.starts_with('/') || entry.starts_with('\\') || has_drive || has_parent {
            return Err(format!(
                "Archive contains unsafe path entry: {}",
                middle_truncate(entry, 72)
            ));
        }
    }
    Ok(())
}

fn reject_any_symlink_in_tree(root: &Path) -> std::io::Result<()> {
    reject_symlink_path(root)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.to_string()))?;
    let mut visited = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            visited += 1;
            if visited > MAX_PACK_SCAN_ENTRIES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "extracted pack exceeded file entry safety limit",
                ));
            }
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "extracted archive contained a symlink",
                ));
            }
            if meta.file_type().is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

fn sibling_backup_path(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pack-item");
    let backup_name = format!(".{name}.backup-{}", Uuid::new_v4().simple());
    dest.parent()
        .map(|p| p.join(&backup_name))
        .unwrap_or_else(|| PathBuf::from(backup_name))
}

fn install_verified_staging_files(
    data_dir: &Path,
    staging_dir: &Path,
    pack_id: &str,
    required_pins: &[RuntimeManifestPin],
) -> std::io::Result<()> {
    reject_any_symlink_in_tree(staging_dir)?;
    if is_directory_pack(pack_id) {
        let src = staging_dir.join(pack_id);
        if !src.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("extracted directory '{pack_id}' missing from archive"),
            ));
        }
        let root = data_dir.join("runtime-packs");
        make_owner_only_dir(&root)?;
        let dest = root.join(pack_id);
        reject_symlink_path(&dest).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.to_string())
        })?;
        let backup = if dest.exists() {
            let bk = sibling_backup_path(&dest);
            fs::rename(&dest, &bk)?;
            Some(bk)
        } else {
            None
        };
        if let Err(err) = fs::rename(&src, &dest) {
            if let Some(ref bk) = backup {
                let _ = fs::rename(bk, &dest);
            }
            return Err(err);
        }
        if let Some(bk) = backup {
            let _ = fs::remove_dir_all(bk);
        }
        return Ok(());
    }

    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(required_pins.len());
    for pin in required_pins {
        let src = staging_dir.join(&pin.path);
        if !src.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("extracted file '{}' missing from archive", pin.path),
            ));
        }
        let dest = data_dir.join("runtimes").join(&pin.path);
        reject_symlink_path(&dest).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.to_string())
        })?;
        pairs.push((src, dest));
    }

    let mut swapped: Vec<(PathBuf, Option<PathBuf>)> = Vec::with_capacity(pairs.len());
    for (src, dest) in pairs {
        if let Some(parent) = dest.parent()
            && let Err(err) = make_owner_only_dir(parent)
        {
            rollback_file_swaps(&swapped);
            return Err(err);
        }
        let backup = if dest.exists() {
            let bk = sibling_backup_path(&dest);
            if let Err(err) = fs::rename(&dest, &bk) {
                rollback_file_swaps(&swapped);
                return Err(err);
            }
            Some(bk)
        } else {
            None
        };
        if let Err(err) = fs::rename(&src, &dest) {
            if let Some(ref bk) = backup {
                let _ = fs::rename(bk, &dest);
            }
            rollback_file_swaps(&swapped);
            return Err(err);
        }
        swapped.push((dest, backup));
    }
    for (_, backup) in swapped {
        if let Some(bk) = backup {
            let _ = fs::remove_file(bk);
        }
    }
    Ok(())
}

fn rollback_file_swaps(swapped: &[(PathBuf, Option<PathBuf>)]) {
    for (dest, backup) in swapped.iter().rev() {
        let _ = fs::remove_file(dest);
        if let Some(bk) = backup {
            let _ = fs::rename(bk, dest);
        }
    }
}

fn is_non_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| is_non_public_ip(std::net::IpAddr::V4(v4)))
        }
    }
}

fn validate_pack_https_url(raw: &str, title: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return Err(format!(
            "Refused download URL for '{title}': invalid control or whitespace characters."
        ));
    }
    let Some(after_scheme) = trimmed.strip_prefix("https://") else {
        return Err(format!("Refused non-HTTPS download URL for '{title}'."));
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(format!(
            "Refused download URL for '{title}': missing host or embedded credentials."
        ));
    }
    let (host_raw, port_opt) = if let Some(rest) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = rest.split_once(']') else {
            return Err(format!(
                "Refused download URL for '{title}': malformed IPv6 host."
            ));
        };
        let port = match tail {
            "" => None,
            t => match t.strip_prefix(':') {
                Some(p) => Some(p),
                None => {
                    return Err(format!(
                        "Refused download URL for '{title}': malformed IPv6 authority."
                    ));
                }
            },
        };
        (ipv6, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };
    if let Some(port) = port_opt
        && (port.is_empty() || port.parse::<u16>().ok().is_none_or(|n| n == 0))
    {
        return Err(format!("Refused download URL for '{title}': invalid port."));
    }
    let host_low = host_raw.trim_end_matches('.').to_ascii_lowercase();
    if host_low.is_empty()
        || host_low == "localhost"
        || host_low.ends_with(".localhost")
        || host_low.ends_with(".local")
        || host_low.ends_with(".internal")
    {
        return Err(format!(
            "Refused internal or loopback HTTPS host for '{title}'."
        ));
    }
    if let Ok(ip) = host_low.parse::<std::net::IpAddr>()
        && is_non_public_ip(ip)
    {
        return Err(format!(
            "Refused non-public IP download host for '{title}'."
        ));
    }
    Ok(())
}

struct PackInstallRequest {
    pack: RuntimePackSpec,
    data_dir: PathBuf,
    profile: SecurityProfile,
    offline: bool,
    tor_available: bool,
    force_reinstall: bool,
}

async fn run_pack_verify_or_install(
    req: PackInstallRequest,
    cancel: Arc<AtomicBool>,
    tx: smol::channel::Sender<PackWorkerEvent>,
) -> (RuntimePackStatus, String) {
    let PackInstallRequest {
        pack,
        data_dir,
        profile,
        offline,
        tor_available,
        force_reinstall,
    } = req;
    let manifest_pair = load_runtime_manifest_readonly(&data_dir);
    let bundle_dir = manifest_pair
        .as_ref()
        .and_then(|(p, _)| p.parent().map(Path::to_path_buf))
        .filter(|d| d != &data_dir);
    let manifest = manifest_pair.as_ref().map(|(_, m)| m);
    let parts = resolve_pack_part_specs(pack.id, manifest);

    // Phase 1: If files are already present on disk and user did not request reinstall,
    // verify SHA-256 locally off the Tokio worker pool (zero network egress).
    if !force_reinstall {
        let mut local_files: Vec<(PathBuf, u64, Option<String>)> = Vec::new();
        let mut all_present = !parts.is_empty();
        for (_, rel, expected_sha) in &parts {
            if let Some((path, sz)) =
                locate_existing_part_file(&data_dir, bundle_dir.as_deref(), pack.id, rel)
            {
                local_files.push((path, sz, expected_sha.clone()));
            } else {
                all_present = false;
                break;
            }
        }
        if all_present {
            let dir_bytes = if is_directory_pack(pack.id) {
                directory_regular_bytes(&data_dir.join("runtime-packs").join(pack.id))
            } else {
                0
            };
            let total_bytes = local_files
                .iter()
                .map(|(_, sz, _)| *sz)
                .sum::<u64>()
                .max(dir_bytes);
            if local_files.iter().all(|(_, _, sha)| sha.is_some()) {
                let cancel_h = Arc::clone(&cancel);
                let title = pack.title;
                let res = run_blocking_io(move || {
                    let mut first_prefix = String::new();
                    for (path, _, expected) in &local_files {
                        if cancel_h.load(Ordering::SeqCst) {
                            return (
                                RuntimePackStatus::InstalledUnverified {
                                    bytes_on_disk: total_bytes,
                                },
                                format!("Cancelled verification for '{title}'."),
                            );
                        }
                        let expected = expected.as_deref().unwrap_or("");
                        if reject_symlink_path(path).is_err() {
                            let reason =
                                format!("Refused symlink while verifying '{title}' on disk.");
                            return (
                                RuntimePackStatus::InstalledNeedsReinstall {
                                    bytes_on_disk: total_bytes,
                                    reason: reason.clone(),
                                },
                                reason,
                            );
                        }
                        let actual = match sha256_file_hex(path) {
                            Ok(h) => h.to_ascii_lowercase(),
                            Err(e) => {
                                let reason = format!(
                                    "Could not read '{title}' for SHA-256 check: {e}"
                                );
                                return (
                                    RuntimePackStatus::InstalledNeedsReinstall {
                                        bytes_on_disk: total_bytes,
                                        reason: reason.clone(),
                                    },
                                    reason,
                                );
                            }
                        };
                        if !constant_time_eq(actual.as_bytes(), expected.as_bytes()) {
                            let reason = format!(
                                "SHA-256 mismatch on installed files for '{title}'. Click Reinstall for a signed release."
                            );
                            return (
                                RuntimePackStatus::InstalledNeedsReinstall {
                                    bytes_on_disk: total_bytes,
                                    reason: reason.clone(),
                                },
                                reason,
                            );
                        }
                        if first_prefix.is_empty() {
                            first_prefix = actual.chars().take(10).collect();
                        }
                    }
                    (
                        RuntimePackStatus::InstalledVerified {
                            bytes_on_disk: total_bytes,
                            sha_prefix: first_prefix.clone(),
                        },
                        format!(
                            "Verified '{title}' on disk ({} · sha256:{first_prefix}… matches pinned manifest).",
                            format_bytes(total_bytes)
                        ),
                    )
                })
                .await;
                return match res {
                    Ok(out) => out,
                    Err(e) => pack_err(e),
                };
            }
            return (
                RuntimePackStatus::InstalledUnverified {
                    bytes_on_disk: total_bytes,
                },
                format!(
                    "Found '{}' on disk ({}), but no pinned manifest SHA-256 digests are configured in this build.",
                    pack.title,
                    format_bytes(total_bytes)
                ),
            );
        }
    }

    // Phase 2: Pack is missing or user requested Reinstall — enforce offline / LocalOnly / Tor
    // policy before ANY network egress.
    if offline {
        return pack_err(format!(
            "Offline Session is active — blocked download for '{}' (zero network traffic).",
            pack.title
        ));
    }
    if profile == SecurityProfile::LocalOnly {
        return pack_err(format!(
            "Local only mode blocks downloading '{}'. Switch to Cloud allowed to install.",
            pack.title
        ));
    }
    let must_use_tor = pack.requires_tor || profile == SecurityProfile::AnonCloud;
    let tor_proxy = live_tor_socks_proxy(&data_dir);
    if must_use_tor && (!tor_available || tor_proxy.is_none()) {
        return pack_err(format!(
            "Start Tor before installing '{}'. Clearnet fallback is blocked for Private Money and Anonymous Cloud packs.",
            pack.title
        ));
    }

    let Some(doc) = manifest else {
        return pack_err(format!(
            "No signed runtime manifest (`manifest.json`) is configured in this build to download '{}'.",
            pack.title
        ));
    };
    let Some(mpack) = doc.runtime_packs.iter().find(|p| p.id == pack.id) else {
        return pack_err(format!(
            "Release archive URL and pinned SHA-256 digest for '{}' are not configured in this build's manifest yet.",
            pack.title
        ));
    };
    let archive_url = mpack.archive_url.trim();
    let expected_archive_sha = mpack.archive_sha256.trim().to_ascii_lowercase();
    if let Err(err) = validate_pack_https_url(archive_url, pack.title) {
        return pack_err(err);
    }
    if !is_valid_sha256_hex(&expected_archive_sha) {
        return pack_err(format!(
            "Refused installing '{}': manifest archive SHA-256 digest must be 64 hex characters.",
            pack.title
        ));
    }
    if mpack.archive_size > MAX_PACK_ARCHIVE_BYTES {
        return pack_err(format!(
            "Refused installing '{}': manifest archive size exceeds {} safety cap.",
            pack.title,
            format_bytes(MAX_PACK_ARCHIVE_BYTES)
        ));
    }
    let required_pins: Vec<RuntimeManifestPin> = mpack
        .parts
        .iter()
        .filter_map(|part| {
            doc.pins
                .iter()
                .find(|pin| {
                    pin.part == *part
                        && is_safe_rel_path(&pin.path)
                        && is_valid_sha256_hex(&pin.sha256)
                })
                .cloned()
        })
        .collect();
    if mpack.parts.is_empty() || required_pins.len() != mpack.parts.len() {
        return pack_err(format!(
            "Refused installing '{}': manifest is missing valid SHA-256 pins for one or more pack files.",
            pack.title
        ));
    }

    let runtimes_dir = data_dir.join("runtimes");
    if let Err(e) = make_owner_only_dir(&runtimes_dir) {
        return pack_err(format!("Could not prepare runtimes directory: {e}"));
    }
    let part_path = runtimes_dir.join(format!(
        ".{}-{}.tar.gz.part",
        pack.id,
        Uuid::new_v4().simple()
    ));
    let _part_guard = TempPathGuard::file(part_path.clone());

    let bytes_done = {
        let resolver = TorSocksResolver::new(tor_proxy);
        let client = match resolver.build_http_client(
            must_use_tor,
            Duration::from_secs(300),
            Some("regents-cloak-runtime-packs/1.0"),
            "Tor proxy is required and unavailable.",
            |e| e,
            |e| e,
        ) {
            Ok(c) => c,
            Err(err) => {
                return pack_err(format!(
                    "Could not initialize download transport for '{}': {err}",
                    pack.title
                ));
            }
        };

        let mut current_url = archive_url.to_owned();
        let mut resp = None;
        for _ in 0..6 {
            if cancel.load(Ordering::SeqCst) {
                return (
                    RuntimePackStatus::NotInstalled,
                    format!("Cancelled download for '{}'.", pack.title),
                );
            }
            let r = match client.get(&current_url).send().await {
                Ok(r) => r,
                Err(e) => return pack_err(format!("Download failed for '{}': {e}", pack.title)),
            };
            let status = r.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let Some(loc) = r
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return pack_err(format!(
                        "Blocked missing redirect while downloading '{}'.",
                        pack.title
                    ));
                };
                if let Err(err) = validate_pack_https_url(loc, pack.title) {
                    return pack_err(err);
                }
                current_url = loc.to_owned();
                continue;
            }
            if !(200..300).contains(&status) {
                return pack_err(format!(
                    "Download server returned HTTP {status} for '{}'.",
                    pack.title
                ));
            }
            resp = Some(r);
            break;
        }
        let Some(mut response) = resp else {
            return pack_err(format!(
                "Too many redirects while downloading '{}'.",
                pack.title
            ));
        };

        let expected_total = if mpack.archive_size > 0 {
            mpack.archive_size
        } else {
            response.content_length().unwrap_or(pack.size_bytes)
        };
        let size_limit = if mpack.archive_size > 0 {
            mpack.archive_size.min(MAX_PACK_ARCHIVE_BYTES)
        } else {
            MAX_PACK_ARCHIVE_BYTES
        };
        if response.content_length().is_some_and(|n| n > size_limit) {
            return pack_err(format!(
                "Archive size for '{}' exceeds manifest limit.",
                pack.title
            ));
        }

        let mut part_file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
        {
            Ok(f) => f,
            Err(e) => return pack_err(format!("Could not create staging archive file: {e}")),
        };
        let _ = set_owner_only_file_permissions(&part_path);

        let mut written = 0u64;
        let _ = tx.try_send(PackWorkerEvent::Progress {
            bytes_done: 0,
            total_bytes: expected_total,
            via_tor: must_use_tor,
        });
        loop {
            if cancel.load(Ordering::SeqCst) {
                return (
                    RuntimePackStatus::NotInstalled,
                    format!("Cancelled download for '{}'.", pack.title),
                );
            }
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    written = written.saturating_add(chunk.len() as u64);
                    if written > size_limit {
                        return pack_err(format!(
                            "Archive stream for '{}' exceeded pinned size cap.",
                            pack.title
                        ));
                    }
                    if let Err(e) = part_file.write_all(chunk.as_ref()) {
                        return pack_err(format!(
                            "Failed writing staging archive for '{}': {e}",
                            pack.title
                        ));
                    }
                    let _ = tx.try_send(PackWorkerEvent::Progress {
                        bytes_done: written,
                        total_bytes: expected_total,
                        via_tor: must_use_tor,
                    });
                }
                Ok(None) => break,
                Err(e) => {
                    return pack_err(format!(
                        "Network stream interrupted for '{}': {e}",
                        pack.title
                    ));
                }
            }
        }
        if let Err(e) = part_file.flush() {
            return pack_err(format!(
                "Failed flushing staging archive for '{}': {e}",
                pack.title
            ));
        }
        if mpack.archive_size > 0 && written != mpack.archive_size {
            return pack_err(format!(
                "Archive size mismatch for '{}' (expected {}, got {}).",
                pack.title,
                format_bytes(mpack.archive_size),
                format_bytes(written)
            ));
        }
        written
    };

    let staging_dir =
        runtimes_dir.join(format!(".staging-{}-{}", pack.id, Uuid::new_v4().simple()));
    let _staging_guard = TempPathGuard::dir(staging_dir.clone());
    let part_path_io = part_path.clone();
    let staging_io = staging_dir.clone();
    let data_dir_io = data_dir.clone();
    let cancel_io = Arc::clone(&cancel);
    let expected_archive_sha_io = expected_archive_sha.clone();
    let io_res = run_blocking_io(move || {
        extract_verify_and_install_blocking(
            pack,
            &data_dir_io,
            &part_path_io,
            &staging_io,
            &expected_archive_sha_io,
            &required_pins,
            &cancel_io,
        )
    })
    .await;

    let first_part_sha = match io_res {
        Ok(Ok(prefix)) => prefix,
        Ok(Err(err)) if err == "cancelled" => {
            return (
                inspect_single_pack_readonly(&data_dir, pack.id),
                format!("Cancelled installation for '{}'.", pack.title),
            );
        }
        Ok(Err(err)) => return pack_err(err),
        Err(err) => return pack_err(err),
    };

    let bytes_on_disk = match inspect_single_pack_readonly(&data_dir, pack.id) {
        RuntimePackStatus::InstalledUnverified { bytes_on_disk }
        | RuntimePackStatus::InstalledVerified { bytes_on_disk, .. } => bytes_on_disk,
        _ => bytes_done,
    };
    let sha_prefix = if first_part_sha.is_empty() {
        expected_archive_sha.chars().take(10).collect()
    } else {
        first_part_sha
    };
    (
        RuntimePackStatus::InstalledVerified {
            bytes_on_disk,
            sha_prefix: sha_prefix.clone(),
        },
        format!(
            "Installed and SHA-256 verified '{}' ({} · sha256:{sha_prefix}…).",
            pack.title,
            format_bytes(bytes_on_disk)
        ),
    )
}

fn extract_verify_and_install_blocking(
    pack: RuntimePackSpec,
    data_dir: &Path,
    part_path: &Path,
    staging_dir: &Path,
    expected_archive_sha: &str,
    required_pins: &[RuntimeManifestPin],
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    let actual_archive_sha = sha256_file_hex(part_path)
        .map(|h| h.to_ascii_lowercase())
        .map_err(|e| {
            format!(
                "Could not hash downloaded archive for '{}': {e}",
                pack.title
            )
        })?;
    if !constant_time_eq(
        actual_archive_sha.as_bytes(),
        expected_archive_sha.as_bytes(),
    ) {
        return Err(format!(
            "Archive SHA-256 verification failed for '{}' — discarded unverified download.",
            pack.title
        ));
    }

    validate_tar_archive_before_extract(part_path, cancel)?;
    make_owner_only_dir(staging_dir)
        .map_err(|e| format!("Could not create staging directory: {e}"))?;

    let mut extract_args = vec![
        OsStr::new("-xzf"),
        part_path.as_os_str(),
        OsStr::new("-C"),
        staging_dir.as_os_str(),
    ];
    #[cfg(unix)]
    {
        extract_args.push(OsStr::new("--no-same-owner"));
        extract_args.push(OsStr::new("--no-same-permissions"));
    }
    run_tar_checked(&extract_args, cancel).map_err(|e| {
        if e == "cancelled" {
            e
        } else {
            format!(
                "Could not extract verified archive for '{}': {e}",
                pack.title
            )
        }
    })?;
    reject_any_symlink_in_tree(staging_dir)
        .map_err(|e| format!("Refused unsafe extracted archive for '{}': {e}", pack.title))?;

    let mut first_part_prefix = String::new();
    for pin in required_pins {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let staged_file = staging_dir.join(&pin.path);
        if reject_symlink_path(&staged_file).is_err()
            || !fs::symlink_metadata(&staged_file).is_ok_and(|m| m.file_type().is_file())
        {
            return Err(format!(
                "Refused non-regular or symlink entry inside extracted archive for '{}'.",
                pack.title
            ));
        }
        let actual = sha256_file_hex(&staged_file)
            .map(|h| h.to_ascii_lowercase())
            .unwrap_or_default();
        if !constant_time_eq(
            actual.as_bytes(),
            pin.sha256.trim().to_ascii_lowercase().as_bytes(),
        ) {
            return Err(format!(
                "Extracted file '{}' failed pinned SHA-256 verification.",
                pin.part
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = part_install_permissions(&pin.part);
            fs::set_permissions(&staged_file, fs::Permissions::from_mode(mode)).map_err(|e| {
                format!(
                    "Could not apply permissions on extracted file '{}': {e}",
                    pin.part
                )
            })?;
        }
        if first_part_prefix.is_empty() {
            first_part_prefix = actual.chars().take(10).collect();
        }
    }

    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    install_verified_staging_files(data_dir, staging_dir, pack.id, required_pins)
        .map_err(|e| format!("Could not install verified files for '{}': {e}", pack.title))?;
    Ok(first_part_prefix)
}

const SUPPORT_LINKS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "fb-link-patchbay",
        "Regents Patchbay Board",
        "regents.sh/patchbay/cloak (public board)",
        "Open Patchbay ↗",
        "https://regents.sh/patchbay/cloak",
    ),
    (
        "fb-link-github",
        "GitHub Repository",
        "github.com/regents-ai/cloak",
        "Open GitHub ↗",
        "https://github.com/regents-ai/cloak",
    ),
];

const WORST_CASE_FEEDBACK: &str = concat!(
    "Contact bartholomew.fitzgerald@northwind-industries-holdings.example.com ",
    "with sk-ant-api03-secret1234567890abcdef1234567890abcdef"
);

const ADV_PRIVACY_TOGGLES: &[BoolPrefRow] = &[
    BoolPrefRow {
        id: "settings-show-agent-tooltips",
        title: "Show Agent Tooltips",
        subtitle: "Reveals copyable Element IDs, safety boundaries, and MCP tools for coding agents (off by default).",
        a11y: "Show Agent Tooltips",
        get: |p| p.show_agent_tooltips,
        set: |p, v| p.show_agent_tooltips = v,
    },
    BoolPrefRow {
        id: "settings-persist-kv",
        title: "Persist Encrypted KV Cache",
        subtitle: "Off by default; ephemeral prefix key is shredded on quit and lock.",
        a11y: "Persist encrypted KV cache",
        get: |p| p.persist_kv_cache,
        set: |p, v| p.persist_kv_cache = v,
    },
];

impl WorkspaceWindow {
    pub(super) fn render_tab_status_proofs(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (break_mode, port, bundle) = (
            st.break_ui_mode,
            prefs.door_port,
            st.d.verified_bundle.clone(),
        );
        let caps = PlatformCapabilities::current();
        let catalog = formal_verification_catalog();
        let (formal_headline, spec_rows) = effective_formal_spec_rows(break_mode);
        let spec_count = spec_rows.len();
        let spec_rc = Rc::new(spec_rows);
        let confinement = match caps.os {
            "macos" => MacOsConfinementAdapter.probe_status(),
            "windows" => WindowsConfinementAdapter.probe_status(),
            _ => LinuxConfinementAdapter.probe_status(),
        };

        let specs_body = if spec_count == 0 {
            v_flex().p_4().items_center().child(quiet_value(
                "No formal verification entries in this dataset.",
                cx,
            ))
        } else {
            let list_data = Rc::clone(&spec_rc);
            let (title_cap, sum_cap) = if narrow { (24, 30) } else { (54, 78) };
            v_flex().w_full().child(
                uniform_list(
                    "settings-formal-specs-list",
                    spec_count,
                    move |range, _, cx| {
                        range
                            .map(|ix| {
                                let row = &list_data[ix];
                                virtual_two_line_row(
                                    ("formal-spec-row", ix),
                                    58.,
                                    middle_truncate(&row.title, title_cap),
                                    middle_truncate(&row.summary, sum_cap),
                                    quiet_value(format!("{} · {}", row.engine, row.scope), cx),
                                    cx,
                                )
                            })
                            .collect()
                    },
                )
                .h(px(260.)),
            )
        };

        let mut bundle_rows = vec![row(
            narrow,
            "Export & Verify Canonical Receipt Bundle",
            "Builds a redacted observation bundle and checks its canonical SHA-256 digest.",
            self.action_btn(
                "settings-verify-trust-bundle",
                "Build & Verify Bundle",
                BtnStyle::Primary,
                false,
                |this, _, cx| {
                    let prof = this.session.read(cx).security_profile;
                    this.update_settings_ui(cx, |s| s.generate_and_verify_trust_bundle(prof));
                },
                cx,
            ),
            cx,
        )];
        if let Some(b) = bundle {
            bundle_rows.push(row(
                narrow,
                pick(
                    b.check.is_intact(),
                    "Integrity digest matches (unkeyed SHA-256)",
                    "Verification flagged mismatch",
                ),
                &format!(
                    "{} · SHA-256 {} · {}",
                    human_plural(b.entry_count, "entry", "entries"),
                    middle_truncate(&b.bundle_sha256, 32),
                    b.check.honesty_summary()
                ),
                quiet_value(receipt_schema_version_label(), cx),
                cx,
            ));
            bundle_rows.push(md_preview_row(
                "trust-bundle-preview",
                format!("```json\n{}\n```", b.pretty_preview),
            ));
        }

        settings_pane("settings-pane-status-proofs")
            .child(metrics_rows(
                [
                    (
                        "CloakDoor Loopback",
                        format!("localhost:{port}"),
                        pick(sess.apps_paused, "Paused", "Active").to_owned(),
                    ),
                    (
                        "Policy Epoch / Gen",
                        format!("{} / {}", sess.policy_epoch, sess.service_generation),
                        format!("OS: {} ({})", caps.os, caps.arch),
                    ),
                    (
                        "Confinement",
                        pick(confinement.available, "Ready", "Degraded").to_owned(),
                        confinement.vm_hypervisor_label.to_owned(),
                    ),
                ],
                cx,
            ))
            .child(settings_section(
                "settings-group-trust-bundle",
                "Trust & Proofs Bundle",
                Some(
                    format!(
                        "Canonical ReceiptBundle {} verified byte-for-byte across macOS, Windows, and Linux.",
                        receipt_schema_version_label()
                    )
                    .into(),
                ),
                bundle_rows,
                cx,
            ))
            .child(section_sub(
                "Formal Verification Catalog (Dynamic from cloak-core)",
                formal_headline,
                cx,
            ))
            .child(banner(
                NoticeTone::Neutral,
                "Scope Boundary (Design-Time Verification)",
                catalog.scope_disclaimer,
                cx,
            ))
            .child(
                settings_group("settings-group-formal-catalog", cx)
                    .flex_shrink_0()
                    .child(specs_body),
            )
    }

    fn start_runtime_pack_check_or_install(
        &mut self,
        pack: RuntimePackSpec,
        force_reinstall: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        let data_dir = self.service.data_dir();
        let win_id = self.window_id.clone();
        let session_entity = self.session.clone();
        RuntimePacksGlobal::bind_window_lifecycle(&win_id, &session_entity, window, cx);
        if snap.locked {
            self.update_settings_ui(cx, |s| {
                s.d.pack_notice =
                    Some("Unlock Cloak before verifying or installing runtime packs.".into());
            });
            return;
        }
        let disk_status = inspect_single_pack_readonly(&data_dir, pack.id);
        let already_on_disk = matches!(
            disk_status,
            RuntimePackStatus::InstalledUnverified { .. }
                | RuntimePackStatus::InstalledVerified { .. }
        );
        let is_network_download = force_reinstall || !already_on_disk;
        let offline = snap.offline_session_enforced;
        let profile = snap.security_profile;
        let must_use_tor = pack.requires_tor || profile == SecurityProfile::AnonCloud;
        if is_network_download {
            if offline {
                self.update_settings_ui(cx, |s| {
                    s.d.pack_notice = Some(format!(
                        "Offline Session is active — blocked download for '{}'.",
                        pack.title
                    ));
                });
                return;
            }
            if profile == SecurityProfile::LocalOnly {
                self.update_settings_ui(cx, |s| {
                    s.d.pack_notice = Some(format!(
                        "Local only mode blocks downloading '{}'.",
                        pack.title
                    ));
                });
                return;
            }
            if must_use_tor && (!snap.tor_available || live_tor_socks_proxy(&data_dir).is_none()) {
                let msg = format!(
                    "Start Tor before installing '{}'. Clearnet fallback is blocked for Private Money and Anonymous Cloud packs.",
                    pack.title
                );
                cx.update_global::<RuntimePacksGlobal, _>(|g, _| {
                    if let Some(st) = g.windows.get_mut(&win_id) {
                        st.statuses
                            .insert(pack.id, RuntimePackStatus::Error(msg.clone()));
                    }
                });
                self.update_settings_ui(cx, |s| s.d.pack_notice = Some(msg));
                return;
            }
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = smol::channel::bounded::<PackWorkerEvent>(16);
        let cancel_worker = Arc::clone(&cancel);
        let tx_finish = tx.clone();
        let data_dir_worker = data_dir.clone();
        let join = self.service.runtime_bridge().spawn(async move {
            let req = PackInstallRequest {
                pack,
                data_dir: data_dir_worker,
                profile,
                offline,
                tor_available: snap.tor_available,
                force_reinstall,
            };
            let (status, notice) = run_pack_verify_or_install(req, cancel_worker, tx).await;
            let _ = tx_finish
                .send(PackWorkerEvent::Finished { status, notice })
                .await;
        });

        let (policy_gen, pack_gen) = cx.update_global::<RuntimePacksGlobal, (u64, u64)>(|g, _| {
            let st = g.windows.entry(win_id.clone()).or_default();
            st.next_pack_gen = st.next_pack_gen.saturating_add(1);
            let pgen = st.next_pack_gen;
            st.statuses.insert(pack.id, RuntimePackStatus::Checking);
            st.active_jobs.insert(
                pack.id,
                ActivePackJob {
                    pack_gen: pgen,
                    is_network_download,
                    requires_tor: must_use_tor,
                    via_tor: is_network_download && must_use_tor,
                    cancel,
                    abort: Some(Box::new(move || join.abort())),
                },
            );
            (st.policy_gen, pgen)
        });
        self.update_settings_ui(cx, |s| s.d.pack_notice = None);

        let db_path = self.service.db_path();
        let job_via_tor = is_network_download && must_use_tor;
        cx.spawn(async move |weak, cx| {
            while let Ok(ev) = rx.recv().await {
                let mut done = false;
                let _ = weak.update(cx, |this, cx| {
                    if !RuntimePacksGlobal::is_job_current(
                        &this.window_id,
                        pack.id,
                        policy_gen,
                        pack_gen,
                        cx,
                    ) {
                        done = true;
                        return;
                    }
                    let live_ok = this.service.snapshot().is_ok_and(|live| {
                        if live.locked {
                            return false;
                        }
                        if !is_network_download {
                            return true;
                        }
                        if live.offline_session_enforced
                            || live.security_profile == SecurityProfile::LocalOnly
                        {
                            return false;
                        }
                        let live_needs_tor = pack.requires_tor
                            || live.security_profile == SecurityProfile::AnonCloud;
                        !live_needs_tor || (job_via_tor && live.tor_available)
                    });
                    if !live_ok {
                        let d = this.service.data_dir();
                        RuntimePacksGlobal::cancel_pack(&this.window_id, &d, pack.id, cx);
                        cx.notify();
                        done = true;
                        return;
                    }
                    match ev {
                        PackWorkerEvent::Progress {
                            bytes_done,
                            total_bytes,
                            via_tor,
                        } => {
                            cx.update_global::<RuntimePacksGlobal, _>(|g, _| {
                                if let Some(st) = g.windows.get_mut(&this.window_id) {
                                    st.statuses.insert(
                                        pack.id,
                                        RuntimePackStatus::Downloading {
                                            bytes_done,
                                            total_bytes,
                                            via_tor,
                                        },
                                    );
                                }
                            });
                            cx.notify();
                        }
                        PackWorkerEvent::Finished { status, notice } => {
                            done = true;
                            cx.update_global::<RuntimePacksGlobal, _>(|g, _| {
                                if let Some(st) = g.windows.get_mut(&this.window_id) {
                                    st.active_jobs.remove(pack.id);
                                    st.statuses.insert(pack.id, status);
                                }
                            });
                            SettingsGlobal::mutate_ui(&this.window_id, &db_path, cx, |s| {
                                s.d.pack_notice = Some(notice);
                            });
                            cx.notify();
                        }
                    }
                });
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    fn render_runtime_packs_col(
        &self,
        narrow: bool,
        break_mode: BreakUiMode,
        offline: bool,
        downloads_allowed: bool,
        tor_available: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let sess = self.session.read(cx).clone();
        let data_dir = self.service.data_dir();
        let (statuses, _) = RuntimePacksGlobal::sync_and_snapshot(
            &self.window_id,
            &data_dir,
            sess.security_profile,
            offline,
            tor_available,
            sess.locked,
            cx,
        );
        let ws_weak = cx.weak_entity();
        let mut packs_col = col().gap_3().child(window_mount_hook(move |window, cx| {
            let _ = ws_weak.update(cx, |this, cx| {
                let wid = this.window_id.clone();
                let sess_ent = this.session.clone();
                RuntimePacksGlobal::bind_window_lifecycle(&wid, &sess_ent, window, cx);
            });
        }));
        if break_mode == BreakUiMode::Empty {
            return packs_col.child(banner(
                NoticeTone::Neutral,
                "No Optional Runtime Packs",
                "BreakUI Empty dataset active.",
                cx,
            ));
        }
        packs_col = packs_col.child(
            wrap_bar()
                .justify_between()
                .child(section_sub(
                    "Optional Runtime Packs",
                    "Read-only status from Cloak data directory (`runtime-packs/` and `runtimes/`).",
                    cx,
                ))
                .child(self.action_btn(
                    "pack-rescan-disk",
                    "Rescan Disk",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| {
                        let d = this.service.data_dir();
                        RuntimePacksGlobal::rescan_idle_packs(&this.window_id, &d, cx);
                        this.update_settings_ui(cx, |s| {
                            s.d.pack_notice = Some(
                                "Rescanned installed runtime packs on disk (read-only).".into(),
                            );
                        });
                    },
                    cx,
                )),
        );
        let max_packs = if break_mode == BreakUiMode::One {
            1
        } else {
            usize::MAX
        };
        let mut emitted = 0usize;
        for group in RuntimePackGroup::ALL {
            if emitted >= max_packs {
                break;
            }
            let (title, subtitle) = group.meta();
            let rows: Vec<AnyElement> = RUNTIME_PACK_CATALOG
                .iter()
                .filter(|p| p.group == group)
                .take(max_packs - emitted)
                .map(|&pack| {
                    emitted += 1;
                    let st = statuses
                        .get(pack.id)
                        .cloned()
                        .unwrap_or(RuntimePackStatus::NotInstalled);
                    let on_disk = matches!(
                        st,
                        RuntimePackStatus::InstalledUnverified { .. }
                            | RuntimePackStatus::InstalledVerified { .. }
                    );
                    let needs_reinstall =
                        matches!(st, RuntimePackStatus::InstalledNeedsReinstall { .. });
                    let needs_tor_now =
                        pack.requires_tor || sess.security_profile == SecurityProfile::AnonCloud;
                    let can_act = !sess.locked
                        && (on_disk || (downloads_allowed && (!needs_tor_now || tor_available)));
                    let status_text = st.status_label();
                    let detail = match &st {
                        RuntimePackStatus::Error(err) => {
                            format!("{status_text} · {}", middle_truncate(err, 88))
                        }
                        RuntimePackStatus::InstalledNeedsReinstall { reason, .. } => {
                            format!("{status_text} · {}", middle_truncate(reason, 88))
                        }
                        RuntimePackStatus::InstalledVerified { .. }
                        | RuntimePackStatus::InstalledUnverified { .. } => {
                            format!("{status_text} · {}", pack.note)
                        }
                        _ => format!(
                            "{status_text} · ~{} · {}",
                            format_bytes(pack.size_bytes),
                            pack.note
                        ),
                    };
                    let control: AnyElement = if st.is_busy() {
                        self.action_btn(
                            format!("pack-cancel-{}", pack.id),
                            "Cancel",
                            BtnStyle::Ghost,
                            false,
                            move |this, _, cx| {
                                let d = this.service.data_dir();
                                RuntimePacksGlobal::cancel_pack(&this.window_id, &d, pack.id, cx);
                                this.update_settings_ui(cx, |s| {
                                    s.d.pack_notice =
                                        Some(format!("Cancelled operation for '{}'.", pack.title));
                                });
                            },
                            cx,
                        )
                        .into_any_element()
                    } else {
                        let lbl = if on_disk {
                            "Verify Disk"
                        } else if offline {
                            "Paused (Offline)"
                        } else if !downloads_allowed {
                            "Local only"
                        } else if needs_tor_now && !tor_available {
                            "Requires Tor"
                        } else if needs_reinstall {
                            "Reinstall"
                        } else {
                            "Verify / Install"
                        };
                        self.action_btn(
                            format!("pack-btn-{}", pack.id),
                            lbl,
                            BtnStyle::Ghost,
                            !can_act,
                            move |this, window, cx| {
                                this.start_runtime_pack_check_or_install(
                                    pack,
                                    needs_reinstall,
                                    window,
                                    cx,
                                );
                            },
                            cx,
                        )
                        .into_any_element()
                    };
                    row(narrow, pack.title, &detail, control, cx)
                })
                .collect();
            if !rows.is_empty() {
                packs_col = packs_col.child(settings_section(
                    format!("pack-group-{title}"),
                    title,
                    Some(subtitle.into()),
                    rows,
                    cx,
                ));
            }
        }
        packs_col
    }

    pub(super) fn render_tab_advanced(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let store = self.host_readonly.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (prefs, inputs, break_mode) = (prefs.clone(), st.inputs.clone(), st.break_ui_mode);
        let (port_err, spend_err, restore_open, diag_snap, pack_notice) = (
            st.d.door_port_error.clone(),
            st.d.spend_error.clone(),
            st.d.restore_confirm_open,
            st.d.diagnostics_snapshot.clone(),
            st.d.pack_notice.clone(),
        );
        let offline = sess.offline_session_enforced;
        let downloads_allowed = !offline && sess.security_profile != SecurityProfile::LocalOnly;
        let eff_daily = match break_mode {
            BreakUiMode::WorstCase => 999_999_990_000u64,
            BreakUiMode::Empty => 0,
            BreakUiMode::One => 1_000_000,
            _ => prefs.daily_cap_micro_usd,
        };

        let mut diag_rows = vec![row(
            narrow,
            "Redacted Runtime Diagnostics",
            &format!(
                "Catalog {} · {} · zero keys or prompts included.",
                store.host.catalog_revision,
                human_plural(store.host.provider_count, "provider", "providers")
            ),
            self.action_btn(
                "settings-gen-diagnostics",
                "Generate Snapshot",
                BtnStyle::Default,
                false,
                |this, _, cx| {
                    let snap = this.host_readonly.read(cx).host.clone();
                    let caps = PlatformCapabilities::current();
                    let text = redact_diagnostic_text(&format!(
                        "os={}/{} profile={} offline={} door_port={} providers={} models={} packs={}",
                        caps.os,
                        caps.arch,
                        profile_wire_str(snap.effective_profile),
                        snap.offline_session_enforced,
                        snap.door_port,
                        snap.provider_count,
                        snap.local_models.len(),
                        snap.offline_packs.len(),
                    ));
                    this.update_settings_ui(cx, |s| s.d.diagnostics_snapshot = Some(text));
                },
                cx,
            ),
            cx,
        )];
        if let Some(txt) = diag_snap {
            diag_rows.push(md_preview_row("adv-diag-view", format!("```\n{txt}\n```")));
        }
        let restore_ctrl = if restore_open {
            btn_pair(
                self.action_btn(
                    "settings-restore-confirm",
                    "Confirm Reset",
                    BtnStyle::Danger,
                    false,
                    |this, window, cx| {
                        let (_, saved) = this
                            .update_settings_both_checked(cx, |ui, p| ((), ui.restore_defaults(p)));
                        if saved {
                            Theme::change(ThemeMode::from(window.appearance()), Some(window), cx);
                        }
                    },
                    cx,
                ),
                self.action_btn(
                    "settings-restore-cancel",
                    "Cancel",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| this.update_settings_ui(cx, |s| s.d.restore_confirm_open = false),
                    cx,
                ),
            )
            .gap_1()
        } else {
            h_flex().child(self.action_btn(
                "settings-restore-trigger",
                "Restore Defaults…",
                BtnStyle::Ghost,
                false,
                |this, _, cx| this.update_settings_ui(cx, |s| s.d.restore_confirm_open = true),
                cx,
            ))
        };
        diag_rows.push(row(
            narrow,
            "Restore Settings Defaults",
            "Keeps wallets, provider keys, chats, and local models intact.",
            restore_ctrl,
            cx,
        ));

        let mut privacy_rows =
            self.toggle_rows(&ADV_PRIVACY_TOGGLES[..1], &prefs, narrow, false, cx);
        let cover_sub = if offline {
            "Off while Offline Session is active."
        } else if sess.security_profile == SecurityProfile::LocalOnly {
            "Off while Local only is active."
        } else if sess.security_profile == SecurityProfile::AnonCloud {
            "Locked on under Anonymous cloud."
        } else {
            "Periodically fetches public pages over isolated Tor circuits."
        };
        privacy_rows.push(row(
            narrow,
            "Tor Cover Traffic",
            cover_sub,
            self.pref_switch(
                "settings-cover-traffic",
                !offline
                    && (sess.security_profile == SecurityProfile::AnonCloud
                        || (prefs.cover_traffic
                            && sess.security_profile == SecurityProfile::PrivateCloud)),
                sess.security_profile != SecurityProfile::PrivateCloud || offline,
                "Tor cover traffic",
                |p, v| p.cover_traffic = v,
                cx,
            ),
            cx,
        ));
        privacy_rows.extend(self.toggle_rows(&ADV_PRIVACY_TOGGLES[1..], &prefs, narrow, false, cx));

        settings_pane("settings-pane-advanced")
            .child(settings_section(
                "settings-group-door-spend",
                "CloakDoor Port & Spend Guard",
                None,
                [
                    self.input_submit_row(
                        InputSubmitSpec {
                            narrow,
                            stack_wide: narrow,
                            title: "CloakDoor Localhost Port",
                            subtitle: Some(
                                port_err
                                    .unwrap_or_else(|| {
                                        format!(
                                            "Connected Apps address: localhost:{} (loopback only).",
                                            prefs.door_port
                                        )
                                    })
                                    .into(),
                            ),
                            field: SettingsInputField::DoorPort,
                            btn_id: "settings-door-port-save",
                            btn_label: "Save",
                            style: BtnStyle::Default,
                        },
                        inputs.as_ref(),
                        |ui, p| ui.save_door_port(p),
                        cx,
                    ),
                    row(
                        narrow,
                        "Enable Spend Guard",
                        &format!(
                            "Daily cap: {} · Monthly: {} · Per-call: {}",
                            format_usd_micros(eff_daily),
                            format_usd_micros(prefs.monthly_cap_micro_usd),
                            format_usd_micros(prefs.per_call_cap_micro_usd),
                        ),
                        self.pref_switch(
                            "settings-spend-guard-toggle",
                            prefs.spend_guard_enabled,
                            false,
                            "Enable Spend Guard",
                            |p, v| p.spend_guard_enabled = v,
                            cx,
                        ),
                        cx,
                    ),
                    self.input_submit_row(
                        InputSubmitSpec {
                            narrow,
                            stack_wide: narrow,
                            title: "Daily Spend Cap (USD)",
                            subtitle: spend_err.map(Into::into),
                            field: SettingsInputField::DailySpendUsd,
                            btn_id: "settings-daily-spend-save",
                            btn_label: "Apply Cap",
                            style: BtnStyle::Default,
                        },
                        inputs.as_ref(),
                        |ui, p| ui.save_daily_spend_cap(p),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(settings_section(
                "settings-group-agent-tooltips",
                "Agent Inspection & Privacy Controls",
                None,
                privacy_rows,
                cx,
            ))
            .when_some(pack_notice, |el, msg| {
                el.child(banner(NoticeTone::InfoBlue, "Runtime Pack Check", msg, cx))
            })
            .child(self.render_runtime_packs_col(
                narrow,
                break_mode,
                offline,
                downloads_allowed,
                sess.tor_available,
                cx,
            ))
            .child(settings_section(
                "settings-group-diagnostics",
                "Diagnostics & Reset",
                None,
                diag_rows,
                cx,
            ))
    }

    fn render_developer_migration_rows(
        &self,
        narrow: bool,
        mig_platform: LegacySourcePlatform,
        flags: (bool, bool, bool),
        mig_report: Option<cloak_platform::migration::MigrationRunReport>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (mig_dev_ns, mig_locked, mig_simulated) = flags;
        let mig_plat_btns = enum_seg_btns(
            &[
                LegacySourcePlatform::MacOs,
                LegacySourcePlatform::Windows,
                LegacySourcePlatform::Linux,
            ],
            "mig-plat-",
            LegacySourcePlatform::label,
            mig_platform,
            cx,
            |this, plat, _, cx| this.update_settings_ui(cx, |s| s.migration_platform = plat),
        );
        let mut mig_rows = vec![
            row(narrow, "Legacy Source Platform", "", mig_plat_btns, cx),
            row(
                narrow,
                "Simulate Locked Keychain / Secret Service",
                "Verifies the migrator halts safely without ever generating a replacement key.",
                self.ui_switch(
                    "mig-sim-locked",
                    mig_locked,
                    "Simulate locked keychain",
                    |s, v| s.d.migration_sim_locked = v,
                    cx,
                ),
                cx,
            ),
            wide_row(
                narrow,
                "Migration Dry-Run & Preview",
                &format!(
                    "Namespace: {} · Simulated preview uses a synthetic vault; Live OS check probes real OS secrets read-only.",
                    pick(mig_dev_ns, "dev-isolated", "standard")
                ),
                row_wrap().gap_1().children(
                    [
                        (
                            "mig-run-dry-run",
                            "Simulated Preview (Synthetic Vault)",
                            BtnStyle::Primary,
                            true,
                        ),
                        (
                            "mig-run-host-dry-run",
                            "Read-Only Host Vault Check",
                            BtnStyle::Ghost,
                            false,
                        ),
                    ]
                    .into_iter()
                    .map(|(id, label, style, simulated)| {
                        self.action_btn(
                            id,
                            label,
                            style,
                            false,
                            move |this, _, cx| {
                                let db = this.service.db_path();
                                let base = db
                                    .parent()
                                    .unwrap_or_else(|| std::path::Path::new("."))
                                    .to_path_buf();
                                this.update_settings_ui(cx, |s| {
                                    if simulated {
                                        s.run_simulated_migration_preview(&base);
                                    } else {
                                        s.run_real_host_dry_run(&base);
                                    }
                                });
                            },
                            cx,
                        )
                    }),
                ),
                cx,
            ),
        ];
        if let Some(rep) = mig_report {
            let mode_badge = pick(
                mig_simulated,
                "Simulated migration preview (synthetic vault — no host files touched)",
                "Read-only host vault dry-run (live OS store — zero bytes written)",
            );
            mig_rows.push(row(
                narrow,
                format!(
                    "{mode_badge} · {} ({})",
                    rep.phase.label(),
                    rep.inventory.platform.label()
                ),
                &format!(
                    "{} · {} provider keys · {} vault refs · {} unreadable · source untouched={}",
                    rep.summary,
                    rep.inventory.provider_key_count,
                    rep.inventory.vault_reference_count,
                    rep.preserved_unreadable_count,
                    rep.source_preserved_untouched
                ),
                quiet_value(
                    pick(rep.inventory.safe_to_proceed, "Safe", "Halted safely"),
                    cx,
                ),
                cx,
            ));
        }
        mig_rows
    }

    fn render_developer_chrome_rows(
        &self,
        flags: (bool, bool),
        tray_preview: &TrayPanelModel,
        wheel_snapshot: &RadialCommandWheelSnapshot,
        tripwire: (Option<TripwirePrompt>, u64),
        chrome_slots: &[cloak_platform::chrome::CachedWindowSlot],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ((narrow, locked), (tripwire_active, tripwire_gen)) = (flags, tripwire);
        let mut chrome_rows = vec![wide_row(
            narrow,
            format!(
                "Tray Hero: Cloak Incognito {} ({})",
                pick(tray_preview.hero.is_on, "On", "Off"),
                tray_preview.hero.status_label
            ),
            &format!(
                "Host: {} (never truncated) · External Apps pill: {}",
                tray_preview.hero.host_display,
                tray_preview
                    .external_apps_pill
                    .as_ref()
                    .map(|(l, _)| l.as_str())
                    .unwrap_or("none (zero duplicate Paused pill)")
            ),
            btn_pair(
                self.action_btn(
                    "chrome-cycle-10x",
                    "Run 10× Handle Reuse Cycle",
                    BtnStyle::Default,
                    false,
                    |this, _, cx| {
                        this.update_settings_ui(cx, |s| {
                            for _ in 0..10 {
                                let vis_gen = s
                                    .d
                                    .chrome_manager
                                    .show(TransientSurfaceKind::CommandWheel, true);
                                s.d.chrome_manager
                                    .hide(TransientSurfaceKind::CommandWheel, Some(vis_gen));
                            }
                            if let Some(slot) =
                                s.d.chrome_manager.slot(TransientSurfaceKind::CommandWheel)
                            {
                                s.d.chrome_preview_notice = Some(format!(
                                    "CommandWheel cached handle: allocs={}, reuses={}, hide_purges={}, sensitive={}",
                                    slot.alloc_count,
                                    slot.reuse_count,
                                    slot.hide_purge_count,
                                    slot.has_sensitive_state
                                ));
                            }
                        });
                    },
                    cx,
                ),
                self.action_btn(
                    "chrome-preview-tripwire",
                    pick(locked, "Tripwire HUD (Locked)", "Preview Tripwire HUD"),
                    BtnStyle::Ghost,
                    locked,
                    |this, _, cx| {
                        if this.session.read(cx).locked {
                            return;
                        }
                        this.update_settings_ui(cx, |s| {
                            s.d.tripwire_hud.enqueue(
                                TripwirePrompt {
                                    id: "preview-tripwire-1".into(),
                                    app_name: "Claude Code".into(),
                                    destination: "Venice".into(),
                                    secret_kinds: vec!["OpenAI API Key".into(), "Env Secret".into()],
                                    can_reroute_local: true,
                                    remaining_ms: 8000,
                                    total_ms: 8000,
                                    is_preview: true,
                                },
                                &mut s.d.chrome_manager,
                            );
                        });
                    },
                    cx,
                ),
            )
            .gap_1(),
            cx,
        )];
        if let Some(tp) = tripwire_active {
            let resolve_btns = [
                (
                    "tripwire-block",
                    "Block",
                    BtnStyle::Danger,
                    TripwireDecision::Block,
                    "Tripwire resolved: Blocked safely.",
                ),
                (
                    "tripwire-scrub",
                    "Scrub & Send",
                    BtnStyle::Default,
                    TripwireDecision::ScrubAndSend,
                    "Tripwire resolved: Scrub & Send.",
                ),
            ]
            .into_iter()
            .map(|(id, lbl, style, dec, msg)| {
                self.action_btn(
                    id,
                    lbl,
                    style,
                    false,
                    move |this, _, cx| {
                        this.update_settings_ui(cx, |s| {
                            let _ = s.d.tripwire_hud.resolve(
                                tripwire_gen,
                                dec,
                                &mut s.d.chrome_manager,
                            );
                            s.d.chrome_preview_notice = Some(msg.into());
                        });
                    },
                    cx,
                )
            });
            chrome_rows.push(row(
                narrow,
                format!("Tripwire HUD — {} -> {}", tp.app_name, tp.destination),
                &format!("Detected: {}", tp.secret_kinds.join(", ")),
                h_flex().gap_1().children(resolve_btns),
                cx,
            ));
        }
        chrome_rows.push(
            v_flex()
                .p_3()
                .gap_2()
                .child(
                    wrap_bar()
                        .justify_between()
                        .child(section_heading_xs(format!(
                            "6-Sector Apps Radial Command Wheel · Hub: {} ({})",
                            wheel_snapshot.hub_title, wheel_snapshot.hub_subtitle
                        )))
                        .child(
                            btn_pair(
                                self.action_btn(
                                    "dev-toggle-command-wheel",
                                    "Command Wheel",
                                    BtnStyle::Default,
                                    false,
                                    |this, w, cx| {
                                        let _ = this.dispatch_shell_command(
                                            ShellCommand::ToggleCommandWheel,
                                            w,
                                            cx,
                                        );
                                    },
                                    cx,
                                ),
                                self.action_btn(
                                    "dev-toggle-quick-bar",
                                    "Quick Bar",
                                    BtnStyle::Ghost,
                                    false,
                                    |this, w, cx| {
                                        let _ = this.dispatch_shell_command(
                                            ShellCommand::ToggleQuickBar,
                                            w,
                                            cx,
                                        );
                                    },
                                    cx,
                                ),
                            )
                            .gap_1(),
                        ),
                )
                .child(h_flex().w_full().gap_2().flex_wrap().children(
                    WheelSector::ALL.into_iter().map(|sector| {
                        let items = wheel_snapshot
                            .sectors
                            .get(&sector)
                            .cloned()
                            .unwrap_or_default();
                        let enabled_cnt = items.iter().filter(|i| i.enabled).count();
                        v_flex()
                            .min_w(px(124.))
                            .flex_1()
                            .p_2()
                            .gap_0p5()
                            .rounded(px(8.))
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(section_heading_xs(format!(
                                "{} ({}/{})",
                                sector.title(),
                                enabled_cnt,
                                items.len()
                            )))
                            .children(items.into_iter().map(|it| {
                                let cmd = it.command.clone();
                                self.action_btn(
                                    format!("wheel-preview-{}", it.id),
                                    if it.enabled {
                                        it.title
                                    } else {
                                        format!("{} (gated)", it.title)
                                    },
                                    BtnStyle::Ghost,
                                    !it.enabled,
                                    move |this, w, cx| {
                                        let _ = this.dispatch_shell_command(cmd.clone(), w, cx);
                                    },
                                    cx,
                                )
                            }))
                    }),
                ))
                .into_any_element(),
        );
        if !chrome_slots.is_empty() {
            let summary: Vec<String> = chrome_slots
                .iter()
                .map(|s| {
                    format!(
                        "{} (alloc={}, reuse={}, purge={})",
                        s.kind.label(),
                        s.alloc_count,
                        s.reuse_count,
                        s.hide_purge_count
                    )
                })
                .collect();
            chrome_rows.push(text_note_row(
                "settings-chrome-handles",
                format!("Cached Handles: {}", summary.join(" · ")),
                true,
                cx,
            ));
        }
        chrome_rows
    }

    pub(super) fn render_tab_developer(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (break_mode, narrow_preview, mig_platform, mig_dev_ns) = (
            st.break_ui_mode,
            st.d.narrow_preview_320,
            st.migration_platform,
            st.migration_dev_namespace,
        );
        let (mig_locked, mig_simulated, mig_report, chrome_slots, chrome_notice) = (
            st.d.migration_sim_locked,
            st.d.migration_report_is_simulated,
            st.d.migration_report.clone(),
            st.d.chrome_manager.all_slots(),
            st.d.chrome_preview_notice.clone(),
        );
        let tripwire_active = (!sess.locked)
            .then(|| st.d.tripwire_hud.active().cloned())
            .flatten();
        let tripwire_gen = st.d.tripwire_hud.generation();
        let (door_port, hidden_spheres) = (prefs.door_port, prefs.hidden_spheres.clone());

        let pending_proposals = self.inbox.read(cx).pending_count();
        let tray_preview = TrayPanelModel::build(TrayPanelInput {
            door_paused: sess.apps_paused,
            door_status: DoorStatusKind::Open,
            port: door_port,
            tor_running: sess.tor_available,
            tor_starting: false,
            needs_attention: sess.locked,
            live_grant_count: usize::from(break_mode == BreakUiMode::One),
            offline_session_enforced: sess.offline_session_enforced,
            pending_proposals,
            local_model: LocalModelTraySlot::Loaded {
                name: pick(
                    break_mode == BreakUiMode::WorstCase,
                    "DeepSeek-V4.1-Flash-1214-UD-IQ1_M (64GB+ Workstation Quant)",
                    "Qwen3-8B-Q4",
                )
                .into(),
                detail: "~5.4 GB in memory".into(),
            },
        });
        let wheel_platform = WheelPlatform::current();
        let pinned_sphere_apps = self.command_wheel_state(cx).pinned_sphere_apps;
        let local_ready = !self.service.workspace_agent_snapshot().missing_local_model;
        let wheel_ctx = CommandWheelContext {
            profile: from_core_profile(sess.security_profile),
            offline_session_enforced: sess.offline_session_enforced,
            local_ready,
            connected_apps_count: if break_mode == BreakUiMode::One { 1 } else { 3 },
            apps_paused: sess.apps_paused,
            pending_proposals_count: pending_proposals,
            platform: wheel_platform,
            pinned_sphere_apps,
            darkbloom_available: wheel_platform == WheelPlatform::MacOs,
            ..CommandWheelContext::default()
        }
        .with_hidden_spheres(&hidden_spheres);
        let wheel_snapshot = RadialCommandWheelSnapshot::build(&wheel_ctx);
        let ksni_tray = LinuxKsniTrayModel::build(
            &wheel_snapshot.hub_title,
            sess.apps_paused,
            door_port,
            sess.locked,
            !sess.offline_session_enforced
                && sess.security_profile == SecurityProfile::PrivateCloud,
        );
        let break_btns = seg_btns(
            BreakUiMode::ALL
                .iter()
                .copied()
                .map(|m| (m, m.id().to_owned(), m.label())),
            break_mode,
            cx,
            |this, mode, _, cx| this.update_settings_ui(cx, |s| s.set_break_ui_mode(mode)),
        );
        let mig_rows = self.render_developer_migration_rows(
            narrow,
            mig_platform,
            (mig_dev_ns, mig_locked, mig_simulated),
            mig_report,
            cx,
        );
        let chrome_rows = self.render_developer_chrome_rows(
            (narrow, sess.locked),
            &tray_preview,
            &wheel_snapshot,
            (tripwire_active, tripwire_gen),
            &chrome_slots,
            cx,
        );

        settings_pane("settings-pane-developer")
            .child(settings_section(
                "settings-group-break-ui",
                "BreakUI Worst-Case Stress Mode (Dev-Only)",
                Some(
                    "Swaps realistic worst-case, empty, singular, and 1,050-row virtualized datasets at the data boundary."
                        .into(),
                ),
                [
                    wide_row(
                        narrow,
                        "Active Dataset Fixture",
                        &format!("Current mode: {}", break_mode.label()),
                        break_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "320px Narrow Pane Stress Preview",
                        "Tests worst-case stacked layout without clipping or horizontal scroll.",
                        self.ui_switch(
                            "dev-narrow-320",
                            narrow_preview,
                            "320px narrow pane stress preview",
                            |s, v| s.d.narrow_preview_320 = v,
                            cx,
                        ),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(settings_section(
                "settings-group-migration",
                "Lossless Legacy Migration Dry-Run Inspector",
                Some(
                    "Read-only scan across macOS (.conversation + 14 Keychain services + vaults) \
                     and Windows/Linux (chat-history.sqlite3)."
                        .into(),
                ),
                mig_rows,
                cx,
            ))
            .child(section_sub(
                "Shell Chrome, 6-Sector Command Wheel & Cached Transient Handles",
                format!(
                    "macOS bridges: {} App Intents + {} AppleScript verbs · Linux ksni zero-GTK3={}",
                    MACOS_APP_INTENTS.len(),
                    MACOS_APPLESCRIPT_COMMANDS.len(),
                    ksni_tray.requires_zero_gtk3
                ),
                cx,
            ))
            .when_some(chrome_notice, |el, msg| {
                el.child(banner(NoticeTone::InfoBlue, "Chrome Lifecycle", msg, cx))
            })
            .child(super::group_rows("settings-group-chrome-preview", chrome_rows, cx))
    }

    pub(super) fn render_tab_feedback(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (st, _) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (break_mode, inputs, scrubbed) = (
            st.break_ui_mode,
            st.inputs.clone(),
            st.d.feedback_scrubbed.clone(),
        );
        let fixture_draft: Option<&'static str> = match break_mode {
            BreakUiMode::WorstCase => Some(WORST_CASE_FEEDBACK),
            BreakUiMode::Empty => Some(""),
            BreakUiMode::One => Some("Single-line feedback check."),
            _ => None,
        };
        let draft = fixture_draft
            .map(str::to_owned)
            .unwrap_or_else(|| st.draft(SettingsInputField::FeedbackBody).to_owned());

        let input_el: AnyElement = if break_mode == BreakUiMode::Normal {
            self.native_input(SettingsInputField::FeedbackBody, inputs.as_ref(), true, cx)
        } else {
            quiet_value(
                if draft.is_empty() {
                    "Empty feedback draft (BreakUI Empty)".to_owned()
                } else {
                    middle_truncate(&draft, if narrow { 32 } else { 72 })
                },
                cx,
            )
            .into_any_element()
        };

        let mut form_rows = vec![wide_row(
            narrow,
            "Report Draft",
            "Type or paste your report; click Scrub Preview to strip secrets locally.",
            wrap_bar().child(input_el).child(self.action_btn(
                "settings-feedback-scrub",
                "Scrub Preview",
                BtnStyle::Primary,
                false,
                move |this, _, cx| {
                    let db = this.service.db_path();
                    SettingsGlobal::scrub_live_feedback(&this.window_id, &db, fixture_draft, cx);
                    cx.notify();
                },
                cx,
            )),
            cx,
        )];
        if let Some((clean, hit_count)) = scrubbed {
            let copy_clean = clean.clone();
            form_rows.push(row(
                narrow,
                if hit_count == 0 {
                    "No secrets detected in draft".into()
                } else {
                    format!(
                        "Scrubbed {} locally",
                        human_plural(hit_count, "secret", "secrets")
                    )
                },
                "Safe preview (never sent automatically; copy and review first).",
                btn_pair(
                    quiet_value("Local Privacy Shield", cx),
                    self.action_btn(
                        "settings-feedback-copy-scrubbed",
                        "Copy Scrubbed",
                        BtnStyle::Default,
                        false,
                        move |this, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_clean.clone()));
                            this.update_settings_ui(cx, |s| {
                                s.d.status_banner =
                                    Some("Copied scrubbed feedback to clipboard.".into());
                            });
                        },
                        cx,
                    ),
                )
                .gap_2(),
                cx,
            ));
            form_rows.push(md_preview_row("feedback-scrubbed-preview", clean));
        }

        let link_rows: Vec<AnyElement> = SUPPORT_LINKS
            .iter()
            .map(|&(id, title, sub, btn_label, url)| {
                self.ext_link_row(narrow, (id, title, sub, btn_label, url), cx)
            })
            .collect();

        settings_pane("settings-pane-feedback")
            .child(settings_section(
                "settings-group-feedback-form",
                "Secret-Scrubbed Feedback & Bug Report",
                Some(
                    "Cloak scrubs API keys, private keys, and paths locally before you copy or post."
                        .into(),
                ),
                form_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-feedback-links",
                "Public Support Channels",
                None,
                link_rows,
                cx,
            ))
            .child(banner(
                NoticeTone::Neutral,
                "Public Channels Notice",
                "Patchbay and GitHub are public. Leave out recovery phrases, keys, wallet addresses, and chat transcripts.",
                cx,
            ))
    }
}
