//! Execution-Only Networkless Linux Guest Controller (`PRD §9`):
//! - Strictly separate from the Sealed `zkAPI` guest; runs offline in `LocalOnly` and
//!   `Strict Offline` once the verified signed pack is installed.
//! - 3-OS host backend descriptors & lifecycle:
//!   - macOS: Apple `Virtualization.framework` via signed `cloak-vm-host` (arm64 Linux + vsock)
//!   - Windows 11 x64: Hyper-V HCS + `AF_HYPERV` (amd64 Hyper-V initramfs)
//!   - Linux: KVM + pinned Firecracker with a DISTINCT Linux virtio initramfs (x86_64/arm64)
//! - Versioned staging protocol (`hello`, `stage_manifest`, `chunk`, `stage_complete`,
//!   `execute`, `output`, `cancel`, `exit`, `collect`, `destroy`), zero NIC, immutable base
//!   plus disposable writable layer, outputs returned strictly as data.
//! - ZERO host-shell fallback and ZERO simulated `Passed` status when no real guest ran.

use chrono::{Duration, Utc};
use cloak_core::agent_home::PolicySnapshot;
use cloak_core::approval_contract::{
    APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use uuid::Uuid;

/// Protocol version negotiated between host and execution-only guest agent.
pub const EXECUTION_GUEST_PROTOCOL_VERSION: u32 = 1;

/// Preserved Sealed VM memory floors (`PRD §9.2.2`).
pub const SEALED_VM_BOOT_FLOOR_MIB: u64 = 2048;
pub const SEALED_VM_IDLE_FLOOR_MIB: u64 = 512;
pub const WINDOWS_MIN_DYNAMIC_MIB: u64 = 256;

/// Separate execution-only guest memory footprint (MiB).
pub const EXECUTION_GUEST_RAM_MIB: u64 = 512;
pub const EXECUTION_GUEST_MAX_STAGE_BYTES: usize = 32 * 1024 * 1024;
pub const EXECUTION_GUEST_MAX_COLLECT_BYTES: usize = 4 * 1024 * 1024;
pub const EXECUTION_GUEST_MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// Distinct host hypervisor backends for all three desktop OS families (`PRD §9.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionHostBackendKind {
    MacOsVirtualizationFramework,
    WindowsHyperVHcs,
    LinuxKvmFirecracker,
}

/// Complete 3-OS host backend descriptor (`PRD §9.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionBackendDescriptor {
    pub kind: ExecutionHostBackendKind,
    pub host_os: &'static str,
    pub display_name: &'static str,
    pub helper_binary: &'static str,
    pub transport: &'static str,
    pub initramfs_asset: &'static str,
    pub kernel_asset: &'static str,
    pub immutable_base_image: &'static str,
    pub writable_layer_mode: &'static str,
    pub nic_attached: bool,
    pub runs_offline_in_local_only: bool,
    pub separate_from_sealed_guest: bool,
    pub host_shell_fallback_allowed: bool,
    pub prerequisite_note: &'static str,
}

impl ExecutionBackendDescriptor {
    pub const ALL: &'static [Self] = &[
        Self {
            kind: ExecutionHostBackendKind::MacOsVirtualizationFramework,
            host_os: "macos",
            display_name: "Apple Virtualization.framework (arm64 Linux guest)",
            helper_binary: "cloak-vm-host",
            transport: "virtio-vsock",
            initramfs_asset: "cloak-exec-arm64-virtio-initrd.cpio.zst",
            kernel_asset: "cloak-exec-arm64-vmlinuz",
            immutable_base_image: "cloak-exec-arm64-rootfs.squashfs",
            writable_layer_mode: "disposable tmpfs overlay (destroyed on exit)",
            nic_attached: false,
            runs_offline_in_local_only: true,
            separate_from_sealed_guest: true,
            host_shell_fallback_allowed: false,
            prerequisite_note: "Requires Apple Silicon macOS with signed Virtualization entitlement and verified execution pack.",
        },
        Self {
            kind: ExecutionHostBackendKind::WindowsHyperVHcs,
            host_os: "windows",
            display_name: "Windows 11 Hyper-V HCS + AF_HYPERV (x64 Linux guest)",
            helper_binary: "cloak-hcs-exec.exe",
            transport: "AF_HYPERV socket",
            initramfs_asset: "cloak-exec-amd64-hyperv-initrd.cpio.zst",
            kernel_asset: "cloak-exec-amd64-vmlinuz",
            immutable_base_image: "cloak-exec-amd64-rootfs.squashfs",
            writable_layer_mode: "disposable ephemeral VHDX diff (destroyed on exit)",
            nic_attached: false,
            runs_offline_in_local_only: true,
            separate_from_sealed_guest: true,
            host_shell_fallback_allowed: false,
            prerequisite_note: "Requires Windows 11 x64 Pro/Enterprise with Hyper-V HCS enabled (offline setup guide in Cloak Guide).",
        },
        Self {
            kind: ExecutionHostBackendKind::LinuxKvmFirecracker,
            host_os: "linux",
            display_name: "Linux KVM + pinned Firecracker (virtio Linux guest)",
            helper_binary: "cloak-firecracker-pinned",
            transport: "virtio-vsock",
            initramfs_asset: "cloak-exec-linux-virtio-initrd.cpio.zst",
            kernel_asset: "cloak-exec-linux-vmlinux",
            immutable_base_image: "cloak-exec-linux-rootfs.squashfs",
            writable_layer_mode: "disposable virtio-blk overlay (destroyed on exit)",
            nic_attached: false,
            runs_offline_in_local_only: true,
            separate_from_sealed_guest: true,
            host_shell_fallback_allowed: false,
            prerequisite_note: concat!(
                "Requires /dev/kvm read/write access and verified Linux virtio execution pack ",
                "(distinct from Hyper-V assets)."
            ),
        },
    ];

    pub fn current() -> &'static Self {
        if cfg!(target_os = "macos") {
            &Self::ALL[0]
        } else if cfg!(target_os = "windows") {
            &Self::ALL[1]
        } else {
            &Self::ALL[2]
        }
    }
}

/// Verified signed execution-pack metadata (`PRD §9.2.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPackManifest {
    pub pack_id: String,
    pub target_os: String,
    pub target_arch: String,
    pub protocol_version: u32,
    pub kernel_sha256: String,
    pub initramfs_sha256: String,
    pub rootfs_sha256: String,
    pub toolchains: Vec<String>,
    pub signature_verified: bool,
    pub installed: bool,
    pub offline_import_supported: bool,
}

impl ExecutionPackManifest {
    pub fn current_uninstalled() -> Self {
        let backend = ExecutionBackendDescriptor::current();
        Self {
            pack_id: format!(
                "cloak-exec-guest-{}-{}",
                backend.host_os,
                std::env::consts::ARCH
            ),
            target_os: backend.host_os.to_owned(),
            target_arch: std::env::consts::ARCH.to_owned(),
            protocol_version: EXECUTION_GUEST_PROTOCOL_VERSION,
            kernel_sha256: "uninstalled".into(),
            initramfs_sha256: "uninstalled".into(),
            rootfs_sha256: "uninstalled".into(),
            toolchains: vec![
                "posix-sh".into(),
                "node-22-offline".into(),
                "python-3.12-offline".into(),
            ],
            signature_verified: false,
            installed: false,
            offline_import_supported: true,
        }
    }
}

/// Versioned staging & execution wire frames (`PRD §9.2.4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GuestStageFrame {
    Hello {
        protocol_version: u32,
        session_id: String,
        nic_attached: bool,
        immutable_base: bool,
    },
    StageManifest {
        session_id: String,
        candidate_digest: String,
        files: Vec<StagedGuestFileMeta>,
        total_bytes: usize,
    },
    Chunk {
        session_id: String,
        rel_path: String,
        offset: usize,
        data_utf8: String,
        chunk_sha256: String,
    },
    StageComplete {
        session_id: String,
        candidate_digest: String,
        manifest_sha256: String,
    },
    Execute {
        session_id: String,
        operation_id: String,
        argv: Vec<String>,
        work_dir: String,
        env_allowlist: Vec<String>,
        timeout_secs: u64,
        network_disabled: bool,
    },
    Output {
        session_id: String,
        stream: String,
        sanitized_text: String,
    },
    Cancel {
        session_id: String,
        reason: String,
    },
    Exit {
        session_id: String,
        exit_code: i32,
        timed_out: bool,
        signal: Option<String>,
    },
    Collect {
        session_id: String,
        requested_paths: Vec<String>,
        max_bytes: usize,
    },
    Destroy {
        session_id: String,
        wipe_writable_layer: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedGuestFileMeta {
    pub rel_path: String,
    pub byte_len: usize,
    pub sha256: String,
}

/// Strictly data-only artifact returned from `collect` — NEVER written to project directly!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectedGuestArtifact {
    pub rel_path: String,
    pub byte_len: usize,
    pub sha256: String,
    pub preview_text: String,
}

/// Observed outcome reported exclusively by a live execution-only Linux guest run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedGuestExit {
    pub session_id: String,
    pub candidate_digest: String,
    pub operation_id: String,
    pub command: String,
    pub exit_code: i32,
    pub timed_out: bool,
    pub signal: Option<String>,
    pub stdout: String,
    pub collected: Vec<CollectedGuestArtifact>,
}

/// Execution-guest controller lifecycle status surfaced in Chat -> Details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionGuestStatus {
    pub backend: ExecutionBackendDescriptor,
    pub all_backends_count: usize,
    pub pack: ExecutionPackManifest,
    pub active_session_id: Option<String>,
    pub active_candidate_digest: Option<String>,
    pub active_operation_id: Option<String>,
    pub last_protocol_frames: Vec<String>,
    pub reserved_ram_mib: u64,
    pub sealed_vm_boot_floor_mib: u64,
    pub sealed_vm_idle_floor_mib: u64,
    pub windows_min_dynamic_mib: u64,
    pub destroyed_sessions_count: u64,
    pub host_shell_fallback_ever_used: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestLaunchOutcome {
    /// Guest pack verified and staged; real hypervisor run started with this session ID.
    Started {
        session_id: String,
        manifest_sha256: String,
    },
    /// Signed execution-only guest pack or host hypervisor unavailable — ZERO host shell fallback!
    Unavailable {
        host_os: String,
        reason: String,
        setup_link: String,
    },
}

/// Host controller enforcing PRD §9 isolation, staging validation, and zero host-shell fallback.
pub(crate) struct ExecutionGuestController {
    backend: &'static ExecutionBackendDescriptor,
    pack: ExecutionPackManifest,
    active_session_id: Option<String>,
    active_thread_id: Option<String>,
    active_command: Option<String>,
    active_candidate_digest: Option<String>,
    active_operation_id: Option<String>,
    active_requested_paths: BTreeSet<String>,
    last_frames: Vec<String>,
    reserved_ram_mib: u64,
    destroyed_sessions_count: u64,
}

impl ExecutionGuestController {
    pub(crate) fn new() -> Self {
        Self {
            backend: ExecutionBackendDescriptor::current(),
            pack: ExecutionPackManifest::current_uninstalled(),
            active_session_id: None,
            active_thread_id: None,
            active_command: None,
            active_candidate_digest: None,
            active_operation_id: None,
            active_requested_paths: BTreeSet::new(),
            last_frames: Vec::new(),
            reserved_ram_mib: 0,
            destroyed_sessions_count: 0,
        }
    }

    pub(crate) fn backend(&self) -> &'static ExecutionBackendDescriptor {
        self.backend
    }

    pub(crate) fn is_pack_ready(&self) -> bool {
        self.pack.installed && self.pack.signature_verified
    }

    pub(crate) fn status(&self) -> ExecutionGuestStatus {
        ExecutionGuestStatus {
            backend: self.backend.clone(),
            all_backends_count: ExecutionBackendDescriptor::ALL.len(),
            pack: self.pack.clone(),
            active_session_id: self.active_session_id.clone(),
            active_candidate_digest: self.active_candidate_digest.clone(),
            active_operation_id: self.active_operation_id.clone(),
            last_protocol_frames: self.last_frames.clone(),
            reserved_ram_mib: self.reserved_ram_mib,
            sealed_vm_boot_floor_mib: SEALED_VM_BOOT_FLOOR_MIB,
            sealed_vm_idle_floor_mib: SEALED_VM_IDLE_FLOOR_MIB,
            windows_min_dynamic_mib: WINDOWS_MIN_DYNAMIC_MIB,
            destroyed_sessions_count: self.destroyed_sessions_count,
            host_shell_fallback_ever_used: false,
        }
    }

    /// Validates a staged guest relative path (never interpreted as a host path).
    pub(crate) fn validate_guest_rel_path(rel: &str) -> Result<(), String> {
        let p = Path::new(rel);
        if rel.trim().is_empty() || p.is_absolute() || rel.chars().any(char::is_control) {
            return Err("Guest path must be non-empty, printable, and relative.".into());
        }
        for comp in p.components() {
            match comp {
                Component::Normal(seg) => {
                    let lower = seg.to_string_lossy().to_ascii_lowercase();
                    if lower == ".env"
                        || lower.starts_with(".env.")
                        || lower.ends_with(".pem")
                        || lower.ends_with(".key")
                        || lower == "id_rsa"
                        || lower == "id_ed25519"
                        || lower == ".git"
                    {
                        return Err(format!("Secret path '{rel}' excluded from guest staging."));
                    }
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(format!("Path escape '{rel}' rejected in guest staging."));
                }
            }
        }
        Ok(())
    }

    /// Validates staged files and launches a real execution-only guest session ONLY when the
    /// verified signed pack is installed. NEVER runs a host shell and NEVER fakes a green pass.
    pub(crate) fn stage_and_launch(
        &mut self,
        thread_id: &str,
        candidate_digest: &str,
        operation_id: &str,
        display_command: &str,
        staged_files: &BTreeMap<String, String>,
        argv: Vec<String>,
    ) -> Result<GuestLaunchOutcome, String> {
        // Always validate every staged path and byte quota first.
        let mut total_bytes = 0usize;
        let mut metas = Vec::new();
        for (rel, body) in staged_files {
            Self::validate_guest_rel_path(rel)?;
            total_bytes = total_bytes.saturating_add(body.len());
            if total_bytes > EXECUTION_GUEST_MAX_STAGE_BYTES {
                return Err("Staged payload exceeds 32 MiB guest quota.".into());
            }
            metas.push(StagedGuestFileMeta {
                rel_path: rel.clone(),
                byte_len: body.len(),
                sha256: sha256_hex(body.as_bytes()),
            });
        }

        // Strict truthfulness gate: without an installed, signature-verified execution pack,
        // NEVER fake `Passed` and NEVER fall back to a host shell!
        if !self.is_pack_ready() {
            return Ok(GuestLaunchOutcome::Unavailable {
                host_os: self.backend.host_os.to_owned(),
                reason: format!(
                    concat!(
                        "No signed execution-only Linux guest pack ({}) is installed yet. ",
                        "No Linux check ran — original files remain untouched. ",
                        "Reading, diff review, and applying changes remain available."
                    ),
                    self.backend.display_name
                ),
                setup_link: "cloak://local/offline".into(),
            });
        }

        // Sweep any abandoned session before allocating a fresh isolated session.
        if self.active_session_id.is_some() {
            self.destroy_active_session("swept_before_reuse");
        }
        let session_id = format!("exec-{}", &Uuid::new_v4().simple().to_string()[..10]);
        self.active_session_id = Some(session_id.clone());
        self.active_thread_id = Some(thread_id.to_owned());
        self.active_command = Some(display_command.to_owned());
        self.active_candidate_digest = Some(candidate_digest.to_owned());
        self.active_operation_id = Some(operation_id.to_owned());
        self.active_requested_paths = staged_files.keys().cloned().collect();
        self.reserved_ram_mib = EXECUTION_GUEST_RAM_MIB;
        self.last_frames.clear();

        let manifest_sha = sha256_hex(serde_json::to_string(&metas).unwrap_or_default().as_bytes());
        self.record_frame(&GuestStageFrame::Hello {
            protocol_version: EXECUTION_GUEST_PROTOCOL_VERSION,
            session_id: session_id.clone(),
            nic_attached: false,
            immutable_base: true,
        });
        self.record_frame(&GuestStageFrame::StageManifest {
            session_id: session_id.clone(),
            candidate_digest: candidate_digest.to_owned(),
            files: metas,
            total_bytes,
        });
        for (rel, body) in staged_files {
            self.record_frame(&GuestStageFrame::Chunk {
                session_id: session_id.clone(),
                rel_path: rel.clone(),
                offset: 0,
                data_utf8: body.clone(),
                chunk_sha256: sha256_hex(body.as_bytes()),
            });
        }
        self.record_frame(&GuestStageFrame::StageComplete {
            session_id: session_id.clone(),
            candidate_digest: candidate_digest.to_owned(),
            manifest_sha256: manifest_sha.clone(),
        });
        self.record_frame(&GuestStageFrame::Execute {
            session_id: session_id.clone(),
            operation_id: operation_id.to_owned(),
            argv,
            work_dir: "/work".into(),
            env_allowlist: vec!["LC_ALL=C.UTF-8".into(), "CLOAK_NETWORK=OFF".into()],
            timeout_secs: 60,
            network_disabled: true,
        });
        Ok(GuestLaunchOutcome::Started {
            session_id,
            manifest_sha256: manifest_sha,
        })
    }

    /// Records an actual observed `Exit` frame from a live execution-only Linux guest, rejecting
    /// stale session/digest/operation/command mismatches and unrequested or oversized artifacts.
    /// Returns `(owning_thread_id, passed, sanitized_stdout)` so callers never misroute results.
    pub(crate) fn complete_observed_exit(
        &mut self,
        obs: &ObservedGuestExit,
    ) -> Result<(String, bool, String), String> {
        if !self.is_pack_ready() {
            return Err("Cannot accept guest exit without a verified installed pack.".into());
        }
        let Some(owner_thread_id) = self.active_thread_id.clone() else {
            return Err("No active execution-only guest session.".into());
        };
        if self.active_session_id.as_deref() != Some(obs.session_id.as_str())
            || self.active_candidate_digest.as_deref() != Some(obs.candidate_digest.as_str())
            || self.active_operation_id.as_deref() != Some(obs.operation_id.as_str())
            || self.active_command.as_deref() != Some(obs.command.as_str())
        {
            return Err("Stale or mismatched guest exit frame rejected.".into());
        }
        let mut collected_total = 0usize;
        for art in &obs.collected {
            Self::validate_guest_rel_path(&art.rel_path)?;
            if !self.active_requested_paths.contains(&art.rel_path) {
                return Err(format!(
                    "Unrequested guest artifact '{}' rejected.",
                    art.rel_path
                ));
            }
            let effective_len = art.byte_len.max(art.preview_text.len());
            collected_total = collected_total.saturating_add(effective_len);
            if collected_total > EXECUTION_GUEST_MAX_COLLECT_BYTES {
                return Err("Collected guest artifacts exceed 4 MiB ceiling.".into());
            }
        }
        let sanitized: String = obs
            .stdout
            .chars()
            .take(EXECUTION_GUEST_MAX_OUTPUT_BYTES)
            .collect();
        self.record_frame(&GuestStageFrame::Output {
            session_id: obs.session_id.clone(),
            stream: "stdout".into(),
            sanitized_text: sanitized.clone(),
        });
        self.record_frame(&GuestStageFrame::Exit {
            session_id: obs.session_id.clone(),
            exit_code: obs.exit_code,
            timed_out: obs.timed_out,
            signal: obs.signal.clone(),
        });
        self.record_frame(&GuestStageFrame::Collect {
            session_id: obs.session_id.clone(),
            requested_paths: self.active_requested_paths.iter().cloned().collect(),
            max_bytes: EXECUTION_GUEST_MAX_COLLECT_BYTES,
        });
        self.destroy_active_session("completed");
        let passed = obs.exit_code == 0 && !obs.timed_out && obs.signal.is_none();
        Ok((owner_thread_id, passed, sanitized))
    }

    /// Destroys the active guest session ONLY if it is owned by `thread_id`.
    pub(crate) fn destroy_session_for_thread(&mut self, thread_id: &str, reason: &str) {
        if self.active_thread_id.as_deref() == Some(thread_id) {
            self.destroy_active_session(reason);
        }
    }

    /// Cancels any active guest session, closes its channel, and destroys the disposable layer.
    pub(crate) fn destroy_active_session(&mut self, reason: &str) {
        if let Some(sid) = self.active_session_id.take() {
            if reason != "completed" {
                self.record_frame(&GuestStageFrame::Cancel {
                    session_id: sid.clone(),
                    reason: reason.to_owned(),
                });
            }
            self.record_frame(&GuestStageFrame::Destroy {
                session_id: sid,
                wipe_writable_layer: true,
            });
            self.active_thread_id = None;
            self.active_command = None;
            self.active_candidate_digest = None;
            self.active_operation_id = None;
            self.active_requested_paths.clear();
            self.reserved_ram_mib = 0;
            self.destroyed_sessions_count = self.destroyed_sessions_count.saturating_add(1);
        }
    }

    fn record_frame(&mut self, frame: &GuestStageFrame) {
        let tag = match frame {
            GuestStageFrame::Hello { .. } => "hello (v1, nic=off, immutable_base=true)",
            GuestStageFrame::StageManifest { .. } => "stage_manifest",
            GuestStageFrame::Chunk { .. } => "chunk",
            GuestStageFrame::StageComplete { .. } => "stage_complete",
            GuestStageFrame::Execute { .. } => "execute (network_disabled=true)",
            GuestStageFrame::Output { .. } => "output",
            GuestStageFrame::Cancel { .. } => "cancel",
            GuestStageFrame::Exit { .. } => "exit",
            GuestStageFrame::Collect { .. } => "collect (data-only)",
            GuestStageFrame::Destroy { .. } => "destroy (writable layer wiped)",
        };
        self.last_frames.push(tag.to_owned());
        if self.last_frames.len() > 16 {
            self.last_frames.remove(0);
        }
    }
}

/// Builds an `ApprovalBindingV3` for project apply, guest execution, or cloud disclosure (`PRD §8.1`).
pub fn build_workspace_approval_binding(
    operation_kind: &str,
    destination: &str,
    artifact_sha256_hex: &str,
    max_cost_micro_usd: u64,
    policy: &PolicySnapshot,
) -> ApprovalBindingV3 {
    let prefixed = if artifact_sha256_hex.starts_with("sha256:") {
        artifact_sha256_hex.to_owned()
    } else {
        format!("sha256:{artifact_sha256_hex}")
    };
    ApprovalBindingV3 {
        schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
        approval_id: Uuid::new_v4(),
        operation_kind: operation_kind.to_owned(),
        stage: ApprovalStage::from_op_id(operation_kind),
        destination: destination.to_owned(),
        artifact_or_args_sha256: prefixed,
        max_cost_micro_usd,
        currency: "USD".into(),
        expires_at_rfc3339: (Utc::now() + Duration::minutes(10)).to_rfc3339(),
        policy_epoch: policy.policy_epoch,
        posture_hash: policy.posture_hash.clone(),
        challenge_nonce: Uuid::new_v4().simple().to_string(),
        approving_principal_id: Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0001),
        approving_device_id: format!("cloak-desktop-{}", std::env::consts::OS),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}
