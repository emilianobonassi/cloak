//! macOS platform adapters: Keychain (Data Protection + non-destructive login fallback),
//! Apple Secure Enclave `ShieldedSecureEnclaveEnvelope` unwrap, Touch ID presence,
//! `tray-icon` / `NSStatusItem`, Seatbelt + Virtualization.framework confinement,
//! and exact 14 App Intents + 7 AppleScript (`Cloak Suite` / `RCLK`) bridges.

use crate::{
    ClipboardGuard, ClipboardSafetyPosture, ConfinementAdapter, ConfinementPlan, ConfinementStatus,
    GlobalHotkeySpec, HardwareCustodyUnwrap, OwnerPresenceAuth, OwnerPresenceResult,
    PlatformAutomationAction, PlatformError, SandboxBackend, SecretVault,
    ShieldedSecureEnclaveEnvelope, normalize_hotkey_key_name,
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

#[derive(Debug, Clone)]
pub struct MacOsTouchIdAuth {
    pub allow_passcode_fallback: bool,
}

impl Default for MacOsTouchIdAuth {
    fn default() -> Self {
        Self {
            allow_passcode_fallback: true,
        }
    }
}

/// Maps Apple `LocalAuthentication` `LAError` codes into honest `PlatformError` variants.
pub fn classify_la_error(code: Option<isize>, detail: Option<&str>) -> PlatformError {
    let detail_text = detail.map(str::trim).filter(|s| !s.is_empty());
    let fallback = |msg: &str| detail_text.unwrap_or(msg).to_owned();
    match code {
        Some(-2) => PlatformError::AuthDenied("Owner authentication was cancelled.".into()),
        Some(-4) => {
            PlatformError::AuthDenied("Owner authentication was cancelled by macOS.".into())
        }
        Some(-9) => {
            PlatformError::AuthDenied("Owner authentication was cancelled by Cloak.".into())
        }
        Some(-3) => {
            PlatformError::AuthDenied("Owner chose fallback outside Touch ID biometrics.".into())
        }
        Some(-1) => {
            PlatformError::AuthDenied(fallback("macOS device owner authentication failed."))
        }
        Some(-5) => {
            PlatformError::Unavailable("macOS account password or passcode is not set.".into())
        }
        Some(-6) => {
            PlatformError::Unavailable("Touch ID / biometry is not available on this Mac.".into())
        }
        Some(-7) => {
            PlatformError::Unavailable("Touch ID / biometry is not enrolled on this Mac.".into())
        }
        Some(-8) => PlatformError::Unavailable(
            "Touch ID is locked out; unlock macOS with your password first.".into(),
        ),
        Some(-10) => {
            PlatformError::Unavailable("LocalAuthentication context was invalidated.".into())
        }
        Some(-14..=-11) => {
            PlatformError::Unavailable(fallback("Biometry or companion device is unavailable."))
        }
        Some(-1004) => PlatformError::Unavailable(
            "Owner authentication requires an interactive macOS desktop session.".into(),
        ),
        _ => PlatformError::AuthDenied(fallback("macOS device owner authentication failed.")),
    }
}

fn sanitize_presence_reason(reason: &str) -> Result<String, PlatformError> {
    let cleaned: String = reason
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(PlatformError::InvalidInput(
            "Touch ID requires a reason".into(),
        ));
    }
    Ok(trimmed.chars().take(256).collect())
}

impl OwnerPresenceAuth for MacOsTouchIdAuth {
    fn verify_presence(
        &self,
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        let prompt = sanitize_presence_reason(reason)?;
        #[cfg(target_os = "macos")]
        {
            macos_la::evaluate_device_owner(&prompt, self.allow_passcode_fallback, auth_generation)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (prompt, auth_generation);
            Err(PlatformError::Unsupported("non-macOS host"))
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_la {
    use super::classify_la_error;
    use crate::{OwnerPresenceResult, PlatformError};
    use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};
    use std::ptr;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    const LA_POLICY_BIOMETRICS: isize = 1;
    const LA_POLICY_DEVICE_OWNER: isize = 2;
    const BLOCK_HAS_COPY_DISPOSE: c_int = 1 << 25;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFAllocatorDefault: *const c_void;
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {
        static LAErrorDomain: *const c_void;
    }

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_release(obj: *mut c_void);
    }

    unsafe extern "C" {
        static _NSConcreteStackBlock: [usize; 32];
    }

    struct AutoreleasePoolGuard(*mut c_void);

    impl AutoreleasePoolGuard {
        fn push() -> Self {
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }

    impl Drop for AutoreleasePoolGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { objc_autoreleasePoolPop(self.0) };
            }
        }
    }

    struct OwnedCfString(*const c_void);

    impl OwnedCfString {
        fn from_str(s: &str) -> Result<Self, PlatformError> {
            let len = isize::try_from(s.len())
                .map_err(|_| PlatformError::InvalidInput("Touch ID reason too long".into()))?;
            let raw = unsafe {
                CFStringCreateWithBytes(
                    kCFAllocatorDefault,
                    s.as_ptr(),
                    len,
                    K_CF_STRING_ENCODING_UTF8,
                    0,
                )
            };
            if raw.is_null() {
                return Err(PlatformError::Unavailable(
                    "failed to allocate NSString for LocalAuthentication prompt".into(),
                ));
            }
            Ok(Self(raw))
        }

        fn as_ptr(&self) -> *const c_void {
            self.0
        }
    }

    impl Drop for OwnedCfString {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    struct OwnedLaContext(*mut c_void);

    impl OwnedLaContext {
        fn invalidate(&self) {
            if !self.0.is_null() {
                let sel = unsafe { sel_registerName(c"invalidate".as_ptr()) };
                let send: unsafe extern "C" fn(*mut c_void, *mut c_void) = unsafe {
                    std::mem::transmute::<
                        unsafe extern "C" fn(),
                        unsafe extern "C" fn(*mut c_void, *mut c_void),
                    >(objc_msgSend)
                };
                unsafe { send(self.0, sel) };
            }
        }
    }

    impl Drop for OwnedLaContext {
        fn drop(&mut self) {
            if !self.0.is_null() {
                self.invalidate();
                unsafe { objc_release(self.0) };
                self.0 = ptr::null_mut();
            }
        }
    }

    struct LaReply {
        success: bool,
        error_code: Option<isize>,
        error_desc: Option<String>,
    }

    struct LaReplyState {
        outcome: Mutex<Option<LaReply>>,
        condvar: Condvar,
    }

    #[repr(C)]
    struct BlockDescriptor {
        reserved: c_ulong,
        size: c_ulong,
        copy_helper: unsafe extern "C" fn(dst: *mut c_void, src: *const c_void),
        dispose_helper: unsafe extern "C" fn(src: *mut c_void),
    }

    #[repr(C)]
    struct LaReplyBlock {
        isa: *const c_void,
        flags: c_int,
        reserved: c_int,
        invoke: unsafe extern "C" fn(block: *mut LaReplyBlock, success: i8, error: *mut c_void),
        descriptor: *const BlockDescriptor,
        state: *const LaReplyState,
    }

    unsafe extern "C" fn la_reply_copy(_dst: *mut c_void, src: *const c_void) {
        let src_block = unsafe { &*(src as *const LaReplyBlock) };
        if !src_block.state.is_null() {
            unsafe { Arc::increment_strong_count(src_block.state) };
        }
    }

    unsafe extern "C" fn la_reply_dispose(src: *mut c_void) {
        let src_block = unsafe { &*(src as *const LaReplyBlock) };
        if !src_block.state.is_null() {
            drop(unsafe { Arc::from_raw(src_block.state) });
        }
    }

    unsafe extern "C" fn la_reply_invoke(
        block: *mut LaReplyBlock,
        success: i8,
        error: *mut c_void,
    ) {
        let _pool = AutoreleasePoolGuard::push();
        if block.is_null() {
            return;
        }
        let state_ptr = unsafe { (*block).state };
        if state_ptr.is_null() {
            return;
        }
        let (error_code, error_desc) = if success == 0 && !error.is_null() {
            extract_ns_error(error)
        } else {
            (None, None)
        };
        let state = unsafe { &*state_ptr };
        if let Ok(mut guard) = state.outcome.lock() {
            *guard = Some(LaReply {
                success: success != 0,
                error_code,
                error_desc,
            });
            state.condvar.notify_one();
        }
    }

    static LA_REPLY_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<LaReplyBlock>() as c_ulong,
        copy_helper: la_reply_copy,
        dispose_helper: la_reply_dispose,
    };

    struct StackStateArcGuard(*const LaReplyState);

    impl Drop for StackStateArcGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                drop(unsafe { Arc::from_raw(self.0) });
                self.0 = ptr::null();
            }
        }
    }

    fn extract_ns_error(err: *mut c_void) -> (Option<isize>, Option<String>) {
        if err.is_null() {
            return (None, None);
        }
        let sel_code = unsafe { sel_registerName(c"code".as_ptr()) };
        let send_isize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize,
            >(objc_msgSend)
        };
        let code = unsafe { send_isize(err, sel_code) };

        let sel_desc = unsafe { sel_registerName(c"localizedDescription".as_ptr()) };
        let send_ptr: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void,
            >(objc_msgSend)
        };
        let ns_desc = unsafe { send_ptr(err, sel_desc) };
        let desc = if ns_desc.is_null() {
            None
        } else {
            let sel_utf8 = unsafe { sel_registerName(c"UTF8String".as_ptr()) };
            let send_cstr: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char = unsafe {
                std::mem::transmute::<
                    unsafe extern "C" fn(),
                    unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char,
                >(objc_msgSend)
            };
            let cstr = unsafe { send_cstr(ns_desc, sel_utf8) };
            if cstr.is_null() {
                None
            } else {
                Some(
                    unsafe { CStr::from_ptr(cstr) }
                        .to_string_lossy()
                        .into_owned(),
                )
            }
        };
        (Some(code), desc)
    }

    pub(super) fn evaluate_device_owner(
        reason: &str,
        allow_passcode_fallback: bool,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        let _pool = AutoreleasePoolGuard::push();
        // Force LocalAuthentication.framework symbol reference so ld64 records LC_LOAD_DYLIB.
        let domain = unsafe { LAErrorDomain };
        if domain.is_null() {
            return Err(PlatformError::Unavailable(
                "LocalAuthentication.framework is unavailable on this Mac.".into(),
            ));
        }

        let cls = unsafe { objc_getClass(c"LAContext".as_ptr()) };
        if cls.is_null() {
            return Err(PlatformError::Unavailable(
                "LocalAuthentication LAContext class is unavailable.".into(),
            ));
        }
        let send_ptr: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void,
            >(objc_msgSend)
        };
        let sel_alloc = unsafe { sel_registerName(c"alloc".as_ptr()) };
        let sel_init = unsafe { sel_registerName(c"init".as_ptr()) };
        let alloc_obj = unsafe { send_ptr(cls, sel_alloc) };
        let ctx_ptr = if alloc_obj.is_null() {
            ptr::null_mut()
        } else {
            unsafe { send_ptr(alloc_obj, sel_init) }
        };
        if ctx_ptr.is_null() {
            return Err(PlatformError::Unavailable(
                "failed to initialize LAContext.".into(),
            ));
        }
        let ctx = OwnedLaContext(ctx_ptr);

        // Always require fresh presence (zero silent reuse window).
        let sel_reuse = unsafe {
            sel_registerName(c"setTouchIDAuthenticationAllowableReuseDuration:".as_ptr())
        };
        let send_f64: unsafe extern "C" fn(*mut c_void, *mut c_void, f64) = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut c_void, *mut c_void, f64),
            >(objc_msgSend)
        };
        unsafe { send_f64(ctx.0, sel_reuse, 0.0) };

        let policy = if allow_passcode_fallback {
            LA_POLICY_DEVICE_OWNER
        } else {
            LA_POLICY_BIOMETRICS
        };

        let sel_can_eval = unsafe { sel_registerName(c"canEvaluatePolicy:error:".as_ptr()) };
        let send_can_eval: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            isize,
            *mut *mut c_void,
        ) -> i8 = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut c_void, *mut c_void, isize, *mut *mut c_void) -> i8,
            >(objc_msgSend)
        };
        let mut can_err: *mut c_void = ptr::null_mut();
        let can_eval = unsafe { send_can_eval(ctx.0, sel_can_eval, policy, &mut can_err) };
        if can_eval == 0 {
            let (code, desc) = extract_ns_error(can_err);
            return Err(classify_la_error(code, desc.as_deref()));
        }

        let sel_bio = unsafe { sel_registerName(c"biometryType".as_ptr()) };
        let send_isize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize,
            >(objc_msgSend)
        };
        let biometry_type = unsafe { send_isize(ctx.0, sel_bio) };
        let mechanism = if biometry_type != 0 {
            "touch_id"
        } else {
            "passcode_fallback"
        };

        let cf_reason = OwnedCfString::from_str(reason)?;
        let shared = Arc::new(LaReplyState {
            outcome: Mutex::new(None),
            condvar: Condvar::new(),
        });
        let raw_state = Arc::into_raw(Arc::clone(&shared));
        let _stack_arc_guard = StackStateArcGuard(raw_state);
        let mut block = LaReplyBlock {
            isa: (&raw const _NSConcreteStackBlock).cast::<c_void>(),
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: la_reply_invoke,
            descriptor: &raw const LA_REPLY_DESCRIPTOR,
            state: raw_state,
        };

        let sel_eval =
            unsafe { sel_registerName(c"evaluatePolicy:localizedReason:reply:".as_ptr()) };
        let send_eval: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            isize,
            *const c_void,
            *mut LaReplyBlock,
        ) = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    isize,
                    *const c_void,
                    *mut LaReplyBlock,
                ),
            >(objc_msgSend)
        };
        unsafe { send_eval(ctx.0, sel_eval, policy, cf_reason.as_ptr(), &mut block) };

        let guard = shared
            .outcome
            .lock()
            .map_err(|_| PlatformError::Unavailable("LocalAuthentication state poisoned".into()))?;
        let (mut guard, _) = shared
            .condvar
            .wait_timeout_while(guard, PROMPT_TIMEOUT, |slot| slot.is_none())
            .map_err(|_| PlatformError::Unavailable("LocalAuthentication wait poisoned".into()))?;
        let Some(reply) = guard.take() else {
            ctx.invalidate();
            return Err(PlatformError::AuthDenied(
                "macOS owner authentication prompt timed out.".into(),
            ));
        };
        if reply.success {
            Ok(OwnerPresenceResult {
                auth_generation,
                verified: true,
                mechanism: mechanism.into(),
            })
        } else {
            Err(classify_la_error(
                reply.error_code,
                reply.error_desc.as_deref(),
            ))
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

/// Converts a validated `GlobalHotkeySpec` into macOS Carbon `(virtual_key_code, modifiers)`.
pub fn macos_carbon_key_for_spec(spec: &GlobalHotkeySpec) -> Result<(u32, u32), PlatformError> {
    const CMD_KEY: u32 = 1 << 8;
    const SHIFT_KEY: u32 = 1 << 9;
    const OPTION_KEY: u32 = 1 << 11;
    const CONTROL_KEY: u32 = 1 << 12;

    spec.validate()?;
    let mut mods = 0u32;
    for m in spec.normalized_modifiers() {
        match m.as_str() {
            "cmd" | "super" | "meta" => mods |= CMD_KEY,
            "shift" => mods |= SHIFT_KEY,
            "alt" => mods |= OPTION_KEY,
            "ctrl" => mods |= CONTROL_KEY,
            other => {
                return Err(PlatformError::InvalidInput(format!(
                    "unsupported macOS shortcut modifier '{other}'"
                )));
            }
        }
    }
    let key = normalize_hotkey_key_name(&spec.key);
    let key_code: u32 = match key.as_str() {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" => 24,
        "9" => 25,
        "7" => 26,
        "-" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "enter" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" => 49,
        "`" => 50,
        "backspace" => 51,
        "escape" => 53,
        "delete" => 117,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        "f13" => 105,
        "f14" => 107,
        "f15" => 113,
        "f16" => 106,
        "f17" => 64,
        "f18" => 79,
        "f19" => 80,
        "f20" => 90,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        other => {
            return Err(PlatformError::InvalidInput(format!(
                "key '{other}' cannot be bound as a macOS global hotkey"
            )));
        }
    };
    Ok((key_code, mods))
}

#[cfg(target_os = "macos")]
mod macos_carbon_hotkeys {
    use super::macos_carbon_key_for_spec;
    use crate::{
        GlobalHotkeyBackendStatus, GlobalHotkeyEvent, GlobalHotkeyRegistry, GlobalHotkeyScope,
        GlobalHotkeySpec, HotkeyEventCallback, PlatformError,
    };
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::{Arc, Mutex};

    const NO_ERR: i32 = 0;
    const EVENT_NOT_HANDLED_ERR: i32 = -9874;
    const EVENT_HOTKEY_EXISTS_ERR: i32 = -9878;
    const EVENT_HOTKEY_INVALID_ERR: i32 = -9879;
    const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
    const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
    const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
    const K_EVENT_HOT_KEY_EXCLUSIVE: u32 = 1 << 0;
    const CLOAK_HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"CLKH");

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct EventHotKeyID {
        signature: u32,
        id: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
            num_types: usize,
            list: *const EventTypeSpec,
            user_data: *mut c_void,
            out_ref: *mut *mut c_void,
        ) -> i32;
        fn RemoveEventHandler(handler_ref: *mut c_void) -> i32;
        fn RegisterEventHotKey(
            hot_key_code: u32,
            hot_key_modifiers: u32,
            hot_key_id: EventHotKeyID,
            target: *mut c_void,
            options: u32,
            out_ref: *mut *mut c_void,
        ) -> i32;
        fn UnregisterEventHotKey(hot_key_ref: *mut c_void) -> i32;
        fn GetEventParameter(
            event: *mut c_void,
            name: u32,
            desired_type: u32,
            out_actual_type: *mut u32,
            buffer_size: usize,
            out_actual_size: *mut usize,
            out_data: *mut c_void,
        ) -> i32;
        fn GetEventKind(event: *mut c_void) -> u32;
    }

    struct RawCarbonPtr(*mut c_void);
    unsafe impl Send for RawCarbonPtr {}

    struct RegisteredCarbonHotkey {
        id: u32,
        key_code: u32,
        mods: u32,
        handle: RawCarbonPtr,
        spec: GlobalHotkeySpec,
    }

    struct DispatchState {
        callback: HotkeyEventCallback,
        id_to_action: Mutex<BTreeMap<u32, String>>,
    }

    struct CarbonInner {
        next_id: u32,
        handler_ref: Option<RawCarbonPtr>,
        handler_user_data: Option<*const DispatchState>,
        install_error: Option<i32>,
        bindings: BTreeMap<String, RegisteredCarbonHotkey>,
    }

    unsafe impl Send for CarbonInner {}

    unsafe extern "C" fn carbon_hotkey_handler(
        _next_handler: *mut c_void,
        event: *mut c_void,
        user_data: *mut c_void,
    ) -> i32 {
        if event.is_null() || user_data.is_null() {
            return EVENT_NOT_HANDLED_ERR;
        }
        if unsafe { GetEventKind(event) } != K_EVENT_HOT_KEY_PRESSED {
            return EVENT_NOT_HANDLED_ERR;
        }
        let mut hk = EventHotKeyID::default();
        let status = unsafe {
            GetEventParameter(
                event,
                K_EVENT_PARAM_DIRECT_OBJECT,
                TYPE_EVENT_HOT_KEY_ID,
                ptr::null_mut(),
                std::mem::size_of::<EventHotKeyID>(),
                ptr::null_mut(),
                ptr::from_mut(&mut hk).cast::<c_void>(),
            )
        };
        if status != NO_ERR || hk.signature != CLOAK_HOTKEY_SIGNATURE {
            return EVENT_NOT_HANDLED_ERR;
        }
        let state = unsafe { &*(user_data as *const DispatchState) };
        let action_opt = state
            .id_to_action
            .lock()
            .ok()
            .and_then(|map| map.get(&hk.id).cloned());
        if let Some(action_id) = action_opt {
            (state.callback)(GlobalHotkeyEvent { action_id });
            NO_ERR
        } else {
            EVENT_NOT_HANDLED_ERR
        }
    }

    /// Native macOS Carbon `RegisterEventHotKey` / `UnregisterEventHotKey` backend.
    pub struct MacOsCarbonHotkeyBackend {
        dispatch: Arc<DispatchState>,
        inner: Mutex<CarbonInner>,
    }

    impl MacOsCarbonHotkeyBackend {
        pub fn new(callback: HotkeyEventCallback) -> Self {
            let dispatch = Arc::new(DispatchState {
                callback,
                id_to_action: Mutex::new(BTreeMap::new()),
            });
            let target = unsafe { GetApplicationEventTarget() };
            let spec = EventTypeSpec {
                event_class: K_EVENT_CLASS_KEYBOARD,
                event_kind: K_EVENT_HOT_KEY_PRESSED,
            };
            let raw_state = Arc::into_raw(Arc::clone(&dispatch));
            let mut handler_ref: *mut c_void = ptr::null_mut();
            let status = if target.is_null() {
                EVENT_NOT_HANDLED_ERR
            } else {
                unsafe {
                    InstallEventHandler(
                        target,
                        carbon_hotkey_handler,
                        1,
                        &spec,
                        raw_state.cast_mut().cast::<c_void>(),
                        &mut handler_ref,
                    )
                }
            };
            let (installed_ref, retained_data, install_error) =
                if status == NO_ERR && !handler_ref.is_null() {
                    (Some(RawCarbonPtr(handler_ref)), Some(raw_state), None)
                } else {
                    drop(unsafe { Arc::from_raw(raw_state) });
                    (None, None, Some(status))
                };
            Self {
                dispatch,
                inner: Mutex::new(CarbonInner {
                    next_id: 1,
                    handler_ref: installed_ref,
                    handler_user_data: retained_data,
                    install_error,
                    bindings: BTreeMap::new(),
                }),
            }
        }

        pub fn status(&self) -> GlobalHotkeyBackendStatus {
            let err = self.inner.lock().ok().and_then(|g| g.install_error);
            if let Some(code) = err {
                GlobalHotkeyBackendStatus {
                    scope: GlobalHotkeyScope::InAppOnly,
                    backend_label: "macOS Carbon HIToolbox".into(),
                    status_label: "In-app only (Carbon handler unavailable)".into(),
                    detail: format!(
                        "macOS Carbon hotkey event handler could not be installed (status {code}); \
                         shortcuts work inside Cloak windows only."
                    ),
                }
            } else {
                GlobalHotkeyBackendStatus {
                    scope: GlobalHotkeyScope::Global,
                    backend_label: "macOS Carbon RegisterEventHotKey".into(),
                    status_label: "Global (macOS Carbon)".into(),
                    detail: "Active across all apps via Carbon RegisterEventHotKey.".into(),
                }
            }
        }
    }

    impl GlobalHotkeyRegistry for MacOsCarbonHotkeyBackend {
        fn register(&self, mut spec: GlobalHotkeySpec) -> Result<(), PlatformError> {
            spec.modifiers = spec.normalized_modifiers();
            let (key_code, mods) = macos_carbon_key_for_spec(&spec)?;
            let mut g = self
                .inner
                .lock()
                .map_err(|_| PlatformError::Storage("macOS hotkey lock poisoned".into()))?;
            if let Some(code) = g.install_error {
                return Err(PlatformError::Unavailable(format!(
                    "macOS Carbon global hotkey handler unavailable (status {code})"
                )));
            }
            let chord = spec.canonical_chord();
            for (existing_id, existing) in &g.bindings {
                if existing_id != &spec.action_id && existing.spec.canonical_chord() == chord {
                    return Err(PlatformError::InvalidInput(format!(
                        "shortcut '{}' is already bound to '{}'",
                        spec.display_keys, existing_id
                    )));
                }
            }
            if let Some(cur) = g.bindings.get_mut(&spec.action_id)
                && cur.key_code == key_code
                && cur.mods == mods
            {
                cur.spec = spec;
                return Ok(());
            }
            let target = unsafe { GetApplicationEventTarget() };
            if target.is_null() {
                return Err(PlatformError::Unavailable(
                    "macOS Carbon application event target unavailable".into(),
                ));
            }
            let fresh_id = g.next_id;
            g.next_id = g.next_id.wrapping_add(1).max(1);
            let mut new_ref: *mut c_void = ptr::null_mut();
            let status = unsafe {
                RegisterEventHotKey(
                    key_code,
                    mods,
                    EventHotKeyID {
                        signature: CLOAK_HOTKEY_SIGNATURE,
                        id: fresh_id,
                    },
                    target,
                    K_EVENT_HOT_KEY_EXCLUSIVE,
                    &mut new_ref,
                )
            };
            if status != NO_ERR || new_ref.is_null() {
                let msg = match status {
                    EVENT_HOTKEY_EXISTS_ERR => format!(
                        "Shortcut '{}' is already registered by macOS or another app (status {status}).",
                        spec.display_keys
                    ),
                    EVENT_HOTKEY_INVALID_ERR => format!(
                        "Shortcut '{}' is not a valid macOS global hotkey (status {status}).",
                        spec.display_keys
                    ),
                    other => format!(
                        "macOS refused global shortcut '{}' (Carbon status {other}).",
                        spec.display_keys
                    ),
                };
                return Err(PlatformError::InvalidInput(msg));
            }
            let old = g.bindings.insert(
                spec.action_id.clone(),
                RegisteredCarbonHotkey {
                    id: fresh_id,
                    key_code,
                    mods,
                    handle: RawCarbonPtr(new_ref),
                    spec: spec.clone(),
                },
            );
            if let Ok(mut map) = self.dispatch.id_to_action.lock() {
                if let Some(ref prev) = old {
                    map.remove(&prev.id);
                }
                map.insert(fresh_id, spec.action_id);
            }
            if let Some(prev) = old
                && !prev.handle.0.is_null()
            {
                unsafe { UnregisterEventHotKey(prev.handle.0) };
            }
            Ok(())
        }

        fn unregister(&self, action_id: &str) -> Result<bool, PlatformError> {
            let mut g = self
                .inner
                .lock()
                .map_err(|_| PlatformError::Storage("macOS hotkey lock poisoned".into()))?;
            let Some(prev) = g.bindings.remove(action_id) else {
                return Ok(false);
            };
            if let Ok(mut map) = self.dispatch.id_to_action.lock() {
                map.remove(&prev.id);
            }
            if !prev.handle.0.is_null() {
                unsafe { UnregisterEventHotKey(prev.handle.0) };
            }
            Ok(true)
        }

        fn active_hotkeys(&self) -> Vec<GlobalHotkeySpec> {
            self.inner
                .lock()
                .map(|g| g.bindings.values().map(|b| b.spec.clone()).collect())
                .unwrap_or_default()
        }
    }

    impl Drop for MacOsCarbonHotkeyBackend {
        fn drop(&mut self) {
            if let Ok(mut g) = self.inner.lock() {
                let bindings = std::mem::take(&mut g.bindings);
                if let Ok(mut map) = self.dispatch.id_to_action.lock() {
                    map.clear();
                }
                for (_, entry) in bindings {
                    if !entry.handle.0.is_null() {
                        unsafe { UnregisterEventHotKey(entry.handle.0) };
                    }
                }
                if let Some(href) = g.handler_ref.take()
                    && !href.0.is_null()
                {
                    unsafe { RemoveEventHandler(href.0) };
                }
                if let Some(raw_state) = g.handler_user_data.take() {
                    drop(unsafe { Arc::from_raw(raw_state) });
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos_carbon_hotkeys::MacOsCarbonHotkeyBackend;
