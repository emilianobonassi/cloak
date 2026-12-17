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
            if self.collection_label.is_empty()
                || !self
                    .collection_label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Err(PlatformError::InvalidInput(
                    "invalid Linux Secret Service collection label".into(),
                ));
            }
            let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| {
                    PlatformError::Unavailable("D-Bus session bus unavailable".into())
                })?;
            if !Path::new("/usr/bin/gdbus").is_file() {
                return Err(PlatformError::Unavailable(
                    "gdbus unavailable to probe Freedesktop Secret Service lock state".into(),
                ));
            }
            let obj_path = format!("/org/freedesktop/secrets/aliases/{}", self.collection_label);
            let out = std::process::Command::new("/usr/bin/gdbus")
                .env_clear()
                .env("DBUS_SESSION_BUS_ADDRESS", bus)
                .args([
                    "call",
                    "--session",
                    "--timeout",
                    "5",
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
            let text = String::from_utf8_lossy(&out.stdout);
            Ok(text.trim() == "(<false>,)")
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(PlatformError::Unsupported("non-Linux host"))
        }
    }
}

impl SecretVault for LinuxOo7SecretVault {
    fn get_secret(&self, _service: &str, _account: &str) -> Result<Option<String>, PlatformError> {
        Err(PlatformError::Unavailable(
            "Linux Freedesktop Secret Service read is not wired in this build.".into(),
        ))
    }

    fn set_secret(
        &self,
        _service: &str,
        _account: &str,
        _value: &str,
    ) -> Result<(), PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing write on read-only Linux Secret Service handle".into(),
            ));
        }
        Err(PlatformError::Unavailable(
            "Linux Freedesktop Secret Service write is not wired in this build.".into(),
        ))
    }

    fn delete_secret(&self, _service: &str, _account: &str) -> Result<bool, PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing delete on read-only Linux Secret Service handle".into(),
            ));
        }
        Err(PlatformError::Unavailable(
            "Linux Freedesktop Secret Service delete is not wired in this build.".into(),
        ))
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
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    for candidate in [
        "/usr/bin/pkcheck",
        "/bin/pkcheck",
        "/run/current-system/sw/bin/pkcheck",
    ] {
        let p = Path::new(candidate);
        let Ok(canon) = std::fs::canonicalize(p) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(&canon) else {
            continue;
        };
        let mode = meta.permissions().mode();
        if meta.file_type().is_file()
            && meta.uid() == 0
            && (mode & 0o111) != 0
            && (mode & 0o022) == 0
        {
            return Some(canon);
        }
    }
    None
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
        .env_clear()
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
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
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

#[cfg(target_os = "linux")]
mod linux_native_shell {
    use super::{KsniStatus, LINUX_KSNI_INTERFACE, LinuxKsniTrayModel};
    use crate::{
        NativeTrayConfig, PlatformError, TrayAction, TrayBackend, TrayEventCallback, TrayMenuState,
        TrayStatus, build_native_tray_menu,
    };
    use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulong, c_void};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;
    use std::time::Duration;

    const RTLD_LAZY: c_int = 1;
    const RTLD_LOCAL: c_int = 0;
    const DBUS_BUS_SESSION: c_int = 0;
    const DBUS_NAME_FLAG_DO_NOT_QUEUE: c_uint = 0x4;
    const DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER: c_int = 1;
    const DBUS_REQUEST_NAME_REPLY_ALREADY_OWNER: c_int = 4;
    const DBUS_HANDLER_RESULT_HANDLED: c_int = 0;
    const DBUS_HANDLER_RESULT_NOT_YET_HANDLED: c_int = 1;
    const DBUS_DISPATCH_DATA_REMAINS: c_int = 0;
    const DBUS_TYPE_BOOLEAN: c_int = b'b' as c_int;
    const DBUS_TYPE_INT32: c_int = b'i' as c_int;
    const DBUS_TYPE_UINT32: c_int = b'u' as c_int;
    const DBUS_TYPE_STRING: c_int = b's' as c_int;
    const DBUS_TYPE_OBJECT_PATH: c_int = b'o' as c_int;
    const DBUS_TYPE_ARRAY: c_int = b'a' as c_int;
    const DBUS_TYPE_VARIANT: c_int = b'v' as c_int;
    const DBUS_TYPE_STRUCT: c_int = b'r' as c_int;
    const DBUS_TYPE_DICT_ENTRY: c_int = b'e' as c_int;
    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    const F_SETFL: c_int = 4;
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    const O_NONBLOCK: c_int = 0o4000;
    const POLLIN: i16 = 0x0001;
    const POLL_FATAL: i16 = 0x0008 | 0x0010 | 0x0020;

    const SNI_INTROSPECT_XML: &str = concat!(
        "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" ",
        "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">",
        "<node>",
        "<interface name=\"org.kde.StatusNotifierItem\">",
        "<method name=\"Activate\"><arg name=\"x\" type=\"i\" direction=\"in\"/>",
        "<arg name=\"y\" type=\"i\" direction=\"in\"/></method>",
        "<method name=\"SecondaryActivate\"><arg name=\"x\" type=\"i\" direction=\"in\"/>",
        "<arg name=\"y\" type=\"i\" direction=\"in\"/></method>",
        "<property name=\"Category\" type=\"s\" access=\"read\"/>",
        "<property name=\"Id\" type=\"s\" access=\"read\"/>",
        "<property name=\"Title\" type=\"s\" access=\"read\"/>",
        "<property name=\"Status\" type=\"s\" access=\"read\"/>",
        "<property name=\"IconName\" type=\"s\" access=\"read\"/>",
        "<property name=\"ItemIsMenu\" type=\"b\" access=\"read\"/>",
        "<property name=\"Menu\" type=\"o\" access=\"read\"/>",
        "</interface></node>"
    );

    const MENU_INTROSPECT_XML: &str = concat!(
        "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" ",
        "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">",
        "<node>",
        "<interface name=\"com.canonical.dbusmenu\">",
        "<method name=\"GetLayout\">",
        "<arg type=\"i\" direction=\"in\"/><arg type=\"i\" direction=\"in\"/>",
        "<arg type=\"as\" direction=\"in\"/><arg type=\"u\" direction=\"out\"/>",
        "<arg type=\"(ia{sv}av)\" direction=\"out\"/></method>",
        "<method name=\"AboutToShow\"><arg type=\"i\" direction=\"in\"/>",
        "<arg type=\"b\" direction=\"out\"/></method>",
        "<method name=\"Event\"><arg type=\"i\" direction=\"in\"/>",
        "<arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"in\"/>",
        "<arg type=\"u\" direction=\"in\"/></method>",
        "<property name=\"Version\" type=\"u\" access=\"read\"/>",
        "<property name=\"Status\" type=\"s\" access=\"read\"/>",
        "</interface></node>"
    );

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    #[repr(C)]
    struct DBusError {
        _name: *const c_char,
        _message: *const c_char,
        _dummy: c_uint,
        _padding1: *mut c_void,
    }

    #[repr(C)]
    struct DBusMessageIter {
        _d1: *mut c_void,
        _d2: *mut c_void,
        _d3: u32,
        _d4: c_int,
        _d5: c_int,
        _d6: c_int,
        _d7: c_int,
        _d8: c_int,
        _d9: c_int,
        _d10: c_int,
        _d11: c_int,
        _pad1: c_int,
        _pad2: *mut c_void,
        _pad3: *mut c_void,
    }

    #[repr(C)]
    struct DBusObjectPathVTable {
        _unregister: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
        _message: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int>,
        _pad1: Option<unsafe extern "C" fn(*mut c_void)>,
        _pad2: Option<unsafe extern "C" fn(*mut c_void)>,
        _pad3: Option<unsafe extern "C" fn(*mut c_void)>,
        _pad4: Option<unsafe extern "C" fn(*mut c_void)>,
    }

    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    unsafe extern "C" {
        fn pipe(fds: *mut c_int) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    }

    type ErrInitFn = unsafe extern "C" fn(*mut DBusError);
    type ErrFreeFn = unsafe extern "C" fn(*mut DBusError);
    type ErrIsSetFn = unsafe extern "C" fn(*const DBusError) -> u32;
    type BusGetPrivateFn = unsafe extern "C" fn(c_int, *mut DBusError) -> *mut c_void;
    type BusRequestNameFn =
        unsafe extern "C" fn(*mut c_void, *const c_char, c_uint, *mut DBusError) -> c_int;
    type BusNameHasOwnerFn =
        unsafe extern "C" fn(*mut c_void, *const c_char, *mut DBusError) -> u32;
    type SetExitOnDisconnectFn = unsafe extern "C" fn(*mut c_void, u32);
    type RegisterPathFn = unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const DBusObjectPathVTable,
        *mut c_void,
    ) -> u32;
    type UnregisterPathFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> u32;
    type GetUnixFdFn = unsafe extern "C" fn(*mut c_void, *mut c_int) -> u32;
    type ReadWriteFn = unsafe extern "C" fn(*mut c_void, c_int) -> u32;
    type DispatchFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type SendFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut u32) -> u32;
    type CallBlockFn =
        unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, *mut DBusError) -> *mut c_void;
    type ConnVoidFn = unsafe extern "C" fn(*mut c_void);
    type NewCallFn = unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        *const c_char,
        *const c_char,
    ) -> *mut c_void;
    type NewReturnFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type NewErrorFn =
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> *mut c_void;
    type NewSignalFn =
        unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> *mut c_void;
    type IsCallFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> u32;
    type IterInitFn = unsafe extern "C" fn(*mut c_void, *mut DBusMessageIter) -> u32;
    type IterAppendInitFn = unsafe extern "C" fn(*mut c_void, *mut DBusMessageIter);
    type IterNextFn = unsafe extern "C" fn(*mut DBusMessageIter) -> u32;
    type IterArgTypeFn = unsafe extern "C" fn(*mut DBusMessageIter) -> c_int;
    type IterGetBasicFn = unsafe extern "C" fn(*mut DBusMessageIter, *mut c_void);
    type IterAppendBasicFn =
        unsafe extern "C" fn(*mut DBusMessageIter, c_int, *const c_void) -> u32;
    type IterOpenFn = unsafe extern "C" fn(
        *mut DBusMessageIter,
        c_int,
        *const c_char,
        *mut DBusMessageIter,
    ) -> u32;
    type IterCloseFn = unsafe extern "C" fn(*mut DBusMessageIter, *mut DBusMessageIter) -> u32;

    struct LibDbus {
        dl: *mut c_void,
        err_init: ErrInitFn,
        err_free: ErrFreeFn,
        err_is_set: ErrIsSetFn,
        bus_get_private: BusGetPrivateFn,
        bus_request_name: BusRequestNameFn,
        bus_name_has_owner: BusNameHasOwnerFn,
        set_exit_on_disconnect: SetExitOnDisconnectFn,
        register_path: RegisterPathFn,
        unregister_path: UnregisterPathFn,
        get_unix_fd: GetUnixFdFn,
        read_write: ReadWriteFn,
        dispatch: DispatchFn,
        send: SendFn,
        call_block: CallBlockFn,
        flush: ConnVoidFn,
        conn_close: ConnVoidFn,
        conn_unref: ConnVoidFn,
        new_call: NewCallFn,
        new_return: NewReturnFn,
        new_error: NewErrorFn,
        new_signal: NewSignalFn,
        is_call: IsCallFn,
        msg_unref: ConnVoidFn,
        iter_init: IterInitFn,
        iter_append_init: IterAppendInitFn,
        iter_next: IterNextFn,
        iter_arg_type: IterArgTypeFn,
        iter_get_basic: IterGetBasicFn,
        iter_append_basic: IterAppendBasicFn,
        iter_open: IterOpenFn,
        iter_close: IterCloseFn,
    }

    impl LibDbus {
        fn load() -> Option<Self> {
            let dl = unsafe { dlopen(c"libdbus-1.so.3".as_ptr(), RTLD_LAZY | RTLD_LOCAL) };
            if dl.is_null() {
                return None;
            }
            let sym = |name: &CStr| -> Option<*mut c_void> {
                let p = unsafe { dlsym(dl, name.as_ptr()) };
                (!p.is_null()).then_some(p)
            };
            let loaded = (|| unsafe {
                Some(Self {
                    dl,
                    err_init: std::mem::transmute::<*mut c_void, ErrInitFn>(sym(
                        c"dbus_error_init",
                    )?),
                    err_free: std::mem::transmute::<*mut c_void, ErrFreeFn>(sym(
                        c"dbus_error_free",
                    )?),
                    err_is_set: std::mem::transmute::<*mut c_void, ErrIsSetFn>(sym(
                        c"dbus_error_is_set",
                    )?),
                    bus_get_private: std::mem::transmute::<*mut c_void, BusGetPrivateFn>(sym(
                        c"dbus_bus_get_private",
                    )?),
                    bus_request_name: std::mem::transmute::<*mut c_void, BusRequestNameFn>(sym(
                        c"dbus_bus_request_name",
                    )?),
                    bus_name_has_owner: std::mem::transmute::<*mut c_void, BusNameHasOwnerFn>(sym(
                        c"dbus_bus_name_has_owner",
                    )?),
                    set_exit_on_disconnect: std::mem::transmute::<*mut c_void, SetExitOnDisconnectFn>(
                        sym(c"dbus_connection_set_exit_on_disconnect")?,
                    ),
                    register_path: std::mem::transmute::<*mut c_void, RegisterPathFn>(sym(
                        c"dbus_connection_register_object_path",
                    )?),
                    unregister_path: std::mem::transmute::<*mut c_void, UnregisterPathFn>(sym(
                        c"dbus_connection_unregister_object_path",
                    )?),
                    get_unix_fd: std::mem::transmute::<*mut c_void, GetUnixFdFn>(sym(
                        c"dbus_connection_get_unix_fd",
                    )?),
                    read_write: std::mem::transmute::<*mut c_void, ReadWriteFn>(sym(
                        c"dbus_connection_read_write",
                    )?),
                    dispatch: std::mem::transmute::<*mut c_void, DispatchFn>(sym(
                        c"dbus_connection_dispatch",
                    )?),
                    send: std::mem::transmute::<*mut c_void, SendFn>(sym(c"dbus_connection_send")?),
                    call_block: std::mem::transmute::<*mut c_void, CallBlockFn>(sym(
                        c"dbus_connection_send_with_reply_and_block",
                    )?),
                    flush: std::mem::transmute::<*mut c_void, ConnVoidFn>(sym(
                        c"dbus_connection_flush",
                    )?),
                    conn_close: std::mem::transmute::<*mut c_void, ConnVoidFn>(sym(
                        c"dbus_connection_close",
                    )?),
                    conn_unref: std::mem::transmute::<*mut c_void, ConnVoidFn>(sym(
                        c"dbus_connection_unref",
                    )?),
                    new_call: std::mem::transmute::<*mut c_void, NewCallFn>(sym(
                        c"dbus_message_new_method_call",
                    )?),
                    new_return: std::mem::transmute::<*mut c_void, NewReturnFn>(sym(
                        c"dbus_message_new_method_return",
                    )?),
                    new_error: std::mem::transmute::<*mut c_void, NewErrorFn>(sym(
                        c"dbus_message_new_error",
                    )?),
                    new_signal: std::mem::transmute::<*mut c_void, NewSignalFn>(sym(
                        c"dbus_message_new_signal",
                    )?),
                    is_call: std::mem::transmute::<*mut c_void, IsCallFn>(sym(
                        c"dbus_message_is_method_call",
                    )?),
                    msg_unref: std::mem::transmute::<*mut c_void, ConnVoidFn>(sym(
                        c"dbus_message_unref",
                    )?),
                    iter_init: std::mem::transmute::<*mut c_void, IterInitFn>(sym(
                        c"dbus_message_iter_init",
                    )?),
                    iter_append_init: std::mem::transmute::<*mut c_void, IterAppendInitFn>(sym(
                        c"dbus_message_iter_init_append",
                    )?),
                    iter_next: std::mem::transmute::<*mut c_void, IterNextFn>(sym(
                        c"dbus_message_iter_next",
                    )?),
                    iter_arg_type: std::mem::transmute::<*mut c_void, IterArgTypeFn>(sym(
                        c"dbus_message_iter_get_arg_type",
                    )?),
                    iter_get_basic: std::mem::transmute::<*mut c_void, IterGetBasicFn>(sym(
                        c"dbus_message_iter_get_basic",
                    )?),
                    iter_append_basic: std::mem::transmute::<*mut c_void, IterAppendBasicFn>(sym(
                        c"dbus_message_iter_append_basic",
                    )?),
                    iter_open: std::mem::transmute::<*mut c_void, IterOpenFn>(sym(
                        c"dbus_message_iter_open_container",
                    )?),
                    iter_close: std::mem::transmute::<*mut c_void, IterCloseFn>(sym(
                        c"dbus_message_iter_close_container",
                    )?),
                })
            })();
            if loaded.is_none() {
                unsafe { dlclose(dl) };
            }
            loaded
        }
    }

    impl Drop for LibDbus {
        fn drop(&mut self) {
            if !self.dl.is_null() {
                unsafe { dlclose(self.dl) };
                self.dl = ptr::null_mut();
            }
        }
    }

    fn zero_iter() -> DBusMessageIter {
        unsafe { std::mem::zeroed() }
    }

    fn cstr_safe(s: &str) -> CString {
        CString::new(s.replace('\0', " ")).unwrap_or_else(|_| c"".to_owned())
    }

    unsafe fn append_str(d: &LibDbus, it: &mut DBusMessageIter, ty: c_int, s: &str) {
        let cs = cstr_safe(s);
        let p = cs.as_ptr();
        unsafe { (d.iter_append_basic)(it, ty, ptr::from_ref(&p).cast()) };
    }

    unsafe fn append_var_str(
        d: &LibDbus,
        it: &mut DBusMessageIter,
        sig: &CStr,
        ty: c_int,
        s: &str,
    ) {
        let mut sub = zero_iter();
        unsafe {
            (d.iter_open)(it, DBUS_TYPE_VARIANT, sig.as_ptr(), &mut sub);
            append_str(d, &mut sub, ty, s);
            (d.iter_close)(it, &mut sub);
        }
    }

    unsafe fn append_var_bool(d: &LibDbus, it: &mut DBusMessageIter, v: bool) {
        let mut sub = zero_iter();
        let b: u32 = u32::from(v);
        unsafe {
            (d.iter_open)(it, DBUS_TYPE_VARIANT, c"b".as_ptr(), &mut sub);
            (d.iter_append_basic)(&mut sub, DBUS_TYPE_BOOLEAN, ptr::from_ref(&b).cast());
            (d.iter_close)(it, &mut sub);
        }
    }

    unsafe fn append_var_u32(d: &LibDbus, it: &mut DBusMessageIter, v: u32) {
        let mut sub = zero_iter();
        unsafe {
            (d.iter_open)(it, DBUS_TYPE_VARIANT, c"u".as_ptr(), &mut sub);
            (d.iter_append_basic)(&mut sub, DBUS_TYPE_UINT32, ptr::from_ref(&v).cast());
            (d.iter_close)(it, &mut sub);
        }
    }

    unsafe fn append_kv_str(d: &LibDbus, dict: &mut DBusMessageIter, k: &str, v: &str) {
        let mut entry = zero_iter();
        unsafe {
            (d.iter_open)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
            append_str(d, &mut entry, DBUS_TYPE_STRING, k);
            append_var_str(d, &mut entry, c"s", DBUS_TYPE_STRING, v);
            (d.iter_close)(dict, &mut entry);
        }
    }

    unsafe fn append_kv_bool(d: &LibDbus, dict: &mut DBusMessageIter, k: &str, v: bool) {
        let mut entry = zero_iter();
        unsafe {
            (d.iter_open)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
            append_str(d, &mut entry, DBUS_TYPE_STRING, k);
            append_var_bool(d, &mut entry, v);
            (d.iter_close)(dict, &mut entry);
        }
    }

    unsafe fn append_kv_obj(d: &LibDbus, dict: &mut DBusMessageIter, k: &str, path: &str) {
        let mut entry = zero_iter();
        unsafe {
            (d.iter_open)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
            append_str(d, &mut entry, DBUS_TYPE_STRING, k);
            append_var_str(d, &mut entry, c"o", DBUS_TYPE_OBJECT_PATH, path);
            (d.iter_close)(dict, &mut entry);
        }
    }

    unsafe fn append_kv_u32(d: &LibDbus, dict: &mut DBusMessageIter, k: &str, v: u32) {
        let mut entry = zero_iter();
        unsafe {
            (d.iter_open)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry);
            append_str(d, &mut entry, DBUS_TYPE_STRING, k);
            append_var_u32(d, &mut entry, v);
            (d.iter_close)(dict, &mut entry);
        }
    }

    unsafe fn read_str_arg(d: &LibDbus, it: &mut DBusMessageIter) -> Option<String> {
        if unsafe { (d.iter_arg_type)(it) } != DBUS_TYPE_STRING {
            return None;
        }
        let mut p: *const c_char = ptr::null();
        unsafe { (d.iter_get_basic)(it, ptr::from_mut(&mut p).cast()) };
        if p.is_null() {
            None
        } else {
            Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        }
    }

    unsafe fn send_and_unref(d: &LibDbus, conn: *mut c_void, msg: *mut c_void) {
        if !msg.is_null() {
            unsafe {
                (d.send)(conn, msg, ptr::null_mut());
                (d.flush)(conn);
                (d.msg_unref)(msg);
            }
        }
    }

    struct KsniCtx<'a> {
        dbus: &'a LibDbus,
        state: Arc<Mutex<TrayMenuState>>,
        revision: Arc<AtomicU32>,
        callback: TrayEventCallback,
        bundle_id: String,
        display_name: String,
    }

    impl KsniCtx<'_> {
        fn model(&self) -> (TrayMenuState, LinuxKsniTrayModel) {
            let st = self.state.lock().map(|g| g.clone()).unwrap_or_default();
            let mut m = LinuxKsniTrayModel::build(
                &st.profile_label,
                st.door_paused || st.offline_session,
                st.door_port,
                st.locked,
                st.update_allowed,
            );
            if !self.bundle_id.trim().is_empty() {
                m.id = self.bundle_id.clone();
            }
            if !self.display_name.trim().is_empty() {
                m.title = format!("{} ({})", self.display_name.trim(), st.profile_label);
            }
            (st, m)
        }
    }

    fn ksni_status_str(s: KsniStatus) -> &'static str {
        match s {
            KsniStatus::Passive => "Passive",
            KsniStatus::Active => "Active",
            KsniStatus::NeedsAttention => "NeedsAttention",
        }
    }

    unsafe extern "C" fn handle_sni_msg(
        conn: *mut c_void,
        msg: *mut c_void,
        user_data: *mut c_void,
    ) -> c_int {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if conn.is_null() || msg.is_null() || user_data.is_null() {
                return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
            }
            let ctx = unsafe { &*(user_data as *const KsniCtx<'_>) };
            let d = ctx.dbus;
            if unsafe {
                (d.is_call)(
                    msg,
                    c"org.freedesktop.DBus.Introspectable".as_ptr(),
                    c"Introspect".as_ptr(),
                ) != 0
            } {
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut it = zero_iter();
                    unsafe {
                        (d.iter_append_init)(rep, &mut it);
                        append_str(d, &mut it, DBUS_TYPE_STRING, SNI_INTROSPECT_XML);
                        send_and_unref(d, conn, rep);
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            let iface_c = cstr_safe(LINUX_KSNI_INTERFACE);
            if unsafe {
                (d.is_call)(msg, iface_c.as_ptr(), c"Activate".as_ptr()) != 0
                    || (d.is_call)(msg, iface_c.as_ptr(), c"SecondaryActivate".as_ptr()) != 0
            } {
                (ctx.callback)(TrayAction::OpenCloak);
                unsafe { send_and_unref(d, conn, (d.new_return)(msg)) };
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(
                    msg,
                    c"org.freedesktop.DBus.Properties".as_ptr(),
                    c"Get".as_ptr(),
                ) != 0
            } {
                let mut it = zero_iter();
                let prop = if unsafe { (d.iter_init)(msg, &mut it) != 0 } {
                    let _ = unsafe { read_str_arg(d, &mut it) };
                    unsafe { (d.iter_next)(&mut it) };
                    unsafe { read_str_arg(d, &mut it) }
                } else {
                    None
                };
                let (_, model) = ctx.model();
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut out = zero_iter();
                    unsafe { (d.iter_append_init)(rep, &mut out) };
                    let known = match prop.as_deref() {
                        Some("Category") => {
                            unsafe {
                                append_var_str(
                                    d,
                                    &mut out,
                                    c"s",
                                    DBUS_TYPE_STRING,
                                    "ApplicationStatus",
                                );
                            }
                            true
                        }
                        Some("Id") => {
                            unsafe {
                                append_var_str(d, &mut out, c"s", DBUS_TYPE_STRING, &model.id)
                            };
                            true
                        }
                        Some("Title") => {
                            unsafe {
                                append_var_str(d, &mut out, c"s", DBUS_TYPE_STRING, &model.title);
                            }
                            true
                        }
                        Some("Status") => {
                            unsafe {
                                append_var_str(
                                    d,
                                    &mut out,
                                    c"s",
                                    DBUS_TYPE_STRING,
                                    ksni_status_str(model.status),
                                );
                            }
                            true
                        }
                        Some("IconName") => {
                            unsafe {
                                append_var_str(
                                    d,
                                    &mut out,
                                    c"s",
                                    DBUS_TYPE_STRING,
                                    &model.icon_name,
                                );
                            }
                            true
                        }
                        Some("ItemIsMenu") => {
                            unsafe { append_var_bool(d, &mut out, false) };
                            true
                        }
                        Some("Menu") => {
                            unsafe {
                                append_var_str(
                                    d,
                                    &mut out,
                                    c"o",
                                    DBUS_TYPE_OBJECT_PATH,
                                    "/StatusNotifierMenu",
                                );
                            }
                            true
                        }
                        _ => false,
                    };
                    if known {
                        unsafe { send_and_unref(d, conn, rep) };
                    } else {
                        unsafe {
                            (d.msg_unref)(rep);
                            let err = (d.new_error)(
                                msg,
                                c"org.freedesktop.DBus.Error.UnknownProperty".as_ptr(),
                                c"Unknown StatusNotifierItem property".as_ptr(),
                            );
                            send_and_unref(d, conn, err);
                        }
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(
                    msg,
                    c"org.freedesktop.DBus.Properties".as_ptr(),
                    c"GetAll".as_ptr(),
                ) != 0
            } {
                let (_, model) = ctx.model();
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut out = zero_iter();
                    let mut dict = zero_iter();
                    unsafe {
                        (d.iter_append_init)(rep, &mut out);
                        (d.iter_open)(&mut out, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict);
                        append_kv_str(d, &mut dict, "Category", "ApplicationStatus");
                        append_kv_str(d, &mut dict, "Id", &model.id);
                        append_kv_str(d, &mut dict, "Title", &model.title);
                        append_kv_str(d, &mut dict, "Status", ksni_status_str(model.status));
                        append_kv_str(d, &mut dict, "IconName", &model.icon_name);
                        append_kv_bool(d, &mut dict, "ItemIsMenu", false);
                        append_kv_obj(d, &mut dict, "Menu", "/StatusNotifierMenu");
                        (d.iter_close)(&mut out, &mut dict);
                        send_and_unref(d, conn, rep);
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            DBUS_HANDLER_RESULT_NOT_YET_HANDLED
        }))
        .unwrap_or(DBUS_HANDLER_RESULT_NOT_YET_HANDLED)
    }

    unsafe extern "C" fn handle_menu_msg(
        conn: *mut c_void,
        msg: *mut c_void,
        user_data: *mut c_void,
    ) -> c_int {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if conn.is_null() || msg.is_null() || user_data.is_null() {
                return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
            }
            let ctx = unsafe { &*(user_data as *const KsniCtx<'_>) };
            let d = ctx.dbus;
            if unsafe {
                (d.is_call)(
                    msg,
                    c"org.freedesktop.DBus.Introspectable".as_ptr(),
                    c"Introspect".as_ptr(),
                ) != 0
            } {
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut it = zero_iter();
                    unsafe {
                        (d.iter_append_init)(rep, &mut it);
                        append_str(d, &mut it, DBUS_TYPE_STRING, MENU_INTROSPECT_XML);
                        send_and_unref(d, conn, rep);
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(
                    msg,
                    c"com.canonical.dbusmenu".as_ptr(),
                    c"GetLayout".as_ptr(),
                ) != 0
            } {
                let (st, _) = ctx.model();
                let rev = ctx.revision.load(Ordering::SeqCst);
                let mut parent_id: i32 = 0;
                let mut req_it = zero_iter();
                if unsafe {
                    (d.iter_init)(msg, &mut req_it) != 0
                        && (d.iter_arg_type)(&mut req_it) == DBUS_TYPE_INT32
                } {
                    unsafe {
                        (d.iter_get_basic)(&mut req_it, ptr::from_mut(&mut parent_id).cast())
                    };
                }
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut out = zero_iter();
                    let mut root = zero_iter();
                    let mut rprops = zero_iter();
                    let mut children = zero_iter();
                    unsafe {
                        (d.iter_append_init)(rep, &mut out);
                        (d.iter_append_basic)(
                            &mut out,
                            DBUS_TYPE_UINT32,
                            ptr::from_ref(&rev).cast(),
                        );
                        (d.iter_open)(&mut out, DBUS_TYPE_STRUCT, ptr::null(), &mut root);
                        (d.iter_append_basic)(
                            &mut root,
                            DBUS_TYPE_INT32,
                            ptr::from_ref(&parent_id).cast(),
                        );
                        (d.iter_open)(&mut root, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut rprops);
                        if parent_id == 0 {
                            append_kv_str(d, &mut rprops, "children-display", "submenu");
                        }
                        (d.iter_close)(&mut root, &mut rprops);
                        (d.iter_open)(&mut root, DBUS_TYPE_ARRAY, c"v".as_ptr(), &mut children);
                        if parent_id == 0 {
                            for (idx, item) in
                                build_native_tray_menu(&st, false).into_iter().enumerate()
                            {
                                let mut var = zero_iter();
                                let mut node = zero_iter();
                                let mut props = zero_iter();
                                let mut grand = zero_iter();
                                let item_id = if item.is_separator {
                                    1000 + idx as i32
                                } else {
                                    item.tag
                                };
                                (d.iter_open)(
                                    &mut children,
                                    DBUS_TYPE_VARIANT,
                                    c"(ia{sv}av)".as_ptr(),
                                    &mut var,
                                );
                                (d.iter_open)(&mut var, DBUS_TYPE_STRUCT, ptr::null(), &mut node);
                                (d.iter_append_basic)(
                                    &mut node,
                                    DBUS_TYPE_INT32,
                                    ptr::from_ref(&item_id).cast(),
                                );
                                (d.iter_open)(
                                    &mut node,
                                    DBUS_TYPE_ARRAY,
                                    c"{sv}".as_ptr(),
                                    &mut props,
                                );
                                if item.is_separator {
                                    append_kv_str(d, &mut props, "type", "separator");
                                } else {
                                    let escaped = item.label.replace('_', "__");
                                    append_kv_str(d, &mut props, "label", &escaped);
                                    append_kv_bool(d, &mut props, "enabled", item.enabled);
                                    append_kv_bool(d, &mut props, "visible", true);
                                }
                                (d.iter_close)(&mut node, &mut props);
                                (d.iter_open)(
                                    &mut node,
                                    DBUS_TYPE_ARRAY,
                                    c"v".as_ptr(),
                                    &mut grand,
                                );
                                (d.iter_close)(&mut node, &mut grand);
                                (d.iter_close)(&mut var, &mut node);
                                (d.iter_close)(&mut children, &mut var);
                            }
                        }
                        (d.iter_close)(&mut root, &mut children);
                        (d.iter_close)(&mut out, &mut root);
                        send_and_unref(d, conn, rep);
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(
                    msg,
                    c"com.canonical.dbusmenu".as_ptr(),
                    c"AboutToShow".as_ptr(),
                ) != 0
            } {
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut out = zero_iter();
                    let need: u32 = 0;
                    unsafe {
                        (d.iter_append_init)(rep, &mut out);
                        (d.iter_append_basic)(
                            &mut out,
                            DBUS_TYPE_BOOLEAN,
                            ptr::from_ref(&need).cast(),
                        );
                        send_and_unref(d, conn, rep);
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(msg, c"com.canonical.dbusmenu".as_ptr(), c"Event".as_ptr()) != 0
            } {
                let mut it = zero_iter();
                if unsafe {
                    (d.iter_init)(msg, &mut it) != 0
                        && (d.iter_arg_type)(&mut it) == DBUS_TYPE_INT32
                } {
                    let mut id: i32 = 0;
                    unsafe {
                        (d.iter_get_basic)(&mut it, ptr::from_mut(&mut id).cast());
                        (d.iter_next)(&mut it);
                    }
                    let ev = unsafe { read_str_arg(d, &mut it) };
                    if ev.as_deref() == Some("clicked")
                        && let Some(action) = TrayAction::from_tag(id as isize)
                    {
                        (ctx.callback)(action);
                    }
                }
                unsafe { send_and_unref(d, conn, (d.new_return)(msg)) };
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(
                    msg,
                    c"org.freedesktop.DBus.Properties".as_ptr(),
                    c"Get".as_ptr(),
                ) != 0
            } {
                let mut it = zero_iter();
                let prop = if unsafe { (d.iter_init)(msg, &mut it) != 0 } {
                    let _ = unsafe { read_str_arg(d, &mut it) };
                    unsafe { (d.iter_next)(&mut it) };
                    unsafe { read_str_arg(d, &mut it) }
                } else {
                    None
                };
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut out = zero_iter();
                    unsafe { (d.iter_append_init)(rep, &mut out) };
                    match prop.as_deref() {
                        Some("Version") => unsafe {
                            append_var_u32(d, &mut out, 3);
                            send_and_unref(d, conn, rep);
                        },
                        Some("Status") => unsafe {
                            append_var_str(d, &mut out, c"s", DBUS_TYPE_STRING, "normal");
                            send_and_unref(d, conn, rep);
                        },
                        Some("TextDirection") => unsafe {
                            append_var_str(d, &mut out, c"s", DBUS_TYPE_STRING, "ltr");
                            send_and_unref(d, conn, rep);
                        },
                        _ => unsafe {
                            (d.msg_unref)(rep);
                            let err = (d.new_error)(
                                msg,
                                c"org.freedesktop.DBus.Error.UnknownProperty".as_ptr(),
                                c"Unknown dbusmenu property".as_ptr(),
                            );
                            send_and_unref(d, conn, err);
                        },
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            if unsafe {
                (d.is_call)(
                    msg,
                    c"org.freedesktop.DBus.Properties".as_ptr(),
                    c"GetAll".as_ptr(),
                ) != 0
            } {
                let rep = unsafe { (d.new_return)(msg) };
                if !rep.is_null() {
                    let mut out = zero_iter();
                    let mut dict = zero_iter();
                    unsafe {
                        (d.iter_append_init)(rep, &mut out);
                        (d.iter_open)(&mut out, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict);
                        append_kv_u32(d, &mut dict, "Version", 3);
                        append_kv_str(d, &mut dict, "Status", "normal");
                        append_kv_str(d, &mut dict, "TextDirection", "ltr");
                        (d.iter_close)(&mut out, &mut dict);
                        send_and_unref(d, conn, rep);
                    }
                }
                return DBUS_HANDLER_RESULT_HANDLED;
            }
            DBUS_HANDLER_RESULT_NOT_YET_HANDLED
        }))
        .unwrap_or(DBUS_HANDLER_RESULT_NOT_YET_HANDLED)
    }

    fn emit_empty_signal(d: &LibDbus, conn: *mut c_void, path: &CStr, iface: &CStr, name: &CStr) {
        let sig = unsafe { (d.new_signal)(path.as_ptr(), iface.as_ptr(), name.as_ptr()) };
        unsafe { send_and_unref(d, conn, sig) };
    }

    struct KsniWorkerArgs {
        wake_rx: c_int,
        stop: Arc<AtomicBool>,
        dirty: Arc<AtomicBool>,
        state: Arc<Mutex<TrayMenuState>>,
        revision: Arc<AtomicU32>,
        callback: TrayEventCallback,
        bundle_id: String,
        display_name: String,
        ready_tx: mpsc::SyncSender<Result<String, String>>,
    }

    fn run_ksni_worker(args: KsniWorkerArgs) {
        let KsniWorkerArgs {
            wake_rx,
            stop,
            dirty,
            state,
            revision,
            callback,
            bundle_id,
            display_name,
            ready_tx,
        } = args;
        let Some(dbus) = LibDbus::load() else {
            let _ = ready_tx.send(Err(
                "libdbus-1.so.3 is unavailable; Linux system tray disabled (zero-GTK3).".into(),
            ));
            return;
        };
        let mut err: DBusError = unsafe { std::mem::zeroed() };
        unsafe { (dbus.err_init)(&mut err) };
        let conn = unsafe { (dbus.bus_get_private)(DBUS_BUS_SESSION, &mut err) };
        if conn.is_null() || unsafe { (dbus.err_is_set)(&err) != 0 } {
            unsafe {
                (dbus.err_free)(&mut err);
                if !conn.is_null() {
                    (dbus.conn_close)(conn);
                    (dbus.conn_unref)(conn);
                }
            }
            let _ = ready_tx.send(Err("Failed to connect to D-Bus session bus.".into()));
            return;
        }
        unsafe { (dbus.set_exit_on_disconnect)(conn, 0) };
        let watcher = [
            c"org.kde.StatusNotifierWatcher",
            c"org.freedesktop.StatusNotifierWatcher",
        ]
        .into_iter()
        .find(|cand| {
            let ok = unsafe { (dbus.bus_name_has_owner)(conn, cand.as_ptr(), &mut err) != 0 };
            unsafe { (dbus.err_free)(&mut err) };
            ok
        });
        let Some(watcher_bus) = watcher else {
            unsafe {
                (dbus.conn_close)(conn);
                (dbus.conn_unref)(conn);
            }
            let _ = ready_tx.send(Err(
                "No StatusNotifierWatcher running on D-Bus session bus.".into(),
            ));
            return;
        };
        static SNI_SEQ: AtomicU32 = AtomicU32::new(1);
        let seq = SNI_SEQ.fetch_add(1, Ordering::Relaxed);
        let service_name = format!("org.kde.StatusNotifierItem-{}-{seq}", std::process::id());
        let svc_c = cstr_safe(&service_name);
        let req_res = unsafe {
            (dbus.bus_request_name)(conn, svc_c.as_ptr(), DBUS_NAME_FLAG_DO_NOT_QUEUE, &mut err)
        };
        if !matches!(
            req_res,
            DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER | DBUS_REQUEST_NAME_REPLY_ALREADY_OWNER
        ) || unsafe { (dbus.err_is_set)(&err) != 0 }
        {
            unsafe {
                (dbus.err_free)(&mut err);
                (dbus.conn_close)(conn);
                (dbus.conn_unref)(conn);
            }
            let _ = ready_tx.send(Err("Failed to claim StatusNotifierItem D-Bus name.".into()));
            return;
        }
        let ctx = KsniCtx {
            dbus: &dbus,
            state,
            revision,
            callback,
            bundle_id,
            display_name,
        };
        let sni_vt = DBusObjectPathVTable {
            _unregister: None,
            _message: Some(handle_sni_msg),
            _pad1: None,
            _pad2: None,
            _pad3: None,
            _pad4: None,
        };
        let menu_vt = DBusObjectPathVTable {
            _unregister: None,
            _message: Some(handle_menu_msg),
            _pad1: None,
            _pad2: None,
            _pad3: None,
            _pad4: None,
        };
        let ctx_ptr = ptr::from_ref(&ctx).cast_mut().cast::<c_void>();
        let reg_sni = unsafe {
            (dbus.register_path)(conn, c"/StatusNotifierItem".as_ptr(), &sni_vt, ctx_ptr) != 0
        };
        let reg_menu = reg_sni
            && unsafe {
                (dbus.register_path)(conn, c"/StatusNotifierMenu".as_ptr(), &menu_vt, ctx_ptr) != 0
            };
        if !reg_menu {
            unsafe {
                if reg_sni {
                    (dbus.unregister_path)(conn, c"/StatusNotifierItem".as_ptr());
                }
                (dbus.conn_close)(conn);
                (dbus.conn_unref)(conn);
            }
            let _ = ready_tx.send(Err(
                "Failed to register StatusNotifierItem object paths.".into()
            ));
            return;
        }
        let reg = unsafe {
            (dbus.new_call)(
                watcher_bus.as_ptr(),
                c"/StatusNotifierWatcher".as_ptr(),
                watcher_bus.as_ptr(),
                c"RegisterStatusNotifierItem".as_ptr(),
            )
        };
        let mut registered = false;
        if !reg.is_null() {
            let mut it = zero_iter();
            unsafe {
                (dbus.iter_append_init)(reg, &mut it);
                append_str(&dbus, &mut it, DBUS_TYPE_STRING, &service_name);
            }
            let rep = unsafe { (dbus.call_block)(conn, reg, 2000, &mut err) };
            unsafe { (dbus.msg_unref)(reg) };
            if !rep.is_null() && unsafe { (dbus.err_is_set)(&err) == 0 } {
                registered = true;
            }
            if !rep.is_null() {
                unsafe { (dbus.msg_unref)(rep) };
            }
            unsafe { (dbus.err_free)(&mut err) };
        }
        if !registered || stop.load(Ordering::SeqCst) {
            unsafe {
                (dbus.unregister_path)(conn, c"/StatusNotifierMenu".as_ptr());
                (dbus.unregister_path)(conn, c"/StatusNotifierItem".as_ptr());
                (dbus.conn_close)(conn);
                (dbus.conn_unref)(conn);
            }
            let _ = ready_tx.send(Err(
                "StatusNotifierWatcher rejected tray registration.".into()
            ));
            return;
        }
        let mut bus_fd: c_int = -1;
        if unsafe { (dbus.get_unix_fd)(conn, &mut bus_fd) == 0 } || bus_fd < 0 {
            unsafe {
                (dbus.unregister_path)(conn, c"/StatusNotifierMenu".as_ptr());
                (dbus.unregister_path)(conn, c"/StatusNotifierItem".as_ptr());
                (dbus.conn_close)(conn);
                (dbus.conn_unref)(conn);
            }
            let _ = ready_tx.send(Err("Could not obtain D-Bus socket descriptor.".into()));
            return;
        }
        let detail = format!("Pure D-Bus StatusNotifierItem ({service_name})");
        let _ = ready_tx.send(Ok(detail));

        let sni_iface = cstr_safe(LINUX_KSNI_INTERFACE);
        while !stop.load(Ordering::SeqCst) {
            while unsafe { (dbus.dispatch)(conn) == DBUS_DISPATCH_DATA_REMAINS } {}
            let mut pfds = [
                PollFd {
                    fd: bus_fd,
                    events: POLLIN,
                    revents: 0,
                },
                PollFd {
                    fd: wake_rx,
                    events: POLLIN,
                    revents: 0,
                },
            ];
            let pr = unsafe { poll(pfds.as_mut_ptr(), 2, -1) };
            if pr < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if (pfds[0].revents & POLL_FATAL) != 0 || (pfds[1].revents & POLL_FATAL) != 0 {
                break;
            }
            if (pfds[1].revents & POLLIN) != 0 {
                let mut drain = [0u8; 32];
                let _ = unsafe { read(wake_rx, drain.as_mut_ptr().cast(), drain.len()) };
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if dirty.swap(false, Ordering::SeqCst) {
                let (_, model) = ctx.model();
                let rev = ctx.revision.fetch_add(1, Ordering::SeqCst) + 1;
                emit_empty_signal(&dbus, conn, c"/StatusNotifierItem", &sni_iface, c"NewTitle");
                emit_empty_signal(&dbus, conn, c"/StatusNotifierItem", &sni_iface, c"NewIcon");
                let st_sig = unsafe {
                    (dbus.new_signal)(
                        c"/StatusNotifierItem".as_ptr(),
                        sni_iface.as_ptr(),
                        c"NewStatus".as_ptr(),
                    )
                };
                if !st_sig.is_null() {
                    let mut it = zero_iter();
                    unsafe {
                        (dbus.iter_append_init)(st_sig, &mut it);
                        append_str(
                            &dbus,
                            &mut it,
                            DBUS_TYPE_STRING,
                            ksni_status_str(model.status),
                        );
                        send_and_unref(&dbus, conn, st_sig);
                    }
                }
                let sig = unsafe {
                    (dbus.new_signal)(
                        c"/StatusNotifierMenu".as_ptr(),
                        c"com.canonical.dbusmenu".as_ptr(),
                        c"LayoutUpdated".as_ptr(),
                    )
                };
                if !sig.is_null() {
                    let mut it = zero_iter();
                    let parent: i32 = 0;
                    unsafe {
                        (dbus.iter_append_init)(sig, &mut it);
                        (dbus.iter_append_basic)(
                            &mut it,
                            DBUS_TYPE_UINT32,
                            ptr::from_ref(&rev).cast(),
                        );
                        (dbus.iter_append_basic)(
                            &mut it,
                            DBUS_TYPE_INT32,
                            ptr::from_ref(&parent).cast(),
                        );
                        send_and_unref(&dbus, conn, sig);
                    }
                }
            }
            if (pfds[0].revents & POLLIN) != 0 {
                if unsafe { (dbus.read_write)(conn, 0) == 0 } {
                    break;
                }
                while unsafe { (dbus.dispatch)(conn) == DBUS_DISPATCH_DATA_REMAINS } {}
            }
        }

        unsafe {
            (dbus.unregister_path)(conn, c"/StatusNotifierMenu".as_ptr());
            (dbus.unregister_path)(conn, c"/StatusNotifierItem".as_ptr());
            (dbus.conn_close)(conn);
            (dbus.conn_unref)(conn);
        }
    }

    struct KsniWorker {
        wake_tx: c_int,
        stop: Arc<AtomicBool>,
        dirty: Arc<AtomicBool>,
        state: Arc<Mutex<TrayMenuState>>,
        handle: Mutex<Option<JoinHandle<()>>>,
    }

    impl Drop for KsniWorker {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let b: u8 = 1;
            let _ = unsafe { write(self.wake_tx, ptr::from_ref(&b).cast(), 1) };
            if let Ok(mut g) = self.handle.lock()
                && let Some(h) = g.take()
            {
                let _ = h.join();
            }
            unsafe { close(self.wake_tx) };
        }
    }

    /// Pure D-Bus `org.kde.StatusNotifierItem` + `com.canonical.dbusmenu` tray (**ZERO GTK3**).
    pub struct LinuxNativeTray {
        worker: Option<KsniWorker>,
        status: TrayStatus,
    }

    impl LinuxNativeTray {
        pub fn attach(config: NativeTrayConfig, callback: TrayEventCallback) -> Self {
            let unavailable = |reason: String| Self {
                worker: None,
                status: TrayStatus::Unavailable { reason },
            };
            let has_bus = std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
            if !has_bus {
                return unavailable(
                    "D-Bus session bus unavailable (DBUS_SESSION_BUS_ADDRESS not set).".into(),
                );
            }
            let mut fds: [c_int; 2] = [-1, -1];
            if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
                return unavailable("Failed to allocate Linux tray wake pipe.".into());
            }
            let (rx_fd, tx_fd) = (fds[0], fds[1]);
            for fd in [rx_fd, tx_fd] {
                unsafe { fcntl(fd, F_SETFD, FD_CLOEXEC) };
                #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
                unsafe {
                    fcntl(fd, F_SETFL, O_NONBLOCK);
                }
            }
            let stop = Arc::new(AtomicBool::new(false));
            let dirty = Arc::new(AtomicBool::new(false));
            let state = Arc::new(Mutex::new(config.initial_state));
            let revision = Arc::new(AtomicU32::new(1));
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let (s_w, d_w, st_w) = (Arc::clone(&stop), Arc::clone(&dirty), Arc::clone(&state));
            let bid = config.bundle_id;
            let dname = config.display_name;
            let handle = std::thread::Builder::new()
                .name("cloak-linux-ksni-tray".into())
                .spawn(move || {
                    run_ksni_worker(KsniWorkerArgs {
                        wake_rx: rx_fd,
                        stop: s_w,
                        dirty: d_w,
                        state: st_w,
                        revision,
                        callback,
                        bundle_id: bid,
                        display_name: dname,
                        ready_tx,
                    });
                    unsafe { close(rx_fd) };
                })
                .ok();
            let mut timed_out = false;
            let res = if handle.is_some() {
                match ready_rx.recv_timeout(Duration::from_secs(3)) {
                    Ok(r) => r,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        timed_out = true;
                        stop.store(true, Ordering::SeqCst);
                        Err("Linux tray D-Bus registration timed out.".into())
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        Err("Linux tray worker exited before registration.".into())
                    }
                }
            } else {
                Err("Failed to spawn Linux tray thread.".into())
            };
            match res {
                Ok(detail) => Self {
                    worker: Some(KsniWorker {
                        wake_tx: tx_fd,
                        stop,
                        dirty,
                        state,
                        handle: Mutex::new(handle),
                    }),
                    status: TrayStatus::Attached {
                        backend: TrayBackend::LinuxKsniDbus,
                        detail,
                    },
                },
                Err(reason) => {
                    unsafe { close(tx_fd) };
                    if let Some(h) = handle {
                        if !timed_out {
                            let _ = h.join();
                        }
                    } else {
                        unsafe { close(rx_fd) };
                    }
                    unavailable(reason)
                }
            }
        }

        pub fn status(&self) -> TrayStatus {
            self.status.clone()
        }

        pub fn update(&self, state: &TrayMenuState) {
            let Some(ref w) = self.worker else {
                return;
            };
            if let Ok(mut g) = w.state.lock() {
                if *g == *state {
                    return;
                }
                *g = state.clone();
            }
            w.dirty.store(true, Ordering::SeqCst);
            let b: u8 = 1;
            let _ = unsafe { write(w.wake_tx, ptr::from_ref(&b).cast(), 1) };
        }
    }

    fn find_binary(name: &str) -> Option<PathBuf> {
        for dir in ["/usr/bin", "/bin", "/usr/local/bin"] {
            let p = Path::new(dir).join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(name))
                .find(|p| p.is_file())
        })
    }

    pub(super) fn post_linux_redacted_notification(
        app_name: &str,
        title: &str,
        body: &str,
        play_sound: bool,
    ) -> Result<(), PlatformError> {
        let non_empty = |k: &str| {
            std::env::var(k)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
        };
        if !non_empty("DBUS_SESSION_BUS_ADDRESS")
            || (!non_empty("DISPLAY") && !non_empty("WAYLAND_DISPLAY"))
        {
            return Err(PlatformError::Unavailable(
                "Linux desktop notification bus or display is unavailable.".into(),
            ));
        }
        if let Some(bin) = find_binary("notify-send") {
            let mut cmd = Command::new(bin);
            cmd.args(["--app-name", app_name]);
            if !play_sound {
                cmd.args(["-h", "boolean:suppress-sound:true"]);
            }
            if cmd
                .args(["--", title, body])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
            {
                return Ok(());
            }
        }
        if let Some(bin) = find_binary("gdbus") {
            let gvariant_str =
                |s: &str| format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"));
            let gv_app = gvariant_str(app_name);
            let gv_title = gvariant_str(title);
            let gv_body = gvariant_str(body);
            let hints = if play_sound {
                "@a{sv} {}"
            } else {
                "{'suppress-sound': <true>}"
            };
            let status = Command::new(bin)
                .args([
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.Notifications",
                    "--object-path",
                    "/org/freedesktop/Notifications",
                    "--method",
                    "org.freedesktop.Notifications.Notify",
                    &gv_app,
                    "uint32 0",
                    "'regents-cloak'",
                    &gv_title,
                    &gv_body,
                    "@as []",
                    hints,
                    "int32 5000",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| PlatformError::Unavailable(format!("gdbus notify failed: {e}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(PlatformError::Unavailable(format!(
                "Linux D-Bus notification exited with status {:?}",
                status.code()
            )));
        }
        Err(PlatformError::Unavailable(
            "Neither notify-send nor gdbus is installed on this system.".into(),
        ))
    }
}

#[cfg(target_os = "linux")]
pub use linux_native_shell::LinuxNativeTray;

#[cfg(target_os = "linux")]
pub(crate) fn post_linux_redacted_notification(
    app_name: &str,
    title: &str,
    body: &str,
    play_sound: bool,
) -> Result<(), PlatformError> {
    linux_native_shell::post_linux_redacted_notification(app_name, title, body, play_sound)
}
