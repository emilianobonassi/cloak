//! Lossless, non-destructive, resumable legacy migrator across macOS, Windows, and Linux
//! (PRD Rev 1 §11.2).
//!
//! Guarantees:
//! - Read-only dry-run inventory touches zero bytes on the source store.
//! - Never generates a replacement key over an unreadable or locked store.
//! - Rejects overlapping (`source_dir` / `target_root`) paths and missing source stores.
//! - Uses OS-released advisory locks (`std::fs::File::try_lock`) so a crash/SIGKILL never
//!   permanently bricks resume or rollback.
//! - Verifies full SHA-256 content hashes before and after staging, re-verifies every
//!   previously completed staged file on resume, and preserves generational rollback snapshots
//!   plus prior `active-store-pointer.kv.prev` backups.
//! - Never duplicates local model weights, never exports wallet secrets, and never rolls back
//!   real spend ledgers, approval nonces, or completed key rotations.

use crate::{PlatformError, SecretVault, base64_encode, now_unix_secs, sha256_bytes, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MIGRATION_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyKeychainEntrySpec {
    pub id: &'static str,
    pub service: &'static str,
    pub account: &'static str,
    pub category: &'static str,
    pub sensitive_wallet: bool,
}

const fn kc(
    id: &'static str,
    service: &'static str,
    account: &'static str,
    category: &'static str,
    sensitive_wallet: bool,
) -> LegacyKeychainEntrySpec {
    LegacyKeychainEntrySpec {
        id,
        service,
        account,
        category,
        sensitive_wallet,
    }
}

pub const MACOS_CONVERSATION_KEYCHAIN: LegacyKeychainEntrySpec = kc(
    "conversations_key",
    "sh.regents.cloak.conversations",
    "conversations",
    "Chat History",
    false,
);

/// Exact 14 macOS provider Keychain services from `app/Sources/CloakChat/Keychain.swift`.
pub const MACOS_PROVIDER_KEYCHAIN_SERVICES: &[LegacyKeychainEntrySpec] = &[
    kc(
        "near",
        "sh.regents.cloak.near",
        "near",
        "Cloud Provider",
        false,
    ),
    kc(
        "venice",
        "sh.regents.cloak.venice",
        "venice",
        "Cloud Provider",
        false,
    ),
    kc(
        "surplus",
        "sh.regents.cloak.surplus",
        "surplus",
        "Cloud Provider",
        false,
    ),
    kc(
        "prime",
        "sh.regents.cloak.prime",
        "prime_inference",
        "Cloud Provider",
        false,
    ),
    kc(
        "openrouter",
        "sh.regents.cloak.openrouter",
        "openrouter",
        "Cloud Provider",
        false,
    ),
    kc(
        "engy",
        "sh.regents.cloak.engy",
        "engy",
        "Cloud Provider",
        false,
    ),
    kc(
        "deepinfra",
        "sh.regents.cloak.deepinfra",
        "deepinfra",
        "Cloud Provider",
        false,
    ),
    kc(
        "akashml",
        "sh.regents.cloak.akashml",
        "akashml",
        "Cloud Provider",
        false,
    ),
    kc(
        "malibu",
        "sh.regents.cloak.malibu",
        "malibu",
        "Cloud Provider",
        false,
    ),
    kc(
        "malibu_invite",
        "sh.regents.cloak.malibu.invite",
        "malibu_invite",
        "Cloud Provider",
        false,
    ),
    kc(
        "phala",
        "sh.regents.cloak.phala",
        "phala",
        "Cloud Provider",
        false,
    ),
    kc(
        "chutes",
        "sh.regents.cloak.chutes",
        "chutes",
        "Cloud Provider",
        false,
    ),
    kc(
        "pearl",
        "sh.regents.cloak.pearl",
        "pearl",
        "Cloud Provider",
        false,
    ),
    kc(
        "marimohub",
        "sh.regents.cloak.marimohub",
        "marimohub",
        "Notebook Hub",
        false,
    ),
];

/// macOS custody & vault Keychain services matching real Swift Keychain namespaces.
///
/// Account conventions:
/// - `""`: service-only lookup (EVM wallets store the `0x...` address as `kSecAttrAccount`).
/// - `"@profile_b64"`: `base64(SHA256(support_dir))` (`ShieldedWalletVault.swift`).
/// - `"@seed_b64"` / `"@dbkey_b64"`: `"seed.<b64>"` / `"dbkey.<b64>"` (`ZcashWalletVault` / `AztecWalletVault`).
pub const MACOS_VAULT_KEYCHAIN_SERVICES: &[LegacyKeychainEntrySpec] = &[
    kc(
        "shielded_evm",
        "sh.regents.cloak.shielded-wallet",
        "@profile_b64",
        "Private Funds · EVM (SE)",
        true,
    ),
    kc(
        "zcash_mainnet",
        "sh.regents.cloak.zcash-wallet.mainnet",
        "@seed_b64",
        "Private Funds · Zcash Mainnet",
        true,
    ),
    kc(
        "zcash_testnet",
        "sh.regents.cloak.zcash-wallet.testnet",
        "@seed_b64",
        "Private Funds · Zcash Testnet",
        true,
    ),
    kc(
        "regents_account",
        "sh.regents.cloak.regents-account",
        "regents-account-session-v1",
        "Regents Account",
        false,
    ),
    kc(
        "payment_disk",
        "sh.regents.cloak.paydisk",
        "payment disk",
        "Sealed Payment Disk",
        true,
    ),
    kc(
        "remote_wallet",
        "sh.regents.cloak.wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "venice_wallet",
        "sh.regents.cloak.venice-wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "surplus_wallet",
        "sh.regents.cloak.surplus-wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "arc_wallet",
        "sh.regents.cloak.arc-wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "taskmarket_wallet",
        "sh.regents.cloak.taskmarket-wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "opengradient_wallet",
        "sh.regents.cloak.opengradient-wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "arkhai_wallet",
        "sh.regents.cloak.arkhai-wallet",
        "",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "seal_wallet",
        "sh.regents.cloak.seal-sepolia-wallet",
        "",
        "Private Funds · SEAL Sepolia",
        true,
    ),
    kc(
        "aztec_testnet",
        "sh.regents.cloak.aztec-wallet.testnet",
        "@dbkey_b64",
        "Private Funds · Aztec Testnet",
        true,
    ),
    kc(
        "aztec_mainnet",
        "sh.regents.cloak.aztec-wallet.mainnet",
        "@dbkey_b64",
        "Private Funds · Aztec Mainnet",
        true,
    ),
    kc(
        "zama_sepolia",
        "sh.regents.cloak.zama-wallet.sepolia",
        "zama-relayer-api-key",
        "Private Funds · Zama Sepolia",
        true,
    ),
    kc(
        "zama_mainnet",
        "sh.regents.cloak.zama-wallet.ethereumMainnet",
        "zama-relayer-api-key",
        "Private Funds · Zama Mainnet",
        true,
    ),
];

pub const WIN_LINUX_LEGACY_FILES: &[(&str, &str, bool)] = &[
    (
        "chat-history.sqlite3",
        "Encrypted chat history SQLite",
        false,
    ),
    ("config.json", "Cloak settings & firewall snapshot", false),
    (
        "credentials.enc",
        "Encrypted provider credentials & wallets",
        true,
    ),
    (
        "spend-ledger.json",
        "Durable micro-USD spend ledger (non-rollback)",
        true,
    ),
    ("ai-profile.json", "Local AI Profile & memory", false),
    ("models", "Local GGUF weights (reused in place)", false),
    ("offline-data", "Offline packs (reused in place)", false),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LegacySourcePlatform {
    MacOs,
    Windows,
    Linux,
}

impl LegacySourcePlatform {
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::Linux
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MacOs => "macOS (Swift 0.11.x)",
            Self::Windows => "Windows (Tauri 0.11.x)",
            Self::Linux => "Linux (Tauri 0.11.x)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyAvailability {
    PresentReadable,
    AbsentEmptyStore,
    MissingWithSealedData,
    LockedOrUnreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MigrationUnitAction {
    MigrateCopy,
    ReuseInPlace,
    PreserveReferenceOnly,
    HaltUnreadable,
    SkipAbsent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationArtifactItem {
    pub id: String,
    pub rel_path: Option<String>,
    pub source_sha256: Option<String>,
    pub label: String,
    pub category: String,
    pub action: MigrationUnitAction,
    pub record_count: usize,
    pub unreadable_count: usize,
    pub bytes: u64,
    pub non_rollback_ledger: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationInventory {
    pub schema_version: u32,
    pub platform: LegacySourcePlatform,
    pub source_exists: bool,
    pub source_digest: String,
    pub dev_namespace: bool,
    pub key_availability: KeyAvailability,
    pub sealed_conversation_count: usize,
    pub unreadable_record_count: usize,
    pub provider_key_count: usize,
    pub vault_reference_count: usize,
    pub estimated_copy_bytes: u64,
    pub reused_in_place_bytes: u64,
    pub safe_to_proceed: bool,
    pub blocking_reason: Option<String>,
    pub items: Vec<MigrationArtifactItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MigrationPhase {
    Idle,
    LockAcquired,
    Inventoried,
    SnapshotProtected,
    Migrating,
    Verifying,
    PointerSwitched,
    RolledBack,
    FailedPreservingSource,
}

impl MigrationPhase {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::LockAcquired => "Lock acquired",
            Self::Inventoried => "Inventoried (read-only)",
            Self::SnapshotProtected => "Snapshot protected",
            Self::Migrating => "Migrating",
            Self::Verifying => "Verifying SHA-256",
            Self::PointerSwitched => "Verified & switched",
            Self::RolledBack => "Rolled back",
            Self::FailedPreservingSource => "Halted (source preserved)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationCheckpoint {
    pub schema_version: u32,
    pub run_id: String,
    pub phase: MigrationPhase,
    pub generation: u64,
    pub source_dir: String,
    pub source_digest: String,
    pub completed_unit_ids: Vec<String>,
    pub completed_digests: BTreeMap<String, String>,
    pub preserved_unreadable_ids: Vec<String>,
    pub non_rollback_ledgers: Vec<String>,
    pub snapshot_dir: String,
    pub active_pointer_switched: bool,
    pub updated_at_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationExecutionConfig {
    pub source_dir: PathBuf,
    pub target_dir: PathBuf,
    pub platform: LegacySourcePlatform,
    pub dev_namespace: bool,
    pub allow_resume: bool,
    pub dry_run_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationRunReport {
    pub phase: MigrationPhase,
    pub inventory: MigrationInventory,
    pub checkpoint: Option<MigrationCheckpoint>,
    pub verified_record_count: usize,
    pub preserved_unreadable_count: usize,
    pub source_preserved_untouched: bool,
    pub rollback_available: bool,
    pub summary: String,
}

/// Exclusive OS-released advisory lock (`File::try_lock`) so a crash or SIGKILL never
/// strands a stale `migration.lock` file and permanently bricks resume or rollback.
struct MigrationLockGuard {
    file: File,
}

impl MigrationLockGuard {
    fn acquire(dir: &Path) -> Result<Self, PlatformError> {
        fs::create_dir_all(dir)
            .map_err(|e| PlatformError::Storage(format!("create migration dir: {e}")))?;
        let path = dir.join("migration.lock");
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| PlatformError::Storage(format!("open migration lock: {e}")))?;
        if file.try_lock().is_err() {
            return Err(PlatformError::Storage(
                "another active migration writer already holds migration.lock".into(),
            ));
        }
        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        let _ = writeln!(
            file,
            "pid={}\ncreated_at={}",
            std::process::id(),
            now_unix_secs()
        );
        let _ = file.sync_all();
        Ok(Self { file })
    }
}

impl Drop for MigrationLockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub struct LegacyMigrator;

impl LegacyMigrator {
    /// Strictly read-only dry-run inventory (zero writes to source, zero key generation).
    pub fn dry_run_inventory(
        source_dir: &Path,
        platform: LegacySourcePlatform,
        dev_namespace: bool,
        vault: &dyn SecretVault,
    ) -> MigrationInventory {
        let mut items = Vec::new();
        let (mut convs, mut unreadable, mut prov_keys, mut vault_refs) = (0, 0, 0, 0);
        let (mut copy_bytes, mut reuse_bytes) = (0u64, 0u64);
        let mut key_availability;
        let mut blocking_reason = None;
        let profile_b64 = macos_profile_hash_b64(source_dir);

        match platform {
            LegacySourcePlatform::MacOs => {
                // Real macOS uses lowercase `conversations/` (`Manifest.swift:205`); fall back to
                // `Conversations/` only when lowercase is absent (avoids double-counting on APFS).
                let (conv_rel_dir, conv_files) = scan_subdir_ext_readonly(
                    source_dir,
                    "conversations",
                    "Conversations",
                    "conversation",
                );
                convs = conv_files.len();
                key_availability = probe_key_readonly(
                    vault,
                    MACOS_CONVERSATION_KEYCHAIN.service,
                    MACOS_CONVERSATION_KEYCHAIN.account,
                    convs > 0,
                );
                let conv_action = match key_availability {
                    KeyAvailability::PresentReadable => MigrationUnitAction::MigrateCopy,
                    KeyAvailability::AbsentEmptyStore => MigrationUnitAction::SkipAbsent,
                    KeyAvailability::MissingWithSealedData
                    | KeyAvailability::LockedOrUnreadable => {
                        unreadable += convs;
                        blocking_reason = Some(
                            concat!(
                                "Sealed conversations exist while Keychain key is locked or missing; ",
                                "source preserved without generating a new key."
                            )
                            .into(),
                        );
                        MigrationUnitAction::HaltUnreadable
                    }
                };
                if conv_files.is_empty() {
                    items.push(MigrationArtifactItem {
                        id: "macos.conversations".into(),
                        rel_path: None,
                        source_sha256: None,
                        label: "Sealed .conversation files".into(),
                        category: "Chat History".into(),
                        action: conv_action,
                        record_count: 0,
                        unreadable_count: 0,
                        bytes: 0,
                        non_rollback_ledger: false,
                        note: "ChaCha20-Poly1305 files authenticated by UUID.".into(),
                    });
                } else {
                    for file in conv_files {
                        if conv_action == MigrationUnitAction::MigrateCopy {
                            copy_bytes = copy_bytes.saturating_add(file.bytes);
                        }
                        let unreadable_one =
                            usize::from(conv_action == MigrationUnitAction::HaltUnreadable);
                        items.push(MigrationArtifactItem {
                            id: format!("macos.conv.{}", file.name),
                            rel_path: Some(format!("{conv_rel_dir}/{}", file.name)),
                            source_sha256: file.sha256,
                            label: format!("Sealed conversation: {}", file.name),
                            category: "Chat History".into(),
                            action: conv_action,
                            record_count: 1,
                            unreadable_count: unreadable_one,
                            bytes: file.bytes,
                            non_rollback_ledger: false,
                            note: "ChaCha20-Poly1305 file authenticated by UUID.".into(),
                        });
                    }
                }

                for (is_vault, specs) in [
                    (false, MACOS_PROVIDER_KEYCHAIN_SERVICES),
                    (true, MACOS_VAULT_KEYCHAIN_SERVICES),
                ] {
                    for spec in specs {
                        let acct = resolve_macos_account(spec.account, &profile_b64);
                        match vault.has_secret_non_interactive(spec.service, &acct) {
                            Ok(true) => {
                                if is_vault {
                                    vault_refs += 1;
                                } else {
                                    prov_keys += 1;
                                }
                                items.push(MigrationArtifactItem {
                                    id: format!(
                                        "macos.{}.{}",
                                        if is_vault { "vault" } else { "keychain" },
                                        spec.id
                                    ),
                                    rel_path: None,
                                    source_sha256: None,
                                    label: if is_vault {
                                        spec.category.into()
                                    } else {
                                        format!("Provider key: {}", spec.id)
                                    },
                                    category: if is_vault {
                                        "Custody & Vaults"
                                    } else {
                                        spec.category
                                    }
                                    .into(),
                                    action: MigrationUnitAction::PreserveReferenceOnly,
                                    record_count: 1,
                                    unreadable_count: 0,
                                    bytes: 0,
                                    non_rollback_ledger: spec.sensitive_wallet,
                                    note: format!(
                                        "Preserved in OS Keychain ('{}') without exporting secrets.",
                                        spec.service
                                    ),
                                });
                            }
                            Ok(false) => {}
                            Err(PlatformError::StoreLocked(_))
                            | Err(PlatformError::AuthDenied(_)) => {
                                unreadable += 1;
                                key_availability = KeyAvailability::LockedOrUnreadable;
                                if blocking_reason.is_none() {
                                    blocking_reason = Some(
                                        "macOS Keychain is locked or denied; unlock before migrating keys or vaults."
                                            .into(),
                                    );
                                }
                                items.push(MigrationArtifactItem {
                                    id: format!(
                                        "macos.{}.{}",
                                        if is_vault { "vault" } else { "keychain" },
                                        spec.id
                                    ),
                                    rel_path: None,
                                    source_sha256: None,
                                    label: format!("Locked Keychain: {}", spec.id),
                                    category: spec.category.into(),
                                    action: MigrationUnitAction::HaltUnreadable,
                                    record_count: 1,
                                    unreadable_count: 1,
                                    bytes: 0,
                                    non_rollback_ledger: spec.sensitive_wallet,
                                    note: "Keychain locked or denied; untouched.".into(),
                                });
                            }
                            Err(err) => {
                                unreadable += 1;
                                key_availability = KeyAvailability::LockedOrUnreadable;
                                if blocking_reason.is_none() {
                                    blocking_reason = Some(format!(
                                        "macOS Keychain probe failed for '{}': {err}",
                                        spec.id
                                    ));
                                }
                                items.push(MigrationArtifactItem {
                                    id: format!(
                                        "macos.{}.{}",
                                        if is_vault { "vault" } else { "keychain" },
                                        spec.id
                                    ),
                                    rel_path: None,
                                    source_sha256: None,
                                    label: format!("Unreadable Keychain: {}", spec.id),
                                    category: spec.category.into(),
                                    action: MigrationUnitAction::HaltUnreadable,
                                    record_count: 1,
                                    unreadable_count: 1,
                                    bytes: 0,
                                    non_rollback_ledger: spec.sensitive_wallet,
                                    note: format!("Keychain probe failed ({err}); untouched."),
                                });
                            }
                        }
                    }
                }

                let fixture_plist = source_dir.join("sh.regents.cloak.plist");
                let plist_opt = if is_regular_non_symlink(&fixture_plist) {
                    Some(fixture_plist)
                } else if cfg!(target_os = "macos") {
                    macos_user_defaults_plist_path().filter(|p| is_regular_non_symlink(p))
                } else {
                    None
                };
                if let Some(plist) = plist_opt {
                    let b = file_len(&plist);
                    copy_bytes = copy_bytes.saturating_add(b);
                    items.push(MigrationArtifactItem {
                        id: "macos.user_defaults".into(),
                        rel_path: Some("sh.regents.cloak.plist".into()),
                        source_sha256: sha256_file(&plist).ok(),
                        label: "UserDefaults preferences".into(),
                        category: "Settings".into(),
                        action: MigrationUnitAction::MigrateCopy,
                        record_count: 1,
                        unreadable_count: 0,
                        bytes: b,
                        non_rollback_ledger: false,
                        note: "Maps AppSettings.Key preferences transactionally.".into(),
                    });
                }
                let models_dir = if source_dir.join("models").is_dir() {
                    source_dir.join("models")
                } else {
                    source_dir.join("Models")
                };
                let mb = dir_bytes(&models_dir);
                if mb > 0 {
                    reuse_bytes = reuse_bytes.saturating_add(mb);
                    items.push(MigrationArtifactItem {
                        id: "macos.models".into(),
                        rel_path: None,
                        source_sha256: None,
                        label: "Local model weights".into(),
                        category: "Local Models".into(),
                        action: MigrationUnitAction::ReuseInPlace,
                        record_count: 1,
                        unreadable_count: 0,
                        bytes: mb,
                        non_rollback_ledger: false,
                        note: "Reused in place with zero duplication.".into(),
                    });
                }
            }
            LegacySourcePlatform::Windows | LegacySourcePlatform::Linux => {
                let has_db = source_dir.join("chat-history.sqlite3").is_file();
                let has_creds = source_dir.join("credentials.enc").is_file();
                key_availability = probe_key_readonly(
                    vault,
                    "sh.regents.cloak.master",
                    "chat_history",
                    has_db || has_creds,
                );
                let key_blocked = matches!(
                    key_availability,
                    KeyAvailability::LockedOrUnreadable | KeyAvailability::MissingWithSealedData
                );
                for &(rel, desc, sensitive) in WIN_LINUX_LEGACY_FILES {
                    let full = source_dir.join(rel);
                    let exists = full.exists();
                    let is_weights = matches!(rel, "models" | "offline-data");
                    let bytes = if full.is_dir() {
                        dir_bytes(&full)
                    } else {
                        file_len(&full)
                    };
                    let mut action = if !exists {
                        MigrationUnitAction::SkipAbsent
                    } else if is_weights {
                        reuse_bytes = reuse_bytes.saturating_add(bytes);
                        MigrationUnitAction::ReuseInPlace
                    } else if sensitive {
                        vault_refs += 1;
                        MigrationUnitAction::PreserveReferenceOnly
                    } else {
                        copy_bytes = copy_bytes.saturating_add(bytes);
                        MigrationUnitAction::MigrateCopy
                    };
                    let mut bad = 0;
                    if matches!(rel, "chat-history.sqlite3" | "credentials.enc") && exists {
                        if rel == "chat-history.sqlite3" {
                            convs = 1;
                        }
                        if key_blocked {
                            action = MigrationUnitAction::HaltUnreadable;
                            bad = 1;
                            unreadable += 1;
                            if blocking_reason.is_none() {
                                blocking_reason = Some(format!(
                                    "Encrypted {rel} found while OS secret store is locked or missing; source preserved."
                                ));
                            }
                        }
                    }
                    let src_hash = if action == MigrationUnitAction::MigrateCopy && full.is_file() {
                        sha256_file(&full).ok()
                    } else {
                        None
                    };
                    items.push(MigrationArtifactItem {
                        id: format!("winlinux.{rel}"),
                        rel_path: (exists && !full.is_dir()).then(|| rel.into()),
                        source_sha256: src_hash,
                        label: rel.into(),
                        category: desc.into(),
                        action,
                        record_count: usize::from(exists),
                        unreadable_count: bad,
                        bytes,
                        non_rollback_ledger: rel == "spend-ledger.json",
                        note: desc.into(),
                    });
                }
            }
        }

        let source_digest = compute_inventory_digest(&items);
        MigrationInventory {
            schema_version: MIGRATION_SCHEMA_VERSION,
            platform,
            source_exists: source_dir.is_dir(),
            source_digest,
            dev_namespace,
            key_availability,
            sealed_conversation_count: convs,
            unreadable_record_count: unreadable,
            provider_key_count: prov_keys,
            vault_reference_count: vault_refs,
            estimated_copy_bytes: copy_bytes,
            reused_in_place_bytes: reuse_bytes,
            safe_to_proceed: blocking_reason.is_none(),
            blocking_reason,
            items,
        }
    }

    pub fn execute_transactional(
        cfg: &MigrationExecutionConfig,
        vault: &dyn SecretVault,
    ) -> Result<MigrationRunReport, PlatformError> {
        let inventory =
            Self::dry_run_inventory(&cfg.source_dir, cfg.platform, cfg.dev_namespace, vault);
        if cfg.dry_run_only {
            return Ok(MigrationRunReport {
                phase: MigrationPhase::Inventoried,
                verified_record_count: 0,
                preserved_unreadable_count: inventory.unreadable_record_count,
                source_preserved_untouched: true,
                rollback_available: false,
                summary: "Read-only dry-run inventory complete (zero files written).".into(),
                inventory,
                checkpoint: None,
            });
        }
        if !inventory.source_exists {
            return Ok(MigrationRunReport {
                phase: MigrationPhase::FailedPreservingSource,
                verified_record_count: 0,
                preserved_unreadable_count: 0,
                source_preserved_untouched: true,
                rollback_available: false,
                summary: "Legacy source directory does not exist; no migration pointer switched."
                    .into(),
                inventory,
                checkpoint: None,
            });
        }
        if !inventory.safe_to_proceed {
            return Ok(MigrationRunReport {
                phase: MigrationPhase::FailedPreservingSource,
                verified_record_count: 0,
                preserved_unreadable_count: inventory.unreadable_record_count,
                source_preserved_untouched: true,
                rollback_available: false,
                summary: inventory
                    .blocking_reason
                    .clone()
                    .unwrap_or_else(|| "Migration halted safely to preserve source.".into()),
                inventory,
                checkpoint: None,
            });
        }

        let target_root = if cfg.dev_namespace {
            cfg.target_dir.join("dev-migration-trial")
        } else {
            cfg.target_dir.clone()
        };
        if paths_overlap(&cfg.source_dir, &target_root) {
            return Err(PlatformError::InvalidInput(
                "migration target directory must be disjoint from source directory".into(),
            ));
        }

        let _lock = MigrationLockGuard::acquire(&target_root)?;
        let cp_path = target_root.join("migration-checkpoint.kv");
        let staged_dir = target_root.join("staged");
        let source_canon = canonical_path_string(&cfg.source_dir);

        let prev_cp = if cp_path.is_file() {
            read_checkpoint(&cp_path)
        } else {
            None
        };
        let next_gen = prev_cp
            .as_ref()
            .map(|c| c.generation.saturating_add(1))
            .unwrap_or(1);
        let snapshot_dir = target_root.join(format!("rollback-snapshot-gen-{next_gen}"));
        fs::create_dir_all(&snapshot_dir)
            .and_then(|_| fs::create_dir_all(&staged_dir))
            .map_err(|e| PlatformError::Storage(format!("prepare migration dirs: {e}")))?;

        let can_resume = cfg.allow_resume
            && prev_cp.as_ref().is_some_and(|prev| {
                prev.phase != MigrationPhase::RolledBack
                    && prev.source_dir == source_canon
                    && prev.source_digest == inventory.source_digest
            });
        let mut cp = if can_resume {
            let mut resumed = prev_cp.expect("checked");
            resumed.generation = next_gen;
            resumed.snapshot_dir = snapshot_dir.to_string_lossy().into_owned();
            resumed
        } else {
            let mut fresh = new_checkpoint(&snapshot_dir, &source_canon, &inventory.source_digest);
            fresh.generation = next_gen;
            fresh
        };
        cp.phase = MigrationPhase::SnapshotProtected;
        cp.non_rollback_ledgers = inventory
            .items
            .iter()
            .filter(|i| i.non_rollback_ledger)
            .map(|i| i.id.clone())
            .collect();
        cp.updated_at_unix = now_unix_secs();
        write_checkpoint_atomic(&cp_path, &cp)?;
        write_text_atomic(
            &snapshot_dir.join("inventory-snapshot.kv"),
            &format_inventory_snapshot(&inventory),
        )?;

        cp.phase = MigrationPhase::Migrating;
        write_checkpoint_atomic(&cp_path, &cp)?;

        let mut verified_records = 0usize;
        for item in &inventory.items {
            if cp.completed_unit_ids.contains(&item.id)
                && is_resumed_unit_intact(item, &staged_dir, &cp)
            {
                verified_records = verified_records.saturating_add(item.record_count);
                continue;
            }
            cp.completed_unit_ids.retain(|id| id != &item.id);
            cp.completed_digests.remove(&item.id);

            match item.action {
                MigrationUnitAction::MigrateCopy => {
                    let Some(rel) = item.rel_path.as_deref() else {
                        return Err(PlatformError::Storage(format!(
                            "migration copy unit '{}' is missing relative path",
                            item.id
                        )));
                    };
                    let Some(expected_sha) = item.source_sha256.as_deref() else {
                        return Err(PlatformError::Storage(format!(
                            "migration copy unit '{}' is missing source SHA-256 digest",
                            item.id
                        )));
                    };
                    let src = if item.id == "macos.user_defaults"
                        && !is_regular_non_symlink(&cfg.source_dir.join(rel))
                    {
                        macos_user_defaults_plist_path().unwrap_or_else(|| cfg.source_dir.join(rel))
                    } else {
                        cfg.source_dir.join(rel)
                    };
                    let before_sha = sha256_file(&src).ok();
                    if before_sha.as_deref() != Some(expected_sha) || file_len(&src) != item.bytes {
                        cp.phase = MigrationPhase::FailedPreservingSource;
                        write_checkpoint_atomic(&cp_path, &cp)?;
                        let ptr_exists = target_root.join("active-store-pointer.kv").is_file();
                        return Ok(MigrationRunReport {
                            phase: MigrationPhase::FailedPreservingSource,
                            verified_record_count: verified_records,
                            preserved_unreadable_count: cp.preserved_unreadable_ids.len(),
                            source_preserved_untouched: true,
                            rollback_available: cp.active_pointer_switched || ptr_exists,
                            summary: format!(
                                "Source file '{rel}' changed during migration (SHA-256 mismatch); halted preserving source."
                            ),
                            inventory,
                            checkpoint: Some(cp),
                        });
                    }
                    let dst = staged_dir.join(rel);
                    copy_file_atomic(&src, &dst)?;
                    let dst_sha = sha256_file(&dst)?;
                    let after_src_sha = sha256_file(&src)?;
                    if dst_sha != expected_sha
                        || after_src_sha != expected_sha
                        || file_len(&dst) != item.bytes
                    {
                        let _ = fs::remove_file(&dst);
                        cp.phase = MigrationPhase::FailedPreservingSource;
                        write_checkpoint_atomic(&cp_path, &cp)?;
                        return Err(PlatformError::Storage(format!(
                            "staged SHA-256 content verification mismatch for '{rel}'"
                        )));
                    }
                    verified_records = verified_records.saturating_add(item.record_count);
                    cp.completed_unit_ids.push(item.id.clone());
                    cp.completed_digests.insert(item.id.clone(), dst_sha);
                    cp.updated_at_unix = now_unix_secs();
                    write_checkpoint_atomic(&cp_path, &cp)?;
                }
                MigrationUnitAction::ReuseInPlace | MigrationUnitAction::PreserveReferenceOnly => {
                    verified_records = verified_records.saturating_add(item.record_count);
                    cp.completed_unit_ids.push(item.id.clone());
                    cp.updated_at_unix = now_unix_secs();
                    write_checkpoint_atomic(&cp_path, &cp)?;
                }
                MigrationUnitAction::HaltUnreadable => {
                    cp.preserved_unreadable_ids.push(item.id.clone());
                    cp.phase = MigrationPhase::FailedPreservingSource;
                    write_checkpoint_atomic(&cp_path, &cp)?;
                    let ptr_exists = target_root.join("active-store-pointer.kv").is_file();
                    return Ok(MigrationRunReport {
                        phase: MigrationPhase::FailedPreservingSource,
                        verified_record_count: verified_records,
                        preserved_unreadable_count: cp.preserved_unreadable_ids.len(),
                        source_preserved_untouched: true,
                        rollback_available: cp.active_pointer_switched || ptr_exists,
                        summary: "Migration paused on unreadable item; source preserved.".into(),
                        inventory,
                        checkpoint: Some(cp),
                    });
                }
                MigrationUnitAction::SkipAbsent => {}
            }
        }

        cp.phase = MigrationPhase::Verifying;
        write_checkpoint_atomic(&cp_path, &cp)?;

        // Preserve any previous active pointer atomically before switching generations.
        let ptr_path = target_root.join("active-store-pointer.kv");
        if ptr_path.is_file() {
            let prev_body = fs::read_to_string(&ptr_path)
                .map_err(|e| PlatformError::Storage(format!("read prior pointer: {e}")))?;
            write_text_atomic(
                &target_root.join("active-store-pointer.kv.prev"),
                &prev_body,
            )?;
            write_text_atomic(
                &snapshot_dir.join("previous-active-store-pointer.kv"),
                &prev_body,
            )?;
        }

        let pointer_body = format!(
            concat!(
                "schema_version={}\nrun_id={}\ngeneration={}\n",
                "source_digest={}\nverified_records={}\nswitched_at_unix={}\n"
            ),
            MIGRATION_SCHEMA_VERSION,
            cp.run_id,
            cp.generation,
            cp.source_digest,
            verified_records,
            now_unix_secs()
        );
        write_text_atomic(&ptr_path, &pointer_body)?;

        cp.phase = MigrationPhase::PointerSwitched;
        cp.active_pointer_switched = true;
        cp.updated_at_unix = now_unix_secs();
        write_checkpoint_atomic(&cp_path, &cp)?;

        Ok(MigrationRunReport {
            phase: MigrationPhase::PointerSwitched,
            verified_record_count: verified_records,
            preserved_unreadable_count: cp.preserved_unreadable_ids.len(),
            source_preserved_untouched: true,
            rollback_available: true,
            summary: format!(
                "SHA-256 verified and migrated {verified_records} item(s); generational rollback snapshot gen-{} retained.",
                cp.generation
            ),
            inventory,
            checkpoint: Some(cp),
        })
    }

    /// Reverts the active store pointer (restoring `.prev` when upgrading across generations)
    /// while preserving non-rollback spend/approval/key ledgers and generational snapshots.
    pub fn rollback_active_pointer(
        target_dir: &Path,
    ) -> Result<MigrationCheckpoint, PlatformError> {
        Self::rollback_active_pointer_in(target_dir, false)
    }

    pub fn rollback_active_pointer_in(
        target_dir: &Path,
        dev_namespace: bool,
    ) -> Result<MigrationCheckpoint, PlatformError> {
        let target_root = if dev_namespace {
            target_dir.join("dev-migration-trial")
        } else {
            target_dir.to_path_buf()
        };
        let target_dir = target_root.as_path();
        let _lock = MigrationLockGuard::acquire(target_dir)?;
        let cp_path = target_dir.join("migration-checkpoint.kv");
        let mut cp = read_checkpoint(&cp_path)
            .ok_or_else(|| PlatformError::Storage("no migration checkpoint found".into()))?;
        if cp.phase == MigrationPhase::RolledBack {
            return Err(PlatformError::Storage(
                "migration checkpoint is already rolled back".into(),
            ));
        }
        let ptr = target_dir.join("active-store-pointer.kv");
        if !cp.active_pointer_switched && !ptr.is_file() {
            return Err(PlatformError::Storage(
                "cannot roll back: active store pointer was never switched".into(),
            ));
        }
        let prev_ptr = target_dir.join("active-store-pointer.kv.prev");
        if prev_ptr.is_file() {
            let prev_body = fs::read_to_string(&prev_ptr)
                .map_err(|e| PlatformError::Storage(format!("read previous pointer: {e}")))?;
            write_text_atomic(&ptr, &prev_body)?;
            let _ = fs::remove_file(&prev_ptr);
        } else if ptr.exists() {
            fs::remove_file(&ptr)
                .map_err(|e| PlatformError::Storage(format!("remove active pointer: {e}")))?;
        }
        cp.phase = MigrationPhase::RolledBack;
        cp.active_pointer_switched = false;
        cp.generation = cp.generation.saturating_add(1);
        cp.updated_at_unix = now_unix_secs();
        write_checkpoint_atomic(&cp_path, &cp)?;
        Ok(cp)
    }
}

fn is_resumed_unit_intact(
    item: &MigrationArtifactItem,
    staged_dir: &Path,
    cp: &MigrationCheckpoint,
) -> bool {
    if item.action != MigrationUnitAction::MigrateCopy {
        return true;
    }
    let Some(rel) = item.rel_path.as_deref() else {
        return false;
    };
    let Some(expected_sha) = item.source_sha256.as_deref() else {
        return false;
    };
    if cp.completed_digests.get(&item.id).map(String::as_str) != Some(expected_sha) {
        return false;
    }
    let dst = staged_dir.join(rel);
    dst.is_file()
        && file_len(&dst) == item.bytes
        && sha256_file(&dst).ok().as_deref() == Some(expected_sha)
}

fn macos_profile_hash_b64(source_dir: &Path) -> String {
    let canon = canonical_path_string(source_dir);
    base64_encode(&sha256_bytes(canon.as_bytes()))
}

fn resolve_macos_account(template: &str, profile_b64: &str) -> String {
    match template {
        "@profile_b64" => profile_b64.to_owned(),
        "@seed_b64" => format!("seed.{profile_b64}"),
        "@dbkey_b64" => format!("dbkey.{profile_b64}"),
        other => other.to_owned(),
    }
}

fn canonical_path_string(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn canonicalize_closest(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    let mut tail = Vec::new();
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !cur.pop() {
            break;
        }
    }
    let mut base = fs::canonicalize(&cur).unwrap_or(cur);
    for seg in tail.into_iter().rev() {
        base.push(seg);
    }
    base
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    let ca = canonicalize_closest(a);
    let cb = canonicalize_closest(b);
    ca == cb || cb.starts_with(&ca) || ca.starts_with(&cb)
}

fn probe_key_readonly(
    vault: &dyn SecretVault,
    service: &str,
    account: &str,
    has_sealed_data: bool,
) -> KeyAvailability {
    match vault.has_secret_non_interactive(service, account) {
        Ok(true) => KeyAvailability::PresentReadable,
        Ok(false) if has_sealed_data => KeyAvailability::MissingWithSealedData,
        Ok(false) => KeyAvailability::AbsentEmptyStore,
        Err(PlatformError::StoreLocked(_)) | Err(PlatformError::AuthDenied(_)) => {
            KeyAvailability::LockedOrUnreadable
        }
        Err(_) if has_sealed_data => KeyAvailability::LockedOrUnreadable,
        Err(_) => KeyAvailability::AbsentEmptyStore,
    }
}

struct ScannedFile {
    name: String,
    bytes: u64,
    sha256: Option<String>,
}

fn scan_subdir_ext_readonly(
    source_dir: &Path,
    primary_sub: &str,
    fallback_sub: &str,
    ext: &str,
) -> (&'static str, Vec<ScannedFile>) {
    let (label, dir) = if source_dir.join(primary_sub).is_dir() {
        (primary_sub, source_dir.join(primary_sub))
    } else if source_dir.join(fallback_sub).is_dir() {
        (fallback_sub, source_dir.join(fallback_sub))
    } else {
        return ("conversations", Vec::new());
    };
    let rel_label = if label == primary_sub {
        "conversations"
    } else {
        "Conversations"
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return (rel_label, Vec::new());
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if is_regular_non_symlink(&p)
            && p.extension().and_then(|s| s.to_str()) == Some(ext)
            && let Some(fname) = p.file_name().and_then(|n| n.to_str())
        {
            found.push(ScannedFile {
                name: fname.to_owned(),
                bytes: file_len(&p),
                sha256: sha256_file(&p).ok(),
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    (rel_label, found)
}

fn dir_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .ok()
        .map(|es| {
            es.flatten()
                .fold(0u64, |acc, e| acc.saturating_add(file_len(&e.path())))
        })
        .unwrap_or(0)
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn macos_user_defaults_plist_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join("Library")
            .join("Preferences")
            .join("sh.regents.cloak.plist")
    })
}

fn unique_part_path(dst: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = OsString::from(dst.as_os_str());
    name.push(format!(".part.{}.{n}", std::process::id()));
    PathBuf::from(name)
}

fn sync_parent_dir(path: &Path) -> Result<(), PlatformError> {
    #[cfg(unix)]
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        File::open(parent)
            .and_then(|d| d.sync_all())
            .map_err(|e| PlatformError::Storage(format!("sync parent dir: {e}")))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, PlatformError> {
    if !is_regular_non_symlink(path) {
        return Err(PlatformError::Storage(format!(
            "refusing non-regular file or symlink for SHA-256: {}",
            path.display()
        )));
    }
    let file =
        File::open(path).map_err(|e| PlatformError::Storage(format!("read for SHA-256: {e}")))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut hasher = crate::Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| PlatformError::Storage(format!("read for SHA-256: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(crate::sha256_hex_digest(hasher.finalize()))
}

fn copy_file_atomic(src: &Path, dst: &Path) -> Result<(), PlatformError> {
    if !is_regular_non_symlink(src) {
        return Err(PlatformError::Storage(format!(
            "refusing to migrate symlink or non-regular file: {}",
            src.display()
        )));
    }
    if fs::symlink_metadata(dst).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(PlatformError::Storage(format!(
            "refusing to overwrite symlink destination: {}",
            dst.display()
        )));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| PlatformError::Storage(format!("create staged parent dir: {e}")))?;
    }
    let tmp = unique_part_path(dst);
    let write_res = (|| -> std::io::Result<()> {
        let mut reader = BufReader::with_capacity(64 * 1024, File::open(src)?);
        let mut f = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n])?;
        }
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(PlatformError::Storage(format!("copy staged file: {err}")));
    }
    #[cfg(windows)]
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    if let Err(err) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(PlatformError::Storage(format!(
            "commit staged file rename: {err}"
        )));
    }
    sync_parent_dir(dst)
}

fn compute_inventory_digest(items: &[MigrationArtifactItem]) -> String {
    let mut acc = String::new();
    for it in items {
        acc.push_str(&it.id);
        acc.push('|');
        if let Some(r) = it.rel_path.as_deref() {
            acc.push_str(r);
        }
        acc.push('|');
        acc.push_str(&it.bytes.to_string());
        acc.push('|');
        if let Some(h) = it.source_sha256.as_deref() {
            acc.push_str(h);
        }
        acc.push('\n');
    }
    sha256_hex(acc.as_bytes())
}

fn new_checkpoint(
    snapshot_dir: &Path,
    source_dir: &str,
    source_digest: &str,
) -> MigrationCheckpoint {
    MigrationCheckpoint {
        schema_version: MIGRATION_SCHEMA_VERSION,
        run_id: format!("mig-{}", now_unix_secs()),
        phase: MigrationPhase::LockAcquired,
        generation: 0,
        source_dir: source_dir.to_owned(),
        source_digest: source_digest.to_owned(),
        completed_unit_ids: Vec::new(),
        completed_digests: BTreeMap::new(),
        preserved_unreadable_ids: Vec::new(),
        non_rollback_ledgers: Vec::new(),
        snapshot_dir: snapshot_dir.to_string_lossy().into_owned(),
        active_pointer_switched: false,
        updated_at_unix: now_unix_secs(),
    }
}

fn phase_wire(p: MigrationPhase) -> &'static str {
    match p {
        MigrationPhase::Idle => "idle",
        MigrationPhase::LockAcquired => "lock_acquired",
        MigrationPhase::Inventoried => "inventoried",
        MigrationPhase::SnapshotProtected => "snapshot_protected",
        MigrationPhase::Migrating => "migrating",
        MigrationPhase::Verifying => "verifying",
        MigrationPhase::PointerSwitched => "pointer_switched",
        MigrationPhase::RolledBack => "rolled_back",
        MigrationPhase::FailedPreservingSource => "failed_preserving_source",
    }
}

fn parse_phase(s: &str) -> MigrationPhase {
    match s {
        "idle" => MigrationPhase::Idle,
        "lock_acquired" => MigrationPhase::LockAcquired,
        "inventoried" => MigrationPhase::Inventoried,
        "snapshot_protected" => MigrationPhase::SnapshotProtected,
        "migrating" => MigrationPhase::Migrating,
        "verifying" => MigrationPhase::Verifying,
        "pointer_switched" => MigrationPhase::PointerSwitched,
        "rolled_back" => MigrationPhase::RolledBack,
        _ => MigrationPhase::FailedPreservingSource,
    }
}

fn kv_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            ',' => out.push_str("%2C"),
            '=' => out.push_str("%3D"),
            '|' => out.push_str("%7C"),
            c => out.push(c),
        }
    }
    out
}

fn kv_unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((h << 4) | l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn join_escaped_csv(items: &[String]) -> String {
    items
        .iter()
        .map(|s| kv_escape(s))
        .collect::<Vec<_>>()
        .join(",")
}

fn split_escaped_csv(v: &str) -> Vec<String> {
    v.split(',')
        .filter(|s| !s.is_empty())
        .map(kv_unescape)
        .collect()
}

fn join_digests(map: &BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(k, v)| format!("{}|{}", kv_escape(k), kv_escape(v)))
        .collect::<Vec<_>>()
        .join(",")
}

fn split_digests(v: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for entry in v.split(',').filter(|s| !s.is_empty()) {
        if let Some((k, val)) = entry.split_once('|') {
            map.insert(kv_unescape(k), kv_unescape(val));
        }
    }
    map
}

fn read_checkpoint(path: &Path) -> Option<MigrationCheckpoint> {
    let raw = fs::read_to_string(path).ok()?;
    let mut cp = new_checkpoint(Path::new(""), "", "");
    cp.run_id.clear();
    for line in raw.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k {
            "schema_version" => cp.schema_version = v.parse().ok()?,
            "run_id" => cp.run_id = kv_unescape(v),
            "phase" => cp.phase = parse_phase(v),
            "generation" => cp.generation = v.parse().ok()?,
            "source_dir" => cp.source_dir = kv_unescape(v),
            "source_digest" => cp.source_digest = kv_unescape(v),
            "completed" => cp.completed_unit_ids = split_escaped_csv(v),
            "completed_digests" => cp.completed_digests = split_digests(v),
            "unreadable" => cp.preserved_unreadable_ids = split_escaped_csv(v),
            "non_rollback" => cp.non_rollback_ledgers = split_escaped_csv(v),
            "snapshot_dir" => cp.snapshot_dir = kv_unescape(v),
            "active_pointer_switched" => cp.active_pointer_switched = v == "true",
            "updated_at_unix" => cp.updated_at_unix = v.parse().ok()?,
            _ => {}
        }
    }
    (cp.schema_version == MIGRATION_SCHEMA_VERSION && !cp.run_id.is_empty()).then_some(cp)
}

fn write_checkpoint_atomic(path: &Path, cp: &MigrationCheckpoint) -> Result<(), PlatformError> {
    let body = format!(
        concat!(
            "schema_version={}\nrun_id={}\nphase={}\ngeneration={}\n",
            "source_dir={}\nsource_digest={}\n",
            "completed={}\ncompleted_digests={}\nunreadable={}\nnon_rollback={}\n",
            "snapshot_dir={}\nactive_pointer_switched={}\nupdated_at_unix={}\n"
        ),
        cp.schema_version,
        kv_escape(&cp.run_id),
        phase_wire(cp.phase),
        cp.generation,
        kv_escape(&cp.source_dir),
        kv_escape(&cp.source_digest),
        join_escaped_csv(&cp.completed_unit_ids),
        join_digests(&cp.completed_digests),
        join_escaped_csv(&cp.preserved_unreadable_ids),
        join_escaped_csv(&cp.non_rollback_ledgers),
        kv_escape(&cp.snapshot_dir),
        cp.active_pointer_switched,
        cp.updated_at_unix,
    );
    write_text_atomic(path, &body)
}

fn format_inventory_snapshot(inv: &MigrationInventory) -> String {
    format!(
        concat!(
            "schema_version={}\nplatform={}\nsource_digest={}\nsealed_conversations={}\n",
            "unreadable_records={}\nprovider_keys={}\nvault_refs={}\n",
            "estimated_copy_bytes={}\nreused_in_place_bytes={}\nsafe_to_proceed={}\n"
        ),
        inv.schema_version,
        inv.platform.label(),
        inv.source_digest,
        inv.sealed_conversation_count,
        inv.unreadable_record_count,
        inv.provider_key_count,
        inv.vault_reference_count,
        inv.estimated_copy_bytes,
        inv.reused_in_place_bytes,
        inv.safe_to_proceed
    )
}

fn write_text_atomic(path: &Path, content: &str) -> Result<(), PlatformError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| PlatformError::Storage(format!("create parent dir: {e}")))?;
    }
    let tmp = unique_part_path(path);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(PlatformError::Storage(format!("write temp file: {err}")));
    }
    #[cfg(windows)]
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(PlatformError::Storage(format!(
            "atomic rename failed: {err}"
        )));
    }
    sync_parent_dir(path)
}
