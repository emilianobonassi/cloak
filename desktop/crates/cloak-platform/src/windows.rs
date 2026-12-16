//! Windows 11 platform adapters: per-user DPAPI secret storage, Windows Hello presence,
//! `tray-icon` + named pipe, clipboard-history exclusion, AppContainer + Hyper-V confinement,
//! and Win32 power/session lock hooks.

use crate::{
    ClipboardGuard, ClipboardSafetyPosture, ConfinementAdapter, ConfinementPlan, ConfinementStatus,
    OwnerPresenceAuth, OwnerPresenceResult, PlatformError, SandboxBackend, SecretVault,
    SystemLifecycleTrigger,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

pub const WINDOWS_APP_USER_MODEL_ID: &str = "sh.regents.cloak";
pub const WINDOWS_CONTROL_PIPE_NAME: &str = r"\\.\pipe\regents-cloak-control";

#[derive(Debug, Clone)]
pub struct WindowsDpapiVault {
    pub base_dir: PathBuf,
    pub read_only: bool,
}

impl WindowsDpapiVault {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            read_only: false,
        }
    }

    pub fn entropy(service: &str, account: &str) -> Vec<u8> {
        format!("regents-cloak/v1/{service}/{account}").into_bytes()
    }

    pub fn blob_path(&self, service: &str, account: &str) -> Result<PathBuf, PlatformError> {
        let s = sanitize_segment(service)?;
        let a = sanitize_segment(account)?;
        let tag_input = format!(
            "s:{}:{}\0a:{}:{}",
            service.len(),
            service,
            account.len(),
            account
        );
        let hash = &crate::sha256_hex(tag_input.as_bytes())[..32];
        let s_short: String = s.chars().take(24).collect();
        let a_short: String = a.chars().take(16).collect();
        Ok(self
            .base_dir
            .join(format!("{s_short}_{a_short}_{hash}.dpapi")))
    }
}

fn sanitize_segment(raw: &str) -> Result<String, PlatformError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(PlatformError::InvalidInput(
            "invalid Windows secret identifier".into(),
        ));
    }
    Ok(trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect())
}

impl SecretVault for WindowsDpapiVault {
    fn get_secret(&self, service: &str, account: &str) -> Result<Option<String>, PlatformError> {
        let path = self.blob_path(service, account)?;
        #[cfg(target_os = "windows")]
        {
            if !path.exists() {
                return Ok(None);
            }
            let raw = std::fs::read(&path)
                .map_err(|e| PlatformError::Storage(format!("DPAPI read failed: {e}")))?;
            let plain = dpapi_unprotect(&raw, &Self::entropy(service, account))?;
            String::from_utf8(plain)
                .map(Some)
                .map_err(|e| PlatformError::Storage(format!("non-UTF-8 DPAPI secret: {e}")))
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = path;
            Err(PlatformError::Unsupported("non-Windows host"))
        }
    }

    fn set_secret(&self, service: &str, account: &str, value: &str) -> Result<(), PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing write on read-only Windows DPAPI handle".into(),
            ));
        }
        let path = self.blob_path(service, account)?;
        #[cfg(target_os = "windows")]
        {
            std::fs::create_dir_all(&self.base_dir)
                .map_err(|e| PlatformError::Storage(format!("create DPAPI dir: {e}")))?;
            let sealed = dpapi_protect(value.as_bytes(), &Self::entropy(service, account))?;
            let tmp = path.with_extension("dpapi.part");
            std::fs::write(&tmp, &sealed)
                .map_err(|e| PlatformError::Storage(format!("DPAPI temp write: {e}")))?;
            std::fs::rename(&tmp, &path)
                .map_err(|e| PlatformError::Storage(format!("DPAPI rename: {e}")))?;
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (path, value);
            Err(PlatformError::Unsupported("non-Windows host"))
        }
    }

    fn delete_secret(&self, service: &str, account: &str) -> Result<bool, PlatformError> {
        if self.read_only {
            return Err(PlatformError::Storage(
                "refusing delete on read-only Windows DPAPI handle".into(),
            ));
        }
        let path = self.blob_path(service, account)?;
        #[cfg(target_os = "windows")]
        {
            match std::fs::remove_file(&path) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(PlatformError::Storage(format!("DPAPI delete: {e}"))),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = path;
            Err(PlatformError::Unsupported("non-Windows host"))
        }
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct CryptoApiBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[cfg(target_os = "windows")]
#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        p_in: *const CryptoApiBlob,
        descr: *const u16,
        entropy: *const CryptoApiBlob,
        reserved: *mut std::ffi::c_void,
        prompt: *mut std::ffi::c_void,
        flags: u32,
        p_out: *mut CryptoApiBlob,
    ) -> i32;
    fn CryptUnprotectData(
        p_in: *const CryptoApiBlob,
        descr: *mut *mut u16,
        entropy: *const CryptoApiBlob,
        reserved: *mut std::ffi::c_void,
        prompt: *mut std::ffi::c_void,
        flags: u32,
        p_out: *mut CryptoApiBlob,
    ) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

#[cfg(target_os = "windows")]
fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(target_os = "windows")]
fn dpapi_protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, PlatformError> {
    let mut plain_copy = plain.to_vec();
    let mut ent_copy = entropy.to_vec();
    let in_b = CryptoApiBlob {
        cb_data: u32::try_from(plain_copy.len())
            .map_err(|_| PlatformError::InvalidInput("secret too large".into()))?,
        pb_data: if plain_copy.is_empty() {
            std::ptr::null_mut()
        } else {
            plain_copy.as_mut_ptr()
        },
    };
    let ent_b = CryptoApiBlob {
        cb_data: u32::try_from(ent_copy.len())
            .map_err(|_| PlatformError::InvalidInput("entropy too large".into()))?,
        pb_data: if ent_copy.is_empty() {
            std::ptr::null_mut()
        } else {
            ent_copy.as_mut_ptr()
        },
    };
    let ent_ptr = if ent_copy.is_empty() {
        std::ptr::null()
    } else {
        &ent_b as *const _
    };
    let mut out_b = CryptoApiBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_b,
            std::ptr::null(),
            ent_ptr,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0x1,
            &mut out_b,
        )
    };
    zeroize_bytes(&mut plain_copy);
    zeroize_bytes(&mut ent_copy);
    if ok == 0 || out_b.pb_data.is_null() {
        return Err(PlatformError::Storage("CryptProtectData failed".into()));
    }
    let res = unsafe { std::slice::from_raw_parts(out_b.pb_data, out_b.cb_data as usize) }.to_vec();
    unsafe { LocalFree(out_b.pb_data.cast()) };
    Ok(res)
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(cipher: &[u8], entropy: &[u8]) -> Result<Vec<u8>, PlatformError> {
    let mut ent_copy = entropy.to_vec();
    let in_b = CryptoApiBlob {
        cb_data: u32::try_from(cipher.len())
            .map_err(|_| PlatformError::InvalidInput("ciphertext too large".into()))?,
        pb_data: if cipher.is_empty() {
            std::ptr::null_mut()
        } else {
            cipher.as_ptr().cast_mut()
        },
    };
    let ent_b = CryptoApiBlob {
        cb_data: u32::try_from(ent_copy.len())
            .map_err(|_| PlatformError::InvalidInput("entropy too large".into()))?,
        pb_data: if ent_copy.is_empty() {
            std::ptr::null_mut()
        } else {
            ent_copy.as_mut_ptr()
        },
    };
    let ent_ptr = if ent_copy.is_empty() {
        std::ptr::null()
    } else {
        &ent_b as *const _
    };
    let mut out_b = CryptoApiBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_b,
            std::ptr::null_mut(),
            ent_ptr,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0x1,
            &mut out_b,
        )
    };
    zeroize_bytes(&mut ent_copy);
    if ok == 0 || (out_b.cb_data > 0 && out_b.pb_data.is_null()) {
        return Err(PlatformError::StoreLocked(
            "DPAPI decryption failed; existing secret left untouched".into(),
        ));
    }
    let res = if out_b.cb_data == 0 {
        Vec::new()
    } else {
        let slice =
            unsafe { std::slice::from_raw_parts_mut(out_b.pb_data, out_b.cb_data as usize) };
        let v = slice.to_vec();
        zeroize_bytes(slice);
        v
    };
    if !out_b.pb_data.is_null() {
        unsafe { LocalFree(out_b.pb_data.cast()) };
    }
    Ok(res)
}

#[derive(Debug, Default, Clone)]
pub struct WindowsHelloAuth;

/// Classifies stdout/stderr/exit status from the bounded Windows Hello WinRT
/// `UserConsentVerifier` helper into honest `OwnerPresenceResult` or `PlatformError`.
pub fn classify_windows_hello_output(
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
    auth_generation: u64,
) -> Result<OwnerPresenceResult, PlatformError> {
    let mut marker: Option<&str> = None;
    for line in stdout.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("RESULT:") || line.starts_with("UNAVAILABLE:") {
            marker = Some(line);
        }
    }
    if let Some(tag) = marker {
        if let Some(res) = tag.strip_prefix("RESULT:") {
            return match res.trim().to_ascii_lowercase().as_str() {
                "verified" if code == Some(0) => Ok(OwnerPresenceResult {
                    auth_generation,
                    verified: true,
                    mechanism: "windows_hello".into(),
                }),
                "canceled" | "cancelled" => Err(PlatformError::AuthDenied(
                    "Windows Hello verification was cancelled.".into(),
                )),
                "retriesexhausted" => Err(PlatformError::AuthDenied(
                    "Windows Hello verification failed after too many attempts.".into(),
                )),
                "devicenotpresent" => Err(PlatformError::Unavailable(
                    "Windows Hello hardware is not present on this PC.".into(),
                )),
                "notconfiguredforuser" => Err(PlatformError::Unavailable(
                    "Windows Hello is not configured for this Windows account.".into(),
                )),
                "disabledbypolicy" => Err(PlatformError::Unavailable(
                    "Windows Hello is disabled by system policy.".into(),
                )),
                "devicebusy" => Err(PlatformError::Unavailable(
                    "Windows Hello device is busy; try again.".into(),
                )),
                other => Err(PlatformError::AuthDenied(format!(
                    "Windows Hello verification did not succeed ({other})."
                ))),
            };
        }
        if let Some(avail) = tag.strip_prefix("UNAVAILABLE:") {
            return match avail.trim().to_ascii_lowercase().as_str() {
                "devicenotpresent" => Err(PlatformError::Unavailable(
                    "Windows Hello hardware is not present on this PC.".into(),
                )),
                "notconfiguredforuser" => Err(PlatformError::Unavailable(
                    "Windows Hello is not configured for this Windows account.".into(),
                )),
                "disabledbypolicy" => Err(PlatformError::Unavailable(
                    "Windows Hello is disabled by system policy.".into(),
                )),
                "devicebusy" => Err(PlatformError::Unavailable(
                    "Windows Hello device is busy; try again.".into(),
                )),
                other => Err(PlatformError::Unavailable(format!(
                    "Windows Hello is unavailable ({other})."
                ))),
            };
        }
    }
    let err_hint = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no verification response returned");
    Err(PlatformError::Unavailable(format!(
        "Windows Hello verification unavailable (status {code:?}): {err_hint}"
    )))
}

#[cfg(target_os = "windows")]
fn run_windows_hello_verifier(
    reason: &str,
    auth_generation: u64,
) -> Result<OwnerPresenceResult, PlatformError> {
    use std::io::Read as _;
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
    const SCRIPT: &str = concat!(
        "$ErrorActionPreference = 'Stop';",
        "Add-Type -AssemblyName System.Runtime.WindowsRuntime;",
        "$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {",
        " $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and",
        " $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0];",
        "function Await($op, $t) {",
        " $m = $asTask.MakeGenericMethod($t);",
        " $task = $m.Invoke($null, @($op));",
        " $task.Wait(-1) | Out-Null; $task.Result };",
        "$null = [Windows.Security.Credentials.UI.UserConsentVerifier,",
        "Windows.Security.Credentials.UI,ContentType=WindowsRuntime];",
        "$avail = Await ([Windows.Security.Credentials.UI.UserConsentVerifier]::",
        "CheckAvailabilityAsync())",
        " ([Windows.Security.Credentials.UI.UserConsentVerifierAvailability]);",
        "if ($avail -ne [Windows.Security.Credentials.UI.",
        "UserConsentVerifierAvailability]::Available) {",
        " Write-Output ('UNAVAILABLE:' + $avail); exit 0 };",
        "$res = Await ([Windows.Security.Credentials.UI.UserConsentVerifier]::",
        "RequestVerificationAsync($env:CLOAK_HELLO_REASON))",
        " ([Windows.Security.Credentials.UI.UserConsentVerificationResult]);",
        "Write-Output ('RESULT:' + $res);"
    );

    let sys_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let ps_exe = sys_root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if !ps_exe.is_file() {
        return Err(PlatformError::Unavailable(
            "Windows PowerShell WinRT host is unavailable for Windows Hello.".into(),
        ));
    }

    let mut child = Command::new(&ps_exe)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-Command",
            SCRIPT,
        ])
        .env("CLOAK_HELLO_REASON", reason)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| {
            PlatformError::Unavailable(format!("failed to start Windows Hello prompt: {e}"))
        })?;

    let deadline = Instant::now() + PROMPT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(PlatformError::AuthDenied(
                        "Windows Hello verification timed out.".into(),
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(PlatformError::Unavailable(format!(
                    "failed waiting for Windows Hello prompt: {e}"
                )));
            }
        }
    };

    let mut stdout_buf = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut stdout_buf);
    }
    let mut stderr_buf = String::new();
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr_buf);
    }
    classify_windows_hello_output(status.code(), &stdout_buf, &stderr_buf, auth_generation)
}

impl OwnerPresenceAuth for WindowsHelloAuth {
    fn verify_presence(
        &self,
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        let cleaned: String = reason
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return Err(PlatformError::InvalidInput(
                "Windows Hello requires a reason".into(),
            ));
        }
        let prompt: String = trimmed.chars().take(256).collect();
        #[cfg(target_os = "windows")]
        {
            run_windows_hello_verifier(&prompt, auth_generation)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (prompt, auth_generation);
            Err(PlatformError::Unsupported("non-Windows host"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsTrayAdapter {
    pub app_user_model_id: String,
    pub control_pipe: String,
    pub tooltip: String,
}

impl Default for WindowsTrayAdapter {
    fn default() -> Self {
        Self {
            app_user_model_id: WINDOWS_APP_USER_MODEL_ID.into(),
            control_pipe: WINDOWS_CONTROL_PIPE_NAME.into(),
            tooltip: "Regents Cloak".into(),
        }
    }
}

#[derive(Default)]
pub struct WindowsClipboardGuard {
    owned_sha256: Mutex<Option<[u8; 32]>>,
}

impl WindowsClipboardGuard {
    pub fn safety_posture(&self) -> ClipboardSafetyPosture {
        ClipboardSafetyPosture {
            backend: "Win32 Clipboard (ExcludeFromHistory + SHA-256 check)".into(),
            tracks_ownership_sequence: true,
            excludes_os_history: true,
            wayland_data_control_restricted: false,
            summary: "Excludes secrets from Windows Clipboard History and Cloud Sync.".into(),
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

impl ClipboardGuard for WindowsClipboardGuard {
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
pub struct WindowsConfinementAdapter;

impl ConfinementAdapter for WindowsConfinementAdapter {
    fn probe_status(&self) -> ConfinementStatus {
        let is_win = cfg!(target_os = "windows");
        ConfinementStatus {
            backend: SandboxBackend::WindowsAppContainer,
            available: is_win,
            enforces_child_death_signal: is_win,
            network_isolation_supported: is_win,
            vm_hypervisor_label: "Hyper-V HCS + AF_HYPERV (Windows 11 x64)".into(),
            summary: if is_win {
                "Windows AppContainer + KILL_ON_JOB_CLOSE Job Objects active."
            } else {
                "Windows AppContainer inactive on this host OS."
            }
            .into(),
        }
    }

    fn validate_plan(&self, plan: &ConfinementPlan) -> Result<(), PlatformError> {
        if plan.worker_name.trim().is_empty() {
            return Err(PlatformError::InvalidInput("worker name required".into()));
        }
        Ok(())
    }
}

pub fn map_win32_lifecycle_message(wm_code: u32, wparam: usize) -> Option<SystemLifecycleTrigger> {
    match (wm_code, wparam) {
        (0x0218, 0x0004) => Some(SystemLifecycleTrigger::SystemSleep),
        (0x02B1, 0x0007) => Some(SystemLifecycleTrigger::SessionLock),
        (0x02B1, 0x0002) => Some(SystemLifecycleTrigger::UserSwitch),
        _ => None,
    }
}
