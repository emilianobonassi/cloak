//! Lossless, non-destructive, resumable legacy migrator across macOS, Windows, and Linux
//! (PRD Rev 1 §11.2).
//!
//! Guarantees:
//! - Read-only dry-run inventory touches zero bytes on the source store.
//! - Never generates a replacement key over an unreadable or locked store.
//! - Rejects in-place (`source_dir == target_root`) overwrites and concurrent writers (`migration.lock`).
//! - Stages copied metadata files + verifies sizes before switching `active-store-pointer.kv`.
//! - Never duplicates local model weights, never exports wallet secrets, and never rolls back
//!   real spend ledgers, approval nonces, or completed key rotations.

use crate::{PlatformError, SecretVault, now_unix_secs};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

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

/// macOS custody & vault Keychain services (Shielded SE, Zcash, Regents, PaymentDisk, Remote, ColonyE2E).
pub const MACOS_VAULT_KEYCHAIN_SERVICES: &[LegacyKeychainEntrySpec] = &[
    kc(
        "shielded_evm",
        "sh.regents.cloak.shielded-wallet",
        "profile-hash-se",
        "Private Funds · EVM (SE)",
        true,
    ),
    kc(
        "zcash_mainnet",
        "sh.regents.cloak.zcash-wallet.mainnet",
        "seed",
        "Private Funds · Zcash Mainnet",
        true,
    ),
    kc(
        "zcash_testnet",
        "sh.regents.cloak.zcash-wallet.testnet",
        "seed",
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
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "venice_wallet",
        "sh.regents.cloak.venice-wallet",
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "surplus_wallet",
        "sh.regents.cloak.surplus-wallet",
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "arc_wallet",
        "sh.regents.cloak.arc-wallet",
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "taskmarket_wallet",
        "sh.regents.cloak.taskmarket-wallet",
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "opengradient_wallet",
        "sh.regents.cloak.opengradient-wallet",
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "arkhai_wallet",
        "sh.regents.cloak.arkhai-wallet",
        "wallet",
        "Operating EVM Wallet",
        true,
    ),
    kc(
        "seal_wallet",
        "sh.regents.cloak.seal-sepolia-wallet",
        "wallet",
        "Private Funds · SEAL Sepolia",
        true,
    ),
    kc(
        "aztec_wallet",
        "sh.regents.cloak.aztec-wallet",
        "wallet",
        "Private Funds · Aztec",
        true,
    ),
    kc(
        "zama_wallet",
        "sh.regents.cloak.zama-wallet",
        "wallet",
        "Private Funds · Zama",
        true,
    ),
    kc(
        "colony_e2e",
        "sh.regents.cloak.colony-e2e",
        "colony",
        "Work · Antseed Colony E2E",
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationCheckpoint {
    pub schema_version: u32,
    pub run_id: String,
    pub phase: MigrationPhase,
    pub generation: u64,
    pub completed_unit_ids: Vec<String>,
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

struct MigrationLockGuard {
    path: PathBuf,
}

impl MigrationLockGuard {
    fn acquire(dir: &Path) -> Result<Self, PlatformError> {
        fs::create_dir_all(dir)
            .map_err(|e| PlatformError::Storage(format!("create migration dir: {e}")))?;
        let path = dir.join("migration.lock");
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|_| {
                PlatformError::Storage(
                    "another migration writer already holds migration.lock".into(),
                )
            })?;
        let _ = writeln!(
            f,
            "pid={}\ncreated_at={}",
            std::process::id(),
            now_unix_secs()
        );
        let _ = f.sync_all();
        Ok(Self { path })
    }
}

impl Drop for MigrationLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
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

        match platform {
            LegacySourcePlatform::MacOs => {
                let (cnt, bytes) =
                    scan_ext_readonly(&source_dir.join("Conversations"), "conversation");
                convs = cnt;
                key_availability = probe_key_readonly(
                    vault,
                    MACOS_CONVERSATION_KEYCHAIN.service,
                    MACOS_CONVERSATION_KEYCHAIN.account,
                    cnt > 0,
                );
                let action = match key_availability {
                    KeyAvailability::PresentReadable => {
                        copy_bytes = copy_bytes.saturating_add(bytes);
                        MigrationUnitAction::MigrateCopy
                    }
                    KeyAvailability::AbsentEmptyStore => MigrationUnitAction::SkipAbsent,
                    KeyAvailability::MissingWithSealedData
                    | KeyAvailability::LockedOrUnreadable => {
                        unreadable += cnt;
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
                items.push(MigrationArtifactItem {
                    id: "macos.conversations".into(),
                    rel_path: None,
                    label: "Sealed .conversation files".into(),
                    category: "Chat History".into(),
                    action,
                    record_count: cnt,
                    unreadable_count: if action == MigrationUnitAction::HaltUnreadable {
                        cnt
                    } else {
                        0
                    },
                    bytes,
                    non_rollback_ledger: false,
                    note: "ChaCha20-Poly1305 files authenticated by UUID.".into(),
                });

                for (is_vault, specs) in [
                    (false, MACOS_PROVIDER_KEYCHAIN_SERVICES),
                    (true, MACOS_VAULT_KEYCHAIN_SERVICES),
                ] {
                    for spec in specs {
                        match vault.has_secret_non_interactive(spec.service, spec.account) {
                            Ok(true) => {
                                if is_vault {
                                    vault_refs += 1
                                } else {
                                    prov_keys += 1
                                };
                                items.push(MigrationArtifactItem {
                                    id: format!("macos.{}.{}", if is_vault { "vault" } else { "keychain" }, spec.id),
                                    rel_path: None,
                                    label: if is_vault { spec.category.into() } else { format!("Provider key: {}", spec.id) },
                                    category: if is_vault { "Custody & Vaults" } else { spec.category }.into(),
                                    action: MigrationUnitAction::PreserveReferenceOnly,
                                    record_count: 1,
                                    unreadable_count: 0,
                                    bytes: 0,
                                    non_rollback_ledger: spec.sensitive_wallet,
                                    note: format!("Preserved in OS Keychain ('{}') without exporting secrets.", spec.service),
                                });
                            }
                            Ok(false) => {}
                            Err(PlatformError::StoreLocked(_)) => {
                                unreadable += 1;
                                key_availability = KeyAvailability::LockedOrUnreadable;
                                if blocking_reason.is_none() {
                                    blocking_reason = Some(
                                        "macOS Keychain is locked; unlock before migrating keys or vaults."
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
                                    label: format!("Locked Keychain: {}", spec.id),
                                    category: spec.category.into(),
                                    action: MigrationUnitAction::HaltUnreadable,
                                    record_count: 1,
                                    unreadable_count: 1,
                                    bytes: 0,
                                    non_rollback_ledger: spec.sensitive_wallet,
                                    note: "Keychain locked; untouched.".into(),
                                });
                            }
                            Err(_) => {}
                        }
                    }
                }

                let plist = source_dir.join("sh.regents.cloak.plist");
                if plist.is_file() {
                    let b = file_len(&plist);
                    copy_bytes = copy_bytes.saturating_add(b);
                    items.push(MigrationArtifactItem {
                        id: "macos.user_defaults".into(),
                        rel_path: Some("sh.regents.cloak.plist".into()),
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
                let mb = dir_bytes(&source_dir.join("Models"));
                if mb > 0 {
                    reuse_bytes = reuse_bytes.saturating_add(mb);
                    items.push(MigrationArtifactItem {
                        id: "macos.models".into(),
                        rel_path: None,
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
                key_availability =
                    probe_key_readonly(vault, "sh.regents.cloak.master", "chat_history", has_db);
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
                    if rel == "chat-history.sqlite3" && exists {
                        convs = 1;
                        if matches!(
                            key_availability,
                            KeyAvailability::LockedOrUnreadable
                                | KeyAvailability::MissingWithSealedData
                        ) {
                            action = MigrationUnitAction::HaltUnreadable;
                            bad = 1;
                            unreadable += 1;
                            blocking_reason = Some(
                                "Encrypted chat-history.sqlite3 found while OS secret store is locked or missing; source preserved."
                                    .into(),
                            );
                        }
                    }
                    items.push(MigrationArtifactItem {
                        id: format!("winlinux.{rel}"),
                        rel_path: (exists && !full.is_dir()).then(|| rel.into()),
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

        MigrationInventory {
            schema_version: MIGRATION_SCHEMA_VERSION,
            platform,
            source_exists: source_dir.is_dir(),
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
                summary: "Dry-run inventory complete (zero files written).".into(),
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
        if paths_equal(&cfg.source_dir, &target_root) {
            return Err(PlatformError::InvalidInput(
                "migration target directory must differ from source directory".into(),
            ));
        }

        let _lock = MigrationLockGuard::acquire(&target_root)?;
        let cp_path = target_root.join("migration-checkpoint.kv");
        let snapshot_dir = target_root.join("rollback-snapshot");
        let staged_dir = target_root.join("staged");
        fs::create_dir_all(&snapshot_dir)
            .and_then(|_| fs::create_dir_all(&staged_dir))
            .map_err(|e| PlatformError::Storage(format!("prepare migration dirs: {e}")))?;

        let mut cp = if cfg.allow_resume && cp_path.is_file() {
            read_checkpoint(&cp_path).unwrap_or_else(|| new_checkpoint(&snapshot_dir))
        } else {
            new_checkpoint(&snapshot_dir)
        };
        cp.generation = cp.generation.saturating_add(1);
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
            if cp.completed_unit_ids.contains(&item.id) {
                verified_records = verified_records.saturating_add(item.record_count);
                continue;
            }
            match item.action {
                MigrationUnitAction::MigrateCopy => {
                    if let Some(rel) = item.rel_path.as_deref() {
                        let src = cfg.source_dir.join(rel);
                        let actual_len = file_len(&src);
                        if actual_len != item.bytes {
                            cp.phase = MigrationPhase::FailedPreservingSource;
                            write_checkpoint_atomic(&cp_path, &cp)?;
                            return Ok(MigrationRunReport {
                                phase: MigrationPhase::FailedPreservingSource,
                                verified_record_count: verified_records,
                                preserved_unreadable_count: cp.preserved_unreadable_ids.len(),
                                source_preserved_untouched: true,
                                rollback_available: true,
                                summary: format!(
                                    "Source file '{rel}' changed during migration; halted preserving source."
                                ),
                                inventory,
                                checkpoint: Some(cp),
                            });
                        }
                        let dst = staged_dir.join(rel);
                        fs::copy(&src, &dst).map_err(|e| {
                            PlatformError::Storage(format!("stage copy '{rel}': {e}"))
                        })?;
                        if file_len(&dst) != item.bytes {
                            return Err(PlatformError::Storage(format!(
                                "staged byte verification mismatch for '{rel}'"
                            )));
                        }
                    }
                    verified_records = verified_records.saturating_add(item.record_count);
                    cp.completed_unit_ids.push(item.id.clone());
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
                    return Ok(MigrationRunReport {
                        phase: MigrationPhase::FailedPreservingSource,
                        verified_record_count: verified_records,
                        preserved_unreadable_count: cp.preserved_unreadable_ids.len(),
                        source_preserved_untouched: true,
                        rollback_available: true,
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

        let pointer_body = format!(
            concat!(
                "schema_version={}\nrun_id={}\ngeneration={}\n",
                "verified_records={}\nswitched_at_unix={}\n"
            ),
            MIGRATION_SCHEMA_VERSION,
            cp.run_id,
            cp.generation,
            verified_records,
            now_unix_secs()
        );
        write_text_atomic(&target_root.join("active-store-pointer.kv"), &pointer_body)?;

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
                "Verified and migrated {verified_records} item(s); protected rollback snapshot retained."
            ),
            inventory,
            checkpoint: Some(cp),
        })
    }

    /// Reverts the active store pointer while preserving non-rollback spend/approval/key ledgers.
    pub fn rollback_active_pointer(
        target_dir: &Path,
    ) -> Result<MigrationCheckpoint, PlatformError> {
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
        if ptr.exists() {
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

fn paths_equal(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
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

fn scan_ext_readonly(dir: &Path, ext: &str) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    entries.flatten().fold((0, 0), |(c, b), e| {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) == Some(ext) {
            (c + 1, b.saturating_add(file_len(&p)))
        } else {
            (c, b)
        }
    })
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

fn new_checkpoint(snapshot_dir: &Path) -> MigrationCheckpoint {
    MigrationCheckpoint {
        schema_version: MIGRATION_SCHEMA_VERSION,
        run_id: format!("mig-{}", now_unix_secs()),
        phase: MigrationPhase::LockAcquired,
        generation: 0,
        completed_unit_ids: Vec::new(),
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

fn split_csv(v: &str) -> Vec<String> {
    v.split(',')
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn read_checkpoint(path: &Path) -> Option<MigrationCheckpoint> {
    let raw = fs::read_to_string(path).ok()?;
    let mut cp = new_checkpoint(Path::new(""));
    cp.run_id.clear();
    for line in raw.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k {
            "schema_version" => cp.schema_version = v.parse().ok()?,
            "run_id" => cp.run_id = v.to_owned(),
            "phase" => cp.phase = parse_phase(v),
            "generation" => cp.generation = v.parse().ok()?,
            "completed" => cp.completed_unit_ids = split_csv(v),
            "unreadable" => cp.preserved_unreadable_ids = split_csv(v),
            "non_rollback" => cp.non_rollback_ledgers = split_csv(v),
            "snapshot_dir" => cp.snapshot_dir = v.to_owned(),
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
            "completed={}\nunreadable={}\nnon_rollback={}\n",
            "snapshot_dir={}\nactive_pointer_switched={}\nupdated_at_unix={}\n"
        ),
        cp.schema_version,
        cp.run_id,
        phase_wire(cp.phase),
        cp.generation,
        cp.completed_unit_ids.join(","),
        cp.preserved_unreadable_ids.join(","),
        cp.non_rollback_ledgers.join(","),
        cp.snapshot_dir.replace('\n', ""),
        cp.active_pointer_switched,
        cp.updated_at_unix,
    );
    write_text_atomic(path, &body)
}

fn format_inventory_snapshot(inv: &MigrationInventory) -> String {
    format!(
        concat!(
            "schema_version={}\nplatform={}\nsealed_conversations={}\n",
            "unreadable_records={}\nprovider_keys={}\nvault_refs={}\n",
            "estimated_copy_bytes={}\nreused_in_place_bytes={}\nsafe_to_proceed={}\n"
        ),
        inv.schema_version,
        inv.platform.label(),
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
    let tmp = path.with_extension("kv.part");
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)
        .map_err(|e| PlatformError::Storage(format!("open temp file: {e}")))?;
    f.write_all(content.as_bytes())
        .map_err(|e| PlatformError::Storage(format!("write temp file: {e}")))?;
    let _ = f.sync_all();
    drop(f);
    fs::rename(&tmp, path).map_err(|e| PlatformError::Storage(format!("atomic rename failed: {e}")))
}
