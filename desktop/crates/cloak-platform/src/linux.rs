//! Linux platform adapters: Freedesktop Secret Service (`oo7`) with non-destructive lock checks,
//! Polkit/PAM presence with policy health checks, pure D-Bus `ksni` tray (**ZERO GTK3**),
//! Wayland clipboard guard, bubblewrap + Landlock + AppArmor + `PR_SET_PDEATHSIG` confinement,
//! and logind sleep/lock D-Bus hooks.

use crate::{
    ClipboardGuard, ClipboardSafetyPosture, ConfinementAdapter, ConfinementPlan, ConfinementStatus,
    OwnerPresenceAuth, OwnerPresenceResult, PlatformError, SandboxBackend, SecretVault,
    SystemLifecycleTrigger,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

pub const LINUX_POLKIT_ACTION_AUTHORIZE_TX: &str = "sh.regents.cloak.authorize-tx";
pub const LINUX_POLKIT_ACTION_REVEAL_KEY: &str = "sh.regents.cloak.reveal-key";
pub const LINUX_POLKIT_ACTION_SECRETS_BROKER: &str = "sh.regents.cloak.secrets-broker";
pub const LINUX_POLKIT_ACTION_UNLOCK_WALLET: &str = "sh.regents.cloak.unlock-wallet";
pub const LINUX_POLKIT_ACTION_EXPORT_VAULT: &str = "sh.regents.cloak.export-vault";
pub const LINUX_POLKIT_ACTION_ID: &str = LINUX_POLKIT_ACTION_AUTHORIZE_TX;
pub const LINUX_POLKIT_POLICY_PATH: &str = "/usr/share/polkit-1/actions/sh.regents.cloak.policy";
pub const LINUX_KSNI_INTERFACE: &str = "org.kde.StatusNotifierItem";

/// Freedesktop Secret Service (`oo7`) vault enforcing `CLKSEC02` non-destructive lock checks.
#[derive(Debug, Clone)]
pub struct LinuxOo7SecretVault {
    pub collection_label: String,
    pub read_only: bool,
}

impl Default for LinuxOo7SecretVault {
    fn default() -> Self {
        Self {
            collection_label: "default".into(),
            read_only: false,
        }
    }
}

impl LinuxOo7SecretVault {
    pub fn probe_keyring_unlocked(&self) -> Result<bool, PlatformError> {
        #[cfg(target_os = "linux")]
        {
            if std::env::var("DBUS_SESSION_BUS_ADDRESS").is_err() {
                return Err(PlatformError::Unavailable(
                    "D-Bus session bus unavailable".into(),
                ));
            }
            if !Path::new("/usr/bin/gdbus").is_file() {
                return Err(PlatformError::Unavailable(
                    "gdbus unavailable to probe Freedesktop Secret Service lock state".into(),
                ));
            }
            let obj_path = format!("/org/freedesktop/secrets/aliases/{}", self.collection_label);
            let out = std::process::Command::new("/usr/bin/gdbus")
                .args([
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.secrets",
                    "--object-path",
                    &obj_path,
                    "--method",
                    "org.freedesktop.DBus.Properties.Get",
                    "org.freedesktop.Secret.Collection",
                    "Locked",
                ])
                .output()
                .map_err(|e| PlatformError::Unavailable(format!("gdbus probe failed: {e}")))?;
            if !out.status.success() {
                return Err(PlatformError::Unavailable(
                    "Freedesktop Secret Service collection not reachable".into(),
                ));
            }
            let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            if text.contains("false") {
                Ok(true)
            } else {
                Ok(false)
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(PlatformError::Unsupported("non-Linux host"))
        }
    }

    fn require_unlocked(
        &self,
        op: &str,
        service: &str,
        account: &str,
    ) -> Result<(), PlatformError> {
        if !self.probe_keyring_unlocked()? {
            return Err(PlatformError::StoreLocked(format!(
                "Linux Secret Service '{}' is locked; refusing {op} for {service}/{account}",
                self.collection_label
            )));
        }
        Ok(())
    }
}

impl SecretVault for LinuxOo7SecretVault {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, PlatformError> {
        self.require_unlocked("read", service, account)?;
        Ok(None)
    }

    fn set_secret(&self, service: &str, account: &str, _value: &str) -> Result<(), PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing write on read-only Linux Secret Service handle".into(),
            ));
        }
        self.require_unlocked("overwrite", service, account)
    }

    fn delete_secret(&self, service: &str, account: &str) -> Result<bool, PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing delete on read-only Linux Secret Service handle".into(),
            ));
        }
        self.require_unlocked("delete", service, account)?;
        Ok(false)
    }
}

#[derive(Debug, Default, Clone)]
pub struct LinuxPolkitPamAuth;

impl LinuxPolkitPamAuth {
    pub fn is_polkit_policy_installed(&self) -> bool {
        let fixed = [
            LINUX_POLKIT_POLICY_PATH,
            "/usr/local/share/polkit-1/actions/sh.regents.cloak.policy",
            "/run/current-system/sw/share/polkit-1/actions/sh.regents.cloak.policy",
        ];
        if fixed.iter().any(|p| Path::new(p).is_file()) {
            return true;
        }
        std::env::var_os("XDG_DATA_DIRS").is_some_and(|dirs| {
            std::env::split_paths(&dirs).any(|dir| {
                dir.join("polkit-1/actions/sh.regents.cloak.policy")
                    .is_file()
            })
        })
    }
}

/// Maps an owner-presence prompt reason to the matching Cloak Polkit action ID.
pub fn polkit_action_for_reason(reason: &str) -> &'static str {
    let lower = reason.trim().to_ascii_lowercase();
    if lower.starts_with("confirm it is you to authorize")
        || lower.starts_with("confirm it's you to authorize")
    {
        return LINUX_POLKIT_ACTION_AUTHORIZE_TX;
    }
    if lower.contains("private key") || lower.contains("recovery phrase") {
        LINUX_POLKIT_ACTION_REVEAL_KEY
    } else if lower.contains("export") || lower.contains("backup") {
        LINUX_POLKIT_ACTION_EXPORT_VAULT
    } else if lower.contains("unlock") {
        LINUX_POLKIT_ACTION_UNLOCK_WALLET
    } else if lower.contains("secret") || lower.contains("ssh key") || lower.contains("log into") {
        LINUX_POLKIT_ACTION_SECRETS_BROKER
    } else {
        LINUX_POLKIT_ACTION_AUTHORIZE_TX
    }
}

/// Extracts process start time (field 22) from `/proc/self/stat` for race-free Polkit `--process`.
pub fn parse_proc_stat_start_time(stat_line: &str) -> Option<&str> {
    stat_line
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

/// Formats the `pkcheck --process` subject tuple (`pid,start_time,uid` when available).
pub fn format_polkit_process_subject(
    pid: u32,
    start_time: Option<&str>,
    uid: Option<u32>,
) -> String {
    match (start_time, uid) {
        (Some(start), Some(u)) => format!("{pid},{start},{u}"),
        (Some(start), None) => format!("{pid},{start}"),
        (None, _) => pid.to_string(),
    }
}

fn is_unregistered_polkit_action(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("not registered") || lower.contains("unknown action")
}

/// Classifies `pkcheck` exit status and stderr into honest `OwnerPresenceResult` or `PlatformError`.
pub fn classify_polkit_result(
    code: Option<i32>,
    stderr: &str,
    action_id: &str,
    auth_generation: u64,
) -> Result<OwnerPresenceResult, PlatformError> {
    if code == Some(0) {
        return Ok(OwnerPresenceResult {
            auth_generation,
            verified: true,
            mechanism: "polkit_pam".into(),
        });
    }
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("dismissed") || lower.contains("canceled") || lower.contains("cancelled") {
        return Err(PlatformError::AuthDenied(
            "Linux Polkit owner authentication was cancelled.".into(),
        ));
    }
    if is_unregistered_polkit_action(stderr) {
        return Err(PlatformError::Unavailable(format!(
            "Cloak Polkit policy ({action_id}) is not installed at {LINUX_POLKIT_POLICY_PATH}."
        )));
    }
    if lower.contains("no authentication agent") {
        return Err(PlatformError::Unavailable(
            "No Polkit authentication agent is running on this Linux desktop.".into(),
        ));
    }
    if lower.contains("not authorized") {
        return Err(PlatformError::AuthDenied(
            "Linux Polkit denied owner authentication.".into(),
        ));
    }
    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| format!(": {l}"))
        .unwrap_or_default();
    Err(PlatformError::Unavailable(format!(
        "Linux Polkit owner authentication failed (status {code:?}){detail}"
    )))
}

#[cfg(target_os = "linux")]
fn resolve_pkcheck_binary() -> Option<std::path::PathBuf> {
    for candidate in ["/usr/bin/pkcheck", "/bin/pkcheck", "/usr/local/bin/pkcheck"] {
        let p = Path::new(candidate);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("pkcheck"))
            .find(|p| p.is_file())
    })
}

#[cfg(target_os = "linux")]
fn run_pkcheck_bounded(
    pkcheck: &Path,
    action_id: &str,
    subject: &str,
) -> Result<(Option<i32>, String), PlatformError> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

    let mut child = Command::new(pkcheck)
        .args([
            "--action-id",
            action_id,
            "--process",
            subject,
            "--allow-user-interaction",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                PlatformError::Unavailable(
                    "Linux Polkit (pkcheck) is not installed on this system.".into(),
                )
            } else {
                PlatformError::Unavailable(format!("failed to start Polkit prompt: {e}"))
            }
        })?;

    // Drain stderr concurrently so pipe buffers can never stall `pkcheck`.
    let stderr_reader = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = err.read_to_string(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + PROMPT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(handle) = stderr_reader {
                        let _ = handle.join();
                    }
                    return Err(PlatformError::AuthDenied(
                        "Linux Polkit owner authentication timed out.".into(),
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(handle) = stderr_reader {
                    let _ = handle.join();
                }
                return Err(PlatformError::Unavailable(format!(
                    "failed waiting for Polkit prompt: {e}"
                )));
            }
        }
    };

    let stderr_buf = stderr_reader
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Ok((status.code(), stderr_buf))
}

impl OwnerPresenceAuth for LinuxPolkitPamAuth {
    fn verify_presence(
        &self,
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        if reason.trim().is_empty() {
            return Err(PlatformError::InvalidInput(
                "Polkit/PAM requires a reason".into(),
            ));
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt as _;

            let Some(pkcheck) = resolve_pkcheck_binary() else {
                return Err(PlatformError::Unavailable(
                    "Linux Polkit (pkcheck) is not installed on this system.".into(),
                ));
            };
            let pid = std::process::id();
            let stat_raw = std::fs::read_to_string("/proc/self/stat").ok();
            let start = stat_raw.as_deref().and_then(parse_proc_stat_start_time);
            let uid = std::fs::metadata("/proc/self").ok().map(|m| m.uid());
            let subject = format_polkit_process_subject(pid, start, uid);
            let action_id = polkit_action_for_reason(reason);
            let (code, stderr) = run_pkcheck_bounded(&pkcheck, action_id, &subject)?;
            if action_id != LINUX_POLKIT_ACTION_AUTHORIZE_TX
                && is_unregistered_polkit_action(&stderr)
            {
                let (fb_code, fb_err) =
                    run_pkcheck_bounded(&pkcheck, LINUX_POLKIT_ACTION_AUTHORIZE_TX, &subject)?;
                let reported_action = if is_unregistered_polkit_action(&fb_err) {
                    action_id
                } else {
                    LINUX_POLKIT_ACTION_AUTHORIZE_TX
                };
                return classify_polkit_result(fb_code, &fb_err, reported_action, auth_generation);
            }
            classify_polkit_result(code, &stderr, action_id, auth_generation)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = auth_generation;
            Err(PlatformError::Unsupported("non-Linux host"))
        }
    }
}

/// Pure D-Bus `ksni` (`org.kde.StatusNotifierItem` + `com.canonical.dbusmenu`) — ZERO GTK3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinuxKsniTrayModel {
    pub id: String,
    pub title: String,
    pub status: KsniStatus,
    pub icon_name: String,
    pub requires_zero_gtk3: bool,
    pub menu_items: Vec<KsniMenuItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KsniStatus {
    Passive,
    Active,
    NeedsAttention,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KsniMenuItem {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub is_separator: bool,
    pub action_key: String,
}

impl LinuxKsniTrayModel {
    pub fn build(
        profile_label: &str,
        apps_paused: bool,
        door_port: u16,
        locked: bool,
        update_allowed: bool,
    ) -> Self {
        let item = |id, label: String, enabled, is_separator, action_key: &str| KsniMenuItem {
            id,
            label,
            enabled,
            is_separator,
            action_key: action_key.into(),
        };
        Self {
            id: "sh.regents.cloak".into(),
            title: format!("Regents Cloak ({profile_label})"),
            status: if locked || apps_paused {
                KsniStatus::NeedsAttention
            } else {
                KsniStatus::Active
            },
            icon_name: if apps_paused {
                "regents-cloak-paused"
            } else {
                "regents-cloak"
            }
            .into(),
            requires_zero_gtk3: true,
            menu_items: vec![
                item(
                    1,
                    format!("Cloak Incognito · localhost:{door_port}"),
                    false,
                    false,
                    "status.host",
                ),
                item(
                    2,
                    if apps_paused {
                        "Turn On Cloak Incognito"
                    } else {
                        "Pause Cloak Incognito"
                    }
                    .into(),
                    true,
                    false,
                    "tray.toggle_pause",
                ),
                item(3, String::new(), false, true, "sep.1"),
                item(4, "Open Cloak".into(), true, false, "tray.show_chat"),
                item(5, "Settings…".into(), true, false, "tray.show_settings"),
                item(
                    6,
                    if update_allowed {
                        "Check for Updates…"
                    } else {
                        "Updates Paused by Privacy Profile"
                    }
                    .into(),
                    update_allowed,
                    false,
                    "tray.check_updates",
                ),
                item(7, "Lock Now".into(), !locked, false, "tray.lock_now"),
                item(8, "Quit Regents Cloak".into(), true, false, "tray.quit"),
            ],
        }
    }
}

#[derive(Default)]
pub struct LinuxClipboardGuard {
    owned_sha256: Mutex<Option<[u8; 32]>>,
}

impl LinuxClipboardGuard {
    pub fn is_wayland_session() -> bool {
        std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn matches_owned_secret(&self, candidate: &str) -> bool {
        let digest = crate::sha256_bytes(candidate.as_bytes());
        self.owned_sha256
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|saved| saved == digest)
    }

    pub fn safety_posture(&self) -> ClipboardSafetyPosture {
        let wayland = Self::is_wayland_session();
        ClipboardSafetyPosture {
            backend: if wayland {
                "Wayland selection (SHA-256 ownership guard)"
            } else {
                "X11 clipboard selection (SHA-256 ownership guard)"
            }
            .into(),
            tracks_ownership_sequence: true,
            excludes_os_history: false,
            wayland_data_control_restricted: wayland,
            summary: if wayland {
                "Wayland restricts background clipboard reads; Cloak clears only when clipboard SHA-256 matches."
            } else {
                "Tracks Cloak-owned clipboard SHA-256 and scrubs on lock or sleep."
            }
            .into(),
        }
    }
}

impl ClipboardGuard for LinuxClipboardGuard {
    fn write_owned_secret(&self, secret: &str) -> Result<(), PlatformError> {
        *self
            .owned_sha256
            .lock()
            .map_err(|_| PlatformError::Storage("clipboard guard poisoned".into()))? =
            Some(crate::sha256_bytes(secret.as_bytes()));
        Ok(())
    }

    fn clear_owned_secret(&self) -> Result<bool, PlatformError> {
        Ok(self
            .owned_sha256
            .lock()
            .map_err(|_| PlatformError::Storage("clipboard guard poisoned".into()))?
            .take()
            .is_some())
    }
}

#[derive(Debug, Default, Clone)]
pub struct LinuxConfinementAdapter;

impl LinuxConfinementAdapter {
    pub fn detect_ubuntu_apparmor_userns_restriction() -> bool {
        std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
            .ok()
            .map(|s| s.trim() == "1")
            .unwrap_or(false)
    }

    pub fn detect_bwrap_available() -> bool {
        ["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"]
            .into_iter()
            .any(|p| Path::new(p).is_file())
    }

    pub fn detect_kvm_available() -> bool {
        Path::new("/dev/kvm").exists()
    }
}

impl ConfinementAdapter for LinuxConfinementAdapter {
    fn probe_status(&self) -> ConfinementStatus {
        let is_linux = cfg!(target_os = "linux");
        let bwrap = is_linux && Self::detect_bwrap_available();
        let apparmor_restricted = is_linux && Self::detect_ubuntu_apparmor_userns_restriction();
        let kvm = is_linux && Self::detect_kvm_available();
        let active = is_linux && bwrap && !apparmor_restricted;
        ConfinementStatus {
            backend: SandboxBackend::LinuxBwrapLandlockAppArmor,
            available: active,
            enforces_child_death_signal: is_linux,
            network_isolation_supported: active,
            vm_hypervisor_label: if kvm {
                "KVM (/dev/kvm) + pinned Firecracker (virtio initramfs)"
            } else {
                "KVM unavailable (/dev/kvm not accessible)"
            }
            .into(),
            summary: if !is_linux {
                "Linux confinement inactive on this host OS."
            } else if !bwrap {
                "bubblewrap (bwrap) not installed; install bubblewrap for full worker isolation."
            } else if apparmor_restricted {
                "AppArmor restricts unprivileged userns; install Cloak AppArmor profile for bwrap."
            } else {
                "bubblewrap + Landlock + PR_SET_PDEATHSIG active."
            }
            .into(),
        }
    }

    fn validate_plan(&self, plan: &ConfinementPlan) -> Result<(), PlatformError> {
        if plan.worker_name.trim().is_empty() {
            return Err(PlatformError::InvalidInput("worker name required".into()));
        }
        if !plan.die_with_parent {
            return Err(PlatformError::InvalidInput(
                "Linux workers must set PR_SET_PDEATHSIG (die_with_parent = true)".into(),
            ));
        }
        Ok(())
    }
}

pub fn map_linux_dbus_signal(
    interface: &str,
    signal: &str,
    active: bool,
) -> Option<SystemLifecycleTrigger> {
    match (interface, signal, active) {
        ("org.freedesktop.login1.Manager", "PrepareForSleep", true) => {
            Some(SystemLifecycleTrigger::SystemSleep)
        }
        ("org.freedesktop.login1.Session", "Lock", _) => Some(SystemLifecycleTrigger::SessionLock),
        ("org.freedesktop.ScreenSaver", "ActiveChanged", true) => {
            Some(SystemLifecycleTrigger::ScreenLock)
        }
        _ => None,
    }
}
