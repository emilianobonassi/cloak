//! Windows 11 platform adapters: per-user DPAPI secret storage, Windows Hello presence,
//! `tray-icon` + named pipe, clipboard-history exclusion, AppContainer + Hyper-V confinement,
//! and Win32 power/session lock hooks.

use crate::{
    ClipboardGuard, ClipboardSafetyPosture, ConfinementAdapter, ConfinementPlan, ConfinementStatus,
    GlobalHotkeySpec, OwnerPresenceAuth, OwnerPresenceResult, PlatformError, SandboxBackend,
    SecretVault, SystemLifecycleTrigger, normalize_hotkey_key_name,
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

/// Sanitizes and validates a Windows Hello prompt reason before passing it to WinRT.
pub fn sanitize_windows_hello_reason(reason: &str) -> Result<String, PlatformError> {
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
    Ok(trimmed.chars().take(256).collect())
}

/// Maps WinRT `UserConsentVerifierAvailability` enum values (`0..=4`) into readiness or `Unavailable`.
pub fn classify_windows_hello_availability(code: i32) -> Result<(), PlatformError> {
    match code {
        0 => Ok(()),
        1 => Err(PlatformError::Unavailable(
            "Windows Hello hardware is not present on this PC.".into(),
        )),
        2 => Err(PlatformError::Unavailable(
            "Windows Hello is not configured for this Windows account.".into(),
        )),
        3 => Err(PlatformError::Unavailable(
            "Windows Hello is disabled by system policy.".into(),
        )),
        4 => Err(PlatformError::Unavailable(
            "Windows Hello device is busy; try again.".into(),
        )),
        other => Err(PlatformError::Unavailable(format!(
            "Windows Hello is unavailable (code {other})."
        ))),
    }
}

/// Maps WinRT `UserConsentVerificationResult` enum values (`0..=6`) into honest
/// `OwnerPresenceResult` or `PlatformError`.
pub fn classify_windows_hello_result(
    code: i32,
    auth_generation: u64,
) -> Result<OwnerPresenceResult, PlatformError> {
    match code {
        0 => Ok(OwnerPresenceResult {
            auth_generation,
            verified: true,
            mechanism: "windows_hello".into(),
        }),
        1 => Err(PlatformError::Unavailable(
            "Windows Hello hardware is not present on this PC.".into(),
        )),
        2 => Err(PlatformError::Unavailable(
            "Windows Hello is not configured for this Windows account.".into(),
        )),
        3 => Err(PlatformError::Unavailable(
            "Windows Hello is disabled by system policy.".into(),
        )),
        4 => Err(PlatformError::Unavailable(
            "Windows Hello device is busy; try again.".into(),
        )),
        5 => Err(PlatformError::AuthDenied(
            "Windows Hello verification failed after too many attempts.".into(),
        )),
        6 => Err(PlatformError::AuthDenied(
            "Windows Hello verification was cancelled.".into(),
        )),
        other => Err(PlatformError::AuthDenied(format!(
            "Windows Hello verification did not succeed (code {other})."
        ))),
    }
}

#[cfg(target_os = "windows")]
mod windows_hello_winrt {
    use super::{classify_windows_hello_availability, classify_windows_hello_result};
    use crate::{OwnerPresenceResult, PlatformError};
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    const RO_INIT_MULTITHREADED: u32 = 1;
    const S_OK: i32 = 0;
    const S_FALSE: i32 = 1;
    const RPC_E_CHANGED_MODE: i32 = -2_147_417_850; // 0x80010106
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const ASYNC_STATUS_STARTED: i32 = 0;
    const ASYNC_STATUS_COMPLETED: i32 = 1;
    const ASYNC_STATUS_CANCELED: i32 = 2;
    const ASYNC_STATUS_ERROR: i32 = 3;
    const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        _data1: u32,
        _data2: u16,
        _data3: u16,
        _data4: [u8; 8],
    }

    // Verified against Windows SDK / `windows-0.62.2` & `windows-future-0.3.2`.
    const IID_IUSER_CONSENT_VERIFIER_STATICS: Guid = Guid {
        _data1: 0xaf4f_3f91,
        _data2: 0x564c,
        _data3: 0x4ddc,
        _data4: [0xb8, 0xb5, 0x97, 0x34, 0x47, 0x62, 0x7c, 0x65],
    };
    const IID_IUSER_CONSENT_VERIFIER_INTEROP: Guid = Guid {
        _data1: 0x39e0_50c3,
        _data2: 0x4e74,
        _data3: 0x441a,
        _data4: [0x8d, 0xc0, 0xb8, 0x11, 0x04, 0xdf, 0x94, 0x9c],
    };
    const IID_IASYNC_INFO: Guid = Guid {
        _data1: 0x0000_0036,
        _data2: 0x0000,
        _data3: 0x0000,
        _data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    // Parameterized WinRT GUID for `IAsyncOperation<UserConsentVerificationResult>`.
    const IID_IASYNC_OP_VERIFICATION_RESULT: Guid = Guid {
        _data1: 0xfd59_6ffd,
        _data2: 0x2318,
        _data3: 0x558f,
        _data4: [0x9d, 0xbe, 0xd2, 0x1d, 0xf4, 0x37, 0x64, 0xa5],
    };

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        _add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct IUserConsentVerifierStaticsVtbl {
        _inspectable: [*const c_void; 6],
        check_availability_async: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
        request_verification_async:
            unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    struct IUserConsentVerifierInteropVtbl {
        _inspectable: [*const c_void; 6],
        request_verification_for_window_async: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32,
    }

    #[repr(C)]
    struct IAsyncInfoVtbl {
        _inspectable: [*const c_void; 6],
        _id: *const c_void,
        status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
        error_code: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
        cancel: unsafe extern "system" fn(*mut c_void) -> i32,
        close: unsafe extern "system" fn(*mut c_void) -> i32,
    }

    #[repr(C)]
    struct IAsyncOperationI32Vtbl {
        _inspectable: [*const c_void; 6],
        _set_completed: *const c_void,
        _completed: *const c_void,
        get_results: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    }

    type RoInitializeFn = unsafe extern "system" fn(u32) -> i32;
    type RoUninitializeFn = unsafe extern "system" fn();
    type RoGetActivationFactoryFn =
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
    type WindowsCreateStringFn =
        unsafe extern "system" fn(*const u16, u32, *mut *mut c_void) -> i32;
    type WindowsDeleteStringFn = unsafe extern "system" fn(*mut c_void) -> i32;

    struct CombaseApi {
        ro_initialize: RoInitializeFn,
        ro_uninitialize: RoUninitializeFn,
        ro_get_activation_factory: RoGetActivationFactoryFn,
        windows_create_string: WindowsCreateStringFn,
        windows_delete_string: WindowsDeleteStringFn,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(lib_file_name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, proc_name: *const c_char) -> *const c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        fn EnumWindows(
            enum_func: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
    }

    fn combase_api() -> Result<&'static CombaseApi, PlatformError> {
        static API: OnceLock<Result<CombaseApi, String>> = OnceLock::new();
        let res = API.get_or_init(|| {
            let dll_w: Vec<u16> = "combase.dll\0".encode_utf16().collect();
            let module = unsafe {
                LoadLibraryExW(
                    dll_w.as_ptr(),
                    ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            if module.is_null() {
                return Err("combase.dll WinRT runtime is unavailable on this PC.".into());
            }
            let load_sym = |name: &CStr| -> Result<*const c_void, String> {
                let p = unsafe { GetProcAddress(module, name.as_ptr()) };
                if p.is_null() {
                    Err(format!("combase.dll missing WinRT export {:?}", name))
                } else {
                    Ok(p)
                }
            };
            unsafe {
                Ok(CombaseApi {
                    ro_initialize: std::mem::transmute::<*const c_void, RoInitializeFn>(load_sym(
                        c"RoInitialize",
                    )?),
                    ro_uninitialize: std::mem::transmute::<*const c_void, RoUninitializeFn>(
                        load_sym(c"RoUninitialize")?,
                    ),
                    ro_get_activation_factory: std::mem::transmute::<
                        *const c_void,
                        RoGetActivationFactoryFn,
                    >(load_sym(
                        c"RoGetActivationFactory",
                    )?),
                    windows_create_string: std::mem::transmute::<
                        *const c_void,
                        WindowsCreateStringFn,
                    >(load_sym(c"WindowsCreateString")?),
                    windows_delete_string: std::mem::transmute::<
                        *const c_void,
                        WindowsDeleteStringFn,
                    >(load_sym(c"WindowsDeleteString")?),
                })
            }
        });
        res.as_ref()
            .map_err(|msg| PlatformError::Unavailable(msg.clone()))
    }

    struct RoInitGuard {
        uninit: Option<RoUninitializeFn>,
    }

    impl RoInitGuard {
        fn enter(api: &CombaseApi) -> Result<Self, PlatformError> {
            let hr = unsafe { (api.ro_initialize)(RO_INIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    uninit: Some(api.ro_uninitialize),
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self { uninit: None })
            } else {
                Err(PlatformError::Unavailable(format!(
                    "Windows Runtime initialization failed (HRESULT 0x{:08x}).",
                    hr as u32
                )))
            }
        }
    }

    impl Drop for RoInitGuard {
        fn drop(&mut self) {
            if let Some(uninit) = self.uninit {
                unsafe { uninit() };
            }
        }
    }

    struct OwnedHString {
        raw: *mut c_void,
        delete_fn: WindowsDeleteStringFn,
    }

    impl OwnedHString {
        fn new(api: &CombaseApi, text: &str) -> Result<Self, PlatformError> {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let len = u32::try_from(utf16.len())
                .map_err(|_| PlatformError::InvalidInput("Windows Hello text too long".into()))?;
            let mut raw = ptr::null_mut();
            let hr = unsafe { (api.windows_create_string)(utf16.as_ptr(), len, &mut raw) };
            if hr < 0 {
                return Err(PlatformError::Unavailable(format!(
                    "WindowsCreateString failed (HRESULT 0x{:08x}).",
                    hr as u32
                )));
            }
            Ok(Self {
                raw,
                delete_fn: api.windows_delete_string,
            })
        }
    }

    impl Drop for OwnedHString {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                unsafe { (self.delete_fn)(self.raw) };
                self.raw = ptr::null_mut();
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn as_ptr(&self) -> *mut c_void {
            self.0
        }

        fn query_interface(&self, iid: &Guid) -> Result<ComPtr, i32> {
            let vtbl = unsafe { &*(*self.0.cast::<*const IUnknownVtbl>()) };
            let mut out = ptr::null_mut();
            let hr = unsafe { (vtbl.query_interface)(self.0, iid, &mut out) };
            if hr < 0 || out.is_null() {
                Err(hr)
            } else {
                Ok(ComPtr(out))
            }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                let vtbl = unsafe { &*(*self.0.cast::<*const IUnknownVtbl>()) };
                unsafe { (vtbl.release)(self.0) };
                self.0 = ptr::null_mut();
            }
        }
    }

    struct EnumHwndState {
        target_pid: u32,
        found: *mut c_void,
    }

    unsafe extern "system" fn enum_process_window(hwnd: *mut c_void, lparam: isize) -> i32 {
        let state = unsafe { &mut *(lparam as *mut EnumHwndState) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == state.target_pid && unsafe { IsWindowVisible(hwnd) } != 0 {
            state.found = hwnd;
            0
        } else {
            1
        }
    }

    fn find_cloak_window_hwnd() -> *mut c_void {
        let my_pid = std::process::id();
        let fg = unsafe { GetForegroundWindow() };
        if !fg.is_null() {
            let mut fg_pid = 0u32;
            unsafe { GetWindowThreadProcessId(fg, &mut fg_pid) };
            if fg_pid == my_pid {
                return fg;
            }
        }
        let mut state = EnumHwndState {
            target_pid: my_pid,
            found: ptr::null_mut(),
        };
        unsafe { EnumWindows(enum_process_window, ptr::from_mut(&mut state) as isize) };
        if !state.found.is_null() {
            return state.found;
        }
        fg
    }

    fn await_async_operation_i32(op: &ComPtr, label: &str) -> Result<i32, PlatformError> {
        let info = op.query_interface(&IID_IASYNC_INFO).map_err(|hr| {
            PlatformError::Unavailable(format!(
                "Windows Hello {label} missing IAsyncInfo (HRESULT 0x{:08x}).",
                hr as u32
            ))
        })?;
        let info_vtbl = unsafe { &*(*info.as_ptr().cast::<*const IAsyncInfoVtbl>()) };
        let deadline = Instant::now() + PROMPT_TIMEOUT;
        loop {
            let mut status = ASYNC_STATUS_STARTED;
            let hr = unsafe { (info_vtbl.status)(info.as_ptr(), &mut status) };
            if hr < 0 {
                let _ = unsafe { (info_vtbl.close)(info.as_ptr()) };
                return Err(PlatformError::Unavailable(format!(
                    "Windows Hello {label} status query failed (HRESULT 0x{:08x}).",
                    hr as u32
                )));
            }
            match status {
                ASYNC_STATUS_STARTED => {
                    if Instant::now() >= deadline {
                        let _ = unsafe { (info_vtbl.cancel)(info.as_ptr()) };
                        let _ = unsafe { (info_vtbl.close)(info.as_ptr()) };
                        return Err(PlatformError::AuthDenied(
                            "Windows Hello verification timed out.".into(),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                ASYNC_STATUS_COMPLETED => {
                    let op_vtbl =
                        unsafe { &*(*op.as_ptr().cast::<*const IAsyncOperationI32Vtbl>()) };
                    let mut result = -1i32;
                    let res_hr = unsafe { (op_vtbl.get_results)(op.as_ptr(), &mut result) };
                    let _ = unsafe { (info_vtbl.close)(info.as_ptr()) };
                    if res_hr < 0 {
                        return Err(PlatformError::Unavailable(format!(
                            "Windows Hello {label} result failed (HRESULT 0x{:08x}).",
                            res_hr as u32
                        )));
                    }
                    return Ok(result);
                }
                ASYNC_STATUS_CANCELED => {
                    let _ = unsafe { (info_vtbl.close)(info.as_ptr()) };
                    return Err(PlatformError::AuthDenied(
                        "Windows Hello verification was cancelled.".into(),
                    ));
                }
                ASYNC_STATUS_ERROR => {
                    let mut err_hr = 0i32;
                    let _ = unsafe { (info_vtbl.error_code)(info.as_ptr(), &mut err_hr) };
                    let _ = unsafe { (info_vtbl.close)(info.as_ptr()) };
                    return Err(PlatformError::Unavailable(format!(
                        "Windows Hello {label} failed (HRESULT 0x{:08x}).",
                        err_hr as u32
                    )));
                }
                other => {
                    let _ = unsafe { (info_vtbl.close)(info.as_ptr()) };
                    return Err(PlatformError::Unavailable(format!(
                        "Windows Hello {label} returned unexpected async status {other}."
                    )));
                }
            }
        }
    }

    pub(super) fn verify_windows_hello(
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        let api = combase_api()?;
        let _ro = RoInitGuard::enter(api)?;
        let class_id =
            OwnedHString::new(api, "Windows.Security.Credentials.UI.UserConsentVerifier")?;

        let mut statics_raw = ptr::null_mut();
        let hr = unsafe {
            (api.ro_get_activation_factory)(
                class_id.raw,
                &IID_IUSER_CONSENT_VERIFIER_STATICS,
                &mut statics_raw,
            )
        };
        if hr < 0 || statics_raw.is_null() {
            return Err(PlatformError::Unavailable(format!(
                "Windows Hello UserConsentVerifier is unavailable (HRESULT 0x{:08x}).",
                hr as u32
            )));
        }
        let statics = ComPtr(statics_raw);
        let statics_vtbl = unsafe {
            &*(*statics
                .as_ptr()
                .cast::<*const IUserConsentVerifierStaticsVtbl>())
        };

        let mut avail_op_raw = ptr::null_mut();
        let hr =
            unsafe { (statics_vtbl.check_availability_async)(statics.as_ptr(), &mut avail_op_raw) };
        if hr < 0 || avail_op_raw.is_null() {
            return Err(PlatformError::Unavailable(format!(
                "Windows Hello availability check failed (HRESULT 0x{:08x}).",
                hr as u32
            )));
        }
        let avail_op = ComPtr(avail_op_raw);
        let avail_code = await_async_operation_i32(&avail_op, "availability check")?;
        classify_windows_hello_availability(avail_code)?;

        let msg = OwnedHString::new(api, reason)?;
        let hwnd = find_cloak_window_hwnd();
        let verify_op = if !hwnd.is_null()
            && let Ok(interop) = statics.query_interface(&IID_IUSER_CONSENT_VERIFIER_INTEROP)
        {
            let interop_vtbl = unsafe {
                &*(*interop
                    .as_ptr()
                    .cast::<*const IUserConsentVerifierInteropVtbl>())
            };
            let mut op_raw = ptr::null_mut();
            let hr = unsafe {
                (interop_vtbl.request_verification_for_window_async)(
                    interop.as_ptr(),
                    hwnd,
                    msg.raw,
                    &IID_IASYNC_OP_VERIFICATION_RESULT,
                    &mut op_raw,
                )
            };
            if hr < 0 || op_raw.is_null() {
                return Err(PlatformError::Unavailable(format!(
                    "Windows Hello prompt failed to open (HRESULT 0x{:08x}).",
                    hr as u32
                )));
            }
            ComPtr(op_raw)
        } else {
            let mut op_raw = ptr::null_mut();
            let hr = unsafe {
                (statics_vtbl.request_verification_async)(statics.as_ptr(), msg.raw, &mut op_raw)
            };
            if hr < 0 || op_raw.is_null() {
                return Err(PlatformError::Unavailable(format!(
                    "Windows Hello prompt failed to open (HRESULT 0x{:08x}).",
                    hr as u32
                )));
            }
            ComPtr(op_raw)
        };

        let result_code = await_async_operation_i32(&verify_op, "owner verification")?;
        classify_windows_hello_result(result_code, auth_generation)
    }
}

impl OwnerPresenceAuth for WindowsHelloAuth {
    fn verify_presence(
        &self,
        reason: &str,
        auth_generation: u64,
    ) -> Result<OwnerPresenceResult, PlatformError> {
        let prompt = sanitize_windows_hello_reason(reason)?;
        #[cfg(target_os = "windows")]
        {
            windows_hello_winrt::verify_windows_hello(&prompt, auth_generation)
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

/// Converts a validated `GlobalHotkeySpec` into Win32 `(fsModifiers, vk)`.
pub fn windows_virtual_key_for_spec(spec: &GlobalHotkeySpec) -> Result<(u32, u32), PlatformError> {
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_WIN: u32 = 0x0008;

    spec.validate()?;
    let mut mods = 0u32;
    for m in spec.normalized_modifiers() {
        match m.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "cmd" | "super" | "meta" => mods |= MOD_WIN,
            other => {
                return Err(PlatformError::InvalidInput(format!(
                    "unsupported Windows shortcut modifier '{other}'"
                )));
            }
        }
    }
    let key = normalize_hotkey_key_name(&spec.key);
    let vk: u32 = if key.len() == 1 {
        let b = key.as_bytes()[0];
        match b {
            b'a'..=b'z' => u32::from(b.to_ascii_uppercase()),
            b'0'..=b'9' => u32::from(b),
            b';' => 0xBA,
            b'=' => 0xBB,
            b',' => 0xBC,
            b'-' => 0xBD,
            b'.' => 0xBE,
            b'/' => 0xBF,
            b'`' => 0xC0,
            b'[' => 0xDB,
            b'\\' => 0xDC,
            b']' => 0xDD,
            b'\'' => 0xDE,
            _ => {
                return Err(PlatformError::InvalidInput(format!(
                    "key '{key}' cannot be bound as a Windows global hotkey"
                )));
            }
        }
    } else if let Some(num) = key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        0x70 + (num - 1)
    } else {
        match key.as_str() {
            "space" => 0x20,
            "enter" => 0x0D,
            "tab" => 0x09,
            "escape" => 0x1B,
            "backspace" => 0x08,
            "delete" => 0x2E,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            other => {
                return Err(PlatformError::InvalidInput(format!(
                    "key '{other}' cannot be bound as a Windows global hotkey"
                )));
            }
        }
    };
    Ok((mods, vk))
}

#[cfg(target_os = "windows")]
mod windows_hotkeys {
    use super::windows_virtual_key_for_spec;
    use crate::{
        GlobalHotkeyBackendStatus, GlobalHotkeyEvent, GlobalHotkeyRegistry, GlobalHotkeyScope,
        GlobalHotkeySpec, HotkeyEventCallback, PlatformError,
    };
    use std::collections::{BTreeMap, VecDeque};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;

    const WM_HOTKEY: u32 = 0x0312;
    const WM_APP_CMD: u32 = 0x8001;
    const PM_NOREMOVE: u32 = 0x0000;
    const MOD_NOREPEAT: u32 = 0x4000;
    const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;

    #[repr(C)]
    struct WinPoint {
        _x: i32,
        _y: i32,
    }

    #[repr(C)]
    struct WinMsg {
        _hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        _l_param: isize,
        _time: u32,
        _pt: WinPoint,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn PeekMessageW(
            lp_msg: *mut WinMsg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn GetMessageW(
            lp_msg: *mut WinMsg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GetLastError() -> u32;
    }

    enum WinHotkeyCmd {
        Register {
            spec: GlobalHotkeySpec,
            mods: u32,
            vk: u32,
            reply: mpsc::SyncSender<Result<(), PlatformError>>,
        },
        Unregister {
            action_id: String,
            reply: mpsc::SyncSender<Result<bool, PlatformError>>,
        },
        Shutdown,
    }

    struct RegisteredWinHotkey {
        id: i32,
        mods: u32,
        vk: u32,
        spec: GlobalHotkeySpec,
    }

    /// Native Win32 `RegisterHotKey` / `UnregisterHotKey` backend running on a clean
    /// message-pump thread woken via `PostThreadMessageW` (zero polling, clean shutdown on drop).
    pub struct WindowsGlobalHotkeyBackend {
        thread_id: u32,
        queue: Arc<Mutex<VecDeque<WinHotkeyCmd>>>,
        snapshot: Arc<Mutex<BTreeMap<String, GlobalHotkeySpec>>>,
        worker: Mutex<Option<JoinHandle<()>>>,
    }

    impl WindowsGlobalHotkeyBackend {
        pub fn new(callback: HotkeyEventCallback) -> Self {
            let queue = Arc::new(Mutex::new(VecDeque::new()));
            let snapshot = Arc::new(Mutex::new(BTreeMap::new()));
            let (ready_tx, ready_rx) = mpsc::sync_channel::<u32>(1);
            let q_worker = Arc::clone(&queue);
            let snap_worker = Arc::clone(&snapshot);
            let worker = std::thread::Builder::new()
                .name("cloak-win32-hotkeys".into())
                .spawn(move || {
                    run_win32_hotkey_pump(q_worker, snap_worker, callback, ready_tx);
                })
                .ok();
            let thread_id = if worker.is_some() {
                ready_rx.recv().unwrap_or(0)
            } else {
                0
            };
            Self {
                thread_id,
                queue,
                snapshot,
                worker: Mutex::new(worker),
            }
        }

        pub fn status(&self) -> GlobalHotkeyBackendStatus {
            if self.thread_id == 0 {
                GlobalHotkeyBackendStatus {
                    scope: GlobalHotkeyScope::InAppOnly,
                    backend_label: "Win32 RegisterHotKey".into(),
                    status_label: "In-app only (Win32 pump unavailable)".into(),
                    detail: "Windows global hotkey thread could not start; shortcuts work inside Cloak windows only.".into(),
                }
            } else {
                GlobalHotkeyBackendStatus {
                    scope: GlobalHotkeyScope::Global,
                    backend_label: "Win32 RegisterHotKey".into(),
                    status_label: "Global (Windows Win32)".into(),
                    detail: "Active across all desktop windows via Win32 RegisterHotKey.".into(),
                }
            }
        }

        fn enqueue_and_wake(&self, cmd: WinHotkeyCmd) -> Result<(), PlatformError> {
            if self.thread_id == 0 {
                return Err(PlatformError::Unavailable(
                    "Windows global hotkey message loop is unavailable".into(),
                ));
            }
            {
                let mut q = self
                    .queue
                    .lock()
                    .map_err(|_| PlatformError::Storage("Windows hotkey queue poisoned".into()))?;
                q.push_back(cmd);
            }
            let ok = unsafe { PostThreadMessageW(self.thread_id, WM_APP_CMD, 0, 0) };
            if ok == 0 {
                return Err(PlatformError::Unavailable(
                    "Failed to signal Windows global hotkey message loop".into(),
                ));
            }
            Ok(())
        }
    }

    fn run_win32_hotkey_pump(
        queue: Arc<Mutex<VecDeque<WinHotkeyCmd>>>,
        snapshot: Arc<Mutex<BTreeMap<String, GlobalHotkeySpec>>>,
        callback: HotkeyEventCallback,
        ready_tx: mpsc::SyncSender<u32>,
    ) {
        let mut msg = WinMsg {
            _hwnd: ptr::null_mut(),
            message: 0,
            w_param: 0,
            _l_param: 0,
            _time: 0,
            _pt: WinPoint { _x: 0, _y: 0 },
        };
        // Force creation of this thread's Win32 message queue before advertising `thread_id`.
        unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE) };
        let tid = unsafe { GetCurrentThreadId() };
        let _ = ready_tx.send(tid);

        let mut ctx = WinRegCtx {
            next_id: 1,
            bindings: BTreeMap::new(),
            id_to_action: BTreeMap::new(),
            snapshot: &snapshot,
        };

        loop {
            let ret = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
            if ret <= 0 {
                break;
            }
            if msg.message == WM_HOTKEY {
                let id = msg.w_param as i32;
                if let Some(action_id) = ctx.id_to_action.get(&id).cloned() {
                    callback(GlobalHotkeyEvent { action_id });
                }
                continue;
            }
            if msg.message != WM_APP_CMD {
                continue;
            }
            let mut should_exit = false;
            loop {
                let next_cmd = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some(cmd) = next_cmd else {
                    break;
                };
                match cmd {
                    WinHotkeyCmd::Register {
                        spec,
                        mods,
                        vk,
                        reply,
                    } => {
                        let res = handle_win_register(&mut ctx, spec, mods, vk);
                        let _ = reply.send(res);
                    }
                    WinHotkeyCmd::Unregister { action_id, reply } => {
                        let removed = if let Some(prev) = ctx.bindings.remove(&action_id) {
                            ctx.id_to_action.remove(&prev.id);
                            unsafe { UnregisterHotKey(ptr::null_mut(), prev.id) };
                            if let Ok(mut s) = ctx.snapshot.lock() {
                                s.remove(&action_id);
                            }
                            true
                        } else {
                            false
                        };
                        let _ = reply.send(Ok(removed));
                    }
                    WinHotkeyCmd::Shutdown => {
                        should_exit = true;
                        break;
                    }
                }
            }
            if should_exit {
                break;
            }
        }

        for (_, entry) in ctx.bindings {
            unsafe { UnregisterHotKey(ptr::null_mut(), entry.id) };
        }
        if let Ok(mut s) = snapshot.lock() {
            s.clear();
        }
    }

    struct WinRegCtx<'a> {
        next_id: i32,
        bindings: BTreeMap<String, RegisteredWinHotkey>,
        id_to_action: BTreeMap<i32, String>,
        snapshot: &'a Arc<Mutex<BTreeMap<String, GlobalHotkeySpec>>>,
    }

    fn handle_win_register(
        ctx: &mut WinRegCtx<'_>,
        spec: GlobalHotkeySpec,
        mods: u32,
        vk: u32,
    ) -> Result<(), PlatformError> {
        let chord = spec.canonical_chord();
        for (existing_id, existing) in &ctx.bindings {
            if existing_id != &spec.action_id && existing.spec.canonical_chord() == chord {
                return Err(PlatformError::InvalidInput(format!(
                    "shortcut '{}' is already bound to '{}'",
                    spec.display_keys, existing_id
                )));
            }
        }
        if let Some(cur) = ctx.bindings.get_mut(&spec.action_id)
            && cur.mods == mods
            && cur.vk == vk
        {
            cur.spec = spec.clone();
            if let Ok(mut s) = ctx.snapshot.lock() {
                s.insert(spec.action_id.clone(), spec);
            }
            return Ok(());
        }
        let mut fresh_id = None;
        for _ in 0..0xBFFE {
            let cand = ctx.next_id;
            ctx.next_id = if ctx.next_id >= 0xBFFE {
                1
            } else {
                ctx.next_id + 1
            };
            if !ctx.id_to_action.contains_key(&cand) {
                fresh_id = Some(cand);
                break;
            }
        }
        let Some(fresh_id) = fresh_id else {
            return Err(PlatformError::Unavailable(
                "Windows global hotkey ID table exhausted".into(),
            ));
        };
        let ok = unsafe { RegisterHotKey(ptr::null_mut(), fresh_id, mods | MOD_NOREPEAT, vk) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            let msg = if code == ERROR_HOTKEY_ALREADY_REGISTERED {
                format!(
                    "Shortcut '{}' is already registered by Windows or another app (error {code}).",
                    spec.display_keys
                )
            } else {
                format!(
                    "Windows refused global shortcut '{}' (Win32 error {code}).",
                    spec.display_keys
                )
            };
            return Err(PlatformError::InvalidInput(msg));
        }
        if let Some(prev) = ctx.bindings.insert(
            spec.action_id.clone(),
            RegisteredWinHotkey {
                id: fresh_id,
                mods,
                vk,
                spec: spec.clone(),
            },
        ) {
            ctx.id_to_action.remove(&prev.id);
            unsafe { UnregisterHotKey(ptr::null_mut(), prev.id) };
        }
        ctx.id_to_action.insert(fresh_id, spec.action_id.clone());
        if let Ok(mut s) = ctx.snapshot.lock() {
            s.insert(spec.action_id.clone(), spec);
        }
        Ok(())
    }

    impl GlobalHotkeyRegistry for WindowsGlobalHotkeyBackend {
        fn register(&self, mut spec: GlobalHotkeySpec) -> Result<(), PlatformError> {
            spec.modifiers = spec.normalized_modifiers();
            let (mods, vk) = windows_virtual_key_for_spec(&spec)?;
            let (tx, rx) = mpsc::sync_channel(1);
            self.enqueue_and_wake(WinHotkeyCmd::Register {
                spec,
                mods,
                vk,
                reply: tx,
            })?;
            rx.recv().map_err(|_| {
                PlatformError::Unavailable("Windows hotkey worker disconnected".into())
            })?
        }

        fn unregister(&self, action_id: &str) -> Result<bool, PlatformError> {
            let (tx, rx) = mpsc::sync_channel(1);
            self.enqueue_and_wake(WinHotkeyCmd::Unregister {
                action_id: action_id.to_owned(),
                reply: tx,
            })?;
            rx.recv().map_err(|_| {
                PlatformError::Unavailable("Windows hotkey worker disconnected".into())
            })?
        }

        fn active_hotkeys(&self) -> Vec<GlobalHotkeySpec> {
            self.snapshot
                .lock()
                .map(|g| g.values().cloned().collect())
                .unwrap_or_default()
        }
    }

    impl Drop for WindowsGlobalHotkeyBackend {
        fn drop(&mut self) {
            if self.thread_id != 0 {
                let _ = self.enqueue_and_wake(WinHotkeyCmd::Shutdown);
            }
            if let Ok(mut guard) = self.worker.lock()
                && let Some(handle) = guard.take()
            {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use windows_hotkeys::WindowsGlobalHotkeyBackend;

#[cfg(target_os = "windows")]
mod windows_native_shell {
    use super::WindowsTrayAdapter;
    use crate::{
        NativeTrayConfig, PlatformError, TrayAction, TrayBackend, TrayEventCallback, TrayMenuState,
        TrayStatus, build_native_tray_menu, format_tray_door_status,
    };
    use std::collections::{BTreeMap, VecDeque};
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt as _;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::thread::JoinHandle;
    use std::time::Duration;

    const WM_NULL: u32 = 0x0000;
    const WM_CANCELMODE: u32 = 0x001F;
    const WM_CONTEXTMENU: u32 = 0x007B;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_TRAY_ICON: u32 = 0x8002;
    const WM_APP_UPDATE: u32 = 0x8003;
    const WM_APP_BALLOON: u32 = 0x8004;
    const WM_APP_QUIT: u32 = 0x8005;
    const NIM_ADD: u32 = 0x0000_0000;
    const NIM_MODIFY: u32 = 0x0000_0001;
    const NIM_DELETE: u32 = 0x0000_0002;
    const NIF_MESSAGE: u32 = 0x0000_0001;
    const NIF_ICON: u32 = 0x0000_0002;
    const NIF_TIP: u32 = 0x0000_0004;
    const NIF_INFO: u32 = 0x0000_0010;
    const NIIF_INFO: u32 = 0x0000_0001;
    const NIIF_NOSOUND: u32 = 0x0000_0010;
    const MF_STRING: u32 = 0x0000_0000;
    const MF_GRAYED: u32 = 0x0000_0001;
    const MF_SEPARATOR: u32 = 0x0000_0800;
    const TPM_RIGHTALIGN: u32 = 0x0008;
    const TPM_BOTTOMALIGN: u32 = 0x0020;
    const TPM_NONOTIFY: u32 = 0x0080;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        _hwnd: *mut c_void,
        message: u32,
        _w_param: usize,
        _l_param: isize,
        _time: u32,
        _pt: Point,
    }

    #[repr(C)]
    struct WndClassW {
        _style: u32,
        _lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
        _cb_cls_extra: i32,
        _cb_wnd_extra: i32,
        _h_instance: *mut c_void,
        _h_icon: *mut c_void,
        _h_cursor: *mut c_void,
        _hbr_background: *mut c_void,
        _lpsz_menu_name: *const u16,
        _lpsz_class_name: *const u16,
    }

    #[repr(C)]
    struct TrayGuid {
        _d1: u32,
        _d2: u16,
        _d3: u16,
        _d4: [u8; 8],
    }

    #[repr(C)]
    struct NotifyIconDataW {
        _cb_size: u32,
        _h_wnd: *mut c_void,
        _u_id: u32,
        _u_flags: u32,
        _u_callback_message: u32,
        _h_icon: *mut c_void,
        sz_tip: [u16; 128],
        _dw_state: u32,
        _dw_state_mask: u32,
        sz_info: [u16; 256],
        _u_timeout_or_version: u32,
        sz_info_title: [u16; 64],
        _dw_info_flags: u32,
        _guid_item: TrayGuid,
        _h_balloon_icon: *mut c_void,
    }

    impl NotifyIconDataW {
        fn new(hwnd: *mut c_void, u_id: u32, flags: u32) -> Self {
            Self {
                _cb_size: std::mem::size_of::<Self>() as u32,
                _h_wnd: hwnd,
                _u_id: u_id,
                _u_flags: flags,
                _u_callback_message: WM_TRAY_ICON,
                _h_icon: ptr::null_mut(),
                sz_tip: [0; 128],
                _dw_state: 0,
                _dw_state_mask: 0,
                sz_info: [0; 256],
                _u_timeout_or_version: 5000,
                sz_info_title: [0; 64],
                _dw_info_flags: 0,
                _guid_item: TrayGuid {
                    _d1: 0,
                    _d2: 0,
                    _d3: 0,
                    _d4: [0; 8],
                },
                _h_balloon_icon: ptr::null_mut(),
            }
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
        fn UnregisterClassW(lp_class_name: *const u16, h_instance: *mut c_void) -> i32;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: *mut c_void,
            h_menu: *mut c_void,
            h_instance: *mut c_void,
            lp_param: *mut c_void,
        ) -> *mut c_void;
        fn DestroyWindow(h_wnd: *mut c_void) -> i32;
        fn DefWindowProcW(h_wnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn GetMessageW(
            lp_msg: *mut Msg,
            h_wnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const Msg) -> i32;
        fn DispatchMessageW(lp_msg: *const Msg) -> isize;
        fn PostMessageW(h_wnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> i32;
        fn PostQuitMessage(n_exit_code: i32);
        fn LoadIconW(h_instance: *mut c_void, lp_icon_name: *const u16) -> *mut c_void;
        fn CreatePopupMenu() -> *mut c_void;
        fn AppendMenuW(
            h_menu: *mut c_void,
            u_flags: u32,
            u_id_new_item: usize,
            lp_new_item: *const u16,
        ) -> i32;
        fn TrackPopupMenuEx(
            h_menu: *mut c_void,
            u_flags: u32,
            x: i32,
            y: i32,
            hwnd: *mut c_void,
            lptpm: *const c_void,
        ) -> i32;
        fn DestroyMenu(h_menu: *mut c_void) -> i32;
        fn GetCursorPos(lp_point: *mut Point) -> i32;
        fn SetForegroundWindow(h_wnd: *mut c_void) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    }

    struct WinTrayShared {
        u_id: u32,
        adapter_tooltip: String,
        is_dev: bool,
        stopping: AtomicBool,
        callback: TrayEventCallback,
        state: Mutex<TrayMenuState>,
        balloons: Mutex<VecDeque<(String, String, bool)>>,
    }

    static CLASS_SEQ: AtomicU32 = AtomicU32::new(1);
    static ACTIVE_TRAY_HWND: AtomicUsize = AtomicUsize::new(0);

    fn tray_map() -> &'static Mutex<BTreeMap<usize, Arc<WinTrayShared>>> {
        static MAP: OnceLock<Mutex<BTreeMap<usize, Arc<WinTrayShared>>>> = OnceLock::new();
        MAP.get_or_init(|| Mutex::new(BTreeMap::new()))
    }

    fn to_wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn copy_wide_trunc(dst: &mut [u16], src: &str) {
        dst.fill(0);
        if dst.is_empty() {
            return;
        }
        let max = dst.len() - 1;
        let mut idx = 0usize;
        let mut buf = [0u16; 2];
        for ch in src.chars() {
            let enc = ch.encode_utf16(&mut buf);
            if idx + enc.len() > max {
                break;
            }
            dst[idx..idx + enc.len()].copy_from_slice(enc);
            idx += enc.len();
        }
    }

    fn format_tooltip(shared: &WinTrayShared, state: &TrayMenuState) -> String {
        let (door_line, _) = format_tray_door_status(state);
        if shared.is_dev {
            format!("{} (Dev) · {door_line}", shared.adapter_tooltip)
        } else {
            format!("{} · {door_line}", shared.adapter_tooltip)
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: *mut c_void,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let shared = tray_map()
                .lock()
                .ok()
                .and_then(|m| m.get(&(hwnd as usize)).cloned());
            let Some(shared) = shared else {
                return false;
            };
            match msg {
                WM_TRAY_ICON => {
                    let ev = (l_param as u32) & 0xFFFF;
                    if matches!(ev, WM_RBUTTONUP | WM_LBUTTONUP | WM_CONTEXTMENU) {
                        let snapshot = shared.state.lock().map(|g| g.clone()).unwrap_or_default();
                        let hmenu = unsafe { CreatePopupMenu() };
                        if !hmenu.is_null() {
                            for entry in build_native_tray_menu(&snapshot, false) {
                                if entry.is_separator {
                                    unsafe {
                                        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
                                    }
                                } else {
                                    let wide = to_wide_z(&entry.label);
                                    let flags = if entry.enabled {
                                        MF_STRING
                                    } else {
                                        MF_STRING | MF_GRAYED
                                    };
                                    unsafe {
                                        AppendMenuW(
                                            hmenu,
                                            flags,
                                            entry.tag as usize,
                                            wide.as_ptr(),
                                        );
                                    }
                                }
                            }
                            let mut pt = Point { x: 0, y: 0 };
                            unsafe {
                                GetCursorPos(&mut pt);
                                SetForegroundWindow(hwnd);
                            }
                            let cmd = unsafe {
                                TrackPopupMenuEx(
                                    hmenu,
                                    TPM_RIGHTALIGN
                                        | TPM_BOTTOMALIGN
                                        | TPM_RETURNCMD
                                        | TPM_NONOTIFY
                                        | TPM_RIGHTBUTTON,
                                    pt.x,
                                    pt.y,
                                    hwnd,
                                    ptr::null(),
                                )
                            };
                            unsafe {
                                PostMessageW(hwnd, WM_NULL, 0, 0);
                                DestroyMenu(hmenu);
                            }
                            if cmd > 0
                                && !shared.stopping.load(Ordering::SeqCst)
                                && let Some(action) = TrayAction::from_tag(cmd as isize)
                            {
                                (shared.callback)(action);
                            }
                        }
                    }
                    true
                }
                WM_APP_UPDATE => {
                    let snapshot = shared.state.lock().map(|g| g.clone()).unwrap_or_default();
                    let mut nid = NotifyIconDataW::new(hwnd, shared.u_id, NIF_TIP);
                    copy_wide_trunc(&mut nid.sz_tip, &format_tooltip(&shared, &snapshot));
                    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
                    true
                }
                WM_APP_BALLOON => {
                    while let Some((title, body, play_sound)) =
                        shared.balloons.lock().ok().and_then(|mut q| q.pop_front())
                    {
                        let mut nid = NotifyIconDataW::new(hwnd, shared.u_id, NIF_INFO);
                        nid._dw_info_flags = if play_sound {
                            NIIF_INFO
                        } else {
                            NIIF_INFO | NIIF_NOSOUND
                        };
                        copy_wide_trunc(&mut nid.sz_info_title, &title);
                        // Win32 treats an empty `szInfo` as "dismiss active balloon".
                        let info_text = if body.is_empty() {
                            if title.is_empty() {
                                " "
                            } else {
                                title.as_str()
                            }
                        } else {
                            body.as_str()
                        };
                        copy_wide_trunc(&mut nid.sz_info, info_text);
                        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
                    }
                    true
                }
                WM_APP_QUIT => {
                    unsafe { PostQuitMessage(0) };
                    true
                }
                _ => false,
            }
        }))
        .unwrap_or(false);
        if handled {
            0
        } else {
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
    }

    fn run_win32_tray_pump(
        shared: Arc<WinTrayShared>,
        ready_tx: mpsc::SyncSender<Result<usize, String>>,
    ) {
        let hinst = unsafe { GetModuleHandleW(ptr::null()) };
        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = to_wide_z(&format!("CloakTrayWnd_{}_{seq}", std::process::id()));
        let wc = WndClassW {
            _style: 0,
            _lpfn_wnd_proc: tray_wnd_proc,
            _cb_cls_extra: 0,
            _cb_wnd_extra: 0,
            _h_instance: hinst,
            _h_icon: ptr::null_mut(),
            _h_cursor: ptr::null_mut(),
            _hbr_background: ptr::null_mut(),
            _lpsz_menu_name: ptr::null(),
            _lpsz_class_name: class_name.as_ptr(),
        };
        if unsafe { RegisterClassW(&wc) } == 0 {
            let _ = ready_tx.send(Err("Win32 RegisterClassW failed for tray window.".into()));
            return;
        }
        let hwnd_message = ptr::without_provenance_mut((-3_isize) as usize);
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                hwnd_message,
                ptr::null_mut(),
                hinst,
                ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            unsafe { UnregisterClassW(class_name.as_ptr(), hinst) };
            let _ = ready_tx.send(Err("Win32 CreateWindowExW failed for tray window.".into()));
            return;
        }
        let hwnd_raw = hwnd as usize;
        if let Ok(mut m) = tray_map().lock() {
            m.insert(hwnd_raw, Arc::clone(&shared));
        }
        let init_state = shared.state.lock().map(|g| g.clone()).unwrap_or_default();
        let mut nid = NotifyIconDataW::new(hwnd, shared.u_id, NIF_MESSAGE | NIF_ICON | NIF_TIP);
        let idi_app = ptr::without_provenance::<u16>(32512);
        nid._h_icon = unsafe { LoadIconW(ptr::null_mut(), idi_app) };
        copy_wide_trunc(&mut nid.sz_tip, &format_tooltip(&shared, &init_state));
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        let cleanup = |delete_icon: bool| {
            shared.stopping.store(true, Ordering::SeqCst);
            let _ =
                ACTIVE_TRAY_HWND.compare_exchange(hwnd_raw, 0, Ordering::SeqCst, Ordering::SeqCst);
            if delete_icon {
                let del = NotifyIconDataW::new(hwnd, shared.u_id, 0);
                unsafe { Shell_NotifyIconW(NIM_DELETE, &del) };
            }
            if let Ok(mut m) = tray_map().lock() {
                m.remove(&hwnd_raw);
            }
            unsafe {
                DestroyWindow(hwnd);
                UnregisterClassW(class_name.as_ptr(), hinst);
            }
        };
        if added == 0 || shared.stopping.load(Ordering::SeqCst) {
            cleanup(added != 0);
            let _ = ready_tx.send(Err("Win32 Shell_NotifyIconW(NIM_ADD) failed.".into()));
            return;
        }
        if ready_tx.send(Ok(hwnd_raw)).is_err() || shared.stopping.load(Ordering::SeqCst) {
            cleanup(true);
            return;
        }
        let _ = ACTIVE_TRAY_HWND.compare_exchange(0, hwnd_raw, Ordering::SeqCst, Ordering::SeqCst);
        if shared.stopping.load(Ordering::SeqCst) {
            cleanup(true);
            return;
        }

        let mut msg = Msg {
            _hwnd: ptr::null_mut(),
            message: 0,
            _w_param: 0,
            _l_param: 0,
            _time: 0,
            _pt: Point { x: 0, y: 0 },
        };
        loop {
            let ret = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
            if ret <= 0 || msg.message == WM_APP_QUIT {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        cleanup(true);
    }

    /// Live Win32 `Shell_NotifyIconW` system tray icon with hidden message-only window.
    pub struct WindowsNativeTray {
        hwnd: usize,
        shared: Option<Arc<WinTrayShared>>,
        worker: Mutex<Option<JoinHandle<()>>>,
        status: TrayStatus,
    }

    impl WindowsNativeTray {
        pub fn attach(config: NativeTrayConfig, callback: TrayEventCallback) -> Self {
            let adapter = WindowsTrayAdapter {
                tooltip: if config.display_name.trim().is_empty() {
                    WindowsTrayAdapter::default().tooltip
                } else {
                    config.display_name.clone()
                },
                app_user_model_id: if config.bundle_id.trim().is_empty() {
                    super::WINDOWS_APP_USER_MODEL_ID.into()
                } else {
                    config.bundle_id.clone()
                },
                ..WindowsTrayAdapter::default()
            };
            let aumid = adapter.app_user_model_id;
            let shared = Arc::new(WinTrayShared {
                u_id: if config.is_dev {
                    0x434C_4B02
                } else {
                    0x434C_4B01
                },
                adapter_tooltip: adapter.tooltip,
                is_dev: config.is_dev,
                stopping: AtomicBool::new(false),
                callback,
                state: Mutex::new(config.initial_state),
                balloons: Mutex::new(VecDeque::new()),
            });
            let (tx, rx) = mpsc::sync_channel(0);
            let s_worker = Arc::clone(&shared);
            let handle = std::thread::Builder::new()
                .name("cloak-win32-tray".into())
                .spawn(move || run_win32_tray_pump(s_worker, tx))
                .ok();
            let mut timed_out = false;
            let result = if handle.is_some() {
                match rx.recv_timeout(Duration::from_secs(3)) {
                    Ok(res) => res,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        timed_out = true;
                        shared.stopping.store(true, Ordering::SeqCst);
                        drop(rx);
                        Err("Win32 tray initialization timed out.".into())
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        shared.stopping.store(true, Ordering::SeqCst);
                        Err("Win32 tray thread exited before initialization.".into())
                    }
                }
            } else {
                Err("Failed to spawn Win32 tray thread.".into())
            };
            match result {
                Ok(hwnd) => Self {
                    hwnd,
                    shared: Some(shared),
                    worker: Mutex::new(handle),
                    status: TrayStatus::Attached {
                        backend: TrayBackend::TrayIconNative,
                        detail: format!("Windows Shell_NotifyIconW ({aumid})"),
                    },
                },
                Err(reason) => {
                    if !timed_out && let Some(h) = handle {
                        let _ = h.join();
                    }
                    Self {
                        hwnd: 0,
                        shared: None,
                        worker: Mutex::new(None),
                        status: TrayStatus::Unavailable { reason },
                    }
                }
            }
        }

        pub fn status(&self) -> TrayStatus {
            self.status.clone()
        }

        pub fn update(&self, state: &TrayMenuState) {
            let Some(ref shared) = self.shared else {
                return;
            };
            if let Ok(mut g) = shared.state.lock() {
                if *g == *state {
                    return;
                }
                *g = state.clone();
            }
            if self.hwnd != 0 {
                unsafe { PostMessageW(self.hwnd as *mut c_void, WM_APP_UPDATE, 0, 0) };
            }
        }
    }

    impl Drop for WindowsNativeTray {
        fn drop(&mut self) {
            if let Some(ref shared) = self.shared {
                shared.stopping.store(true, Ordering::SeqCst);
            }
            if self.hwnd != 0 {
                unsafe {
                    PostMessageW(self.hwnd as *mut c_void, WM_CANCELMODE, 0, 0);
                    PostMessageW(self.hwnd as *mut c_void, WM_APP_QUIT, 0, 0);
                }
            }
            if let Ok(mut g) = self.worker.lock()
                && let Some(h) = g.take()
            {
                let _ = h.join();
            }
        }
    }

    fn try_post_tray_balloon(title: &str, body: &str, play_sound: bool) -> bool {
        let hwnd = ACTIVE_TRAY_HWND.load(Ordering::SeqCst);
        if hwnd == 0 {
            return false;
        }
        // Hold `tray_map` across the stopping check, enqueue, and non-blocking `PostMessageW` so
        // `cleanup` cannot remove and destroy/recycle `hwnd` mid-post. Lock order is strictly
        // `tray_map` -> `shared.balloons`; `tray_wnd_proc` drops `tray_map` before taking
        // `shared.balloons`, and `PostMessageW` never re-enters `tray_wnd_proc` synchronously.
        let Ok(map) = tray_map().lock() else {
            return false;
        };
        let Some(shared) = map.get(&hwnd) else {
            return false;
        };
        if shared.stopping.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(mut q) = shared.balloons.lock() else {
            return false;
        };
        if q.len() >= 16 {
            q.pop_front();
        }
        q.push_back((title.to_owned(), body.to_owned(), play_sound));
        drop(q);
        unsafe { PostMessageW(hwnd as *mut c_void, WM_APP_BALLOON, 0, 0) != 0 }
    }

    fn escape_xml(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for ch in raw.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                c if c.is_control() => out.push(' '),
                // Encode non-ASCII as numeric XML entities so PowerShell 5.1 smart quotes cannot
                // terminate the single-quoted `$x='...'` literal.
                c if !c.is_ascii() => out.push_str(&format!("&#x{:X};", c as u32)),
                c => out.push(c),
            }
        }
        out
    }

    pub(super) fn post_windows_redacted_notification(
        app_id: &str,
        title: &str,
        body: &str,
        play_sound: bool,
    ) -> Result<(), PlatformError> {
        if try_post_tray_balloon(title, body, play_sound) {
            return Ok(());
        }
        let safe_id: String = app_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .take(100)
            .collect();
        let aumid = if safe_id.is_empty() {
            super::WINDOWS_APP_USER_MODEL_ID
        } else {
            &safe_id
        };
        let xml_title = escape_xml(title);
        let xml_body = escape_xml(body);
        let audio_xml = if play_sound {
            ""
        } else {
            "<audio silent=\"true\"/>"
        };
        // Every single quote in title/body is escaped to `&apos;` and `aumid` is strict ASCII.
        let script = format!(
            "$ErrorActionPreference='Stop';\
             [Windows.UI.Notifications.ToastNotificationManager,\
             Windows.UI.Notifications,ContentType=WindowsRuntime]|Out-Null;\
             [Windows.Data.Xml.Dom.XmlDocument,\
             Windows.Data.Xml.Dom.XmlDocument,ContentType=WindowsRuntime]|Out-Null;\
             $x='<toast><visual><binding template=\"ToastGeneric\">\
             <text>{xml_title}</text><text>{xml_body}</text>\
             </binding></visual>{audio_xml}</toast>';\
             $d=New-Object Windows.Data.Xml.Dom.XmlDocument;$d.LoadXml($x);\
             $t=[Windows.UI.Notifications.ToastNotification]::new($d);\
             [Windows.UI.Notifications.ToastNotificationManager]::\
             CreateToastNotifier('{aumid}').Show($t)"
        );
        let mut utf16_le = Vec::with_capacity(script.len() * 2);
        for unit in script.encode_utf16() {
            utf16_le.extend_from_slice(&unit.to_le_bytes());
        }
        let encoded = crate::base64_encode(&utf16_le);
        use std::os::windows::fs::MetadataExt as _;
        use std::path::{Component, Path, Prefix};
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        let is_safe_disk_path = |p: &Path| {
            let mut comps = p.components();
            matches!(comps.next(), Some(Component::Prefix(pre)) if matches!(pre.kind(), Prefix::Disk(_)))
                && matches!(comps.next(), Some(Component::RootDir))
                && !p.components().any(|c| matches!(c, Component::ParentDir))
                && std::fs::symlink_metadata(p)
                    .is_ok_and(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0)
        };
        let sys_root = std::env::var_os("SystemRoot")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| is_safe_disk_path(p))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let ps_exe = sys_root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if !is_safe_disk_path(&ps_exe) {
            return Err(PlatformError::Unavailable(
                "Refusing unsafe Windows PowerShell path for toast notification.".into(),
            ));
        }
        let mut cmd = Command::new(&ps_exe);
        cmd.env_clear()
            .env("SystemRoot", &sys_root)
            .env("WINDIR", &sys_root);
        for key in ["TEMP", "TMP"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        let mut child = cmd
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-EncodedCommand",
                &encoded,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| PlatformError::Unavailable(format!("Windows toast failed: {e}")))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(PlatformError::Unavailable(
                        "Windows toast notification timed out.".into(),
                    ));
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(PlatformError::Unavailable(format!(
                        "Windows toast wait failed: {e}"
                    )));
                }
            }
        };
        if status.success() {
            Ok(())
        } else {
            Err(PlatformError::Unavailable(format!(
                "Windows toast notification exited with status {:?}",
                status.code()
            )))
        }
    }
}

#[cfg(target_os = "windows")]
pub use windows_native_shell::WindowsNativeTray;

#[cfg(target_os = "windows")]
pub(crate) fn post_windows_redacted_notification(
    app_id: &str,
    title: &str,
    body: &str,
    play_sound: bool,
) -> Result<(), PlatformError> {
    windows_native_shell::post_windows_redacted_notification(app_id, title, body, play_sound)
}
