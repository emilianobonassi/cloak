//! Cross-OS platform adapter traits and capability descriptors for the Cloak GPUI shell.
//!
//! Concrete OS implementations (macOS Keychain/Secure Enclave/Touch ID/Sparkle, Windows
//! DPAPI/Hello/AppContainer/tray-icon, Linux oo7/Polkit/bwrap+Landlock/pure D-Bus `ksni`
//! with zero GTK3) drop into `src/{macos,windows,linux,migration_macos}.rs` in WP-1B.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("platform capability unavailable: {0}")]
    Unavailable(String),
    #[error("owner authentication denied or cancelled: {0}")]
    AuthDenied(String),
    #[error("secret not found for service '{service}' account '{account}'")]
    SecretNotFound { service: String, account: String },
    #[error("platform storage error: {0}")]
    Storage(String),
    #[error("unsupported on {0}")]
    Unsupported(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrayBackend {
    TrayIconNative,
    LinuxKsniDbus,
    HeadlessStub,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxBackend {
    MacOsSeatbeltAndVirtualization,
    WindowsAppContainer,
    LinuxBwrapLandlockAppArmor,
    None,
}

/// Compile-time and runtime OS capability snapshot exposed to service and UI layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformCapabilities {
    pub os: &'static str,
    pub arch: &'static str,
    pub tray_backend: TrayBackend,
    pub sandbox_backend: SandboxBackend,
    pub supports_macos_keychain_migration: bool,
    pub requires_zero_gtk3: bool,
}

impl PlatformCapabilities {
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                os: "macos",
                arch: std::env::consts::ARCH,
                tray_backend: TrayBackend::TrayIconNative,
                sandbox_backend: SandboxBackend::MacOsSeatbeltAndVirtualization,
                supports_macos_keychain_migration: true,
                requires_zero_gtk3: false,
            }
        }
        #[cfg(target_os = "windows")]
        {
            Self {
                os: "windows",
                arch: std::env::consts::ARCH,
                tray_backend: TrayBackend::TrayIconNative,
                sandbox_backend: SandboxBackend::WindowsAppContainer,
                supports_macos_keychain_migration: false,
                requires_zero_gtk3: false,
            }
        }
        #[cfg(target_os = "linux")]
        {
            Self {
                os: "linux",
                arch: std::env::consts::ARCH,
                tray_backend: TrayBackend::LinuxKsniDbus,
                sandbox_backend: SandboxBackend::LinuxBwrapLandlockAppArmor,
                supports_macos_keychain_migration: false,
                requires_zero_gtk3: true,
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            Self {
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
                tray_backend: TrayBackend::HeadlessStub,
                sandbox_backend: SandboxBackend::None,
                supports_macos_keychain_migration: false,
                requires_zero_gtk3: false,
            }
        }
    }
}

/// Abstract OS secret storage boundary (Keychain / DPAPI / Freedesktop Secret Service `oo7`).
pub trait SecretVault: Send + Sync {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, PlatformError>;
    fn set_secret(&self, service: &str, account: &str, value: &str) -> Result<(), PlatformError>;
    fn delete_secret(&self, service: &str, account: &str) -> Result<bool, PlatformError>;
}

/// Abstract owner presence prompt (Touch ID / Windows Hello / Polkit-PAM).
pub trait OwnerPresenceAuth: Send + Sync {
    fn verify_presence(
        &self,
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerPresenceResult {
    pub auth_generation: u64,
    pub verified: bool,
    pub mechanism: String,
}

/// Abstract owned clipboard secret guard (Wayland-safe, clears only Cloak-owned secrets).
pub trait ClipboardGuard: Send + Sync {
    fn write_owned_secret(&self, secret: &str) -> Result<(), PlatformError>;
    fn clear_owned_secret(&self) -> Result<bool, PlatformError>;
}

/// Abstract OS redacted notification sink.
pub trait NotificationSink: Send + Sync {
    fn post_redacted(&self, id: &str, title: &str, body: &str) -> Result<(), PlatformError>;
}

/// Non-persistent in-memory secret vault for offline fixtures and unit tests.
#[derive(Default)]
pub struct InMemorySecretVault {
    entries: Mutex<BTreeMap<(String, String), String>>,
}

impl SecretVault for InMemorySecretVault {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, PlatformError> {
        let g = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Storage("vault lock poisoned".into()))?;
        Ok(g.get(&(service.to_owned(), account.to_owned())).cloned())
    }

    fn set_secret(&self, service: &str, account: &str, value: &str) -> Result<(), PlatformError> {
        let mut g = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Storage("vault lock poisoned".into()))?;
        g.insert((service.to_owned(), account.to_owned()), value.to_owned());
        Ok(())
    }

    fn delete_secret(&self, service: &str, account: &str) -> Result<bool, PlatformError> {
        let mut g = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Storage("vault lock poisoned".into()))?;
        Ok(g.remove(&(service.to_owned(), account.to_owned()))
            .is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_vault_and_platform_capabilities() {
        let vault = InMemorySecretVault::default();
        assert_eq!(vault.get_secret("svc", "acct").unwrap(), None);
        vault.set_secret("svc", "acct", "val-1").unwrap();
        assert_eq!(
            vault.get_secret("svc", "acct").unwrap().as_deref(),
            Some("val-1")
        );
        assert!(vault.delete_secret("svc", "acct").unwrap());
        assert!(!vault.delete_secret("svc", "acct").unwrap());
        let caps = PlatformCapabilities::current();
        assert_eq!(caps.os, std::env::consts::OS);
        #[cfg(target_os = "linux")]
        assert!(caps.requires_zero_gtk3);
    }
}
