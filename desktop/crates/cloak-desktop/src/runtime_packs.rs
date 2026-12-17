//! Unified runtime-pack engine shared by `Settings -> Advanced -> Runtime Packs` and
//! `Local -> Offline Packs`.

use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;
use cloak_core::TorSocksResolver;
use cloak_core::app_platform::{DEFAULT_JOURNAL_MAX_BYTES, read_bounded_json};
use cloak_core::models::OFFLINE_DATASETS_JSON;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::locate_bundled_manifest;
use cloak_core::state::constant_time_eq;
#[cfg(windows)]
use cloak_core::storage::set_owner_only_file_permissions;
use cloak_core::storage::{
    create_new_owner_only_file, make_owner_only_dir, reject_symlink_path, spawn_managed_child,
};
#[cfg(unix)]
use cloak_core::storage::{default_runtime_dir, unix_socket_owned_by_self};
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_core::trust_bundle::sha256_file_hex;
use cloak_desktop_service::domains::workspace_agent::execution_guest::manifest::{
    bundled_manifest_has_matching_linux_vm_pack, is_macos_arm64_pin, is_valid_sha256_hex,
    resolve_non_symlink_path, target_matches,
};
use cloak_desktop_service::domains::workspace_agent::execution_guest::{
    HostIsolatedCheckAvailability, current_host_has_execution_backend,
    current_host_supports_isolated_checks, host_isolated_check_availability,
    static_linux_vm_pack_availability,
};
use cloak_desktop_service::{DesktopService, ServiceSnapshot};
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, banner, btn, ensure_global_window_eviction, format_bytes,
    middle_truncate, window_mount_hook,
};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_PACK_ARCHIVE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_PACK_SCAN_ENTRIES: usize = 4096;
const MAX_TAR_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const RELEASES_FALLBACK_URL: &str = "https://github.com/regents-ai/cloak/releases";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimePackGroup {
    LocalAi,
    PrivateCloudSandbox,
    PrivateMoney,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimePackSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub group: RuntimePackGroup,
    pub size_bytes: u64,
    pub requires_tor: bool,
    pub note: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackPolicy {
    pub profile: SecurityProfile,
    pub offline: bool,
    pub tor_available: bool,
    pub locked: bool,
}

impl PackPolicy {
    pub(crate) fn from_session(s: &AppSession) -> Self {
        Self {
            profile: s.security_profile,
            offline: s.offline_session_enforced,
            tor_available: s.tor_available,
            locked: s.locked,
        }
    }

    fn from_snapshot(s: &ServiceSnapshot) -> Self {
        Self {
            profile: s.security_profile,
            offline: s.offline_session_enforced,
            tor_available: s.tor_available,
            locked: s.locked,
        }
    }

    pub(crate) fn downloads_allowed(self) -> bool {
        !self.offline && self.profile != SecurityProfile::LocalOnly
    }

    pub(crate) fn requires_tor_for(self, pack: RuntimePackSpec) -> bool {
        pack.requires_tor || self.profile == SecurityProfile::AnonCloud
    }
}

const fn pack(
    id: &'static str,
    title: &'static str,
    group: RuntimePackGroup,
    mb: u64,
    requires_tor: bool,
    note: &'static str,
) -> RuntimePackSpec {
    RuntimePackSpec {
        id,
        title,
        group,
        size_bytes: mb * 1024 * 1024,
        requires_tor,
        note,
    }
}

const RUNTIME_PACK_CATALOG: &[RuntimePackSpec] = &[
    pack(
        "vmlx",
        "Apple Silicon MLX Engine",
        RuntimePackGroup::LocalAi,
        184,
        false,
        "High-throughput local Metal inference on Apple Silicon.",
    ),
    pack(
        "linux_vm",
        "Execution-Only Linux Guest Pack",
        RuntimePackGroup::PrivateCloudSandbox,
        312,
        false,
        "Networkless kernel + initramfs for isolated project checks.",
    ),
    pack(
        "orbio_incognito",
        "Orbio Incognito Runtime",
        RuntimePackGroup::PrivateCloudSandbox,
        92,
        false,
        "Attested Orbio private enclave transport helper.",
    ),
    pack(
        "anon_funds_ppv2",
        "Privacy Pools v2 Prover",
        RuntimePackGroup::PrivateMoney,
        145,
        true,
        "On-demand Groth16 association-set prover downloaded over Tor.",
    ),
    pack(
        "anon_funds_zcash",
        "Zcash Orchard + Sapling Pack",
        RuntimePackGroup::PrivateMoney,
        210,
        true,
        "Isolated shielded ZEC wallet prover downloaded over Tor.",
    ),
    pack(
        "anon_funds_aztec",
        "Aztec Barretenberg Prover",
        RuntimePackGroup::PrivateMoney,
        268,
        true,
        "Opt-in zk.money preview prover downloaded over Tor.",
    ),
];

pub(crate) const fn catalog() -> &'static [RuntimePackSpec] {
    RUNTIME_PACK_CATALOG
}

pub(crate) fn find_spec(id: &str) -> Option<RuntimePackSpec> {
    catalog().iter().copied().find(|p| p.id == id)
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RuntimeManifestDoc {
    #[serde(default, alias = "targetOs")]
    target_os: Option<String>,
    #[serde(default, alias = "targetArch")]
    target_arch: Option<String>,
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
    #[serde(default, alias = "targetOs")]
    target_os: Option<String>,
    #[serde(default, alias = "targetArch")]
    target_arch: Option<String>,
    #[serde(default, alias = "archiveUrl")]
    archive_url: String,
    #[serde(default, alias = "archiveSize")]
    archive_size: u64,
    #[serde(default, alias = "archiveSha256")]
    archive_sha256: String,
    #[serde(default)]
    parts: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDatasetScanEntry {
    id: String,
    #[serde(default)]
    files: Vec<RawDatasetScanFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDatasetScanFile {
    #[serde(default)]
    installed_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RuntimePackStatus {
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
    Removing,
    Downloading {
        bytes_done: u64,
        total_bytes: u64,
        via_tor: bool,
    },
    Error(String),
}

impl RuntimePackStatus {
    pub(crate) fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Removing | Self::Downloading { .. }
        )
    }

    pub(crate) fn is_on_disk(&self) -> bool {
        matches!(
            self,
            Self::InstalledUnverified { .. } | Self::InstalledVerified { .. }
        )
    }

    pub(crate) fn needs_reinstall(&self) -> bool {
        matches!(self, Self::InstalledNeedsReinstall { .. })
    }

    pub(crate) fn bytes_on_disk(&self) -> Option<u64> {
        match self {
            Self::InstalledUnverified { bytes_on_disk }
            | Self::InstalledVerified { bytes_on_disk, .. }
            | Self::InstalledNeedsReinstall { bytes_on_disk, .. } => Some(*bytes_on_disk),
            _ => None,
        }
    }

    pub(crate) fn status_label(&self) -> String {
        match self {
            Self::NotInstalled => "Not Installed".into(),
            Self::InstalledUnverified { bytes_on_disk } => {
                format!("Installed (Unverified · {})", format_bytes(*bytes_on_disk))
            }
            Self::InstalledVerified {
                bytes_on_disk,
                sha_prefix,
            } => format!(
                "Installed (Verified {sha_prefix}… · {})",
                format_bytes(*bytes_on_disk)
            ),
            Self::InstalledNeedsReinstall { bytes_on_disk, .. } => {
                format!("Needs Reinstall ({})", format_bytes(*bytes_on_disk))
            }
            Self::Checking => "Checking…".into(),
            Self::Removing => "Removing…".into(),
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

#[derive(Debug, Clone)]
pub(crate) struct PackCardMeta {
    pub installed_files: usize,
    pub total_files: usize,
    pub source_url: String,
}

pub(crate) struct PackDiskCatalogScan {
    pub statuses: BTreeMap<&'static str, RuntimePackStatus>,
    pub card_meta: BTreeMap<&'static str, PackCardMeta>,
    pub dataset_installed: BTreeMap<String, usize>,
}

pub(crate) struct RuntimePacksSnapshot {
    pub statuses: BTreeMap<&'static str, RuntimePackStatus>,
    pub card_meta: BTreeMap<&'static str, PackCardMeta>,
    pub dataset_installed: BTreeMap<String, usize>,
    pub cancelled_any: bool,
}

pub(crate) struct RuntimePackActionView {
    pub needs_reinstall: bool,
    pub is_busy: bool,
    removing: bool,
    pub can_act: bool,
    pub can_remove: bool,
    pub button_label: &'static str,
    pub status_label: String,
    pub detail: String,
    pub summary_note: String,
}

pub(crate) fn pack_supported_on_host(pack_id: &str) -> bool {
    pack_id != "linux_vm"
        || current_host_supports_isolated_checks()
        || (current_host_has_execution_backend() && bundled_manifest_has_matching_linux_vm_pack())
}

pub(crate) fn pack_action_view(
    pack: RuntimePackSpec,
    st: &RuntimePackStatus,
    policy: PackPolicy,
) -> RuntimePackActionView {
    let availability = (pack.id == "linux_vm").then(static_linux_vm_pack_availability);
    pack_action_view_for_availability(pack, st, policy, availability.as_ref())
}

pub(crate) fn pack_action_view_for_availability(
    pack: RuntimePackSpec,
    st: &RuntimePackStatus,
    policy: PackPolicy,
    linux_vm_availability: Option<&HostIsolatedCheckAvailability>,
) -> RuntimePackActionView {
    let (on_disk, needs_reinstall) = (st.is_on_disk(), st.needs_reinstall());
    let has_disk_files = on_disk || needs_reinstall;
    let can_remove = !policy.locked && !st.is_busy() && has_disk_files;
    let (downloads_allowed, needs_tor_now) =
        (policy.downloads_allowed(), policy.requires_tor_for(pack));
    let blocked_avail = linux_vm_availability.filter(|a| !a.can_download_pack());
    let can_act = if blocked_avail.is_some() {
        !policy.locked && on_disk
    } else {
        !policy.locked
            && (on_disk || (downloads_allowed && (!needs_tor_now || policy.tor_available)))
    };
    let blocked_tag = blocked_avail.map(|avail| match avail {
        HostIsolatedCheckAvailability::PackNotPublishedYet(_) => "Not yet published",
        HostIsolatedCheckAvailability::SupportedNeedsHostPrereq(_) => "Prerequisite needed",
        HostIsolatedCheckAvailability::UnsupportedHost(reason)
            if reason.contains("Apple Silicon") =>
        {
            "Apple Silicon only"
        }
        _ => "Unsupported host",
    });
    let status_label = if let Some(tag) = blocked_tag
        && !has_disk_files
        && !st.is_busy()
        && !matches!(st, RuntimePackStatus::Error(_))
    {
        tag.to_owned()
    } else {
        st.status_label()
    };
    let summary_note = match st {
        RuntimePackStatus::Error(err) => middle_truncate(err, 88),
        RuntimePackStatus::InstalledNeedsReinstall { .. } if blocked_avail.is_some() => {
            "Existing guest files do not match this host or build; use Remove to free space.".into()
        }
        RuntimePackStatus::InstalledNeedsReinstall { reason, .. } => middle_truncate(reason, 88),
        _ if blocked_avail.is_some() => format!(
            "{} File review, apply, and undo stay available.",
            blocked_avail
                .and_then(HostIsolatedCheckAvailability::unavailable_message)
                .unwrap_or_default()
        ),
        RuntimePackStatus::InstalledVerified { .. }
        | RuntimePackStatus::InstalledUnverified { .. } => pack.note.to_owned(),
        _ => format!("~{} · {}", format_bytes(pack.size_bytes), pack.note),
    };
    let detail = format!("{status_label} · {summary_note}");
    let button_label = if on_disk {
        "Verify Disk"
    } else if let Some(tag) = blocked_tag {
        tag
    } else if policy.offline {
        "Paused (Offline)"
    } else if !downloads_allowed {
        "Local only"
    } else if needs_tor_now && !policy.tor_available {
        "Requires Tor"
    } else if needs_reinstall {
        "Reinstall"
    } else if needs_tor_now {
        "Install over Tor"
    } else {
        "Verify / Install"
    };
    RuntimePackActionView {
        needs_reinstall,
        is_busy: st.is_busy(),
        removing: matches!(st, RuntimePackStatus::Removing),
        can_act,
        can_remove,
        button_label,
        status_label,
        detail,
        summary_note,
    }
}

fn job_allowed_under_policy(
    is_network_download: bool,
    requires_tor: bool,
    via_tor: bool,
    policy: PackPolicy,
) -> bool {
    if policy.locked {
        return false;
    }
    if !is_network_download {
        return true;
    }
    if !policy.downloads_allowed() || (via_tor && !policy.tor_available) {
        return false;
    }
    let live_needs_tor = requires_tor || policy.profile == SecurityProfile::AnonCloud;
    !live_needs_tor || (via_tor && policy.tor_available)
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

#[derive(Default)]
struct WindowRuntimePacksState {
    policy_gen: u64,
    next_pack_gen: u64,
    last_locked: bool,
    scanned_dir: Option<PathBuf>,
    statuses: BTreeMap<&'static str, RuntimePackStatus>,
    card_meta: BTreeMap<&'static str, PackCardMeta>,
    dataset_installed: BTreeMap<String, usize>,
    active_jobs: BTreeMap<&'static str, ActivePackJob>,
    last_notice: Option<String>,
}

cloak_ui_kit::impl_window_store_global!(pub(crate) RuntimePacksGlobal, WindowRuntimePacksState);

impl RuntimePacksGlobal {
    fn pack_in_use(data_dir: &Path, pack_id: &str, cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|g| {
            g.inner.windows.values().any(|state| {
                state
                    .scanned_dir
                    .as_deref()
                    .is_none_or(|dir| dir == data_dir)
                    && state.active_jobs.contains_key(pack_id)
            })
        })
    }

    fn get_win<'a>(cx: &'a App, window_id: &str) -> Option<&'a WindowRuntimePacksState> {
        cx.try_global::<Self>()
            .and_then(|g| g.inner.windows.get(window_id))
    }

    fn update_win<R>(
        cx: &mut App,
        window_id: &str,
        f: impl FnOnce(&mut WindowRuntimePacksState) -> R,
    ) -> R {
        cx.default_global::<Self>();
        cx.update_global::<Self, R>(|g, _| f(g.inner.entry_mut(window_id)))
    }

    pub(crate) fn sync_and_snapshot(
        window_id: &str,
        data_dir: &Path,
        policy: PackPolicy,
        cx: &mut App,
    ) -> RuntimePacksSnapshot {
        Self::update_win(cx, window_id, |st| {
            let mut cancelled_any = false;
            if st.scanned_dir.as_deref() != Some(data_dir) {
                cancelled_any |= !st.active_jobs.is_empty();
                st.policy_gen = st.policy_gen.saturating_add(1);
                st.active_jobs.clear();
                let fresh = scan_all_packs_and_datasets_readonly(data_dir);
                st.statuses = fresh.statuses;
                st.card_meta = fresh.card_meta;
                st.dataset_installed = fresh.dataset_installed;
                st.scanned_dir = Some(data_dir.to_path_buf());
            }
            if policy.locked && !st.last_locked {
                st.last_notice = None;
            }
            let to_cancel: Vec<&'static str> = st
                .active_jobs
                .iter()
                .filter(|(_, job)| {
                    !job_allowed_under_policy(
                        job.is_network_download,
                        job.requires_tor,
                        job.via_tor,
                        policy,
                    )
                })
                .map(|(&id, _)| id)
                .collect();
            if !to_cancel.is_empty() {
                cancelled_any = true;
                let fresh = scan_all_packs_and_datasets_readonly(data_dir);
                for id in to_cancel {
                    st.active_jobs.remove(id);
                    st.statuses.insert(
                        id,
                        fresh
                            .statuses
                            .get(id)
                            .cloned()
                            .unwrap_or(RuntimePackStatus::NotInstalled),
                    );
                    if let Some(m) = fresh.card_meta.get(id) {
                        st.card_meta.insert(id, m.clone());
                    }
                }
                if !policy.locked {
                    st.last_notice = Some(
                        "Cancelled active runtime pack operation due to security policy change."
                            .into(),
                    );
                }
            }
            st.last_locked = policy.locked;
            RuntimePacksSnapshot {
                statuses: st.statuses.clone(),
                card_meta: st.card_meta.clone(),
                dataset_installed: st.dataset_installed.clone(),
                cancelled_any,
            }
        })
    }

    pub(crate) fn bind_window_lifecycle(
        window_id: &str,
        session_entity: &Entity<AppSession>,
        window: &mut Window,
        cx: &mut Context<WorkspaceWindow>,
    ) {
        let live_win_id = window.window_handle().window_id();
        if cx
            .try_global::<Self>()
            .and_then(|g| g.inner.bound_windows.get(window_id))
            == Some(&live_win_id)
        {
            return;
        }
        ensure_global_window_eviction::<WindowRuntimePacksState, Self>(window_id, window, cx);
        let session_sub = cx.observe(session_entity, |this, s, cx| {
            let policy = PackPolicy::from_session(s.read(cx));
            let data_dir = this.service.data_dir();
            if Self::sync_and_snapshot(&this.window_id, &data_dir, policy, cx).cancelled_any {
                cx.notify();
            }
        });
        cx.update_global::<Self, _>(|g, _| g.inner.add_subscription(window_id, session_sub));
    }

    pub(crate) fn notice(window_id: &str, cx: &App) -> Option<String> {
        Self::get_win(cx, window_id).and_then(|st| st.last_notice.clone())
    }

    pub(crate) fn clear_notice(window_id: &str, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.update_global::<Self, _>(|g, _| {
                if let Some(st) = g.inner.windows.get_mut(window_id) {
                    st.last_notice = None;
                }
            });
        }
    }

    fn rescan_idle_packs(window_id: &str, data_dir: &Path, cx: &mut App) {
        let fresh = scan_all_packs_and_datasets_readonly(data_dir);
        Self::update_win(cx, window_id, |st| {
            st.scanned_dir = Some(data_dir.to_path_buf());
            st.dataset_installed = fresh.dataset_installed;
            for (id, disk_st) in fresh.statuses {
                if !st.active_jobs.contains_key(id) {
                    st.statuses.insert(id, disk_st);
                }
            }
            for (id, meta) in fresh.card_meta {
                st.card_meta.insert(id, meta);
            }
        });
    }

    fn cancel_pack(window_id: &str, data_dir: &Path, pack_id: &'static str, cx: &mut App) {
        let (disk_st, meta) = inspect_single_pack_and_meta_readonly(data_dir, pack_id);
        if cx.has_global::<Self>() {
            cx.update_global::<Self, _>(|g, _| {
                if let Some(st) = g.inner.windows.get_mut(window_id) {
                    st.active_jobs.remove(pack_id);
                    st.statuses.insert(pack_id, disk_st);
                    st.card_meta.insert(pack_id, meta);
                }
            });
        }
    }

    fn is_job_current(
        window_id: &str,
        pack_id: &'static str,
        policy_gen: u64,
        pack_gen: u64,
        cx: &App,
    ) -> bool {
        Self::get_win(cx, window_id).is_some_and(|st| {
            st.policy_gen == policy_gen
                && st
                    .active_jobs
                    .get(pack_id)
                    .is_some_and(|job| job.pack_gen == pack_gen)
        })
    }
}

#[derive(Clone, Copy)]
enum PackRequest {
    CheckOrInstall { force_reinstall: bool },
    Remove,
}

enum PackWorkerEvent {
    Progress {
        bytes_done: u64,
        total_bytes: u64,
        via_tor: bool,
    },
    Finished {
        status: RuntimePackStatus,
        meta: PackCardMeta,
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
        | "tor" | "near" | "sender" | "zama_node" | "firecracker" | "check_service"
        | "cloak_check_host" => 0o755,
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
        "linux_vm" => {
            if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
                &[("kernel", "guest/vmlinux"), ("initrd", "guest/initrd.gz")]
            } else {
                &[("kernel", "guest/Image"), ("initrd", "guest/initrd.gz")]
            }
        }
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

pub(crate) fn is_safe_rel_path(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.trim().is_empty()
        && !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Loads the signed bundled `manifest.json` read-only. Release builds never trust a writable
/// `data_dir/manifest.json` over the signed bundle; debug builds permit a `data_dir/manifest.json`
/// fallback only when no bundled manifest exists.
fn load_runtime_manifest_readonly(data_dir: &Path) -> Option<(PathBuf, RuntimeManifestDoc)> {
    if let Some(raw) = locate_bundled_manifest(std::env::current_exe().ok().as_deref()) {
        let clean = resolve_non_symlink_path(&raw).ok()?;
        let doc = read_bounded_json::<RuntimeManifestDoc>(&clean, DEFAULT_JOURNAL_MAX_BYTES)
            .ok()
            .flatten()?;
        return Some((clean, doc));
    }
    #[cfg(debug_assertions)]
    {
        let dev = data_dir.join("manifest.json");
        reject_symlink_path(&dev).ok()?;
        let doc = read_bounded_json::<RuntimeManifestDoc>(&dev, DEFAULT_JOURNAL_MAX_BYTES)
            .ok()
            .flatten()?;
        Some((dev, doc))
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = data_dir;
        None
    }
}

pub(crate) fn safe_regular_file_size(path: &Path) -> Option<u64> {
    reject_symlink_path(path).ok()?;
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.file_type().is_file())
        .map(|m| m.len())
}

fn perm_denied(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, e.to_string())
}

fn walk_pack_tree(root: &Path, strict_symlinks: bool) -> io::Result<u64> {
    reject_symlink_path(root).map_err(perm_denied)?;
    if !root.is_dir() {
        return Ok(0);
    }
    let (mut total, mut visited, mut stack) = (0u64, 0usize, vec![root.to_path_buf()]);
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            if strict_symlinks {
                return Err(io::Error::other("could not read extracted pack directory"));
            }
            continue;
        };
        for entry in rd {
            visited += 1;
            if visited > MAX_PACK_SCAN_ENTRIES {
                return if strict_symlinks {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "extracted pack exceeded file entry safety limit",
                    ))
                } else {
                    Ok(total)
                };
            }
            let path = match entry {
                Ok(e) => e.path(),
                Err(e) if strict_symlinks => return Err(e),
                Err(_) => continue,
            };
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) if strict_symlinks => return Err(e),
                Err(_) => continue,
            };
            if meta.file_type().is_symlink() {
                if strict_symlinks {
                    return Err(perm_denied("extracted archive contained a symlink"));
                }
                continue;
            }
            if meta.file_type().is_dir() {
                stack.push(path);
            } else if meta.file_type().is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Ok(total)
}

fn linux_vm_manifest_target_matches(
    doc: &RuntimeManifestDoc,
    pack: Option<&RuntimeManifestPack>,
) -> bool {
    if !current_host_has_execution_backend() {
        return false;
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (root_compat, root_explicit) = target_matches(
        doc.target_os.as_deref(),
        doc.target_arch.as_deref(),
        os,
        arch,
    );
    if !root_compat {
        return false;
    }
    let (pack_compat, pack_explicit) = match pack {
        Some(p) => target_matches(
            p.target_os.as_deref().or(doc.target_os.as_deref()),
            p.target_arch.as_deref().or(doc.target_arch.as_deref()),
            os,
            arch,
        ),
        None => (true, false),
    };
    pack_compat && (current_host_supports_isolated_checks() || root_explicit || pack_explicit)
}

fn is_incompatible_macos_arm64_pin(sha_lower: &str) -> bool {
    cfg!(target_arch = "x86_64") && is_macos_arm64_pin(sha_lower)
}

fn resolve_pack_part_specs(
    pack_id: &str,
    manifest: Option<&RuntimeManifestDoc>,
) -> Vec<(String, String, Option<String>)> {
    if let Some(doc) = manifest {
        let pack_entry = doc.runtime_packs.iter().find(|p| p.id == pack_id);
        let entry_allowed =
            pack_id != "linux_vm" || linux_vm_manifest_target_matches(doc, pack_entry);
        if entry_allowed {
            let part_names: Vec<String> = pack_entry
                .map(|p| p.parts.clone())
                .filter(|parts| !parts.is_empty())
                .unwrap_or_else(|| {
                    default_pack_parts(pack_id)
                        .iter()
                        .map(|(n, _)| (*n).to_owned())
                        .collect()
                });
            let pinned: Vec<_> = part_names
                .iter()
                .filter_map(|name| {
                    doc.pins
                        .iter()
                        .find(|pin| pin.part == *name && is_safe_rel_path(&pin.path))
                        .map(|pin| {
                            let sha = is_valid_sha256_hex(&pin.sha256)
                                .then(|| pin.sha256.trim().to_ascii_lowercase())
                                .filter(|s| {
                                    pack_id != "linux_vm" || !is_incompatible_macos_arm64_pin(s)
                                });
                            (pin.part.clone(), pin.path.clone(), sha)
                        })
                })
                .collect();
            if !pinned.is_empty() && pinned.len() == part_names.len() {
                return pinned;
            }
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
    if let Some(bundled) = bundle_dir.map(|d| d.join(rel_path))
        && let Some(sz) = safe_regular_file_size(&bundled)
    {
        return Some((bundled, sz));
    }
    let root = if is_directory_pack(pack_id) {
        "runtime-packs"
    } else {
        "runtimes"
    };
    let installed = data_dir.join(root).join(rel_path);
    safe_regular_file_size(&installed).map(|sz| (installed, sz))
}

struct PackDiskScan {
    total_parts: usize,
    present_files: Vec<(PathBuf, u64, Option<String>)>,
    total_bytes: u64,
    mismatched_kernel_name: bool,
}

fn scan_pack_disk_parts(
    data_dir: &Path,
    pack_id: &str,
    manifest_pair: Option<&(PathBuf, RuntimeManifestDoc)>,
) -> PackDiskScan {
    let bundle_dir = manifest_pair
        .and_then(|(p, _)| p.parent())
        .filter(|d| *d != data_dir);
    let parts = resolve_pack_part_specs(pack_id, manifest_pair.map(|(_, m)| m));
    let total_parts = parts.len();
    let mut mismatched_kernel_name = false;
    let present_files: Vec<_> = parts
        .iter()
        .filter_map(|(part, rel, sha)| {
            locate_existing_part_file(data_dir, bundle_dir, pack_id, rel)
                .map(|(path, sz)| (path, sz, sha.clone()))
                .or_else(|| {
                    if pack_id != "linux_vm" || part != "kernel" {
                        return None;
                    }
                    let alt = match rel.as_str() {
                        "guest/vmlinux" => "guest/Image",
                        "guest/Image" => "guest/vmlinux",
                        _ => return None,
                    };
                    let (path, sz) = locate_existing_part_file(data_dir, bundle_dir, pack_id, alt)?;
                    if sha.is_some() {
                        mismatched_kernel_name = true;
                    }
                    Some((path, sz, None))
                })
        })
        .collect();
    let dir_bytes = if is_directory_pack(pack_id) && present_files.len() == total_parts {
        walk_pack_tree(&data_dir.join("runtime-packs").join(pack_id), false).unwrap_or(0)
    } else {
        0
    };
    let part_bytes: u64 = present_files.iter().map(|(_, sz, _)| *sz).sum();
    PackDiskScan {
        total_parts,
        present_files,
        total_bytes: part_bytes.max(dir_bytes),
        mismatched_kernel_name,
    }
}

fn status_from_scan(scan: &PackDiskScan) -> RuntimePackStatus {
    if scan.total_parts > 0 && scan.present_files.len() == scan.total_parts {
        RuntimePackStatus::InstalledUnverified {
            bytes_on_disk: scan.total_bytes,
        }
    } else {
        RuntimePackStatus::NotInstalled
    }
}

fn card_meta_from_scan(
    pack_id: &str,
    scan: &PackDiskScan,
    manifest_pair: Option<&(PathBuf, RuntimeManifestDoc)>,
) -> PackCardMeta {
    let source_url = manifest_pair
        .as_ref()
        .and_then(|(_, doc)| {
            doc.runtime_packs
                .iter()
                .find(|p| p.id == pack_id)
                .filter(|p| pack_id != "linux_vm" || linux_vm_manifest_target_matches(doc, Some(p)))
        })
        .map(|p| p.archive_url.trim().to_owned())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| RELEASES_FALLBACK_URL.to_owned());
    PackCardMeta {
        installed_files: scan.present_files.len(),
        total_files: scan.total_parts,
        source_url,
    }
}

fn inspect_single_pack_and_meta_readonly(
    data_dir: &Path,
    pack_id: &str,
) -> (RuntimePackStatus, PackCardMeta) {
    let manifest_pair = load_runtime_manifest_readonly(data_dir);
    let scan = scan_pack_disk_parts(data_dir, pack_id, manifest_pair.as_ref());
    (
        status_from_scan(&scan),
        card_meta_from_scan(pack_id, &scan, manifest_pair.as_ref()),
    )
}

pub(crate) fn inspect_single_pack_readonly(data_dir: &Path, pack_id: &str) -> RuntimePackStatus {
    inspect_single_pack_and_meta_readonly(data_dir, pack_id).0
}

pub(crate) fn scan_offline_datasets_readonly(data_dir: &Path) -> BTreeMap<String, usize> {
    let offline_root = data_dir.join("offline-data");
    let mut out = BTreeMap::new();
    let Ok(datasets) = serde_json::from_str::<Vec<RawDatasetScanEntry>>(OFFLINE_DATASETS_JSON)
    else {
        return out;
    };
    for ds in datasets {
        if !is_safe_rel_path(&ds.id) {
            continue;
        }
        let dir = offline_root.join(&ds.id);
        let count = ds
            .files
            .iter()
            .filter(|f| {
                is_safe_rel_path(&f.installed_name)
                    && safe_regular_file_size(&dir.join(&f.installed_name)).is_some()
            })
            .count();
        out.insert(ds.id, count);
    }
    out
}

/// Single-pass read-only scan of all cataloged runtime packs (status + card metadata) and
/// `<data_dir>/offline-data` datasets.
pub(crate) fn scan_all_packs_and_datasets_readonly(data_dir: &Path) -> PackDiskCatalogScan {
    let manifest_pair = load_runtime_manifest_readonly(data_dir);
    let (mut statuses, mut card_meta) = (BTreeMap::new(), BTreeMap::new());
    for spec in catalog() {
        let scan = scan_pack_disk_parts(data_dir, spec.id, manifest_pair.as_ref());
        statuses.insert(spec.id, status_from_scan(&scan));
        card_meta.insert(
            spec.id,
            card_meta_from_scan(spec.id, &scan, manifest_pair.as_ref()),
        );
    }
    PackDiskCatalogScan {
        statuses,
        card_meta,
        dataset_installed: scan_offline_datasets_readonly(data_dir),
    }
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
        let valid = !trimmed.is_empty() && is_valid_owned_unix_socket(sock);
        #[cfg(not(unix))]
        let valid = !trimmed.is_empty() && sock.exists();
        if valid {
            return Some(trimmed.to_owned());
        }
    }
    #[cfg(unix)]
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
    #[cfg(not(unix))]
    let _ = data_dir;
    None
}

/// Enforces Offline Session, Local-only, and mandatory Tor rules before ANY network egress.
fn check_pack_download_policy(
    pack: RuntimePackSpec,
    data_dir: &Path,
    policy: PackPolicy,
) -> Result<(bool, Option<String>), (String, bool)> {
    if policy.offline {
        return Err((
            format!(
                "Offline Session is active — blocked download for '{}' (zero network traffic).",
                pack.title
            ),
            false,
        ));
    }
    if policy.profile == SecurityProfile::LocalOnly {
        return Err((
            format!(
                "Local only mode blocks downloading '{}'. Switch to Cloud allowed to install.",
                pack.title
            ),
            false,
        ));
    }
    let must_use_tor = policy.requires_tor_for(pack);
    let tor_proxy = live_tor_socks_proxy(data_dir);
    if must_use_tor && (!policy.tor_available || tor_proxy.is_none()) {
        return Err((
            format!(
                "Start Tor before installing '{}'. Clearnet fallback is blocked for Private Money and Anonymous Cloud packs.",
                pack.title
            ),
            true,
        ));
    }
    Ok((must_use_tor, tor_proxy))
}

struct TempPathGuard(PathBuf, bool);

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        let _ = if self.1 {
            fs::remove_dir_all(&self.0)
        } else {
            fs::remove_file(&self.0)
        };
    }
}

async fn run_blocking_io<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = smol::channel::bounded::<T>(1);
    std::thread::Builder::new()
        .name("cloak-pack-io".into())
        .spawn(move || drop(tx.send_blocking(f())))
        .map_err(|e| format!("Could not start background pack worker: {e}"))?;
    rx.recv()
        .await
        .map_err(|_| "Background pack worker stopped unexpectedly.".to_string())
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    mut reader: R,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = reader
            .by_ref()
            .take(MAX_TAR_OUTPUT_BYTES)
            .read_to_end(&mut buf);
        let (mut truncated, mut drain) = (false, [0u8; 512]);
        while matches!(reader.read(&mut drain), Ok(n) if n > 0) {
            truncated = true;
        }
        (buf, truncated)
    })
}

fn run_tar_checked(args: &[&OsStr], cancel: &Arc<AtomicBool>) -> Result<String, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    #[cfg(windows)]
    let tar = {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|p| {
                p.is_absolute()
                    && matches!(p.components().next(), Some(Component::Prefix(prefix))
                        if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
            })
            .ok_or_else(|| "Could not locate the Windows system directory.".to_owned())?;
        let path = root.join("System32").join("tar.exe");
        reject_symlink_path(&path).map_err(|e| format!("Invalid system tar path: {e}"))?;
        path
    };
    #[cfg(target_os = "linux")]
    let tar = if Path::new("/usr/bin/tar").is_file() {
        "/usr/bin/tar"
    } else {
        "/bin/tar"
    };
    #[cfg(not(any(windows, target_os = "linux")))]
    let tar = "/usr/bin/tar";
    let mut cmd = Command::new(tar);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = spawn_managed_child(cmd).map_err(|e| format!("tar launch failed: {e}"))?;
    let stdout_handle = child.stdout.take().map(spawn_bounded_reader);
    let stderr_handle = child.stderr.take().map(spawn_bounded_reader);
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.map(|h| h.join());
            let _ = stderr_handle.map(|h| h.join());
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
    let (out, out_truncated) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let (err, _) = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let msg = String::from_utf8_lossy(&err).trim().to_owned();
        return Err(if msg.is_empty() {
            format!("tar exited with status {status}")
        } else {
            format!("tar failed: {msg}")
        });
    }
    if out_truncated {
        return Err("Archive listing exceeded safety output limit.".into());
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn tar_nonempty_lines(
    flag: &str,
    part_path: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<String>, String> {
    let raw = run_tar_checked(&[OsStr::new(flag), part_path.as_os_str()], cancel)?;
    let mut lines = Vec::new();
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if lines.len() >= MAX_PACK_SCAN_ENTRIES {
            return Err("Archive exceeds maximum entry safety limit.".into());
        }
        lines.push(line.to_owned());
    }
    Ok(lines)
}

fn validate_tar_archive_before_extract(
    part_path: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    for trimmed in tar_nonempty_lines("-tvzf", part_path, cancel)? {
        if !matches!(trimmed.as_bytes().first(), Some(b'-' | b'd')) {
            return Err(format!(
                "Archive contains disallowed non-regular entry: {}",
                middle_truncate(&trimmed, 72)
            ));
        }
    }
    for entry in tar_nonempty_lines("-tzf", part_path, cancel)? {
        let has_drive = entry
            .split(['/', '\\'])
            .next()
            .is_some_and(|first| first.contains(':'));
        let has_parent = entry.split(['/', '\\']).any(|seg| seg == "..");
        let has_ctrl = entry.bytes().any(|b| b < 0x20 || b == 0x7F);
        if entry.starts_with('/') || entry.starts_with('\\') || has_drive || has_parent || has_ctrl
        {
            return Err(format!(
                "Archive contains unsafe path entry: {}",
                middle_truncate(&entry, 72)
            ));
        }
    }
    Ok(())
}

fn swap_into_place(src: &Path, dest: &Path) -> io::Result<Option<PathBuf>> {
    reject_symlink_path(dest).map_err(perm_denied)?;
    let src_is_dir = fs::symlink_metadata(src)?.is_dir();
    let backup = match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_dir() != src_is_dir {
                return Err(perm_denied(format!(
                    "unexpected destination entry type at '{}'",
                    dest.display()
                )));
            }
            let name = dest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("pack-item");
            let bk_name = format!(".{name}.backup-{}", Uuid::new_v4().simple());
            let bk = dest
                .parent()
                .map_or_else(|| PathBuf::from(&bk_name), |p| p.join(&bk_name));
            fs::rename(dest, &bk)?;
            Some(bk)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    if let Err(err) = fs::rename(src, dest) {
        if let Some(ref bk) = backup {
            let _ = fs::rename(bk, dest);
        }
        return Err(err);
    }
    Ok(backup)
}

fn install_verified_staging_files(
    data_dir: &Path,
    staging_dir: &Path,
    pack_id: &str,
    required_pins: &[RuntimeManifestPin],
) -> io::Result<()> {
    walk_pack_tree(staging_dir, true)?;
    if is_directory_pack(pack_id) {
        let src = staging_dir.join(pack_id);
        if !src.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("extracted directory '{pack_id}' missing from archive"),
            ));
        }
        let root = data_dir.join("runtime-packs");
        reject_symlink_path(&root.join(pack_id))?;
        make_owner_only_dir(&root)?;
        if let Some(bk) = swap_into_place(&src, &root.join(pack_id))? {
            let _ = fs::remove_dir_all(bk);
        }
        return Ok(());
    }
    let mut pairs = Vec::with_capacity(required_pins.len());
    for pin in required_pins {
        let src = staging_dir.join(&pin.path);
        if safe_regular_file_size(&src).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("extracted file '{}' missing from archive", pin.path),
            ));
        }
        let dest = data_dir.join("runtimes").join(&pin.path);
        reject_symlink_path(&dest).map_err(perm_denied)?;
        pairs.push((src, dest));
    }
    let mut swapped: Vec<(PathBuf, Option<PathBuf>)> = Vec::with_capacity(pairs.len());
    for (src, dest) in pairs {
        match dest
            .parent()
            .map_or(Ok(()), make_owner_only_dir)
            .and_then(|()| swap_into_place(&src, &dest))
        {
            Ok(backup) => swapped.push((dest, backup)),
            Err(err) => {
                for (d, bk) in swapped.iter().rev() {
                    let _ = fs::remove_file(d);
                    if let Some(bk) = bk {
                        let _ = fs::rename(bk, d);
                    }
                }
                return Err(err);
            }
        }
    }
    for (_, bk) in swapped {
        if let Some(bk) = bk {
            let _ = fs::remove_file(bk);
        }
    }
    Ok(())
}

fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| is_non_public_ip(IpAddr::V4(v4)))
        }
    }
}

fn validate_pack_https_url(raw: &str, title: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("Refused download URL for '{title}': {why}."));
    let trimmed = raw.trim();
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return refuse("invalid characters");
    }
    let Some(after_scheme) = trimmed.strip_prefix("https://") else {
        return Err(format!("Refused non-HTTPS download URL for '{title}'."));
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return refuse("missing host or embedded credentials");
    }
    let (host_raw, port_opt) = if let Some(rest) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = rest.split_once(']') else {
            return refuse("malformed IPv6 host");
        };
        let port = match tail {
            "" => None,
            t => Some(t.strip_prefix(':').ok_or_else(|| {
                format!("Refused download URL for '{title}': malformed IPv6 authority.")
            })?),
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
        return refuse("invalid port");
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
    if let Ok(ip) = host_low.parse::<IpAddr>() {
        if is_non_public_ip(ip) {
            return Err(format!(
                "Refused non-public IP download host for '{title}'."
            ));
        }
    } else if host_low
        .split('.')
        .all(|part| match part.strip_prefix("0x") {
            Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()),
            None => part.bytes().all(|b| b.is_ascii_digit()),
        })
    {
        return refuse("use standard dotted decimal IPv4 notation");
    }
    Ok(())
}

enum PackOpOutcome {
    Early(RuntimePackStatus, String),
    Err(String),
}

impl From<String> for PackOpOutcome {
    fn from(s: String) -> Self {
        Self::Err(s)
    }
}

async fn verify_installed_parts_offline(
    pack: RuntimePackSpec,
    scan: PackDiskScan,
    cancel: Arc<AtomicBool>,
) -> (RuntimePackStatus, String) {
    let total_bytes = scan.total_bytes;
    if scan.mismatched_kernel_name {
        let reason = format!(
            concat!(
                "Installed kernel image for '{}' does not match the manifest-pinned filename ",
                "for this host. Use Remove (or Reinstall when available)."
            ),
            pack.title
        );
        return (
            RuntimePackStatus::InstalledNeedsReinstall {
                bytes_on_disk: total_bytes,
                reason: reason.clone(),
            },
            reason,
        );
    }
    if !scan.present_files.iter().all(|(_, _, sha)| sha.is_some()) {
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
    let title = pack.title;
    run_blocking_io(move || {
        let reinstall = |reason: String| {
            (
                RuntimePackStatus::InstalledNeedsReinstall {
                    bytes_on_disk: total_bytes,
                    reason: reason.clone(),
                },
                reason,
            )
        };
        let mut first_prefix = String::new();
        for (path, _, expected) in &scan.present_files {
            if cancel.load(Ordering::SeqCst) {
                return (
                    RuntimePackStatus::InstalledUnverified {
                        bytes_on_disk: total_bytes,
                    },
                    format!("Cancelled verification for '{title}'."),
                );
            }
            if reject_symlink_path(path).is_err() {
                return reinstall(format!("Refused symlink while verifying '{title}' on disk."));
            }
            let actual = match sha256_file_hex(path) {
                Ok(h) => h.to_ascii_lowercase(),
                Err(e) => {
                    return reinstall(format!("Could not read '{title}' for SHA-256 check: {e}"));
                }
            };
            if !constant_time_eq(actual.as_bytes(), expected.as_deref().unwrap_or("").as_bytes()) {
                return reinstall(format!(
                    "SHA-256 mismatch on installed files for '{title}'. Click Reinstall for a signed release."
                ));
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
    .await
    .unwrap_or_else(pack_err)
}

async fn run_pack_verify_or_install(
    pack: RuntimePackSpec,
    data_dir: PathBuf,
    service: Weak<DesktopService>,
    force_reinstall: bool,
    allow_download: bool,
    cancel: Arc<AtomicBool>,
    tx: smol::channel::Sender<PackWorkerEvent>,
) -> (RuntimePackStatus, String) {
    let manifest_pair = load_runtime_manifest_readonly(&data_dir);
    if !force_reinstall {
        let scan = scan_pack_disk_parts(&data_dir, pack.id, manifest_pair.as_ref());
        if scan.total_parts > 0 && scan.present_files.len() == scan.total_parts {
            return verify_installed_parts_offline(pack, scan, cancel).await;
        }
    }
    if !allow_download {
        return (
            RuntimePackStatus::NotInstalled,
            format!("'{}' is not installed on disk.", pack.title),
        );
    }
    match download_and_install_pack(
        pack,
        data_dir,
        service,
        manifest_pair.as_ref().map(|(_, m)| m),
        cancel,
        tx,
    )
    .await
    {
        Ok(pair) => pair,
        Err(PackOpOutcome::Early(st, msg)) => (st, msg),
        Err(PackOpOutcome::Err(msg)) => pack_err(msg),
    }
}

async fn download_and_install_pack(
    pack: RuntimePackSpec,
    data_dir: PathBuf,
    service: Weak<DesktopService>,
    manifest: Option<&RuntimeManifestDoc>,
    cancel: Arc<AtomicBool>,
    tx: smol::channel::Sender<PackWorkerEvent>,
) -> Result<(RuntimePackStatus, String), PackOpOutcome> {
    let title = pack.title;
    let doc = manifest.ok_or_else(|| {
        format!("No signed runtime manifest (`manifest.json`) is configured in this build to download '{title}'.")
    })?;
    if pack.id == "linux_vm" && !pack_supported_on_host(pack.id) {
        return Err(static_linux_vm_pack_availability()
            .unavailable_message()
            .unwrap_or_else(|| format!("Refused downloading '{title}': unsupported on this host."))
            .into());
    }
    let mpack = doc.runtime_packs.iter().find(|p| p.id == pack.id).ok_or_else(|| {
        format!("Release archive URL and pinned SHA-256 digest for '{title}' are not configured in this build's manifest yet.")
    })?;
    if pack.id == "linux_vm" && !linux_vm_manifest_target_matches(doc, Some(mpack)) {
        return Err(format!(
            "Refused downloading '{title}': manifest entry does not explicitly match {}/{}.",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
        .into());
    }
    let archive_url = mpack.archive_url.trim();
    let expected_archive_sha = mpack.archive_sha256.trim().to_ascii_lowercase();
    validate_pack_https_url(archive_url, title)?;
    if !is_valid_sha256_hex(&expected_archive_sha) {
        return Err(
            format!("Refused installing '{title}': manifest archive SHA-256 digest must be 64 hex characters.").into(),
        );
    }
    if mpack.archive_size > MAX_PACK_ARCHIVE_BYTES {
        return Err(format!(
            "Refused installing '{title}': manifest archive size exceeds {} safety cap.",
            format_bytes(MAX_PACK_ARCHIVE_BYTES)
        )
        .into());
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
        return Err(
            format!("Refused installing '{title}': manifest is missing valid SHA-256 pins for one or more pack files.").into(),
        );
    }
    if pack.id == "linux_vm"
        && required_pins
            .iter()
            .any(|p| is_incompatible_macos_arm64_pin(&p.sha256.trim().to_ascii_lowercase()))
    {
        return Err(format!(
            "Refused downloading '{title}': manifest pins match the macOS arm64 guest image, not {}.",
            std::env::consts::ARCH
        )
        .into());
    }

    let runtimes_dir = data_dir.join("runtimes");
    reject_symlink_path(&runtimes_dir).map_err(|e| e.to_string())?;
    if is_directory_pack(pack.id) {
        reject_symlink_path(&data_dir.join("runtime-packs").join(pack.id))
            .map_err(|e| e.to_string())?;
    } else {
        for pin in &required_pins {
            reject_symlink_path(&runtimes_dir.join(&pin.path)).map_err(|e| e.to_string())?;
        }
    }
    let part_path = runtimes_dir.join(format!(
        ".{}-{}.tar.gz.part",
        pack.id,
        Uuid::new_v4().simple()
    ));
    // The window owns the service. Read and drop the short-lived handle off the Tokio runtime.
    let policy = run_blocking_io(move || {
        let service = service
            .upgrade()
            .ok_or("The workspace closed before the download.")?;
        let snap = service
            .snapshot()
            .map_err(|_| "Could not verify download settings.")?;
        if snap.locked || service.has_external_readonly_host() {
            return Err("Downloads are unavailable in a locked or read-only workspace.");
        }
        Ok(PackPolicy::from_snapshot(&snap))
    })
    .await?
    .map_err(str::to_owned)?;
    let (must_use_tor, tor_proxy) = check_pack_download_policy(pack, &data_dir, policy)
        .map_err(|(msg, _)| PackOpOutcome::Err(msg))?;
    if cancel.load(Ordering::SeqCst) {
        return Err(PackOpOutcome::Early(
            inspect_single_pack_readonly(&data_dir, pack.id),
            format!("Cancelled download for '{title}'."),
        ));
    }
    reject_symlink_path(&part_path).map_err(|e| e.to_string())?;
    make_owner_only_dir(&runtimes_dir)
        .map_err(|e| format!("Could not prepare runtimes directory: {e}"))?;
    let part_file = create_new_owner_only_file(&part_path)
        .map_err(|e| format!("Could not create staging archive file: {e}"))?;
    let part_guard = Arc::new(TempPathGuard(part_path, false));
    #[cfg(windows)]
    set_owner_only_file_permissions(&part_guard.0).map_err(|e| e.to_string())?;
    let bytes_done = stream_pack_archive(
        pack,
        (&data_dir, part_file),
        (archive_url, mpack.archive_size),
        (must_use_tor, tor_proxy),
        &cancel,
        &tx,
    )
    .await?;

    let staging_dir =
        runtimes_dir.join(format!(".staging-{}-{}", pack.id, Uuid::new_v4().simple()));
    reject_symlink_path(&staging_dir).map_err(|e| e.to_string())?;
    let staging_guard = Arc::new(TempPathGuard(staging_dir, true));
    // Cancelling the async task cannot remove files still in use by the detached worker.
    let part = Arc::clone(&part_guard);
    let staging = Arc::clone(&staging_guard);
    let (data_io, sha_io) = (data_dir.clone(), expected_archive_sha.clone());
    let io_res = run_blocking_io(move || {
        extract_verify_and_install_blocking(
            pack,
            &data_io,
            &part.0,
            &staging.0,
            &sha_io,
            &required_pins,
            &cancel,
        )
    })
    .await?;
    let first_part_sha = match io_res {
        Ok(prefix) => prefix,
        Err(err) if err == "cancelled" => {
            return Err(PackOpOutcome::Early(
                inspect_single_pack_readonly(&data_dir, pack.id),
                format!("Cancelled installation for '{title}'."),
            ));
        }
        Err(err) => return Err(err.into()),
    };

    let bytes_on_disk = inspect_single_pack_readonly(&data_dir, pack.id)
        .bytes_on_disk()
        .unwrap_or(bytes_done);
    let sha_prefix = if first_part_sha.is_empty() {
        expected_archive_sha.chars().take(10).collect()
    } else {
        first_part_sha
    };
    Ok((
        RuntimePackStatus::InstalledVerified {
            bytes_on_disk,
            sha_prefix: sha_prefix.clone(),
        },
        format!(
            "Installed and SHA-256 verified '{title}' ({} · sha256:{sha_prefix}…).",
            format_bytes(bytes_on_disk)
        ),
    ))
}

async fn stream_pack_archive(
    pack: RuntimePackSpec,
    output: (&Path, fs::File),
    archive: (&str, u64),
    tor: (bool, Option<String>),
    cancel: &Arc<AtomicBool>,
    tx: &smol::channel::Sender<PackWorkerEvent>,
) -> Result<u64, PackOpOutcome> {
    let ((data_dir, mut part_file), (archive_url, archive_size), (must_use_tor, tor_proxy), title) =
        (output, archive, tor, pack.title);
    let cancelled = || {
        PackOpOutcome::Early(
            inspect_single_pack_readonly(data_dir, pack.id),
            format!("Cancelled download for '{title}'."),
        )
    };
    let tor_resolver = TorSocksResolver::new(tor_proxy);
    let client = tor_resolver
        .build_http_client(
            must_use_tor,
            Duration::from_secs(300),
            Some("regents-cloak-runtime-packs/1.0"),
            "Tor proxy is required and unavailable.",
            |e| e,
            |e| e,
        )
        .map_err(|err| format!("Could not initialize download transport for '{title}': {err}"))?;

    let (mut current_url, mut resp) = (archive_url.to_owned(), None);
    for _ in 0..6 {
        if cancel.load(Ordering::SeqCst) {
            return Err(cancelled());
        }
        let r = client
            .get(&current_url)
            .send()
            .await
            .map_err(|e| format!("Download failed for '{title}': {e}"))?;
        let status = r.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = r
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("Blocked missing redirect while downloading '{title}'."))?;
            validate_pack_https_url(loc, title)?;
            current_url = loc.to_owned();
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("Download server returned HTTP {status} for '{title}'.").into());
        }
        resp = Some(r);
        break;
    }
    let mut response =
        resp.ok_or_else(|| format!("Too many redirects while downloading '{title}'."))?;
    let expected_total = if archive_size > 0 {
        archive_size
    } else {
        response.content_length().unwrap_or(pack.size_bytes)
    };
    let size_limit = if archive_size > 0 {
        archive_size.min(MAX_PACK_ARCHIVE_BYTES)
    } else {
        MAX_PACK_ARCHIVE_BYTES
    };
    if response.content_length().is_some_and(|n| n > size_limit) {
        return Err(format!("Archive size for '{title}' exceeds manifest limit.").into());
    }
    let mut written = 0u64;
    let send_progress = |bytes_done| {
        let _ = tx.try_send(PackWorkerEvent::Progress {
            bytes_done,
            total_bytes: expected_total,
            via_tor: must_use_tor,
        });
    };
    send_progress(0);
    let mut last_progress = Instant::now();
    while let Some(chunk) = {
        if cancel.load(Ordering::SeqCst) {
            return Err(cancelled());
        }
        response
            .chunk()
            .await
            .map_err(|e| format!("Network stream interrupted for '{title}': {e}"))?
    } {
        written = written.saturating_add(chunk.len() as u64);
        if written > size_limit {
            return Err(format!("Archive stream for '{title}' exceeded pinned size cap.").into());
        }
        part_file
            .write_all(chunk.as_ref())
            .map_err(|e| format!("Failed writing staging archive for '{title}': {e}"))?;
        if last_progress.elapsed() >= Duration::from_millis(100) {
            send_progress(written);
            last_progress = Instant::now();
        }
    }
    part_file
        .flush()
        .map_err(|e| format!("Failed flushing staging archive for '{title}': {e}"))?;
    if archive_size > 0 && written != archive_size {
        return Err(format!(
            "Archive size mismatch for '{title}' (expected {}, got {}).",
            format_bytes(archive_size),
            format_bytes(written)
        )
        .into());
    }
    let _ = tx
        .send(PackWorkerEvent::Progress {
            bytes_done: written,
            total_bytes: expected_total,
            via_tor: must_use_tor,
        })
        .await;
    Ok(written)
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
    let title = pack.title;
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    let actual_archive_sha = sha256_file_hex(part_path)
        .map(|h| h.to_ascii_lowercase())
        .map_err(|e| format!("Could not hash downloaded archive for '{title}': {e}"))?;
    if !constant_time_eq(
        actual_archive_sha.as_bytes(),
        expected_archive_sha.as_bytes(),
    ) {
        return Err(format!(
            "Archive SHA-256 verification failed for '{title}' — discarded unverified download."
        ));
    }
    validate_tar_archive_before_extract(part_path, cancel)?;
    reject_symlink_path(staging_dir).map_err(|e| e.to_string())?;
    make_owner_only_dir(staging_dir)
        .map_err(|e| format!("Could not create staging directory: {e}"))?;
    let extract_args: &[&OsStr] = &[
        OsStr::new("-xzf"),
        part_path.as_os_str(),
        OsStr::new("-C"),
        staging_dir.as_os_str(),
        #[cfg(unix)]
        OsStr::new("--no-same-owner"),
        #[cfg(unix)]
        OsStr::new("--no-same-permissions"),
    ];
    run_tar_checked(extract_args, cancel).map_err(|e| {
        if e == "cancelled" {
            e
        } else {
            format!("Could not extract verified archive for '{title}': {e}")
        }
    })?;
    walk_pack_tree(staging_dir, true)
        .map_err(|e| format!("Refused unsafe extracted archive for '{title}': {e}"))?;

    let mut first_part_prefix = String::new();
    for pin in required_pins {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let staged_file = staging_dir.join(&pin.path);
        if safe_regular_file_size(&staged_file).is_none() {
            return Err(format!(
                "Refused non-regular or symlink entry inside extracted archive for '{title}'."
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
        .map_err(|e| format!("Could not install verified files for '{title}': {e}"))?;
    Ok(first_part_prefix)
}

impl WorkspaceWindow {
    pub(crate) fn mount_runtime_packs_lifecycle_hook(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ws_weak = cx.weak_entity();
        window_mount_hook(move |window, cx| {
            let _ = ws_weak.update(cx, |this, cx| {
                let (wid, sess_ent) = (this.window_id.clone(), this.session.clone());
                RuntimePacksGlobal::bind_window_lifecycle(&wid, &sess_ent, window, cx);
            });
        })
    }

    pub(crate) fn render_runtime_pack_notice_banner(
        &self,
        dismiss_id: &'static str,
        msg: String,
        cx: &mut Context<Self>,
    ) -> Div {
        h_flex()
            .w_full()
            .gap_2()
            .items_start()
            .child(div().flex_1().min_w_0().child(banner(
                NoticeTone::InfoBlue,
                "Runtime Pack Check",
                msg,
                cx,
            )))
            .child(act_btn(
                dismiss_id,
                "Dismiss",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    RuntimePacksGlobal::clear_notice(&this.window_id, cx);
                    cx.notify();
                }),
            ))
    }

    pub(crate) fn render_runtime_pack_action_btn(
        pack: RuntimePackSpec,
        view: &RuntimePackActionView,
        idle_id_prefix: &'static str,
        idle_style: Btn,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if view.is_busy {
            btn(
                format!("pack-cancel-{}", pack.id),
                if view.removing {
                    "Removing…"
                } else {
                    "Cancel"
                },
                Btn::Ghost,
                view.removing,
                cx.listener(move |this, _, _, cx| this.cancel_runtime_pack_operation(pack, cx)),
            )
            .into_any_element()
        } else {
            let reinstall = view.needs_reinstall;
            let primary_btn = btn(
                format!("{idle_id_prefix}-{}", pack.id),
                view.button_label,
                idle_style,
                !view.can_act,
                cx.listener(move |this, _, window, cx| {
                    this.start_runtime_pack_check_or_install(pack, reinstall, window, cx);
                }),
            );
            if view.can_remove {
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(primary_btn)
                    .child(act_btn(
                        format!("{idle_id_prefix}-remove-{}", pack.id),
                        "Remove",
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.remove_runtime_pack_from_disk(pack, cx);
                        }),
                    ))
                    .into_any_element()
            } else {
                primary_btn.into_any_element()
            }
        }
    }

    pub(crate) fn remove_runtime_pack_from_disk(
        &mut self,
        pack: RuntimePackSpec,
        cx: &mut Context<Self>,
    ) {
        self.start_pack_job(pack, PackRequest::Remove, cx);
    }

    fn remove_runtime_pack_files(data_dir: &Path, pack: RuntimePackSpec) -> String {
        let manifest_pair = load_runtime_manifest_readonly(data_dir);
        let mut removed_any = false;
        let mut refused_symlink = false;
        let mut remove_err: Option<String> = None;
        if is_directory_pack(pack.id) {
            let root = data_dir.join("runtime-packs");
            let dir = root.join(pack.id);
            if reject_symlink_path(&root).is_err() || reject_symlink_path(&dir).is_err() {
                refused_symlink = true;
            } else if dir.is_dir() {
                match fs::remove_dir_all(&dir) {
                    Ok(()) => removed_any = true,
                    Err(e) => remove_err = Some(e.to_string()),
                }
            }
        } else {
            let runtimes_root = data_dir.join("runtimes");
            let mut rel_paths: Vec<String> =
                resolve_pack_part_specs(pack.id, manifest_pair.as_ref().map(|(_, m)| m))
                    .into_iter()
                    .map(|(_, rel, _)| rel)
                    .collect();
            if pack.id == "linux_vm" {
                for alt in ["guest/Image", "guest/vmlinux", "guest/initrd.gz"] {
                    if !rel_paths.iter().any(|r| r == alt) {
                        rel_paths.push(alt.to_owned());
                    }
                }
            }
            if reject_symlink_path(&runtimes_root).is_err() {
                refused_symlink = true;
            } else {
                for rel in rel_paths {
                    if !is_safe_rel_path(&rel) {
                        continue;
                    }
                    let path = runtimes_root.join(&rel);
                    let parent_safe = path.parent().is_none_or(|p| reject_symlink_path(p).is_ok());
                    if !parent_safe || reject_symlink_path(&path).is_err() {
                        refused_symlink = true;
                        continue;
                    }
                    if path.is_file() {
                        match fs::remove_file(&path) {
                            Ok(()) => removed_any = true,
                            Err(e) => remove_err = Some(e.to_string()),
                        }
                    }
                }
            }
        }
        if let Some(err) = remove_err {
            format!("Could not remove '{}' from disk: {err}", pack.title)
        } else if refused_symlink && removed_any {
            format!(
                "Removed some files for '{}', but refused to remove a path containing a symlink.",
                pack.title
            )
        } else if refused_symlink {
            format!(
                "Refused to remove '{}' because the path contains a symlink.",
                pack.title
            )
        } else if removed_any {
            format!("Removed '{}' from user data directory.", pack.title)
        } else {
            format!(
                "'{}' is bundled with the app or has no removable user files.",
                pack.title
            )
        }
    }

    fn emit_runtime_pack_notice(&mut self, notice: Option<String>, cx: &mut Context<Self>) {
        RuntimePacksGlobal::update_win(cx, &self.window_id, |st| st.last_notice = notice);
        cx.notify();
    }

    pub(crate) fn rescan_runtime_packs_on_disk(&mut self, cx: &mut Context<Self>) {
        let d = self.service.data_dir();
        RuntimePacksGlobal::rescan_idle_packs(&self.window_id, &d, cx);
        let _ = self.service.workspace_refresh_execution_guest();
        self.emit_runtime_pack_notice(
            Some("Rescanned installed runtime packs on disk (read-only).".into()),
            cx,
        );
    }

    pub(crate) fn cancel_runtime_pack_operation(
        &mut self,
        pack: RuntimePackSpec,
        cx: &mut Context<Self>,
    ) {
        let d = self.service.data_dir();
        RuntimePacksGlobal::cancel_pack(&self.window_id, &d, pack.id, cx);
        self.emit_runtime_pack_notice(
            Some(format!("Cancelled operation for '{}'.", pack.title)),
            cx,
        );
    }

    pub(crate) fn start_runtime_pack_check_or_install(
        &mut self,
        pack: RuntimePackSpec,
        force_reinstall: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        RuntimePacksGlobal::bind_window_lifecycle(&self.window_id, &self.session, window, cx);
        self.start_pack_job(pack, PackRequest::CheckOrInstall { force_reinstall }, cx);
    }

    fn start_pack_job(
        &mut self,
        pack: RuntimePackSpec,
        request: PackRequest,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return self.emit_runtime_pack_notice(
                Some("Could not check workspace settings. Try again.".into()),
                cx,
            );
        };
        if snap.locked {
            return self.emit_runtime_pack_notice(
                Some("Unlock Cloak to manage runtime packs.".into()),
                cx,
            );
        }
        let data_dir = self.service.data_dir();
        let win_id = self.window_id.clone();
        if RuntimePacksGlobal::pack_in_use(&data_dir, pack.id, cx) {
            return self.emit_runtime_pack_notice(
                Some(format!(
                    "An operation for '{}' is already in progress.",
                    pack.title
                )),
                cx,
            );
        }
        let policy = PackPolicy::from_snapshot(&snap);
        let (removing, force_reinstall) = match request {
            PackRequest::Remove => (true, false),
            PackRequest::CheckOrInstall { force_reinstall } => (false, force_reinstall),
        };
        let is_network_download = !removing
            && (force_reinstall || !inspect_single_pack_readonly(&data_dir, pack.id).is_on_disk());
        if removing || is_network_download {
            if self.is_any_break_ui_active(cx) {
                return self.emit_runtime_pack_notice(
                    Some("Leave preview mode to change runtime packs.".into()),
                    cx,
                );
            }
            if self.service.has_external_readonly_host() {
                return self.emit_runtime_pack_notice(
                    Some("Runtime packs are read-only in this workspace.".into()),
                    cx,
                );
            }
        }
        if is_network_download && pack.id == "linux_vm" {
            let live_avail = host_isolated_check_availability(&data_dir);
            let blocked_reason = if !pack_supported_on_host(pack.id) {
                (!live_avail.can_download_pack())
                    .then(|| live_avail.unavailable_message())
                    .flatten()
                    .or_else(|| static_linux_vm_pack_availability().unavailable_message())
            } else if !current_host_supports_isolated_checks() && !live_avail.can_download_pack() {
                live_avail.unavailable_message()
            } else {
                None
            };
            if let Some(reason) = blocked_reason {
                return self.emit_runtime_pack_notice(
                    Some(format!(
                        "{reason} File review, apply, and undo stay available everywhere."
                    )),
                    cx,
                );
            }
        }
        let must_use_tor = policy.requires_tor_for(pack);
        if is_network_download
            && let Err((msg, record_error)) = check_pack_download_policy(pack, &data_dir, policy)
        {
            if record_error && !force_reinstall {
                RuntimePacksGlobal::update_win(cx, &win_id, |st| {
                    st.statuses
                        .insert(pack.id, RuntimePackStatus::Error(msg.clone()));
                });
            }
            return self.emit_runtime_pack_notice(Some(msg), cx);
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = smol::channel::bounded::<PackWorkerEvent>(16);
        let (cancel_worker, tx_finish) = (Arc::clone(&cancel), tx.clone());
        let service_gen = snap.service_generation;
        let policy_epoch = snap.policy_epoch;
        let service = Arc::new(self.service.clone());
        let worker_service = Arc::downgrade(&service);
        let join = self.service.runtime_bridge().spawn(async move {
            let data_dir_worker = data_dir.clone();
            let (result, notice) = if removing {
                let notice = run_blocking_io(move || {
                    let current = worker_service.upgrade().is_some_and(|svc| {
                        !svc.has_external_readonly_host()
                            && svc.snapshot().is_ok_and(|live| {
                                !live.locked
                                    && live.service_generation == service_gen
                                    && live.policy_epoch == policy_epoch
                            })
                    });
                    if current && !cancel_worker.load(Ordering::SeqCst) {
                        Self::remove_runtime_pack_files(&data_dir_worker, pack)
                    } else {
                        "Workspace changed before removal. No files were removed.".into()
                    }
                })
                .await
                .unwrap_or_else(|err| err);
                (None, notice)
            } else {
                let (status, notice) = run_pack_verify_or_install(
                    pack,
                    data_dir_worker,
                    worker_service,
                    force_reinstall,
                    is_network_download,
                    cancel_worker,
                    tx,
                )
                .await;
                (Some(status), notice)
            };
            let (disk, meta) = inspect_single_pack_and_meta_readonly(&data_dir, pack.id);
            let status = result.unwrap_or(disk);
            let _ = tx_finish
                .send(PackWorkerEvent::Finished {
                    status,
                    meta,
                    notice,
                })
                .await;
        });

        let job_via_tor = is_network_download && must_use_tor;
        let (policy_gen, pack_gen) = RuntimePacksGlobal::update_win(cx, &win_id, |st| {
            st.next_pack_gen = st.next_pack_gen.saturating_add(1);
            let pgen = st.next_pack_gen;
            st.last_locked = policy.locked;
            st.last_notice = None;
            st.statuses.insert(
                pack.id,
                if removing {
                    RuntimePackStatus::Removing
                } else {
                    RuntimePackStatus::Checking
                },
            );
            st.active_jobs.insert(
                pack.id,
                ActivePackJob {
                    pack_gen: pgen,
                    is_network_download,
                    requires_tor: must_use_tor,
                    via_tor: job_via_tor,
                    cancel,
                    abort: Some(Box::new(move || join.abort())),
                },
            );
            (st.policy_gen, pgen)
        });
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let mut done = false;
            while let Ok(ev) = rx.recv().await {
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
                    let live_ok = service.snapshot().is_ok_and(|live| {
                        live.service_generation == service_gen
                            && (!(removing || is_network_download)
                                || (!this.is_any_break_ui_active(cx)
                                    && !service.has_external_readonly_host()))
                            && (!removing || live.policy_epoch == policy_epoch)
                            && job_allowed_under_policy(
                                is_network_download,
                                must_use_tor,
                                job_via_tor,
                                PackPolicy::from_snapshot(&live),
                            )
                    });
                    if !live_ok {
                        let d = this.service.data_dir();
                        RuntimePacksGlobal::cancel_pack(&this.window_id, &d, pack.id, cx);
                        cx.notify();
                        done = true;
                        return;
                    }
                    let wid = this.window_id.clone();
                    match ev {
                        PackWorkerEvent::Progress {
                            bytes_done,
                            total_bytes,
                            via_tor,
                        } => {
                            RuntimePacksGlobal::update_win(cx, &wid, |st| {
                                st.statuses.insert(
                                    pack.id,
                                    RuntimePackStatus::Downloading {
                                        bytes_done,
                                        total_bytes,
                                        via_tor,
                                    },
                                );
                            });
                            cx.notify();
                        }
                        PackWorkerEvent::Finished {
                            status,
                            meta,
                            notice,
                        } => {
                            done = true;
                            RuntimePacksGlobal::update_win(cx, &wid, |st| {
                                st.active_jobs.remove(pack.id);
                                st.statuses.insert(pack.id, status);
                                st.card_meta.insert(pack.id, meta);
                            });
                            if pack.id == "linux_vm" {
                                let _ = this.service.workspace_refresh_execution_guest();
                            }
                            this.emit_runtime_pack_notice(Some(notice), cx);
                        }
                    }
                });
                if done {
                    break;
                }
            }
            if !done {
                let _ = weak.update(cx, |this, cx| {
                    if RuntimePacksGlobal::is_job_current(
                        &this.window_id,
                        pack.id,
                        policy_gen,
                        pack_gen,
                        cx,
                    ) {
                        let d = this.service.data_dir();
                        RuntimePacksGlobal::cancel_pack(&this.window_id, &d, pack.id, cx);
                        this.emit_runtime_pack_notice(
                            Some(format!(
                                "Runtime pack worker stopped unexpectedly for '{}'.",
                                pack.title
                            )),
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
    }
}
