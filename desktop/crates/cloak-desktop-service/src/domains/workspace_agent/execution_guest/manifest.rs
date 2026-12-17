//! Manifest pin resolution, architecture matching, and strict sidecar verification for the
//! execution-only networkless Linux guest across macOS, Linux, and Windows.
//!
//! Security invariants:
//! - Release builds read only the bundled `manifest.json` adjacent to `current_exe()`.
//!   Debug builds allow `<data_dir>/manifest.json` only when no bundled manifest exists.
//! - macOS ARM64 hardcoded SHA-256 pin constants are never reused on `x86_64` or on a non-macOS
//!   manifest lacking explicit matching `target_os` / `target_arch` metadata.
//! - Every helper binary is checked with `reject_symlink_path`, strict manifest SHA-256 lookup
//!   (`verify_sidecar_against_manifest`), and `verify_sidecar_before_spawn` (which also enforces
//!   offline-safe `WinVerifyTrust` on signed Windows release builds).

use cloak_core::app_platform::{DEFAULT_JOURNAL_MAX_BYTES, read_bounded_json};
use cloak_core::sidecar_integrity::locate_bundled_manifest;
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "windows", target_arch = "x86_64"),
))]
use cloak_core::sidecar_integrity::{verify_sidecar_against_manifest, verify_sidecar_before_spawn};
use cloak_core::storage;
use serde::Deserialize;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use super::{
    GuestPackPins, PINNED_BASE_INITRD_SHA256, PINNED_KERNEL_SHA256, PINNED_SERVICE_SHA256,
};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ExecutionManifestDoc {
    #[serde(default, alias = "targetOs")]
    pub target_os: Option<String>,
    #[serde(default, alias = "targetArch")]
    pub target_arch: Option<String>,
    #[serde(default)]
    pub pins: Vec<ExecutionManifestPin>,
    #[serde(default, alias = "runtimePacks")]
    pub runtime_packs: Vec<ExecutionManifestPack>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExecutionManifestPin {
    pub part: String,
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExecutionManifestPack {
    pub id: String,
    #[serde(default, alias = "targetOs")]
    pub target_os: Option<String>,
    #[serde(default, alias = "targetArch")]
    pub target_arch: Option<String>,
    #[serde(default, alias = "archiveUrl")]
    pub archive_url: String,
    #[serde(default, alias = "archiveSha256")]
    pub archive_sha256: String,
    #[serde(default)]
    pub parts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedManifestGuestPins {
    pub manifest_path: PathBuf,
    pub kernel_rel_path: String,
    pub initrd_rel_path: String,
    pub service_rel_path: String,
    pub pins: GuestPackPins,
    pub has_published_pack_archive: bool,
}

pub fn is_valid_sha256_hex(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_safe_rel_path(rel: &str) -> bool {
    let path = Path::new(rel);
    !rel.trim().is_empty()
        && !rel.contains('\0')
        && !path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Lexically resolves `.` and `..` segments in exe-relative bundle paths (such as
/// `/usr/bin/../lib/regents-cloak/manifest.json` or `.../MacOS/../Resources/manifest.json`)
/// while verifying via `storage::reject_symlink_path` and `symlink_metadata` before each `..`
/// pop (and on the final path) that no traversed component is a symlink.
pub fn resolve_non_symlink_path(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Err("empty path".into());
    }
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                clean.push(comp.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                storage::reject_symlink_path(&clean).map_err(|e| e.to_string())?;
                let is_real_dir = std::fs::symlink_metadata(&clean)
                    .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir());
                if !is_real_dir || !clean.pop() {
                    return Err(format!(
                        "refusing parent traversal across non-directory or symlink: {}",
                        path.display()
                    ));
                }
            }
        }
    }
    storage::reject_symlink_path(&clean).map_err(|e| e.to_string())?;
    Ok(clean)
}

pub fn normalize_arch(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "x64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        _ => "",
    }
}

pub fn expected_service_binary_name(arch: &str) -> Option<&'static str> {
    match normalize_arch(arch) {
        "x86_64" => Some("cloak-check-linux-amd64"),
        "aarch64" => Some("cloak-check-linux-arm64"),
        _ => None,
    }
}

pub fn default_kernel_file_name(os: &str, arch: &str) -> &'static str {
    if os.eq_ignore_ascii_case("linux") && normalize_arch(arch) == "x86_64" {
        "vmlinux"
    } else {
        "Image"
    }
}

fn is_valid_https_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("https://")
        && trimmed.len() > "https://".len()
        && !trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F)
}

pub fn is_macos_arm64_pin(sha_lower: &str) -> bool {
    sha_lower == PINNED_KERNEL_SHA256
        || sha_lower == PINNED_BASE_INITRD_SHA256
        || sha_lower == PINNED_SERVICE_SHA256
}

fn service_path_matches_arch(rel: &str, norm_arch: &str) -> bool {
    let base = rel
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(rel)
        .to_ascii_lowercase();
    if base.contains("arm64") || base.contains("aarch64") {
        norm_arch == "aarch64"
    } else if base.contains("amd64") || base.contains("x86_64") || base.contains("x64") {
        norm_arch == "x86_64"
    } else {
        true
    }
}

/// Checks whether optional manifest `(declared_os, declared_arch)` values are compatible with
/// `(target_os, target_arch)`, returning `(compatible, explicit_both_matched)`.
pub fn target_matches(
    declared_os: Option<&str>,
    declared_arch: Option<&str>,
    target_os: &str,
    target_arch: &str,
) -> (bool, bool) {
    let norm_arch = normalize_arch(target_arch);
    let os_ok = declared_os
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.eq_ignore_ascii_case(target_os));
    let arch_ok = declared_arch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| !norm_arch.is_empty() && normalize_arch(s) == norm_arch);
    let compatible = os_ok.unwrap_or(true) && arch_ok.unwrap_or(true);
    let explicit_match = os_ok == Some(true) && arch_ok == Some(true);
    (compatible, explicit_match)
}

/// Parses and validates `linux_vm` guest artifact pins from `doc` for `(target_os, target_arch)`.
/// Returns `None` when pins are missing, malformed, scoped to another OS/arch, or collide with the
/// hardcoded macOS ARM64 digests on an incompatible target.
pub fn parse_manifest_guest_pins(
    doc: &ExecutionManifestDoc,
    manifest_path: PathBuf,
    target_os: &str,
    target_arch: &str,
) -> Option<ResolvedManifestGuestPins> {
    let norm_arch = normalize_arch(target_arch);
    let service_name = expected_service_binary_name(norm_arch)?;
    let (root_compat, root_explicit) = target_matches(
        doc.target_os.as_deref(),
        doc.target_arch.as_deref(),
        target_os,
        norm_arch,
    );
    if !root_compat {
        return None;
    }

    let is_macos_arm64 = target_os.eq_ignore_ascii_case("macos") && norm_arch == "aarch64";
    let vm_pack = doc.runtime_packs.iter().find(|p| p.id == "linux_vm");
    let mut pack_explicit = false;
    let mut has_published_pack_archive = false;
    if let Some(pack) = vm_pack {
        let (compat, explicit) = target_matches(
            pack.target_os.as_deref().or(doc.target_os.as_deref()),
            pack.target_arch.as_deref().or(doc.target_arch.as_deref()),
            target_os,
            norm_arch,
        );
        if !compat {
            return None;
        }
        pack_explicit = explicit;
        let has_core_parts =
            pack.parts.iter().any(|p| p == "kernel") && pack.parts.iter().any(|p| p == "initrd");
        let target_authorized = explicit || is_macos_arm64;
        has_published_pack_archive = target_authorized
            && has_core_parts
            && is_valid_https_url(&pack.archive_url)
            && is_valid_sha256_hex(&pack.archive_sha256);
    }

    let find_pin = |part: &str| -> Option<(&str, String)> {
        doc.pins
            .iter()
            .find(|p| p.part == part && is_safe_rel_path(&p.path) && is_valid_sha256_hex(&p.sha256))
            .map(|p| (p.path.as_str(), p.sha256.trim().to_ascii_lowercase()))
    };
    let (kernel_rel, kernel_sha) = find_pin("kernel")?;
    let (initrd_rel, initrd_sha) = find_pin("initrd")?;
    let (service_rel, service_sha) = find_pin("check_service")
        .filter(|(rel, _)| service_path_matches_arch(rel, norm_arch))
        .or_else(|| {
            doc.pins
                .iter()
                .find(|p| {
                    is_safe_rel_path(&p.path)
                        && is_valid_sha256_hex(&p.sha256)
                        && p.path
                            .rsplit(['/', '\\'])
                            .next()
                            .is_some_and(|base| base.eq_ignore_ascii_case(service_name))
                })
                .map(|p| (p.path.as_str(), p.sha256.trim().to_ascii_lowercase()))
        })?;
    let notebook_sha = find_pin("notebook").map(|(_, sha)| sha).unwrap_or_default();

    let explicit_target = root_explicit || pack_explicit;
    if !is_macos_arm64 && !explicit_target {
        return None;
    }
    if norm_arch == "x86_64"
        && (is_macos_arm64_pin(&kernel_sha)
            || is_macos_arm64_pin(&initrd_sha)
            || is_macos_arm64_pin(&service_sha))
    {
        return None;
    }

    Some(ResolvedManifestGuestPins {
        manifest_path,
        kernel_rel_path: kernel_rel.to_owned(),
        initrd_rel_path: initrd_rel.to_owned(),
        service_rel_path: service_rel.to_owned(),
        pins: GuestPackPins {
            kernel_sha256: kernel_sha,
            base_initrd_sha256: initrd_sha,
            service_sha256: service_sha,
            notebook_sha256: notebook_sha,
        },
        has_published_pack_archive,
    })
}

fn read_manifest_if_safe(path: &Path) -> Option<ExecutionManifestDoc> {
    storage::reject_symlink_path(path).ok()?;
    read_bounded_json::<ExecutionManifestDoc>(path, DEFAULT_JOURNAL_MAX_BYTES)
        .ok()
        .flatten()
}

enum BundledManifest {
    Absent,
    Invalid,
    Loaded(PathBuf, ExecutionManifestDoc),
}

fn load_bundled_manifest_doc() -> BundledManifest {
    let Some(raw) = locate_bundled_manifest(std::env::current_exe().ok().as_deref()) else {
        return BundledManifest::Absent;
    };
    let Ok(clean) = resolve_non_symlink_path(&raw) else {
        return BundledManifest::Invalid;
    };
    match read_manifest_if_safe(&clean) {
        Some(doc) => BundledManifest::Loaded(clean, doc),
        None => BundledManifest::Invalid,
    }
}

/// Locates and loads `linux_vm` guest pins from the bundled `manifest.json` (and in debug builds,
/// `<data_dir>/manifest.json` only when no bundled manifest file exists at all).
#[cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "windows", target_arch = "x86_64"),
))]
pub(super) fn load_manifest_guest_pins(
    data_dir: &Path,
    target_os: &str,
    target_arch: &str,
) -> Option<ResolvedManifestGuestPins> {
    match load_bundled_manifest_doc() {
        BundledManifest::Loaded(path, doc) => {
            return parse_manifest_guest_pins(&doc, path, target_os, target_arch);
        }
        BundledManifest::Invalid => return None,
        BundledManifest::Absent => {}
    }
    #[cfg(debug_assertions)]
    {
        let dev_path = data_dir.join("manifest.json");
        let doc = read_manifest_if_safe(&dev_path)?;
        parse_manifest_guest_pins(&doc, dev_path, target_os, target_arch)
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = data_dir;
        None
    }
}

/// Returns `true` when the read-only bundled `manifest.json` adjacent to `current_exe()` publishes
/// a pinned `linux_vm` download archive explicitly matching the current host OS and architecture.
/// Cached once per process so UI render paths never perform disk I/O.
pub fn bundled_manifest_has_matching_linux_vm_pack() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        let BundledManifest::Loaded(path, doc) = load_bundled_manifest_doc() else {
            return false;
        };
        parse_manifest_guest_pins(&doc, path, std::env::consts::OS, std::env::consts::ARCH)
            .is_some_and(|resolved| resolved.has_published_pack_archive)
    })
}

/// Checks uncompressed Linux kernel binary header magic against `target_arch` so an arm64 `Image`
/// or compressed `bzImage` cannot be passed to an x86_64 Firecracker/HCS bootloader (or vice versa).
pub fn validate_kernel_magic(bytes: &[u8], target_arch: &str) -> Result<(), String> {
    match normalize_arch(target_arch) {
        "x86_64" => {
            if bytes.len() < 20 {
                return Err("Linux x86_64 kernel image is truncated. No command ran.".into());
            }
            let is_elf64_le = &bytes[..4] == b"\x7fELF" && bytes[4] == 2 && bytes[5] == 1;
            let machine = u16::from_le_bytes([bytes[18], bytes[19]]);
            if !is_elf64_le || machine != 0x003E {
                return Err(concat!(
                    "Expected an uncompressed x86_64 ELF Linux kernel (vmlinux), ",
                    "not a compressed bzImage or arm64 Image. No command ran."
                )
                .into());
            }
            Ok(())
        }
        "aarch64" => {
            if bytes.len() < 64 || &bytes[56..60] != b"ARMd" {
                return Err(concat!(
                    "Expected an uncompressed aarch64 Linux kernel (Image with ARMd header). ",
                    "No command ran."
                )
                .into());
            }
            Ok(())
        }
        _ => Err(format!(
            "Unsupported guest architecture '{target_arch}'. No command ran."
        )),
    }
}

/// Strictly verifies a helper binary before spawning: refuses symlinks, requires an explicit
/// SHA-256 pin in `manifest_path`, and invokes `verify_sidecar_before_spawn` (which adds
/// offline-safe `WinVerifyTrust` on signed Windows release builds).
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "windows", target_arch = "x86_64"),
))]
pub(super) fn verify_helper_binary_strict(
    helper: &Path,
    manifest_path: &Path,
    label: &str,
) -> Result<(), String> {
    storage::reject_symlink_path(helper)
        .map_err(|e| format!("Refused symlinked {label}: {e}. No command ran."))?;
    storage::reject_symlink_path(manifest_path)
        .map_err(|e| format!("Refused symlinked manifest while checking {label}: {e}."))?;
    verify_sidecar_against_manifest(helper, manifest_path)
        .map_err(|e| format!("{label} failed manifest SHA-256 verification: {e}."))?;
    verify_sidecar_before_spawn(helper)
        .map_err(|e| format!("{label} failed integrity verification: {e}."))?;
    Ok(())
}

/// Extracts the single final filename from a validated manifest relative path.
#[cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "windows", target_arch = "x86_64"),
))]
pub(super) fn leaf_file_name(rel_path: &str, fallback: &str) -> String {
    Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .unwrap_or(fallback)
        .to_owned()
}
