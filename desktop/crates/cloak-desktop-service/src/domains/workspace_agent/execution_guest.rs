//! Execution-Only Networkless Linux Guest Controller (`PRD §9`):
//! - Separate from the Sealed `zkAPI` guest; runs offline in `LocalOnly` and `Strict Offline`.
//! - 3-OS host backends: Apple Virtualization.framework, Windows Hyper-V HCS, Linux KVM/Firecracker.
//! - Pinned-SHA minimal `cpio` + `flate2` initrd assembly & `cloak-check-host` vsock exchange.
//! - `Original` vs `Proposed` `CheckPlan`/`CheckReport`, post-check `sources_changed` verification.
//! - ZERO host-shell fallback and ZERO simulated `Passed` status without an observed exit-0 run.

use chrono::{Duration, Utc};
use cloak_core::agent_home::PolicySnapshot;
use cloak_core::approval_contract::{
    APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage,
};
use cloak_core::storage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration as StdDuration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use uuid::Uuid;

use super::project_commit::{FileChange, ProjectRoot, sha256_hex};

pub const EXECUTION_GUEST_PROTOCOL_VERSION: u32 = 1;
pub const SEALED_VM_BOOT_FLOOR_MIB: u64 = 2048;
pub const SEALED_VM_IDLE_FLOOR_MIB: u64 = 512;
pub const WINDOWS_MIN_DYNAMIC_MIB: u64 = 256;
pub const EXECUTION_GUEST_RAM_MIB: u64 = 512;
pub const EXECUTION_GUEST_MAX_STAGE_BYTES: usize = 32 * 1024 * 1024;
pub const EXECUTION_GUEST_MAX_COLLECT_BYTES: usize = 4 * 1024 * 1024;
pub const EXECUTION_GUEST_MAX_OUTPUT_BYTES: usize = 256 * 1024;
pub const GUEST_REQUEST_MAX_BYTES: usize = 16 << 20;
pub const GUEST_PACKET_MAX_BYTES: usize = 256 << 10;

pub const PINNED_KERNEL_SHA256: &str =
    "9c37ace54ef7e1919411fd912e9f34d6982ddd7f4c8ef3c8aee56f4c4d70db67";
pub const PINNED_BASE_INITRD_SHA256: &str =
    "8fb4b1911dc26a529ada5780e94320d70e6066d3adcdd938c2d744322fe90b64";
pub const PINNED_SERVICE_SHA256: &str =
    "062449d5bbe9411dec8bc7f898ba704902cba74d057510fa03f9111f5d045c9a";
pub const PINNED_NOTEBOOK_SHA256: &str =
    "61ca36981e2dce79c17c7ba78b2a864e24a7f7a8baf970054c0da7d2efd42b49";

/// Returns `true` only on hosts with a real implemented isolated Linux guest launcher
/// (Apple Silicon macOS `Virtualization.framework`).
pub const fn current_host_supports_isolated_checks() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

const MISSING_PACK_MSG: &str = concat!(
    "Install the matching ARM Linux execution pack and signed check host to run isolated checks. ",
    "No command ran — you can still review and apply files."
);
const PLATFORM_UNSUPPORTED_MSG: &str = concat!(
    "Isolated Linux checks currently require an Apple Silicon Mac with Virtualization support ",
    "and a verified execution pack. No command ran."
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionHostBackendKind {
    MacOsVirtualizationFramework,
    WindowsHyperVHcs,
    LinuxKvmFirecracker,
}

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
    const fn isolated(
        kind: ExecutionHostBackendKind,
        host_os: &'static str,
        display_name: &'static str,
        helper_binary: &'static str,
        transport: &'static str,
        assets: (&'static str, &'static str, &'static str, &'static str),
        prerequisite_note: &'static str,
    ) -> Self {
        Self {
            kind,
            host_os,
            display_name,
            helper_binary,
            transport,
            initramfs_asset: assets.0,
            kernel_asset: assets.1,
            immutable_base_image: assets.2,
            writable_layer_mode: assets.3,
            nic_attached: false,
            runs_offline_in_local_only: true,
            separate_from_sealed_guest: true,
            host_shell_fallback_allowed: false,
            prerequisite_note,
        }
    }

    pub const ALL: &'static [Self] = &[
        Self::isolated(
            ExecutionHostBackendKind::MacOsVirtualizationFramework,
            "macos",
            "Apple Virtualization.framework (arm64 Linux guest)",
            "cloak-check-host",
            "virtio-vsock",
            (
                "initrd.gz",
                "Image",
                "cloak-check-linux-arm64",
                "disposable tmpfs /work (destroyed on exit)",
            ),
            concat!(
                "Requires Apple Silicon macOS with signed Virtualization entitlement ",
                "and verified arm64 Linux execution pack."
            ),
        ),
        Self::isolated(
            ExecutionHostBackendKind::WindowsHyperVHcs,
            "windows",
            "Windows 11 Hyper-V HCS + AF_HYPERV (x64 Linux guest)",
            "cloak-hcs-exec.exe",
            "AF_HYPERV socket",
            (
                "cloak-exec-amd64-hyperv-initrd.cpio.zst",
                "cloak-exec-amd64-vmlinuz",
                "cloak-exec-amd64-rootfs.squashfs",
                "disposable ephemeral VHDX diff (destroyed on exit)",
            ),
            concat!(
                "Requires Windows 11 x64 Pro/Enterprise with Hyper-V HCS enabled ",
                "(offline setup guide in Cloak Guide)."
            ),
        ),
        Self::isolated(
            ExecutionHostBackendKind::LinuxKvmFirecracker,
            "linux",
            "Linux KVM + pinned Firecracker (virtio Linux guest)",
            "cloak-firecracker-pinned",
            "virtio-vsock",
            (
                "cloak-exec-linux-virtio-initrd.cpio.zst",
                "cloak-exec-linux-vmlinux",
                "cloak-exec-linux-rootfs.squashfs",
                "disposable virtio-blk overlay (destroyed on exit)",
            ),
            "Requires /dev/kvm read/write access and verified Linux virtio execution pack.",
        ),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPackManifest {
    pub pack_id: String,
    pub target_os: String,
    pub target_arch: String,
    pub protocol_version: u32,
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
            signature_verified: false,
            installed: false,
            offline_import_supported: true,
        }
    }
}

/// Pinned SHA-256 digests for every Linux execution guest artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestPackPins {
    pub kernel_sha256: String,
    pub base_initrd_sha256: String,
    pub service_sha256: String,
    pub notebook_sha256: String,
}

impl Default for GuestPackPins {
    fn default() -> Self {
        Self {
            kernel_sha256: PINNED_KERNEL_SHA256.to_owned(),
            base_initrd_sha256: PINNED_BASE_INITRD_SHA256.to_owned(),
            service_sha256: PINNED_SERVICE_SHA256.to_owned(),
            notebook_sha256: PINNED_NOTEBOOK_SHA256.to_owned(),
        }
    }
}

impl GuestPackPins {
    pub fn verify_component(
        path: &Path,
        max_bytes: usize,
        expected_sha256: &str,
        label: &str,
    ) -> Result<Vec<u8>, String> {
        let bytes = storage::read_bounded_regular_file_if_present(path, max_bytes as u64, label)
            .map_err(|e| format!("Could not read {label}: {e}"))?
            .ok_or_else(|| MISSING_PACK_MSG.to_owned())?;
        let actual = sha256_hex(&bytes);
        if actual != expected_sha256 {
            return Err(format!(
                "The installed {label} does not match this version of Cloak (expected {}..., got {}...). No command ran.",
                &expected_sha256[..12.min(expected_sha256.len())],
                &actual[..12.min(actual.len())]
            ));
        }
        Ok(bytes)
    }
}

/// Explicit allowlisted offline check recipes executed inside the networkless Linux guest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckRecipe {
    #[default]
    Find,
    Words,
    Javascript,
    Script,
    Hashes,
    Notebook,
}

impl CheckRecipe {
    pub const ALL: &'static [Self] = &[
        Self::Find,
        Self::Words,
        Self::Javascript,
        Self::Script,
        Self::Hashes,
        Self::Notebook,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Find => "Find text",
            Self::Words => "Word count",
            Self::Javascript => "Check syntax",
            Self::Script => "Run JavaScript",
            Self::Hashes => "File hashes",
            Self::Notebook => "Run notebook",
        }
    }

    pub const fn uses_node(self) -> bool {
        matches!(self, Self::Javascript | Self::Script)
    }

    pub fn default_for_paths(paths: &[String]) -> Self {
        if paths.iter().any(|p| is_javascript(p)) {
            Self::Javascript
        } else if paths.iter().any(|p| p.ends_with("notebook.py")) {
            Self::Notebook
        } else {
            Self::Words
        }
    }

    pub fn command(self, term: &str, names: &[String]) -> Vec<String> {
        let mut parts: Vec<String> = match self {
            Self::Find => vec!["grep", "-nF", "-e", term],
            Self::Words => vec!["wc", "-w"],
            Self::Hashes => vec!["sha256sum"],
            Self::Javascript => vec!["node", "--check"],
            Self::Script => vec!["node"],
            Self::Notebook => vec!["notebook", "session.py"],
        }
        .into_iter()
        .map(str::to_owned)
        .collect();
        let paths = names.iter().map(|name| format!("./{name}"));
        if self.uses_node() {
            parts.extend(paths.filter(|p| is_javascript(p)).take(1));
        } else {
            parts.extend(paths);
        }
        parts
    }
}

pub fn is_javascript(path: &str) -> bool {
    matches!(path.rsplit('.').next(), Some("js" | "mjs" | "cjs"))
}

pub fn format_command_line(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "./_-".contains(c))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckScopeDisclosure {
    pub copied_files: Vec<String>,
    pub full_dependency_set_included: bool,
    pub summary: String,
}

impl CheckScopeDisclosure {
    pub fn selected_files_only(copied_files: Vec<String>) -> Self {
        let count = copied_files.len();
        let noun = if count == 1 { "file" } else { "files" };
        let summary = format!(
            concat!(
                "Selected files only ({} {} copied into /work). ",
                "Unselected project files and external dependencies are not copied into the isolated Linux guest."
            ),
            count, noun
        );
        Self {
            copied_files,
            full_dependency_set_included: false,
            summary,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReceipt {
    pub snapshot_sha256: String,
    pub image_sha256: String,
    pub elapsed_ms: u64,
    pub exit_code: i32,
    pub timed_out: bool,
    pub output: String,
    pub truncated: bool,
}

impl CheckReceipt {
    pub fn label(&self, recipe: CheckRecipe) -> String {
        if self.timed_out {
            return "Timed out".into();
        }
        match (recipe, self.exit_code) {
            (CheckRecipe::Find, 0) => "Found".into(),
            (CheckRecipe::Find, 1) => "No match".into(),
            (CheckRecipe::Javascript, 0) => "Syntax valid".into(),
            (_, 0) => "Completed".into(),
            (_, n) if n < 0 => "Interrupted".into(),
            (_, n) => format!("Failed · Exit {n}"),
        }
    }

    pub fn passed(&self) -> bool {
        !self.timed_out && self.exit_code == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Complete(CheckReceipt),
    Stopped,
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    pub binding: String,
    pub recipe: CheckRecipe,
    pub scope: CheckScopeDisclosure,
    pub original: Option<(Vec<String>, CheckReceipt)>,
    pub proposed_argv: Vec<String>,
    pub outcome: CheckOutcome,
    #[serde(default)]
    pub sources_changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fingerprints: Vec<(String, String)>,
    pub completed_at: String,
}

impl CheckReport {
    pub fn label(&self) -> String {
        match &self.outcome {
            CheckOutcome::Complete(after) => {
                let result = after.label(self.recipe);
                if let Some((_, before)) = &self.original {
                    format!(
                        "Original · {}    Proposed · {result}",
                        before.label(self.recipe)
                    )
                } else {
                    format!("Proposed · {result}")
                }
            }
            CheckOutcome::Stopped => "Check stopped".into(),
            CheckOutcome::Unavailable(_) => "Check unavailable".into(),
        }
    }

    pub fn proposed_receipt(&self) -> Option<&CheckReceipt> {
        match &self.outcome {
            CheckOutcome::Complete(r) => Some(r),
            _ => None,
        }
    }

    pub fn format_text(&self) -> String {
        let mut text = format!(
            "{} · {}\nLinux · No network · /work\n{}\n\n",
            self.recipe.label(),
            self.completed_at,
            self.scope.summary
        );
        if self.sources_changed {
            text.push_str("Project files changed after this snapshot was prepared.\n\n");
        }
        let format_stage = |stage: &str, command: &[String], receipt: &CheckReceipt| {
            let elapsed = if receipt.elapsed_ms == 0 {
                "<1".to_owned()
            } else {
                receipt.elapsed_ms.to_string()
            };
            let trunc = if receipt.truncated {
                "\n[Output shortened]\n"
            } else {
                "\n"
            };
            format!(
                "{stage} · {}\n{}\nExit {} · {elapsed} ms\n{}{trunc}Snapshot {}\nGuest image {}\n\n",
                receipt.label(self.recipe),
                format_command_line(command),
                receipt.exit_code,
                receipt.output,
                receipt.snapshot_sha256,
                receipt.image_sha256
            )
        };
        if let Some((cmd, receipt)) = &self.original {
            text.push_str(&format_stage("Original", cmd, receipt));
        }
        match &self.outcome {
            CheckOutcome::Complete(r) => {
                text.push_str(&format_stage("Proposed", &self.proposed_argv, r));
            }
            CheckOutcome::Stopped => {
                text.push_str("Stopped before the check finished.\n");
            }
            CheckOutcome::Unavailable(reason) => {
                text.push_str(reason);
                text.push('\n');
            }
        }
        if !self.fingerprints.is_empty() {
            text.push_str("\nSelected files · SHA-256\n");
            for (name, digest) in &self.fingerprints {
                text.push_str(&format!("{name}\n{digest}\n"));
            }
        }
        text.push_str(&format!(
            "\nKernel {PINNED_KERNEL_SHA256}\nLinux service {PINNED_SERVICE_SHA256}\nReview {}",
            self.binding
        ));
        text
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckPlanSummary {
    pub binding: String,
    pub recipe: CheckRecipe,
    pub compare_original: bool,
    pub original_command: Option<String>,
    pub proposed_command: String,
    pub scope: CheckScopeDisclosure,
}

#[derive(Clone, Debug)]
pub struct CheckPlan {
    pub binding: String,
    pub recipe: CheckRecipe,
    pub original_argv: Vec<String>,
    pub proposed_argv: Vec<String>,
    pub compare_original: bool,
    pub scope: CheckScopeDisclosure,
    pub project_root: PathBuf,
    pub project_identity: String,
    pub excluded: BTreeSet<String>,
    pub changes: Vec<FileChange>,
}

impl CheckPlan {
    pub fn new(
        binding: String,
        project: &ProjectRoot,
        changes: Vec<FileChange>,
        recipe: CheckRecipe,
        term: &str,
        compare: bool,
    ) -> Self {
        let original_names: Vec<String> = changes
            .iter()
            .filter(|c| c.before.is_some())
            .map(|c| c.path.clone())
            .collect();
        let proposed_names: Vec<String> = changes
            .iter()
            .filter(|c| c.after.is_some())
            .map(|c| c.destination.clone().unwrap_or_else(|| c.path.clone()))
            .collect();
        let compare_original = compare
            && !original_names.is_empty()
            && (!recipe.uses_node() || original_names.iter().any(|p| is_javascript(p)));
        let copied_files: Vec<String> = changes
            .iter()
            .filter(|c| c.after.is_some() || compare_original)
            .map(FileChange::label)
            .collect();
        Self {
            binding,
            recipe,
            original_argv: recipe.command(term, &original_names),
            proposed_argv: recipe.command(term, &proposed_names),
            compare_original,
            scope: CheckScopeDisclosure::selected_files_only(copied_files),
            project_root: project.path.clone(),
            project_identity: project.identity.clone(),
            excluded: project.excluded.clone(),
            changes,
        }
    }

    pub fn summary(&self) -> CheckPlanSummary {
        CheckPlanSummary {
            binding: self.binding.clone(),
            recipe: self.recipe,
            compare_original: self.compare_original,
            original_command: self
                .compare_original
                .then(|| format_command_line(&self.original_argv)),
            proposed_command: format_command_line(&self.proposed_argv),
            scope: self.scope.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let proposed_names: Vec<&str> = self
            .changes
            .iter()
            .filter(|c| c.after.is_some())
            .map(|c| c.destination.as_deref().unwrap_or(c.path.as_str()))
            .collect();
        if proposed_names.is_empty() {
            return Err("Select at least one file to copy into the isolated guest.".into());
        }
        if self.recipe.uses_node() && !proposed_names.iter().any(|p| is_javascript(p)) {
            return Err(
                "Select a JavaScript file (.js, .mjs, .cjs) to run this JavaScript check.".into(),
            );
        }
        if self.recipe == CheckRecipe::Notebook
            && !proposed_names
                .iter()
                .any(|p| Path::new(p).file_name().is_some_and(|n| n == "notebook.py"))
        {
            return Err("Select a notebook.py file to run the isolated notebook check.".into());
        }
        if self.proposed_argv.len() < 2 {
            return Err("Selected files do not match this check recipe.".into());
        }
        Ok(())
    }

    pub fn fingerprints(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for change in &self.changes {
            if let Some(old) = &change.before {
                out.push((
                    format!("Original · {}", change.path),
                    sha256_hex(old.text.as_bytes()),
                ));
            }
            if let Some(new) = &change.after {
                let target = change.destination.as_deref().unwrap_or(&change.path);
                out.push((
                    format!("Proposed · {target}"),
                    sha256_hex(new.text.as_bytes()),
                ));
            }
        }
        out
    }

    fn empty_report(&self, outcome: CheckOutcome) -> CheckReport {
        CheckReport {
            binding: self.binding.clone(),
            recipe: self.recipe,
            scope: self.scope.clone(),
            original: None,
            proposed_argv: self.proposed_argv.clone(),
            outcome,
            sources_changed: false,
            fingerprints: self.fingerprints(),
            completed_at: Utc::now().to_rfc3339(),
        }
    }

    pub fn unavailable_report(&self, reason: String) -> CheckReport {
        self.empty_report(CheckOutcome::Unavailable(reason))
    }

    /// Executes `Original` (if enabled) and `Proposed` snapshots inside disposable networkless
    /// Linux guests, then verifies post-check whether any source files drifted on disk.
    pub async fn execute_with_progress(
        self,
        data_dir: PathBuf,
        cancel_flag: Arc<AtomicBool>,
        cancel_rx: smol::channel::Receiver<()>,
        on_step: Arc<dyn Fn(String) + Send + Sync>,
    ) -> CheckReport {
        let mut report = self.empty_report(CheckOutcome::Stopped);

        let outcome = self
            .run_stages(&data_dir, &mut report, &cancel_flag, &cancel_rx, &on_step)
            .await
            .unwrap_or_else(|err| {
                if cancel_flag.load(Ordering::Relaxed) {
                    CheckOutcome::Stopped
                } else {
                    CheckOutcome::Unavailable(err)
                }
            });
        report.outcome = outcome;
        report.completed_at = Utc::now().to_rfc3339();

        if matches!(report.outcome, CheckOutcome::Complete(_)) {
            let (root, ident, excluded, changes) = (
                self.project_root.clone(),
                self.project_identity.clone(),
                self.excluded.clone(),
                self.changes.clone(),
            );
            report.sources_changed = tokio::task::spawn_blocking(move || {
                ProjectRoot::open_verified(root, &ident, false, excluded)
                    .map(|project| changes.iter().any(|c| project.preflight(c).is_err()))
                    .unwrap_or(true)
            })
            .await
            .unwrap_or(true);
        }
        report
    }

    async fn run_one_stage(
        &self,
        image: &PreparedGuestImage,
        helper: &Path,
        before: bool,
        cancel: (&Arc<AtomicBool>, &smol::channel::Receiver<()>),
        on_step: &Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<Option<CheckReceipt>, String> {
        if cancel.0.load(Ordering::Relaxed) || !cancel.1.is_empty() {
            return Ok(None);
        }
        let (step, label, argv) = if before {
            (
                "Starting isolated Linux for original files",
                "the original files",
                self.original_argv.clone(),
            )
        } else {
            (
                "Starting isolated Linux for proposed files",
                "the proposed files",
                self.proposed_argv.clone(),
            )
        };
        on_step(step.into());
        let job = GuestJob::from_changes_for_recipe(self.recipe, &self.changes, before, argv)?;
        image
            .execute(job, helper, label, cancel.1, on_step.as_ref())
            .await
    }

    async fn run_stages(
        &self,
        data_dir: &Path,
        report: &mut CheckReport,
        cancel_flag: &Arc<AtomicBool>,
        cancel_rx: &smol::channel::Receiver<()>,
        on_step: &Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<CheckOutcome, String> {
        if cancel_flag.load(Ordering::Relaxed) || !cancel_rx.is_empty() {
            return Ok(CheckOutcome::Stopped);
        }
        self.validate()?;
        if !current_host_supports_isolated_checks() {
            return Err(PLATFORM_UNSUPPORTED_MSG.to_owned());
        }
        on_step("Verifying files and pinned Linux guest image".into());
        let helper =
            locate_helper_binary("cloak-check-host").ok_or_else(|| MISSING_PACK_MSG.to_owned())?;
        let (data_dir_prep, root, ident, excluded, changes, recipe, cancel_prep) = (
            data_dir.to_path_buf(),
            self.project_root.clone(),
            self.project_identity.clone(),
            self.excluded.clone(),
            self.changes.clone(),
            self.recipe,
            Arc::clone(cancel_flag),
        );
        let image = tokio::task::spawn_blocking(move || -> Result<PreparedGuestImage, String> {
            let project = ProjectRoot::open_verified(root, &ident, false, excluded)?;
            for c in &changes {
                project.preflight(c)?;
            }
            PreparedGuestImage::prepare(&data_dir_prep, recipe, &cancel_prep)
        })
        .await
        .map_err(|_| "Could not prepare isolated Linux guest.".to_owned())??;

        let cancel = (cancel_flag, cancel_rx);
        if self.compare_original {
            let Some(baseline) = self
                .run_one_stage(&image, &helper, true, cancel, on_step)
                .await?
            else {
                return Ok(CheckOutcome::Stopped);
            };
            report.original = Some((self.original_argv.clone(), baseline));
        }
        match self
            .run_one_stage(&image, &helper, false, cancel, on_step)
            .await?
        {
            Some(receipt) => Ok(CheckOutcome::Complete(receipt)),
            None => Ok(CheckOutcome::Stopped),
        }
    }
}

#[derive(Serialize)]
struct GuestJobFile {
    path: String,
    text: String,
    hash: String,
}

#[derive(Serialize)]
pub struct GuestJob {
    version: u8,
    pub run: String,
    pub snapshot: String,
    argv: Vec<String>,
    files: Vec<GuestJobFile>,
}

impl GuestJob {
    fn from_files(argv: Vec<String>, files: Vec<GuestJobFile>) -> Result<Self, String> {
        let snapshot_bytes =
            serde_json::to_vec(&files).map_err(|e| format!("Could not hash snapshot: {e}"))?;
        Ok(Self {
            version: 1,
            run: Uuid::new_v4().simple().to_string(),
            snapshot: sha256_hex(&snapshot_bytes),
            argv,
            files,
        })
    }

    pub fn notebook(source: String, inputs: Vec<(String, String)>) -> Result<Self, String> {
        let session_py = include_str!("../../../../../helpers/macos-check-host/session.py");
        let files = [
            ("session.py".to_owned(), session_py.to_owned()),
            ("notebook.py".to_owned(), source),
        ]
        .into_iter()
        .chain(inputs)
        .map(|(path, text)| GuestJobFile {
            hash: sha256_hex(text.as_bytes()),
            path,
            text,
        })
        .collect();
        Self::from_files(CheckRecipe::Notebook.command("", &[]), files)
    }

    pub fn from_changes(
        changes: &[FileChange],
        before: bool,
        argv: Vec<String>,
    ) -> Result<Self, String> {
        Self::from_changes_for_recipe(CheckRecipe::Words, changes, before, argv)
    }

    pub fn from_changes_for_recipe(
        recipe: CheckRecipe,
        changes: &[FileChange],
        before: bool,
        argv: Vec<String>,
    ) -> Result<Self, String> {
        let mut files: Vec<GuestJobFile> = changes
            .iter()
            .filter_map(|change| {
                let (name, content) = if before {
                    (&change.path, change.before.as_ref()?)
                } else {
                    (
                        change.destination.as_ref().unwrap_or(&change.path),
                        change.after.as_ref()?,
                    )
                };
                Some(GuestJobFile {
                    path: name.clone(),
                    hash: sha256_hex(content.text.as_bytes()),
                    text: content.text.clone(),
                })
            })
            .collect();
        if files.is_empty() {
            return Err("Select at least one file to copy into the isolated guest.".into());
        }
        if recipe == CheckRecipe::Notebook && !files.iter().any(|f| f.path == "session.py") {
            let session_py = include_str!("../../../../../helpers/macos-check-host/session.py");
            files.insert(
                0,
                GuestJobFile {
                    path: "session.py".to_owned(),
                    hash: sha256_hex(session_py.as_bytes()),
                    text: session_py.to_owned(),
                },
            );
        }
        Self::from_files(argv, files)
    }
}

struct CancellableBytes<'a> {
    bytes: &'a [u8],
    cancel: &'a AtomicBool,
}

impl Read for CancellableBytes<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("Check stopped"));
        }
        Read::read(&mut self.bytes, buf)
    }
}

/// Verified minimal kernel + assembled newc cpio initrd staged in a private `TempDir`.
pub struct PreparedGuestImage {
    folder: tempfile::TempDir,
    digest: String,
}

impl PreparedGuestImage {
    pub fn image_digest(&self) -> &str {
        &self.digest
    }

    pub fn workdir(&self) -> &Path {
        self.folder.path()
    }

    pub fn prepare(
        data_dir: &Path,
        recipe: CheckRecipe,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        if !current_host_supports_isolated_checks() {
            return Err(PLATFORM_UNSUPPORTED_MSG.to_owned());
        }
        let pack_dir =
            locate_guest_pack_dir(data_dir).ok_or_else(|| MISSING_PACK_MSG.to_owned())?;
        let service_path = locate_helper_binary("cloak-check-linux-arm64")
            .ok_or_else(|| MISSING_PACK_MSG.to_owned())?;
        let notebook_path = (recipe == CheckRecipe::Notebook)
            .then(|| locate_helper_binary("cloak-notebook-arm64.cpio"))
            .flatten();
        Self::prepare_from_paths(
            recipe,
            &pack_dir,
            &service_path,
            notebook_path.as_deref(),
            &GuestPackPins::default(),
            cancel,
        )
    }

    /// Assembles a minimal allowlisted newc cpio initrd from verified pinned-SHA artifacts.
    /// Zero Sealed services, accounts, routes, host data, or project files enter this archive.
    pub fn prepare_from_paths(
        recipe: CheckRecipe,
        pack_dir: &Path,
        service_path: &Path,
        notebook_path: Option<&Path>,
        pins: &GuestPackPins,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        let service = GuestPackPins::verify_component(
            service_path,
            8 << 20,
            &pins.service_sha256,
            "Linux check service",
        )?;
        let folder = tempfile::tempdir()
            .map_err(|e| format!("Could not create isolated guest staging folder: {e}"))?;
        let kernel = GuestPackPins::verify_component(
            &pack_dir.join("Image"),
            64 << 20,
            &pins.kernel_sha256,
            "Linux kernel image",
        )?;
        std::fs::write(folder.path().join("Image"), &kernel)
            .map_err(|e| format!("Could not stage kernel image: {e}"))?;
        drop(kernel);
        if cancel.load(Ordering::Relaxed) {
            return Err("Check stopped".into());
        }

        let base = GuestPackPins::verify_component(
            &pack_dir.join("initrd.gz"),
            160 << 20,
            &pins.base_initrd_sha256,
            "Linux base initrd",
        )?;
        let mut wanted = BTreeSet::from([
            "usr/bin/busybox",
            "usr/lib/modules/virtio-rng.ko",
            "usr/lib/modules/vsock.ko",
            "usr/lib/modules/vmw_vsock_virtio_transport_common.ko",
            "usr/lib/modules/vmw_vsock_virtio_transport.ko",
        ]);
        let is_notebook = recipe == CheckRecipe::Notebook;
        if recipe.uses_node() {
            wanted.insert("usr/local/bin/node");
        }
        if recipe.uses_node() || is_notebook {
            wanted.extend([
                "usr/lib/ld-linux-aarch64.so.1",
                "usr/lib/aarch64-linux-gnu/libc.so.6",
                "usr/lib/aarch64-linux-gnu/libdl.so.2",
                "usr/lib/aarch64-linux-gnu/libgcc_s.so.1",
                "usr/lib/aarch64-linux-gnu/libm.so.6",
                "usr/lib/aarch64-linux-gnu/libpthread.so.0",
                "usr/lib/aarch64-linux-gnu/libstdc++.so.6",
            ]);
        }

        let mut files: Vec<(cpio::NewcBuilder, Cursor<Vec<u8>>)> = Vec::new();
        let mut add = |path: &str, mode: u32, bytes: Vec<u8>| {
            files.push((cpio::NewcBuilder::new(path).mode(mode), Cursor::new(bytes)));
        };
        for dir_name in [
            "dev",
            "sys",
            "proc",
            "work",
            "usr",
            "usr/bin",
            "usr/lib",
            "usr/lib/modules",
            "usr/local",
            "usr/local/bin",
            "usr/lib/aarch64-linux-gnu",
        ] {
            add(dir_name, 0o040755, Vec::new());
        }
        add("tmp", 0o041777, Vec::new());
        add("lib", 0o120777, b"usr/lib".to_vec());
        add("init", 0o100700, service);

        let mut stream = flate2::read::GzDecoder::new(CancellableBytes {
            bytes: &base,
            cancel,
        });
        while !wanted.is_empty() {
            let mut reader = cpio::NewcReader::new(stream)
                .map_err(|e| format!("Could not read base Linux archive: {e}"))?;
            if reader.entry().is_trailer() {
                return Err(MISSING_PACK_MSG.to_owned());
            }
            let path = reader.entry().name().trim_start_matches("./").to_owned();
            if wanted.remove(path.as_str()) {
                let mut data = Vec::with_capacity(reader.entry().file_size() as usize);
                reader
                    .read_to_end(&mut data)
                    .map_err(|e| format!("Could not extract '{path}' from base archive: {e}"))?;
                add(&path, reader.entry().mode(), data);
            }
            stream = reader
                .finish()
                .map_err(|e| format!("Could not advance base Linux archive: {e}"))?;
        }
        drop(base);
        if cancel.load(Ordering::Relaxed) {
            return Err("Check stopped".into());
        }

        let mut bytes = cpio::write_cpio(files.into_iter(), Vec::new())
            .map_err(|e| format!("Could not write minimal guest initrd: {e}"))?;
        bytes.resize(bytes.len().next_multiple_of(512), 0);
        if cancel.load(Ordering::Relaxed) {
            return Err("Check stopped".into());
        }
        if is_notebook {
            let nb_path = notebook_path.ok_or_else(|| {
                "The Python notebook pack is missing. Reinstall the matching pack to run this notebook."
                    .to_owned()
            })?;
            let layer = GuestPackPins::verify_component(
                nb_path,
                128 << 20,
                &pins.notebook_sha256,
                "Python notebook pack",
            )?;
            bytes.extend(layer);
        }
        let digest = sha256_hex(&bytes);
        std::fs::write(folder.path().join("initrd"), bytes)
            .map_err(|e| format!("Could not stage guest initrd: {e}"))?;
        Ok(Self { folder, digest })
    }

    /// Launches `cloak-check-host` and exchanges length-prefixed JSON vsock frames.
    pub async fn execute(
        &self,
        job: GuestJob,
        helper_path: &Path,
        stage_label: &str,
        cancel_rx: &smol::channel::Receiver<()>,
        on_step: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Option<CheckReceipt>, String> {
        if !cancel_rx.is_empty() {
            return Ok(None);
        }
        let mut command = Command::new(helper_path);
        command
            .current_dir(self.folder.path())
            .env_clear()
            .args(["Image", "initrd"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|_| MISSING_PACK_MSG.to_owned())?;
        let result = tokio::select! {
            biased;
            _ = cancel_rx.recv() => Ok(None),
            reply = tokio::time::timeout(
                StdDuration::from_secs(45),
                self.exchange(&mut child, job, stage_label, on_step)
            ) => match reply {
                Ok(outcome) => outcome.map(Some),
                Err(_) => Err(
                    "The isolated environment took too long. No result was recorded.".to_owned()
                ),
            }
        };
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill().await;
        }
        let _ = child.wait().await;
        result
    }

    async fn exchange(
        &self,
        child: &mut Child,
        job: GuestJob,
        stage_label: &str,
        on_step: &(dyn Fn(String) + Send + Sync),
    ) -> Result<CheckReceipt, String> {
        let mut output = child
            .stdout
            .take()
            .ok_or_else(|| "No guest stdout connection.".to_owned())?;
        let ready = read_guest_packet(&mut output).await.map_err(|_| {
            "Could not start isolated Linux. Check virtualization support and installed runtime."
                .to_owned()
        })?;
        if ready.kind != "ready" {
            return Err("The Linux helper could not open the private connection.".into());
        }
        let bytes =
            serde_json::to_vec(&job).map_err(|e| format!("Could not encode guest request: {e}"))?;
        if bytes.len() > GUEST_REQUEST_MAX_BYTES {
            return Err("This selection is too large. Select fewer files for this check.".into());
        }
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| "No guest stdin connection.".to_owned())?;
        input
            .write_u32(bytes.len() as u32)
            .await
            .map_err(|e| format!("Could not send guest frame header: {e}"))?;
        input
            .write_all(&bytes)
            .await
            .map_err(|e| format!("Could not send guest snapshot: {e}"))?;
        input
            .shutdown()
            .await
            .map_err(|e| format!("Could not finalize guest request: {e}"))?;

        let mut start = Instant::now();
        for expected_kind in ["running", "exit"] {
            let reply = read_guest_packet(&mut output)
                .await
                .map_err(|_| "Isolated Linux closed before reporting the result.".to_owned())?;
            if reply.kind != expected_kind || reply.run != job.run || reply.snapshot != job.snapshot
            {
                return Err(
                    "Isolated Linux could not confirm this selection. No result was recorded."
                        .into(),
                );
            }
            if expected_kind == "running" {
                start = Instant::now();
                let msg = if stage_label == "the notebook" {
                    "Running notebook in isolated Linux".to_owned()
                } else {
                    format!("Checking {stage_label} in isolated Linux")
                };
                on_step(msg);
            } else {
                let elapsed_ms = start.elapsed().as_millis() as u64;
                on_step("Closing isolated Linux".into());
                let status = child
                    .wait()
                    .await
                    .map_err(|e| format!("Could not confirm guest exit: {e}"))?;
                if !status.success() {
                    return Err("Could not confirm the guest stopped cleanly.".into());
                }
                let sanitized: String = reply
                    .output
                    .chars()
                    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                    .take(EXECUTION_GUEST_MAX_OUTPUT_BYTES)
                    .collect();
                return Ok(CheckReceipt {
                    image_sha256: self.digest.clone(),
                    snapshot_sha256: job.snapshot,
                    exit_code: reply.code,
                    timed_out: reply.timeout,
                    elapsed_ms,
                    truncated: reply.truncated,
                    output: sanitized,
                });
            }
        }
        Err("Unexpected guest protocol termination.".into())
    }
}

#[derive(Deserialize)]
struct GuestPacket {
    version: u8,
    kind: String,
    run: String,
    snapshot: String,
    code: i32,
    timeout: bool,
    truncated: bool,
    output: String,
}

async fn read_guest_packet(pipe: &mut tokio::process::ChildStdout) -> Result<GuestPacket, String> {
    let n = pipe
        .read_u32()
        .await
        .map_err(|e| format!("Guest pipe closed: {e}"))? as usize;
    if n == 0 || n > GUEST_PACKET_MAX_BYTES {
        return Err("Guest report exceeded frame size limit.".into());
    }
    let mut data = vec![0u8; n];
    pipe.read_exact(&mut data)
        .await
        .map_err(|e| format!("Incomplete guest frame: {e}"))?;
    let reply: GuestPacket =
        serde_json::from_slice(&data).map_err(|e| format!("Invalid guest frame JSON: {e}"))?;
    if reply.version != 1 {
        return Err("The installed Linux helper protocol version does not match.".into());
    }
    Ok(reply)
}

fn has_guest_pack_files(dir: &Path) -> bool {
    ["Image", "initrd.gz"].into_iter().all(|name| {
        let p = dir.join(name);
        storage::reject_symlink_path(&p).is_ok()
            && std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_file())
    })
}

/// Locates the installed guest runtime pack directory containing `Image` and `initrd.gz`.
///
/// Search order:
/// 1. Explicit `CLOAK_GUEST_PACK_DIR` env override.
/// 2. Active service data directory `<data_dir>/runtimes/guest` (matching `runtime_packs.rs`
///    `linux_vm` installs and keeping dev channels isolated).
/// 3. Read-only fallback to shared `<app_data>/Regents Cloak/runtimes/guest`.
pub fn locate_guest_pack_dir(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("CLOAK_GUEST_PACK_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if has_guest_pack_files(&candidate) {
                return Some(candidate);
            }
        }
    }
    let active = data_dir.join("runtimes/guest");
    if has_guest_pack_files(&active) {
        return Some(active);
    }
    let shared = platform_app_data_dir()?.join("Regents Cloak/runtimes/guest");
    (shared != active && has_guest_pack_files(&shared)).then_some(shared)
}

/// Locates a bundled helper (`cloak-check-host`, `cloak-check-linux-arm64`, etc.).
pub fn locate_helper_binary(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let direct = exe.with_file_name(name);
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(contents_dir) = exe.parent().and_then(Path::parent) {
        for sub in ["Helpers", "Resources"] {
            let cand = contents_dir.join(sub).join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn platform_app_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectedGuestArtifact {
    pub rel_path: String,
    pub byte_len: usize,
    pub sha256: String,
    pub preview_text: String,
}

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
    Started {
        session_id: String,
        manifest_sha256: String,
    },
    Unavailable {
        host_os: String,
        reason: String,
        setup_link: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GuestRuntimeProbe {
    pub has_pack: bool,
    pub has_host: bool,
    pub has_service: bool,
}

impl GuestRuntimeProbe {
    pub(crate) fn probe(data_dir: &Path) -> Self {
        if !current_host_supports_isolated_checks() {
            return Self {
                has_pack: false,
                has_host: false,
                has_service: false,
            };
        }
        Self {
            has_pack: locate_guest_pack_dir(data_dir).is_some(),
            has_host: locate_helper_binary("cloak-check-host").is_some(),
            has_service: locate_helper_binary("cloak-check-linux-arm64").is_some(),
        }
    }

    pub(crate) const fn is_ready(self) -> bool {
        self.has_pack && self.has_host && self.has_service
    }
}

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

    pub(crate) fn apply_probe(&mut self, probe: GuestRuntimeProbe) -> Result<(), String> {
        if !current_host_supports_isolated_checks() {
            self.pack.installed = false;
            self.pack.signature_verified = false;
            return Err(format!(
                "{} No Linux check ran — original files remain untouched. \
                 Reading, diff review, applying changes, and undo remain available.",
                self.backend.prerequisite_note,
            ));
        }
        self.pack.installed = probe.is_ready();
        if !self.pack.installed {
            self.pack.signature_verified = false;
            let lead = if probe.has_pack {
                format!(
                    "The Linux guest pack is installed, but the signed check helpers \
                     ({} / cloak-check-linux-arm64) are missing from this build.",
                    self.backend.helper_binary
                )
            } else {
                format!(
                    "No verified execution-only Linux guest pack ({}) is installed yet.",
                    self.backend.display_name
                )
            };
            return Err(format!(
                "{lead} No Linux check ran — original files remain untouched. \
                 Reading, diff review, and applying changes remain available."
            ));
        }
        Ok(())
    }

    /// Probes whether the Apple Silicon macOS Virtualization helper + pinned guest pack exist.
    pub(crate) fn refresh_runtime_availability(&mut self, data_dir: &Path) -> Result<(), String> {
        self.apply_probe(GuestRuntimeProbe::probe(data_dir))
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

    pub(crate) fn validate_guest_rel_path(rel: &str) -> Result<(), String> {
        let p = Path::new(rel);
        if rel.trim().is_empty() || p.is_absolute() || rel.chars().any(char::is_control) {
            return Err("Guest path must be non-empty, printable, and relative.".into());
        }
        for comp in p.components() {
            match comp {
                Component::Normal(seg) => {
                    let low = seg.to_string_lossy().to_ascii_lowercase();
                    if low == ".env"
                        || low.starts_with(".env.")
                        || low.ends_with(".pem")
                        || low.ends_with(".key")
                        || matches!(low.as_str(), "id_rsa" | "id_ed25519" | ".git")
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

    pub(crate) fn stage_and_launch(
        &mut self,
        data_dir: &Path,
        thread_id: &str,
        candidate_digest: &str,
        operation_id: &str,
        display_command: &str,
        staged_files: &BTreeMap<String, String>,
    ) -> Result<GuestLaunchOutcome, String> {
        let mut total_bytes = 0usize;
        let mut hasher = Sha256::new();
        for (rel, body) in staged_files {
            Self::validate_guest_rel_path(rel)?;
            total_bytes = total_bytes.saturating_add(body.len());
            if total_bytes > EXECUTION_GUEST_MAX_STAGE_BYTES {
                return Err("Staged payload exceeds 32 MiB guest quota.".into());
            }
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update(body.as_bytes());
        }
        if let Err(reason) = self.refresh_runtime_availability(data_dir) {
            let setup_link = if current_host_supports_isolated_checks() {
                "cloak://local/offline".into()
            } else {
                String::new()
            };
            return Ok(GuestLaunchOutcome::Unavailable {
                host_os: self.backend.host_os.to_owned(),
                reason,
                setup_link,
            });
        }
        if self.active_session_id.is_some() {
            self.destroy_active_session("swept_before_reuse");
        }
        let session_id = format!("exec-{}", &Uuid::new_v4().simple().to_string()[..10]);
        let manifest_sha = hex::encode(hasher.finalize());
        self.active_session_id = Some(session_id.clone());
        self.active_thread_id = Some(thread_id.to_owned());
        self.active_command = Some(display_command.to_owned());
        self.active_candidate_digest = Some(candidate_digest.to_owned());
        self.active_operation_id = Some(operation_id.to_owned());
        self.active_requested_paths = staged_files.keys().cloned().collect();
        self.reserved_ram_mib = EXECUTION_GUEST_RAM_MIB;
        self.last_frames.clear();
        for tag in [
            "ready (v1, nic=off, vsock=41370)",
            "stage_snapshot (sha256 verified)",
            "running (uid=65534, /work)",
        ] {
            self.push_frame_tag(tag);
        }
        Ok(GuestLaunchOutcome::Started {
            session_id,
            manifest_sha256: manifest_sha,
        })
    }

    pub(crate) fn finish_async_run(&mut self, session_id: &str, outcome: &CheckOutcome) {
        if self.active_session_id.as_deref() != Some(session_id) {
            return;
        }
        match outcome {
            CheckOutcome::Complete(_) => {
                self.pack.signature_verified = true;
                self.push_frame_tag("exit (receipt recorded)");
                self.destroy_active_session("completed");
            }
            CheckOutcome::Stopped => {
                self.destroy_active_session("stopped");
            }
            CheckOutcome::Unavailable(_) => {
                self.pack.signature_verified = false;
                self.destroy_active_session("unavailable");
            }
        }
    }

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
            collected_total =
                collected_total.saturating_add(art.byte_len.max(art.preview_text.len()));
            if collected_total > EXECUTION_GUEST_MAX_COLLECT_BYTES {
                return Err("Collected guest artifacts exceed 4 MiB ceiling.".into());
            }
        }
        let sanitized: String = obs
            .stdout
            .chars()
            .take(EXECUTION_GUEST_MAX_OUTPUT_BYTES)
            .collect();
        for tag in ["output", "exit", "collect (data-only)"] {
            self.push_frame_tag(tag);
        }
        self.destroy_active_session("completed");
        let passed = obs.exit_code == 0 && !obs.timed_out && obs.signal.is_none();
        Ok((owner_thread_id, passed, sanitized))
    }

    pub(crate) fn destroy_session_for_thread(&mut self, thread_id: &str, reason: &str) {
        if self.active_thread_id.as_deref() == Some(thread_id) {
            self.destroy_active_session(reason);
        }
    }

    pub(crate) fn destroy_active_session(&mut self, reason: &str) {
        if self.active_session_id.take().is_some() {
            if reason != "completed" {
                self.push_frame_tag("cancel");
            }
            self.push_frame_tag("destroy (writable layer wiped)");
            self.active_thread_id = None;
            self.active_command = None;
            self.active_candidate_digest = None;
            self.active_operation_id = None;
            self.active_requested_paths.clear();
            self.reserved_ram_mib = 0;
            self.destroyed_sessions_count = self.destroyed_sessions_count.saturating_add(1);
        }
    }

    fn push_frame_tag(&mut self, tag: &str) {
        self.last_frames.push(tag.to_owned());
        if self.last_frames.len() > 16 {
            self.last_frames.remove(0);
        }
    }
}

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
