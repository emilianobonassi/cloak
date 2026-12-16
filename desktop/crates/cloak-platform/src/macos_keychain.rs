//! Read-only, non-interactive macOS Data Protection Keychain (`SecItemCopyMatching`) FFI reader.
//!
//! Used by signed macOS builds to read `0.11.5` keys stored in the Data Protection Keychain
//! (`kSecUseDataProtectionKeychain = kCFBooleanTrue`, access group `367G3Z7G3J.sh.regents.cloak`)
//! that `/usr/bin/security` cannot access. Strictly read-only: NEVER calls `SecItemAdd`,
//! `SecItemUpdate`, or `SecItemDelete`, and NEVER prompts interactively.

use thiserror::Error;

/// Exact Apple `OSStatus` error codes from `<Security/SecBase.h>`.
pub const ERR_SEC_SUCCESS: i32 = 0;
pub const ERR_SEC_USER_CANCELED: i32 = -128;
pub const ERR_SEC_NOT_AVAILABLE: i32 = -25291;
pub const ERR_SEC_AUTH_FAILED: i32 = -25293;
pub const ERR_SEC_NO_SUCH_KEYCHAIN: i32 = -25294;
pub const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
pub const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;
pub const ERR_SEC_DECODE: i32 = -26275;
pub const ERR_SEC_MISSING_ENTITLEMENT: i32 = -34018;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DataProtectionKeychainError {
    #[error("keychain item was not found in the Data Protection Keychain")]
    NotFound,
    #[error(
        "macOS Data Protection Keychain is locked or non-interactive access was refused (OSStatus {status})"
    )]
    Locked { status: i32 },
    #[error(
        "macOS Data Protection Keychain entitlement is unavailable for this build (OSStatus {status})"
    )]
    EntitlementUnavailable { status: i32 },
    #[error("macOS Data Protection Keychain is unavailable in this session (OSStatus {status})")]
    KeychainUnavailable { status: i32 },
    #[error("macOS Keychain authorization was cancelled (OSStatus {status})")]
    AuthCanceled { status: i32 },
    #[error("invalid keychain query input: {0}")]
    InvalidInput(String),
    #[error("macOS Keychain returned unexpected status {status}")]
    OsStatus { status: i32 },
    #[error("macOS Data Protection Keychain is only supported on macOS")]
    Unsupported,
}

/// Classifies a non-zero `Security.framework` `OSStatus` into a structured error variant.
pub fn classify_os_status(status: i32) -> DataProtectionKeychainError {
    match status {
        ERR_SEC_ITEM_NOT_FOUND => DataProtectionKeychainError::NotFound,
        ERR_SEC_MISSING_ENTITLEMENT => {
            DataProtectionKeychainError::EntitlementUnavailable { status }
        }
        ERR_SEC_NOT_AVAILABLE | ERR_SEC_NO_SUCH_KEYCHAIN => {
            DataProtectionKeychainError::KeychainUnavailable { status }
        }
        ERR_SEC_INTERACTION_NOT_ALLOWED | ERR_SEC_AUTH_FAILED => {
            DataProtectionKeychainError::Locked { status }
        }
        ERR_SEC_USER_CANCELED => DataProtectionKeychainError::AuthCanceled { status },
        _ => DataProtectionKeychainError::OsStatus { status },
    }
}

fn validate_field(
    value: &str,
    allow_empty: bool,
    label: &str,
) -> Result<(), DataProtectionKeychainError> {
    if (!allow_empty && value.trim().is_empty()) || value.chars().any(|c| c.is_control()) {
        return Err(DataProtectionKeychainError::InvalidInput(format!(
            "{label} is empty or contains control characters"
        )));
    }
    Ok(())
}

/// Reads a generic-password item's raw bytes from the macOS Data Protection Keychain using
/// `SecItemCopyMatching` (`kSecUseDataProtectionKeychain = kCFBooleanTrue`, non-interactive).
///
/// Never creates, rotates, or overwrites any Keychain entry.
pub fn read_generic_password_data_protection(
    service: &str,
    account: &str,
    access_group: Option<&str>,
) -> Result<Vec<u8>, DataProtectionKeychainError> {
    validate_field(service, false, "service")?;
    validate_field(account, true, "account")?;
    if let Some(group) = access_group {
        validate_field(group, false, "access_group")?;
    }

    #[cfg(target_os = "macos")]
    {
        macos_ffi::read_generic_password_dp(service, account, access_group)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (service, account, access_group);
        Err(DataProtectionKeychainError::Unsupported)
    }
}

#[cfg(target_os = "macos")]
mod macos_ffi {
    use super::{DataProtectionKeychainError, ERR_SEC_DECODE, ERR_SEC_SUCCESS, classify_os_status};
    use std::ffi::c_void;
    use std::ptr;

    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFBooleanRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFIndex = isize;
    type CFTypeID = usize;
    type CFStringEncoding = u32;
    type OSStatus = i32;

    const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;

    #[repr(C)]
    struct OpaqueCallBacks {
        _private: [u8; 0],
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFAllocatorDefault: CFAllocatorRef;
        static kCFBooleanTrue: CFBooleanRef;
        static kCFTypeDictionaryKeyCallBacks: OpaqueCallBacks;
        static kCFTypeDictionaryValueCallBacks: OpaqueCallBacks;

        fn CFRelease(cf: CFTypeRef);
        fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
        fn CFDataGetTypeID() -> CFTypeID;
        fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: CFStringEncoding,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFDictionaryCreate(
            allocator: CFAllocatorRef,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: CFIndex,
            key_callbacks: *const OpaqueCallBacks,
            value_callbacks: *const OpaqueCallBacks,
        ) -> CFDictionaryRef;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecAttrAccessGroup: CFStringRef;
        static kSecUseDataProtectionKeychain: CFStringRef;
        static kSecUseAuthenticationUI: CFStringRef;
        static kSecUseAuthenticationUIFail: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
    }

    /// RAII guard ensuring every CoreFoundation object returned with a +1 retain count is
    /// unconditionally released via `CFRelease` on every return or unwind path.
    struct OwnedCFRef(CFTypeRef);

    impl OwnedCFRef {
        fn new(ptr: CFTypeRef) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for OwnedCFRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is a valid non-null CFTypeRef owned by this guard.
                unsafe {
                    CFRelease(self.0);
                }
            }
        }
    }

    fn cf_string(s: &str) -> Result<OwnedCFRef, DataProtectionKeychainError> {
        let len = CFIndex::try_from(s.len())
            .map_err(|_| DataProtectionKeychainError::InvalidInput("string too long".into()))?;
        // SAFETY: `s.as_ptr()` is valid UTF-8 for `len` bytes; `CFStringCreateWithBytes` copies
        // the bytes and returns a +1 retained `CFStringRef` (or null on allocation failure).
        let raw = unsafe {
            CFStringCreateWithBytes(
                kCFAllocatorDefault,
                s.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        OwnedCFRef::new(raw).ok_or_else(|| {
            DataProtectionKeychainError::InvalidInput("failed to allocate CFString".into())
        })
    }

    pub(super) fn read_generic_password_dp(
        service: &str,
        account: &str,
        access_group: Option<&str>,
    ) -> Result<Vec<u8>, DataProtectionKeychainError> {
        let cf_service = cf_string(service)?;
        let cf_account = if account.is_empty() {
            None
        } else {
            Some(cf_string(account)?)
        };
        let cf_group = match access_group {
            Some(g) => Some(cf_string(g)?),
            None => None,
        };

        let mut keys: Vec<CFTypeRef> = Vec::with_capacity(8);
        let mut values: Vec<CFTypeRef> = Vec::with_capacity(8);

        // SAFETY: Reading Apple's immutable framework `CFStringRef` / `CFBooleanRef` globals.
        unsafe {
            keys.push(kSecClass);
            values.push(kSecClassGenericPassword);

            keys.push(kSecAttrService);
            values.push(cf_service.as_ptr());

            if let Some(ref acct) = cf_account {
                keys.push(kSecAttrAccount);
                values.push(acct.as_ptr());
            }

            if let Some(ref grp) = cf_group {
                keys.push(kSecAttrAccessGroup);
                values.push(grp.as_ptr());
            }

            keys.push(kSecUseDataProtectionKeychain);
            values.push(kCFBooleanTrue);

            keys.push(kSecUseAuthenticationUI);
            values.push(kSecUseAuthenticationUIFail);

            keys.push(kSecReturnData);
            values.push(kCFBooleanTrue);

            keys.push(kSecMatchLimit);
            values.push(kSecMatchLimitOne);
        }

        debug_assert_eq!(keys.len(), values.len());
        let count = keys.len() as CFIndex;

        // SAFETY: `keys` and `values` hold `count` valid CoreFoundation pointers alive across
        // `CFDictionaryCreate`. `kCFTypeDictionary{Key,Value}CallBacks` retain each entry.
        let query_raw = unsafe {
            CFDictionaryCreate(
                kCFAllocatorDefault,
                keys.as_ptr(),
                values.as_ptr(),
                count,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        let query = OwnedCFRef::new(query_raw).ok_or_else(|| {
            DataProtectionKeychainError::InvalidInput("failed to build Keychain query".into())
        })?;

        let mut result_raw: CFTypeRef = ptr::null();
        // SAFETY: `query` is a valid `CFDictionaryRef` and `result_raw` is a valid out-pointer.
        // Strictly read-only lookup (`SecItemCopyMatching`); never creates or mutates entries.
        let status = unsafe { SecItemCopyMatching(query.as_ptr(), &mut result_raw) };
        let result = OwnedCFRef::new(result_raw);

        if status != ERR_SEC_SUCCESS {
            return Err(classify_os_status(status));
        }

        let Some(data_ref) = result else {
            return Err(DataProtectionKeychainError::NotFound);
        };
        extract_cf_data_bytes(&data_ref)
    }

    fn extract_cf_data_bytes(
        data_ref: &OwnedCFRef,
    ) -> Result<Vec<u8>, DataProtectionKeychainError> {
        // SAFETY: `data_ref` is a valid non-null CFTypeRef returned by `SecItemCopyMatching`.
        // Verify runtime CoreFoundation type ID equals `CFData` before accessing byte buffer.
        let is_data = unsafe { CFGetTypeID(data_ref.as_ptr()) == CFDataGetTypeID() };
        if !is_data {
            return Err(DataProtectionKeychainError::OsStatus {
                status: ERR_SEC_DECODE,
            });
        }

        // SAFETY: `data_ref` has been verified as a valid `CFDataRef`.
        let len = unsafe { CFDataGetLength(data_ref.as_ptr()) };
        if len < 0 {
            return Err(DataProtectionKeychainError::OsStatus {
                status: ERR_SEC_DECODE,
            });
        }
        if len == 0 {
            return Ok(Vec::new());
        }

        // SAFETY: `data_ref` is a valid non-empty `CFDataRef`; `CFDataGetBytePtr` returns a
        // pointer valid for `len` bytes while `data_ref` remains alive.
        let byte_ptr = unsafe { CFDataGetBytePtr(data_ref.as_ptr()) };
        if byte_ptr.is_null() {
            return Err(DataProtectionKeychainError::OsStatus {
                status: ERR_SEC_DECODE,
            });
        }
        let bytes = unsafe { std::slice::from_raw_parts(byte_ptr, len as usize) }.to_vec();
        Ok(bytes)
    }
}
