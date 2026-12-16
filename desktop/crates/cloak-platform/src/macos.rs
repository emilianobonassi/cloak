//! macOS platform adapters: Keychain (Data Protection + non-destructive login fallback),
//! Apple Secure Enclave `ShieldedSecureEnclaveEnvelope` unwrap, Touch ID presence,
//! `tray-icon` / `NSStatusItem`, Seatbelt + Virtualization.framework confinement,
//! and exact 14 App Intents + 7 AppleScript (`Cloak Suite` / `RCLK`) bridges.

use crate::{
    ClipboardGuard, ClipboardSafetyPosture, ConfinementAdapter, ConfinementPlan, ConfinementStatus,
    HardwareCustodyUnwrap, OwnerPresenceAuth, OwnerPresenceResult, PlatformAutomationAction,
    PlatformError, SandboxBackend, SecretVault, ShieldedSecureEnclaveEnvelope,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

pub const MACOS_KEYCHAIN_ACCESS_GROUP: &str = "367G3Z7G3J.sh.regents.cloak";
pub const MACOS_BUNDLE_ID_PROD: &str = "sh.regents.cloak";
pub const MACOS_MIN_OS_VERSION: &str = "26.0";
pub const MACOS_APPLESCRIPT_SUITE_CODE: &str = "RCLK";

#[derive(Debug, Clone, Default)]
pub struct MacOsKeychainVault {
    pub is_dev: bool,
    pub dev_label: Option<char>,
    pub use_data_protection: bool,
    pub read_only: bool,
}

impl MacOsKeychainVault {
    pub fn service_name(&self, base: &str) -> String {
        if self.is_dev {
            format!("{base}.dev")
        } else {
            base.to_owned()
        }
    }

    pub fn should_skip_legacy_keychain(&self) -> bool {
        if !self.is_dev {
            return false;
        }
        if std::env::var("CLOAK_DEV_NO_KEYCHAIN").as_deref() == Ok("1") {
            return true;
        }
        let home = std::env::var("CFFIXED_USER_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("HOME").ok().filter(|s| !s.is_empty()));
        let Some(home) = home else {
            return false;
        };
        let dir = PathBuf::from(home).join("Library/Keychains");
        !dir.join("login.keychain-db").exists() && !dir.join("login.keychain").exists()
    }
}

impl SecretVault for MacOsKeychainVault {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, PlatformError> {
        validate_keychain_field(service, false)?;
        validate_keychain_field(account, true)?;
        #[cfg(target_os = "macos")]
        {
            if self.should_skip_legacy_keychain() {
                return Err(PlatformError::StoreLocked(
                    "macOS dev keychain skipped".into(),
                ));
            }
            let svc = self.service_name(service);
            let mut cmd = std::process::Command::new("/usr/bin/security");
            cmd.args(["find-generic-password", "-s", &svc]);
            if !account.is_empty() {
                cmd.args(["-a", account]);
            }
            cmd.arg("-w");
            let out = cmd
                .output()
                .map_err(|e| PlatformError::Storage(format!("security lookup failed: {e}")))?;
            if out.status.success() {
                let val = String::from_utf8(out.stdout)
                    .map_err(|e| PlatformError::Storage(format!("non-UTF-8 secret: {e}")))?;
                return Ok(Some(val.trim_end_matches(['\r', '\n']).to_owned()));
            }
            classify_macos_keychain_error(out.status.code(), &String::from_utf8_lossy(&out.stderr))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account);
            Err(PlatformError::Unsupported("non-macOS host"))
        }
    }

    fn has_secret_non_interactive(
        &self,
        service: &str,
        account: &str,
    ) -> Result<bool, PlatformError> {
        validate_keychain_field(service, false)?;
        validate_keychain_field(account, true)?;
        #[cfg(target_os = "macos")]
        {
            if self.should_skip_legacy_keychain() {
                return Err(PlatformError::StoreLocked(
                    "macOS dev keychain skipped".into(),
                ));
            }
            // Omit `-w` so macOS checks item metadata only without prompting to decrypt secret bytes.
            let svc = self.service_name(service);
            let mut cmd = std::process::Command::new("/usr/bin/security");
            cmd.args(["find-generic-password", "-s", &svc]);
            if !account.is_empty() {
                cmd.args(["-a", account]);
            }
            let out = cmd
                .output()
                .map_err(|e| PlatformError::Storage(format!("security metadata lookup: {e}")))?;
            if out.status.success() {
                return Ok(true);
            }
            match classify_macos_keychain_error(
                out.status.code(),
                &String::from_utf8_lossy(&out.stderr),
            ) {
                Ok(None) => Ok(false),
                Ok(Some(_)) => Ok(true),
                Err(e) => Err(e),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account);
            Err(PlatformError::Unsupported("non-macOS host"))
        }
    }

    fn set_secret(&self, service: &str, account: &str, value: &str) -> Result<(), PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing write on read-only macOS Keychain migration handle".into(),
            ));
        }
        validate_keychain_field(service, false)?;
        validate_keychain_field(account, false)?;
        #[cfg(target_os = "macos")]
        {
            use std::fmt::Write as _;
            use std::io::Write as _;
            use std::process::Stdio;
            if self.should_skip_legacy_keychain() {
                return Err(PlatformError::StoreLocked(
                    "macOS dev keychain unavailable".into(),
                ));
            }
            let svc = self.service_name(service);
            // Deliver secret via stdin to `/usr/bin/security -i` so secret never enters argv.
            // Hex `-X` preserves arbitrary UTF-8 (including newlines) safely.
            let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            let secret_arg = if value.is_empty() {
                "-w \"\"".to_owned()
            } else {
                let mut hex_val = String::with_capacity(value.len() * 2);
                for b in value.as_bytes() {
                    let _ = write!(hex_val, "{b:02x}");
                }
                format!("-X {hex_val}")
            };
            let mut child = std::process::Command::new("/usr/bin/security")
                .arg("-i")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| PlatformError::Storage(format!("security spawn: {e}")))?;
            if let Some(mut stdin) = child.stdin.take() {
                let cmd = format!(
                    "add-generic-password -U -s \"{}\" -a \"{}\" {secret_arg}\n",
                    esc(&svc),
                    esc(account)
                );
                stdin
                    .write_all(cmd.as_bytes())
                    .map_err(|e| PlatformError::Storage(format!("security stdin: {e}")))?;
            }
            let out = child
                .wait_with_output()
                .map_err(|e| PlatformError::Storage(format!("security wait: {e}")))?;
            if out.status.success() {
                Ok(())
            } else {
                Err(PlatformError::Storage(format!(
                    "macOS Keychain write failed (status {:?})",
                    out.status.code()
                )))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account, value);
            Err(PlatformError::Unsupported("non-macOS host"))
        }
    }

    fn delete_secret(&self, service: &str, account: &str) -> Result<bool, PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing delete on read-only macOS Keychain migration handle".into(),
            ));
        }
        validate_keychain_field(service, false)?;
        validate_keychain_field(account, false)?;
        #[cfg(target_os = "macos")]
        {
            let svc = self.service_name(service);
            let out = std::process::Command::new("/usr/bin/security")
                .args(["delete-generic-password", "-s", &svc, "-a", account])
                .output()
                .map_err(|e| PlatformError::Storage(format!("security delete: {e}")))?;
            if out.status.success() {
                Ok(true)
            } else if out.status.code() == Some(44) {
                Ok(false)
            } else {
                Err(PlatformError::Storage(format!(
                    "macOS Keychain delete failed (status {:?})",
                    out.status.code()
                )))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account);
            Err(PlatformError::Unsupported("non-macOS host"))
        }
    }
}

fn validate_keychain_field(raw: &str, allow_empty: bool) -> Result<(), PlatformError> {
    if (!allow_empty && raw.trim().is_empty()) || raw.chars().any(|c| c.is_control()) {
        return Err(PlatformError::InvalidInput(
            "keychain identifier is empty or contains control characters".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn classify_macos_keychain_error(
    code: Option<i32>,
    stderr: &str,
) -> Result<Option<String>, PlatformError> {
    if stderr.contains("could not be found") || code == Some(44) {
        return Ok(None);
    }
    if stderr.contains("User interaction is not allowed")
        || stderr.contains("locked")
        || code == Some(36)
    {
        return Err(PlatformError::StoreLocked(
            "macOS Keychain is locked or denied".into(),
        ));
    }
    if stderr.contains("User canceled") || code == Some(128) {
        return Err(PlatformError::AuthDenied(
            "macOS Keychain authorization was cancelled".into(),
        ));
    }
    Err(PlatformError::Storage(format!(
        "macOS Keychain read refused (status {code:?})"
    )))
}

#[derive(Debug, Default, Clone)]
pub struct MacOsSecureEnclaveUnwrapper;

impl HardwareCustodyUnwrap for MacOsSecureEnclaveUnwrapper {
    fn is_hardware_enclave_available(&self) -> bool {
        cfg!(all(target_os = "macos", target_arch = "aarch64"))
    }

    fn unwrap_secure_enclave(
        &self,
        envelope: &ShieldedSecureEnclaveEnvelope,
    ) -> Result<Vec<u8>, PlatformError> {
        envelope.validate()?;
        if !self.is_hardware_enclave_available() {
            return Err(PlatformError::Unavailable(
                "Apple Secure Enclave requires Apple Silicon macOS".into(),
            ));
        }
        Err(PlatformError::Unavailable(format!(
            "Secure Enclave unwrap for '{}' requires signed Keychain group '{}'",
            envelope.key_tag, MACOS_KEYCHAIN_ACCESS_GROUP
        )))
    }
}

#[derive(Debug, Default, Clone)]
pub struct MacOsTouchIdAuth {
    pub allow_passcode_fallback: bool,
}

impl OwnerPresenceAuth for MacOsTouchIdAuth {
    fn verify_presence(
        &self,
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        if reason.trim().is_empty() {
            return Err(PlatformError::InvalidInput(
                "Touch ID requires a reason".into(),
            ));
        }
        #[cfg(target_os = "macos")]
        {
            Err(PlatformError::Unavailable(format!(
                "Touch ID LAContext prompt (gen {auth_generation}) requires signed AppKit session"
            )))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = auth_generation;
            Err(PlatformError::Unsupported("non-macOS host"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacOsTrayAdapter {
    pub bundle_id: String,
    pub dev_letter: Option<char>,
    pub dock_visible: bool,
    pub menu_bar_visible: bool,
}

impl MacOsTrayAdapter {
    pub fn status_item_autosave_name(&self) -> String {
        format!("{}.statusItem", self.bundle_id)
    }

    pub fn dev_badge_title(&self) -> Option<String> {
        self.dev_letter
            .filter(|c| c.is_ascii_uppercase())
            .map(|c| format!("DEV {c}"))
    }
}

#[derive(Default)]
pub struct MacOsClipboardGuard {
    owned_sha256: Mutex<Option<[u8; 32]>>,
}

impl MacOsClipboardGuard {
    pub fn safety_posture(&self) -> ClipboardSafetyPosture {
        ClipboardSafetyPosture {
            backend: "NSPasteboard (changeCount + SHA-256 ownership)".into(),
            tracks_ownership_sequence: true,
            excludes_os_history: true,
            wayland_data_control_restricted: false,
            summary: "Marks secrets transient and clears only Cloak-owned pasteboard items.".into(),
        }
    }

    pub fn matches_owned_secret(&self, candidate: &str) -> bool {
        let digest = crate::sha256_bytes(candidate.as_bytes());
        self.owned_sha256
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|saved| saved == digest)
    }
}

impl ClipboardGuard for MacOsClipboardGuard {
    fn write_owned_secret(&self, secret: &str) -> Result<(), PlatformError> {
        let digest = crate::sha256_bytes(secret.as_bytes());
        *self
            .owned_sha256
            .lock()
            .map_err(|_| PlatformError::Storage("clipboard guard poisoned".into()))? = Some(digest);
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
pub struct MacOsConfinementAdapter;

fn validate_seatbelt_path(path: &str) -> Result<&str, PlatformError> {
    if path.is_empty()
        || !path.starts_with('/')
        || path
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\\' | '(' | ')' | ';'))
        || path.split('/').any(|seg| seg == "..")
    {
        return Err(PlatformError::InvalidInput(
            "invalid or unsafe path in Seatbelt confinement plan".into(),
        ));
    }
    Ok(path)
}

impl MacOsConfinementAdapter {
    pub fn build_seatbelt_profile(plan: &ConfinementPlan) -> Result<String, PlatformError> {
        if plan.worker_name.trim().is_empty() {
            return Err(PlatformError::InvalidInput("worker name required".into()));
        }
        let mut lines = vec![
            "(version 1)".to_owned(),
            "(deny default)".to_owned(),
            "(allow process-exec)".to_owned(),
        ];
        for ro in &plan.read_only_paths {
            let safe = validate_seatbelt_path(ro)?;
            lines.push(format!("(allow file-read* (subpath \"{safe}\"))"));
        }
        for rw in &plan.scratch_rw_paths {
            let safe = validate_seatbelt_path(rw)?;
            lines.push(format!(
                "(allow file-read* file-write* (subpath \"{safe}\"))"
            ));
        }
        if plan.allow_loopback_only && !plan.unshare_network {
            lines.push("(allow network* (local ip \"localhost:*\"))".to_owned());
        }
        Ok(lines.join("\n"))
    }
}

impl ConfinementAdapter for MacOsConfinementAdapter {
    fn probe_status(&self) -> ConfinementStatus {
        let is_mac = cfg!(target_os = "macos");
        ConfinementStatus {
            backend: SandboxBackend::MacOsSeatbeltAndVirtualization,
            available: is_mac,
            enforces_child_death_signal: is_mac,
            network_isolation_supported: is_mac,
            vm_hypervisor_label: if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                "Virtualization.framework (arm64 Linux guest)"
            } else {
                "Virtualization.framework (Apple Silicon required)"
            }
            .into(),
            summary: if is_mac {
                "Seatbelt worker confinement + Virtualization.framework guest ready."
            } else {
                "macOS confinement inactive on this host OS."
            }
            .into(),
        }
    }

    fn validate_plan(&self, plan: &ConfinementPlan) -> Result<(), PlatformError> {
        Self::build_seatbelt_profile(plan).map(|_| ())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacOsAppIntentSpec {
    pub struct_name: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub foreground: bool,
    pub accepts_prompt_text: bool,
}

const fn intent(
    struct_name: &'static str,
    title: &'static str,
    category: &'static str,
    foreground: bool,
) -> MacOsAppIntentSpec {
    MacOsAppIntentSpec {
        struct_name,
        title,
        category,
        foreground,
        accepts_prompt_text: false,
    }
}

/// Exact 14 control-only App Intents matching `app/Sources/RegentsCloak/CloakIntents.swift`.
pub const MACOS_APP_INTENTS: &[MacOsAppIntentSpec] = &[
    intent("StartCloakIntent", "Start Cloak", "Privacy Controls", false),
    intent("PauseCloakIntent", "Pause Cloak", "Privacy Controls", false),
    intent(
        "ToggleCoverTrafficIntent",
        "Toggle Cover Traffic",
        "Privacy Controls",
        false,
    ),
    intent("NewPrivateChatIntent", "New Chat", "Chat", true),
    intent(
        "OpenCloakFundsIntent",
        "Open Cloak Funds",
        "Navigation",
        true,
    ),
    intent(
        "TakeCloakTourIntent",
        "Open Cloak Welcome",
        "Navigation",
        true,
    ),
    intent(
        "OpenCloakSettingsIntent",
        "Open Cloak Settings",
        "Navigation",
        true,
    ),
    intent(
        "GetCloakStatusIntent",
        "Get Cloak Status",
        "Privacy Controls",
        false,
    ),
    intent(
        "IsCloakRunningIntent",
        "Is Cloak Running",
        "Privacy Controls",
        false,
    ),
    intent(
        "SwitchSecurityProfileIntent",
        "Switch Cloak Security Profile",
        "Privacy Controls",
        false,
    ),
    intent(
        "ScrubSecretsIntent",
        "Scrub Secrets with Cloak",
        "Privacy Controls",
        false,
    ),
    intent("OpenQuickBarIntent", "Open Cloak Quick Bar", "Chat", true),
    intent(
        "UnloadLocalModelsIntent",
        "Unload Local Models",
        "Privacy Controls",
        false,
    ),
    intent(
        "OpenVoiceNotesIntent",
        "Open Cloak Voice Notes",
        "Navigation",
        true,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacOsAppleScriptSpec {
    pub command_name: &'static str,
    pub four_char_code: &'static str,
    pub cocoa_class: &'static str,
}

const fn script(
    command_name: &'static str,
    four_char_code: &'static str,
    cocoa_class: &'static str,
) -> MacOsAppleScriptSpec {
    MacOsAppleScriptSpec {
        command_name,
        four_char_code,
        cocoa_class,
    }
}

/// Exact 7 control-only AppleScript commands from `app/RegentsCloak.sdef` (`Cloak Suite` / `RCLK`).
pub const MACOS_APPLESCRIPT_COMMANDS: &[MacOsAppleScriptSpec] = &[
    script("start", "RCLKstrt", "CloakStartCommand"),
    script("pause", "RCLKpaus", "CloakPauseCommand"),
    script("show chat", "RCLKshch", "CloakShowChatCommand"),
    script("show agents", "RCLKshag", "CloakShowAgentsCommand"),
    script("show darkbloom", "RCLKshdb", "CloakShowDarkbloomCommand"),
    script("show details", "RCLKshdt", "CloakShowDetailsCommand"),
    script("show settings", "RCLKshst", "CloakShowSettingsCommand"),
];

pub struct MacOsAutomationBridge;

impl MacOsAutomationBridge {
    pub fn map_intent(
        struct_name: &str,
        arg: Option<&str>,
    ) -> Result<PlatformAutomationAction, PlatformError> {
        match struct_name {
            "StartCloakIntent" => Ok(PlatformAutomationAction::StartCloak),
            "PauseCloakIntent" => Ok(PlatformAutomationAction::PauseCloak),
            "ToggleCoverTrafficIntent" => Ok(PlatformAutomationAction::ToggleCoverTraffic),
            "NewPrivateChatIntent" => Ok(PlatformAutomationAction::OpenNewChat {
                mode_hint: arg.map(ToOwned::to_owned),
            }),
            "OpenCloakFundsIntent" => Ok(PlatformAutomationAction::OpenFunds),
            "TakeCloakTourIntent" => Ok(PlatformAutomationAction::OpenWelcomeTour),
            "OpenCloakSettingsIntent" => Ok(PlatformAutomationAction::OpenSettings),
            "GetCloakStatusIntent" => Ok(PlatformAutomationAction::QueryStatus),
            "IsCloakRunningIntent" => Ok(PlatformAutomationAction::QueryIsRunning),
            "SwitchSecurityProfileIntent" => {
                let wire = match arg.unwrap_or("") {
                    "localOnly" => "localOnly",
                    "anonCloud" | "anonPrivateCloud" => "anonCloud",
                    "privateCloud" => "privateCloud",
                    other => {
                        return Err(PlatformError::InvalidInput(format!(
                            "unknown security profile '{other}'"
                        )));
                    }
                };
                Ok(PlatformAutomationAction::SwitchSecurityProfile {
                    profile_wire: wire.into(),
                })
            }
            "ScrubSecretsIntent" => Ok(PlatformAutomationAction::ScrubClipboardSecrets),
            "OpenQuickBarIntent" => Ok(PlatformAutomationAction::OpenQuickBar),
            "UnloadLocalModelsIntent" => Ok(PlatformAutomationAction::UnloadLocalModels),
            "OpenVoiceNotesIntent" => Ok(PlatformAutomationAction::OpenVoiceNotes),
            other => Err(PlatformError::InvalidInput(format!(
                "unregistered macOS App Intent '{other}'"
            ))),
        }
    }

    pub fn map_applescript(command: &str) -> Result<PlatformAutomationAction, PlatformError> {
        match command.trim().to_ascii_lowercase().as_str() {
            "start" => Ok(PlatformAutomationAction::StartCloak),
            "pause" => Ok(PlatformAutomationAction::PauseCloak),
            "show chat" => Ok(PlatformAutomationAction::OpenNewChat { mode_hint: None }),
            "show agents" => Ok(PlatformAutomationAction::ShowAgents),
            "show darkbloom" => Ok(PlatformAutomationAction::ShowDarkbloom),
            "show details" => Ok(PlatformAutomationAction::ShowDetails),
            "show settings" => Ok(PlatformAutomationAction::OpenSettings),
            other => Err(PlatformError::InvalidInput(format!(
                "unregistered AppleScript verb '{other}'"
            ))),
        }
    }
}
