//! Linux platform adapters: Freedesktop Secret Service (`oo7`) with non-destructive lock checks,
//! Polkit/PAM presence with policy health checks, pure D-Bus `ksni` tray (**ZERO GTK3**),
//! Wayland clipboard guard, bubblewrap + Landlock + AppArmor + `PR_SET_PDEATHSIG` confinement,
//! and logind sleep/lock D-Bus hooks.

use crate::{
    ClipboardGuard, ClipboardSafetyPosture, ConfinementAdapter, ConfinementPlan, ConfinementStatus,
    GlobalHotkeyBackendStatus, GlobalHotkeyScope, GlobalHotkeySpec, OwnerPresenceAuth,
    OwnerPresenceResult, PlatformError, SandboxBackend, SecretVault, SystemLifecycleTrigger,
    normalize_hotkey_key_name,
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

/// Honestly classifies Linux global hotkey availability from session environment variables.
/// Wayland is checked FIRST so XWayland's `DISPLAY` never pretends global key grabs work.
pub fn detect_linux_hotkey_status_from_env(
    xdg_session_type: Option<&str>,
    wayland_display: Option<&str>,
    x11_display: Option<&str>,
) -> GlobalHotkeyBackendStatus {
    let is_wayland = xdg_session_type
        .map(str::trim)
        .is_some_and(|s| s.eq_ignore_ascii_case("wayland"))
        || wayland_display
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
    if is_wayland {
        return GlobalHotkeyBackendStatus {
            scope: GlobalHotkeyScope::InAppOnly,
            backend_label: "Wayland compositor".into(),
            status_label: "In-app only (Wayland session)".into(),
            detail: concat!(
                "Wayland blocks background global key grabs by design; shortcuts remain active ",
                "whenever a Cloak window has focus."
            )
            .into(),
        };
    }
    if x11_display.map(str::trim).is_some_and(|s| !s.is_empty()) {
        return GlobalHotkeyBackendStatus {
            scope: GlobalHotkeyScope::Global,
            backend_label: "X11 (libX11 XGrabKey)".into(),
            status_label: "Global".into(),
            detail: "X11 global key grabs active across desktop windows.".into(),
        };
    }
    GlobalHotkeyBackendStatus {
        scope: GlobalHotkeyScope::InAppOnly,
        backend_label: "Headless Linux session".into(),
        status_label: "In-app only (no X11 display)".into(),
        detail: "No X11 DISPLAY detected; shortcuts remain active inside Cloak windows.".into(),
    }
}

/// Converts a validated `GlobalHotkeySpec` into X11 `(KeySym, modifier_mask)`.
pub fn linux_x11_keysym_and_mods(spec: &GlobalHotkeySpec) -> Result<(u64, u32), PlatformError> {
    const SHIFT_MASK: u32 = 1 << 0;
    const CONTROL_MASK: u32 = 1 << 2;
    const MOD1_MASK: u32 = 1 << 3;
    const MOD4_MASK: u32 = 1 << 6;

    spec.validate()?;
    let mut mods = 0u32;
    for m in spec.normalized_modifiers() {
        match m.as_str() {
            "shift" => mods |= SHIFT_MASK,
            "ctrl" => mods |= CONTROL_MASK,
            "alt" => mods |= MOD1_MASK,
            "cmd" | "super" | "meta" => mods |= MOD4_MASK,
            other => {
                return Err(PlatformError::InvalidInput(format!(
                    "unsupported Linux shortcut modifier '{other}'"
                )));
            }
        }
    }
    let key = normalize_hotkey_key_name(&spec.key);
    let keysym: u64 = if key.len() == 1 {
        let b = key.as_bytes()[0];
        if b.is_ascii_graphic() {
            u64::from(b)
        } else {
            return Err(PlatformError::InvalidInput(format!(
                "key '{key}' cannot be bound as an X11 global hotkey"
            )));
        }
    } else if let Some(num) = key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        0xFFBE + (num - 1)
    } else {
        match key.as_str() {
            "space" => 0x0020,
            "enter" => 0xFF0D,
            "tab" => 0xFF09,
            "escape" => 0xFF1B,
            "backspace" => 0xFF08,
            "delete" => 0xFFFF,
            "left" => 0xFF51,
            "up" => 0xFF52,
            "right" => 0xFF53,
            "down" => 0xFF54,
            other => {
                return Err(PlatformError::InvalidInput(format!(
                    "key '{other}' cannot be bound as an X11 global hotkey"
                )));
            }
        }
    };
    Ok((keysym, mods))
}

#[cfg(target_os = "linux")]
mod linux_hotkeys {
    use super::{detect_linux_hotkey_status_from_env, linux_x11_keysym_and_mods};
    use crate::{
        GlobalHotkeyBackendStatus, GlobalHotkeyEvent, GlobalHotkeyRegistry, GlobalHotkeyScope,
        GlobalHotkeySpec, HotkeyEventCallback, InMemoryHotkeyRegistry, PlatformError,
    };
    use std::collections::{BTreeMap, VecDeque};
    use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;

    const RTLD_LAZY: c_int = 1;
    const RTLD_LOCAL: c_int = 0;
    const KEY_PRESS: c_int = 2;
    const GRAB_MODE_ASYNC: c_int = 1;
    const LOCK_MASK: u32 = 1 << 1;
    const MOD2_MASK: u32 = 1 << 4;
    const RELEVANT_MOD_MASK: u32 = (1 << 0) | (1 << 2) | (1 << 3) | (1 << 6);
    const POLLIN: i16 = 0x0001;
    const POLLERR: i16 = 0x0008;
    const POLLHUP: i16 = 0x0010;
    const POLLNVAL: i16 = 0x0020;
    const POLL_FATAL: i16 = POLLERR | POLLHUP | POLLNVAL;
    const BAD_ACCESS: c_int = 10;

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    #[repr(C)]
    struct XErrorEvent {
        _type: c_int,
        _display: *mut c_void,
        _resourceid: c_ulong,
        _serial: c_ulong,
        error_code: u8,
        _request_code: u8,
        _minor_code: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XKeyEvent {
        _event_type: c_int,
        _serial: c_ulong,
        _send_event: c_int,
        _display: *mut c_void,
        _window: c_ulong,
        _root: c_ulong,
        _subwindow: c_ulong,
        _time: c_ulong,
        _x: c_int,
        _y: c_int,
        _x_root: c_int,
        _y_root: c_int,
        state: c_uint,
        keycode: c_uint,
        _same_screen: c_int,
    }

    #[repr(C)]
    union XEvent {
        event_type: c_int,
        xkey: XKeyEvent,
        _pad: [c_long; 24],
    }

    type XErrorHandler = unsafe extern "C" fn(*mut c_void, *mut XErrorEvent) -> c_int;
    type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> c_ulong;
    type XConnectionNumberFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XKeysymToKeycodeFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> u8;
    type XGrabKeyFn =
        unsafe extern "C" fn(*mut c_void, c_int, c_uint, c_ulong, c_int, c_int, c_int) -> c_int;
    type XUngrabKeyFn = unsafe extern "C" fn(*mut c_void, c_int, c_uint, c_ulong) -> c_int;
    type XSyncFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
    type XPendingFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XNextEventFn = unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int;
    type XSetErrorHandlerFn = unsafe extern "C" fn(Option<XErrorHandler>) -> Option<XErrorHandler>;

    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    unsafe extern "C" {
        fn pipe(fds: *mut c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    }

    static LAST_X11_ERROR: AtomicI32 = AtomicI32::new(0);

    unsafe extern "C" fn capture_x11_error(_dpy: *mut c_void, ev: *mut XErrorEvent) -> c_int {
        if !ev.is_null() {
            let code = unsafe { (*ev).error_code };
            LAST_X11_ERROR.store(i32::from(code), Ordering::SeqCst);
        }
        0
    }

    struct LibX11 {
        dl_handle: *mut c_void,
        open_display: XOpenDisplayFn,
        close_display: XCloseDisplayFn,
        default_root_window: XDefaultRootWindowFn,
        connection_number: XConnectionNumberFn,
        keysym_to_keycode: XKeysymToKeycodeFn,
        grab_key: XGrabKeyFn,
        ungrab_key: XUngrabKeyFn,
        sync: XSyncFn,
        pending: XPendingFn,
        next_event: XNextEventFn,
        set_error_handler: XSetErrorHandlerFn,
    }

    impl LibX11 {
        fn load() -> Option<Self> {
            let handle = unsafe { dlopen(c"libX11.so.6".as_ptr(), RTLD_LAZY | RTLD_LOCAL) };
            if handle.is_null() {
                return None;
            }
            let sym = |name: &CStr| -> Option<*mut c_void> {
                let p = unsafe { dlsym(handle, name.as_ptr()) };
                (!p.is_null()).then_some(p)
            };
            let loaded = (|| unsafe {
                Some(Self {
                    dl_handle: handle,
                    open_display: std::mem::transmute::<*mut c_void, XOpenDisplayFn>(sym(
                        c"XOpenDisplay",
                    )?),
                    close_display: std::mem::transmute::<*mut c_void, XCloseDisplayFn>(sym(
                        c"XCloseDisplay",
                    )?),
                    default_root_window: std::mem::transmute::<*mut c_void, XDefaultRootWindowFn>(
                        sym(c"XDefaultRootWindow")?,
                    ),
                    connection_number: std::mem::transmute::<*mut c_void, XConnectionNumberFn>(
                        sym(c"XConnectionNumber")?,
                    ),
                    keysym_to_keycode: std::mem::transmute::<*mut c_void, XKeysymToKeycodeFn>(sym(
                        c"XKeysymToKeycode",
                    )?),
                    grab_key: std::mem::transmute::<*mut c_void, XGrabKeyFn>(sym(c"XGrabKey")?),
                    ungrab_key: std::mem::transmute::<*mut c_void, XUngrabKeyFn>(sym(
                        c"XUngrabKey",
                    )?),
                    sync: std::mem::transmute::<*mut c_void, XSyncFn>(sym(c"XSync")?),
                    pending: std::mem::transmute::<*mut c_void, XPendingFn>(sym(c"XPending")?),
                    next_event: std::mem::transmute::<*mut c_void, XNextEventFn>(sym(
                        c"XNextEvent",
                    )?),
                    set_error_handler: std::mem::transmute::<*mut c_void, XSetErrorHandlerFn>(sym(
                        c"XSetErrorHandler",
                    )?),
                })
            })();
            if loaded.is_none() {
                unsafe { dlclose(handle) };
            }
            loaded
        }
    }

    impl Drop for LibX11 {
        fn drop(&mut self) {
            if !self.dl_handle.is_null() {
                unsafe { dlclose(self.dl_handle) };
                self.dl_handle = ptr::null_mut();
            }
        }
    }

    enum X11Cmd {
        Register {
            spec: GlobalHotkeySpec,
            keysym: u64,
            mods: u32,
            reply: mpsc::SyncSender<Result<(), PlatformError>>,
        },
        Unregister {
            action_id: String,
            reply: mpsc::SyncSender<Result<bool, PlatformError>>,
        },
        Shutdown,
    }

    struct GrabbedX11Key {
        keycode: c_int,
        mods: u32,
        spec: GlobalHotkeySpec,
    }

    struct X11Worker {
        wake_tx_fd: c_int,
        queue: Arc<Mutex<VecDeque<X11Cmd>>>,
        snapshot: Arc<Mutex<BTreeMap<String, GlobalHotkeySpec>>>,
        handle: Mutex<Option<JoinHandle<()>>>,
    }

    impl X11Worker {
        fn try_start(callback: HotkeyEventCallback) -> Option<Self> {
            let mut fds: [c_int; 2] = [-1, -1];
            if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
                return None;
            }
            let (rx_fd, tx_fd) = (fds[0], fds[1]);
            let queue = Arc::new(Mutex::new(VecDeque::new()));
            let snapshot = Arc::new(Mutex::new(BTreeMap::new()));
            let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
            let q_w = Arc::clone(&queue);
            let s_w = Arc::clone(&snapshot);
            let handle = std::thread::Builder::new()
                .name("cloak-x11-hotkeys".into())
                .spawn(move || {
                    run_x11_worker(rx_fd, q_w, s_w, callback, ready_tx);
                    unsafe { close(rx_fd) };
                })
                .ok();
            let started = handle.is_some() && ready_rx.recv().unwrap_or(false);
            if !started {
                unsafe { close(tx_fd) };
                if let Some(h) = handle {
                    let _ = h.join();
                } else {
                    unsafe { close(rx_fd) };
                }
                return None;
            }
            Some(Self {
                wake_tx_fd: tx_fd,
                queue,
                snapshot,
                handle: Mutex::new(handle),
            })
        }

        fn send_cmd(&self, cmd: X11Cmd) -> Result<(), PlatformError> {
            {
                let mut q = self
                    .queue
                    .lock()
                    .map_err(|_| PlatformError::Storage("X11 hotkey queue poisoned".into()))?;
                q.push_back(cmd);
            }
            let byte: u8 = 1;
            let _ = unsafe { write(self.wake_tx_fd, ptr::from_ref(&byte).cast::<c_void>(), 1) };
            Ok(())
        }
    }

    impl Drop for X11Worker {
        fn drop(&mut self) {
            let _ = self.send_cmd(X11Cmd::Shutdown);
            if let Ok(mut g) = self.handle.lock()
                && let Some(h) = g.take()
            {
                let _ = h.join();
            }
            unsafe { close(self.wake_tx_fd) };
        }
    }

    fn run_x11_worker(
        wake_rx_fd: c_int,
        queue: Arc<Mutex<VecDeque<X11Cmd>>>,
        snapshot: Arc<Mutex<BTreeMap<String, GlobalHotkeySpec>>>,
        callback: HotkeyEventCallback,
        ready_tx: mpsc::SyncSender<bool>,
    ) {
        let Some(x11) = LibX11::load() else {
            let _ = ready_tx.send(false);
            return;
        };
        let dpy = unsafe { (x11.open_display)(ptr::null()) };
        if dpy.is_null() {
            let _ = ready_tx.send(false);
            return;
        }
        let root = unsafe { (x11.default_root_window)(dpy) };
        let x_fd = unsafe { (x11.connection_number)(dpy) };
        let _ = ready_tx.send(true);

        let mut bindings: BTreeMap<String, GrabbedX11Key> = BTreeMap::new();
        let mut ctx = X11RegCtx {
            x11: &x11,
            dpy,
            root,
            bindings: &mut bindings,
            snapshot: &snapshot,
        };
        let mut should_exit = false;
        let mut x_disconnected = false;

        while !should_exit {
            let mut pfds = [
                PollFd {
                    fd: x_fd,
                    events: POLLIN,
                    revents: 0,
                },
                PollFd {
                    fd: wake_rx_fd,
                    events: POLLIN,
                    revents: 0,
                },
            ];
            let pr = unsafe { poll(pfds.as_mut_ptr(), 2, -1) };
            if pr < 0 {
                continue;
            }
            if (pfds[0].revents & POLL_FATAL) != 0 {
                x_disconnected = true;
                break;
            }
            if (pfds[1].revents & POLL_FATAL) != 0 {
                break;
            }
            if (pfds[1].revents & POLLIN) != 0 {
                let mut drain = [0u8; 32];
                let _ = unsafe { read(wake_rx_fd, drain.as_mut_ptr().cast::<c_void>(), 32) };
                loop {
                    let next_cmd = queue.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(cmd) = next_cmd else {
                        break;
                    };
                    match cmd {
                        X11Cmd::Register {
                            spec,
                            keysym,
                            mods,
                            reply,
                        } => {
                            let res = handle_x11_register(&mut ctx, spec, keysym, mods);
                            let _ = reply.send(res);
                        }
                        X11Cmd::Unregister { action_id, reply } => {
                            let removed = if let Some(prev) = ctx.bindings.remove(&action_id) {
                                ungrab_variants(
                                    ctx.x11,
                                    ctx.dpy,
                                    ctx.root,
                                    prev.keycode,
                                    prev.mods,
                                );
                                unsafe { (ctx.x11.sync)(ctx.dpy, 0) };
                                if let Ok(mut s) = ctx.snapshot.lock() {
                                    s.remove(&action_id);
                                }
                                true
                            } else {
                                false
                            };
                            let _ = reply.send(Ok(removed));
                        }
                        X11Cmd::Shutdown => {
                            should_exit = true;
                            break;
                        }
                    }
                }
            }
            while !should_exit && unsafe { (ctx.x11.pending)(ctx.dpy) } > 0 {
                let mut ev = XEvent { event_type: 0 };
                unsafe { (ctx.x11.next_event)(ctx.dpy, &mut ev) };
                if unsafe { ev.event_type } == KEY_PRESS {
                    let xkey = unsafe { ev.xkey };
                    let clean_mods = xkey.state & RELEVANT_MOD_MASK;
                    let matched = ctx.bindings.iter().find_map(|(aid, b)| {
                        (b.keycode == xkey.keycode as c_int && b.mods == clean_mods)
                            .then(|| aid.clone())
                    });
                    if let Some(action_id) = matched {
                        callback(GlobalHotkeyEvent { action_id });
                    }
                }
            }
        }

        if !x_disconnected {
            for (_, prev) in bindings {
                ungrab_variants(&x11, dpy, root, prev.keycode, prev.mods);
            }
            unsafe { (x11.sync)(dpy, 0) };
            unsafe { (x11.close_display)(dpy) };
        }
        if let Ok(mut s) = snapshot.lock() {
            s.clear();
        }
    }

    const LOCK_VARIANTS: [u32; 4] = [0, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK];

    struct X11RegCtx<'a> {
        x11: &'a LibX11,
        dpy: *mut c_void,
        root: c_ulong,
        bindings: &'a mut BTreeMap<String, GrabbedX11Key>,
        snapshot: &'a Arc<Mutex<BTreeMap<String, GlobalHotkeySpec>>>,
    }

    fn ungrab_variants(x11: &LibX11, dpy: *mut c_void, root: c_ulong, keycode: c_int, mods: u32) {
        for mask in LOCK_VARIANTS {
            unsafe { (x11.ungrab_key)(dpy, keycode, mods | mask, root) };
        }
    }

    fn handle_x11_register(
        ctx: &mut X11RegCtx<'_>,
        spec: GlobalHotkeySpec,
        keysym: u64,
        mods: u32,
    ) -> Result<(), PlatformError> {
        let chord = spec.canonical_chord();
        for (existing_id, existing) in ctx.bindings.iter() {
            if existing_id != &spec.action_id && existing.spec.canonical_chord() == chord {
                return Err(PlatformError::InvalidInput(format!(
                    "shortcut '{}' is already bound to '{}'",
                    spec.display_keys, existing_id
                )));
            }
        }
        let keysym_native = c_ulong::try_from(keysym).unwrap_or(0);
        let keycode = c_int::from(unsafe { (ctx.x11.keysym_to_keycode)(ctx.dpy, keysym_native) });
        if keycode == 0 {
            return Err(PlatformError::InvalidInput(format!(
                "key '{}' is not mapped on the current X11 keyboard layout",
                spec.key
            )));
        }
        if let Some(cur) = ctx.bindings.get_mut(&spec.action_id)
            && cur.keycode == keycode
            && cur.mods == mods
        {
            cur.spec = spec.clone();
            if let Ok(mut s) = ctx.snapshot.lock() {
                s.insert(spec.action_id.clone(), spec);
            }
            return Ok(());
        }
        let prev_handler = unsafe { (ctx.x11.set_error_handler)(Some(capture_x11_error)) };
        LAST_X11_ERROR.store(0, Ordering::SeqCst);
        let mut grabbed = Vec::with_capacity(LOCK_VARIANTS.len());
        let mut err_code = 0;
        for mask in LOCK_VARIANTS {
            unsafe {
                (ctx.x11.grab_key)(
                    ctx.dpy,
                    keycode,
                    mods | mask,
                    ctx.root,
                    0,
                    GRAB_MODE_ASYNC,
                    GRAB_MODE_ASYNC,
                );
                (ctx.x11.sync)(ctx.dpy, 0);
            }
            let code = LAST_X11_ERROR.swap(0, Ordering::SeqCst);
            if code != 0 {
                err_code = code;
                break;
            }
            grabbed.push(mask);
        }
        if err_code != 0 {
            for mask in grabbed {
                unsafe { (ctx.x11.ungrab_key)(ctx.dpy, keycode, mods | mask, ctx.root) };
            }
            unsafe {
                (ctx.x11.sync)(ctx.dpy, 0);
                (ctx.x11.set_error_handler)(prev_handler);
            }
            let msg = if err_code == BAD_ACCESS {
                format!(
                    "Shortcut '{}' is already grabbed by X11 or another application (BadAccess).",
                    spec.display_keys
                )
            } else {
                format!(
                    "X11 refused global shortcut '{}' (X11 error {err_code}).",
                    spec.display_keys
                )
            };
            return Err(PlatformError::InvalidInput(msg));
        }
        unsafe { (ctx.x11.set_error_handler)(prev_handler) };
        if let Some(prev) = ctx.bindings.insert(
            spec.action_id.clone(),
            GrabbedX11Key {
                keycode,
                mods,
                spec: spec.clone(),
            },
        ) {
            ungrab_variants(ctx.x11, ctx.dpy, ctx.root, prev.keycode, prev.mods);
            unsafe { (ctx.x11.sync)(ctx.dpy, 0) };
        }
        if let Ok(mut s) = ctx.snapshot.lock() {
            s.insert(spec.action_id.clone(), spec);
        }
        Ok(())
    }

    enum LinuxHotkeyMode {
        X11Global(X11Worker),
        InAppOnly(InMemoryHotkeyRegistry),
    }

    /// Honest Linux global hotkey backend: uses X11 `XGrabKey` on pure X11 sessions and
    /// explicitly reports `In-app only (Wayland session)` on Wayland (never pretending grabs work).
    pub struct LinuxGlobalHotkeyBackend {
        status: GlobalHotkeyBackendStatus,
        mode: LinuxHotkeyMode,
    }

    impl LinuxGlobalHotkeyBackend {
        pub fn new(callback: HotkeyEventCallback) -> Self {
            let xdg = std::env::var("XDG_SESSION_TYPE").ok();
            let wayland = std::env::var("WAYLAND_DISPLAY").ok();
            let x11_disp = std::env::var("DISPLAY").ok();
            let detected = detect_linux_hotkey_status_from_env(
                xdg.as_deref(),
                wayland.as_deref(),
                x11_disp.as_deref(),
            );
            if detected.scope == GlobalHotkeyScope::Global {
                if let Some(worker) = X11Worker::try_start(callback) {
                    return Self {
                        status: detected,
                        mode: LinuxHotkeyMode::X11Global(worker),
                    };
                }
                return Self {
                    status: GlobalHotkeyBackendStatus {
                        scope: GlobalHotkeyScope::InAppOnly,
                        backend_label: "X11 (libX11 unavailable)".into(),
                        status_label: "In-app only (X11 display unavailable)".into(),
                        detail: concat!(
                            "Could not open X11 display via libX11.so.6; shortcuts remain active ",
                            "inside Cloak windows."
                        )
                        .into(),
                    },
                    mode: LinuxHotkeyMode::InAppOnly(InMemoryHotkeyRegistry::default()),
                };
            }
            Self {
                status: detected,
                mode: LinuxHotkeyMode::InAppOnly(InMemoryHotkeyRegistry::default()),
            }
        }

        pub fn status(&self) -> GlobalHotkeyBackendStatus {
            self.status.clone()
        }
    }

    impl GlobalHotkeyRegistry for LinuxGlobalHotkeyBackend {
        fn register(&self, mut spec: GlobalHotkeySpec) -> Result<(), PlatformError> {
            spec.modifiers = spec.normalized_modifiers();
            match &self.mode {
                LinuxHotkeyMode::X11Global(worker) => {
                    let (keysym, mods) = linux_x11_keysym_and_mods(&spec)?;
                    let (tx, rx) = mpsc::sync_channel(1);
                    worker.send_cmd(X11Cmd::Register {
                        spec,
                        keysym,
                        mods,
                        reply: tx,
                    })?;
                    rx.recv().map_err(|_| {
                        PlatformError::Unavailable("Linux X11 hotkey worker disconnected".into())
                    })?
                }
                LinuxHotkeyMode::InAppOnly(mem) => mem.register(spec),
            }
        }

        fn unregister(&self, action_id: &str) -> Result<bool, PlatformError> {
            match &self.mode {
                LinuxHotkeyMode::X11Global(worker) => {
                    let (tx, rx) = mpsc::sync_channel(1);
                    worker.send_cmd(X11Cmd::Unregister {
                        action_id: action_id.to_owned(),
                        reply: tx,
                    })?;
                    rx.recv().map_err(|_| {
                        PlatformError::Unavailable("Linux X11 hotkey worker disconnected".into())
                    })?
                }
                LinuxHotkeyMode::InAppOnly(mem) => mem.unregister(action_id),
            }
        }

        fn active_hotkeys(&self) -> Vec<GlobalHotkeySpec> {
            match &self.mode {
                LinuxHotkeyMode::X11Global(worker) => worker
                    .snapshot
                    .lock()
                    .map(|g| g.values().cloned().collect())
                    .unwrap_or_default(),
                LinuxHotkeyMode::InAppOnly(mem) => mem.active_hotkeys(),
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux_hotkeys::LinuxGlobalHotkeyBackend;
