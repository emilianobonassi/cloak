//! Per-window Private Funds UI state backed by shared `WindowStateStore` (`cx.on_window_closed`
//! eviction from first mount), monotonic generation tokens, edge-triggered unconditional teardown,
//! and durable accounting.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{Ordering, compiler_fence};
use std::time::Duration;

use cloak_core::bridge::BridgeAsset;
use cloak_core::seal_exec::{verify_backup_file, verify_pinned_binary};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::{
    locate_bundled_manifest, locate_installed_sidecar, verify_sidecar_against_manifest,
    verify_sidecar_before_spawn,
};
use cloak_desktop_service::domains::wallet_review::custody_bridge::{
    AllRailsRuntimeStatus, EnsResolutionResult, EphemeralVaultStatus, LiveClearSignDispatchOutcome,
    LiveHardwareDevice, OWNED_CLIPBOARD_MARKER, PoolStatsSnapshot, PrivateQuotePreview,
    RailRuntimeStatus, SweepSimulation, VaultBackupResult, random_clipboard_salt,
    salted_clipboard_digest,
};
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, MONERIUM_DEFAULT_DAILY_CAP_CENTS, MoneriumDailyCapLedger,
    PrivateClearSignPlan, PrivateFundsRailId, PrivateTransportPolicy, SealBackupGate,
    contains_banking_pii_or_secret,
};
use cloak_platform::chrome::PrivateFundsSubRoute;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use wallet_clear_sign_core::{
    U256, eip55_checksum, parse_checked_decimal, parse_eip55_or_hex_address,
};

use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum OverviewTab {
    #[default]
    Balances,
    Activity,
    FundAi,
    Swaps,
}

#[derive(Clone, Copy, PartialEq)]
pub enum WalletRead {
    Pool,
    Quote,
    Vaults,
    Sweep(u32),
}

#[derive(Clone, Default)]
pub struct WalletViews {
    pub pending: Option<(WalletRead, u64)>,
    pub pool: Option<PoolStatsSnapshot>,
    pub quote: Option<PrivateQuotePreview>,
    pub vaults: Option<std::sync::Arc<[EphemeralVaultStatus]>>,
    pub sweep: Option<SweepSimulation>,
}

#[derive(Clone, Default)]
pub enum ActivityLoad {
    #[default]
    Idle,
    Reading(u64),
    Ready(std::sync::Arc<[super::models::ActivityEntry]>),
    Failed,
}

#[derive(Clone, Default)]
pub struct ActivityView {
    pub load: ActivityLoad,
    pub filter: &'static str,
    pub page: usize,
}

#[cfg(any(test, feature = "fixture-pilot"))]
#[derive(Clone, Copy, PartialEq)]
pub enum FixtureSweep {
    Ready,
    Pending,
    ReadFailed,
    Reverted,
    Confirmed,
}

pub fn quote_expiry(
    plan: &PrivateClearSignPlan,
    quote: Option<&PrivateQuotePreview>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    let local = chrono::DateTime::parse_from_rfc3339(&plan.approval_binding.expires_at_rfc3339)
        .ok()?
        .to_utc();
    let expiry = match quote {
        Some(q) => local.min(chrono::DateTime::from_timestamp(q.expires_at_unix, 0)?),
        None => local,
    };
    (expiry > chrono::Utc::now()).then_some(expiry)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivePrivateModal {
    #[default]
    None,
    ClearSign,
    HardwareSigner,
    AllowanceManager,
    PrivacyAudit,
    SeedRecovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeSignerSubTab {
    #[default]
    Allowances,
    SafeZodiac,
    LocalDeFi,
    HardwareClearSign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocalDefiModule {
    #[default]
    LadderCowTwap,
    AllowanceTools,
    Morpho,
    Ens,
}

impl LocalDefiModule {
    pub const fn label(self) -> &'static str {
        match self {
            Self::LadderCowTwap => "Ladder / CoW TWAP",
            Self::AllowanceTools => "Allowance",
            Self::Morpho => "Morpho",
            Self::Ens => "ENS",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::LadderCowTwap => "CoW TWAP / Ladder standing orders (requires Safe ERC-1271).",
            Self::AllowanceTools => "Exact-amount ERC-20 approve / zero-allowance revoke.",
            Self::Morpho => "Morpho Vault Earn deposit/withdraw with exact atomic units.",
            Self::Ens => "ENS primary reverse name, forward address, and text records over Tor.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PqaiDevnetChoice {
    #[default]
    HegotaDevnet0,
    DaisugiArchived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AztecNetworkChoice {
    #[default]
    TestnetAlpha,
    LocalSandbox,
}

impl AztecNetworkChoice {
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::TestnetAlpha => "aztec-testnet",
            Self::LocalSandbox => "aztec-sandbox",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TestnetAlpha => "Testnet Alpha",
            Self::LocalSandbox => "Local Sandbox",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoneriumEnvChoice {
    #[default]
    Sandbox,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowanceItem {
    pub id: String,
    pub token_symbol: String,
    pub token_decimals: u8,
    pub token_address: String,
    pub spender_label: String,
    pub spender_address: String,
    pub amount_display: String,
    pub state: AllowanceBadgeState,
}

/// Validation hook strictly bound to one Clear-Sign `revision` — never mutates live state on dry-run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagedConfirmEffect {
    MoneriumOrder {
        idem: String,
        cents: u64,
        is_prod: bool,
    },
    AllowanceRevoke {
        allowance_id: String,
        prior_state: AllowanceBadgeState,
    },
}

pub fn wipe_secret_string(secret: &mut String) {
    // SAFETY: writing zero bytes produces valid UTF-8 before clearing the length to zero.
    let bytes = unsafe { secret.as_bytes_mut() };
    for b in bytes.iter_mut() {
        // SAFETY: `b` points to an initialized mutable byte inside `secret`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
    secret.clear();
}

pub fn wipe_opt_secret(opt: &mut Option<String>) {
    if let Some(mut s) = opt.take() {
        wipe_secret_string(&mut s);
    }
}

/// Copies a sensitive secret to the OS clipboard and stores ONLY an opaque non-secret marker in
/// `DesktopService` (never persisting plaintext to SQLite). Scrubs the OS clipboard after 30s
/// (or on explicit teardown/lock/close) only if the clipboard still matches the salted digest.
pub fn copy_owned_secret_to_clipboard(
    cx: &mut Context<WorkspaceWindow>,
    window_id: &str,
    service: &cloak_desktop_service::DesktopService,
    secret: &str,
) {
    let salt = random_clipboard_salt();
    let digest = salted_clipboard_digest(&salt, secret);
    let clip_seq = with_window_state(cx, window_id, |s| {
        s.owned_clipboard_seq = s.owned_clipboard_seq.saturating_add(1);
        s.owned_clipboard_digest = Some((salt, digest));
        s.pending_clipboard_scrub = false;
        s.owned_clipboard_seq
    });
    cx.write_to_clipboard(ClipboardItem::new_string(secret.to_owned()));
    let _ = service.set_owned_clipboard_secret(Some(OWNED_CLIPBOARD_MARKER.to_owned()));
    let wid = window_id.to_owned();
    let svc = service.clone();
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(Duration::from_secs(30))
            .await;
        cx.update(|cx| {
            let live_exists = cx
                .try_global::<PrivateFundsUiRegistry>()
                .is_some_and(|r| r.0.windows.contains_key(&wid));
            if live_exists {
                scrub_owned_clipboard_if_matching(cx, &wid, Some(clip_seq), &svc);
            } else {
                scrub_clipboard_digest(cx, (salt, digest));
                let _ = svc.set_owned_clipboard_secret(None);
            }
        });
    })
    .detach();
}

fn scrub_clipboard_digest(cx: &mut App, (mut salt, mut digest): ([u8; 16], [u8; 32])) {
    if let Some(mut cur) = cx.read_from_clipboard().and_then(|item| item.text()) {
        let matches = salted_clipboard_digest(&salt, &cur) == digest;
        wipe_secret_string(&mut cur);
        if matches {
            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        }
    }
    for b in salt.iter_mut().chain(digest.iter_mut()) {
        // SAFETY: `b` points to an initialized byte inside a local stack array.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Clears the OS clipboard iff its current text matches the stored salted digest for this window,
/// then zeros the digest and clears the opaque marker on `DesktopService`.
pub fn scrub_owned_clipboard_if_matching(
    cx: &mut App,
    window_id: &str,
    expected_seq: Option<u64>,
    service: &cloak_desktop_service::DesktopService,
) {
    let target = with_window_state(cx, window_id, |s| {
        if let Some(exp) = expected_seq
            && s.owned_clipboard_seq != exp
        {
            return None;
        }
        s.pending_clipboard_scrub = false;
        s.owned_clipboard_digest.take()
    });
    let Some(target) = target else {
        return;
    };
    scrub_clipboard_digest(cx, target);
    let _ = service.set_owned_clipboard_secret(None);
}

pub fn parse_positive_decimal_units(raw: &str, decimals: u8) -> Result<U256, String> {
    let units = parse_checked_decimal(raw, decimals).map_err(|e| e.to_string())?;
    if units == U256::ZERO {
        return Err("Amount must be greater than zero.".into());
    }
    Ok(units)
}

pub fn parse_positive_micro_usd(raw: &str) -> Result<u64, String> {
    let units = parse_positive_decimal_units(raw, 6)?;
    units
        .to_dec_string()
        .parse::<u64>()
        .map_err(|_| "Amount exceeds u64 micro-USD limit.".into())
}

pub fn parse_nonzero_evm_addr(raw: &str) -> Result<String, String> {
    let bytes = parse_eip55_or_hex_address(raw).map_err(|e| e.to_string())?;
    if bytes == [0u8; 20] {
        return Err("Zero EVM address is blocked.".into());
    }
    Ok(eip55_checksum(&bytes))
}

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file() && m.len() > 0)
}

fn is_valid_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let is_regular = !meta.file_type().is_symlink() && meta.file_type().is_file() && meta.len() > 0;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        is_regular && (mode & 0o002) == 0 && (mode & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        is_regular
    }
}

fn find_regular_in_dirs(data_dir: &Path, subdirs: &[&str], names: &[&str]) -> Option<PathBuf> {
    subdirs.iter().find_map(|sub| {
        let dir = if sub.is_empty() {
            data_dir.to_path_buf()
        } else {
            data_dir.join(sub)
        };
        names
            .iter()
            .map(|n| dir.join(n))
            .find(|p| is_regular_non_symlink(p))
    })
}

pub fn locate_and_verify_sidecar_binary(
    env_var: &str,
    names: &[&str],
    data_dir: &Path,
    subdirs: &[&str],
) -> Result<PathBuf, String> {
    let label = names.first().copied().unwrap_or("sidecar");
    let manifest = std::env::current_exe()
        .ok()
        .and_then(|exe| locate_bundled_manifest(Some(&exe)));
    let found = locate_installed_sidecar(env_var, names, subdirs, subdirs, &[], false)
        .filter(|p| is_regular_non_symlink(p))
        .or_else(|| {
            manifest
                .as_ref()
                .and_then(|_| find_regular_in_dirs(data_dir, subdirs, names))
        });
    let Some(path) = found else {
        return Err(format!(
            "{label} not installed (checked signed install dirs and {env_var})."
        ));
    };
    if !is_valid_executable_file(&path) {
        return Err(format!(
            "{label} at {} is not a non-empty, owner-safe executable file.",
            path.display()
        ));
    }
    let Some(manifest_path) = manifest else {
        return Err(format!(
            "{label} found at {}, but no bundled manifest.json SHA-256 pin is available to verify it.",
            path.display()
        ));
    };
    verify_sidecar_against_manifest(&path, &manifest_path)
        .and_then(|()| verify_sidecar_before_spawn(&path))
        .map_err(|e| {
            format!(
                "Sidecar SHA-256 verification failed for {}: {e}",
                path.display()
            )
        })?;
    Ok(path)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDryRunRecord {
    pub id: String,
    pub rail: PrivateFundsRailId,
    pub headline: String,
    pub detail: String,
    pub amount_display: String,
}

#[derive(Debug, Clone)]
pub struct SharedInputs {
    pub filter: Entity<InputState>,
    pub amount: Entity<InputState>,
    pub recipient: Entity<InputState>,
    pub memo: Entity<InputState>,
    pub safe_addr: Entity<InputState>,
    pub seed_import: Entity<InputState>,
    pub vault_passphrase: Entity<InputState>,
    pub vault_path: Entity<InputState>,
    pub surface_focus: FocusHandle,
}

#[derive(Clone)]
pub struct PrivateFundsUiState {
    pub terms_accepted: bool,
    pub overview_tab: OverviewTab,
    pub activity: ActivityView,
    pub quote_source: BridgeAsset,
    pub quote_target: BridgeAsset,
    pub swap_to_base: bool,
    pub wallet_views: WalletViews,
    pub slippage_bps: u64,
    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fixture_vaults: BTreeMap<uuid::Uuid, FixtureSweep>,
    pub active_rail: PrivateFundsRailId,
    pub rail_sidebar_open: bool,
    pub privacy_shield_hidden: bool,
    pub active_modal: ActivePrivateModal,
    pub ui_generation: u64,
    pub async_op_seq: u64,
    pub last_service_generation: u64,
    pub last_policy_epoch: u64,
    pub last_profile: Option<SecurityProfile>,
    pub last_offline: bool,
    pub last_locked: bool,
    pub last_tor_available: bool,
    pub tor_probe_gen: Option<u64>,
    pub status_banner: Option<String>,
    pub error_banner: Option<String>,
    pub clear_sign_plan: Option<PrivateClearSignPlan>,
    pub clear_sign_acks: BTreeSet<String>,
    pub clear_sign_mutated_banner: Option<String>,
    pub clear_sign_dry_run_confirmed: bool,
    pub clear_sign_revision: u64,
    pub clear_sign_dispatch_gen: Option<u64>,
    pub clear_sign_live_receipt: Option<LiveClearSignDispatchOutcome>,
    pub staged_effect: Option<(u64, StagedConfirmEffect)>,
    pub dry_run_records: Vec<LocalDryRunRecord>,
    pub filter_query: String,
    pub amount_draft: String,
    pub recipient_draft: String,
    pub memo_draft: String,
    pub safe_address_draft: String,
    pub inputs: Option<SharedInputs>,
    pub rail_list_scroll: UniformListScrollHandle,
    pub modal_allowance_scroll: UniformListScrollHandle,
    pub hw_scan_gen: Option<u64>,
    pub hw_scanned_once: bool,
    pub hw_sidecar_staged: Option<bool>,
    pub hw_live_devices: Vec<LiveHardwareDevice>,
    pub hw_selected_device_id: Option<String>,
    pub hw_scan_status: Option<String>,
    pub hw_challenge_message: Option<String>,
    pub hw_derivation_path: Option<String>,
    pub allowance_scan_gen: Option<u64>,
    pub allowance_scan_status: Option<String>,
    pub ens_resolve_gen: Option<u64>,
    pub ens_last_result: Option<EnsResolutionResult>,
    pub seed_busy_gen: Option<u64>,
    pub seed_phrase_revealed: Option<String>,
    pub zcash_seed_revealed: Option<String>,
    pub seed_import_draft: String,
    pub vault_passphrase_draft: String,
    pub vault_restore_path_draft: String,
    pub vault_last_backup: Option<VaultBackupResult>,
    pub seed_status_note: Option<String>,
    pub railgun_vk_busy_gen: Option<u64>,
    pub rails_status_gen: Option<u64>,
    pub rails_status_loaded: bool,
    pub rails_runtime: AllRailsRuntimeStatus,
    pub zcash_spendable_zatoshis: u64,
    pub zcash_unified_address: Option<String>,
    pub wallet_public_address: Option<String>,
    pub wallet_private_address: Option<String>,
    pub wallet_chain_id: Option<u64>,
    pub seed_evm_chain_id: u64,
    pub allowance_chain_ids: BTreeMap<String, u64>,
    pub owned_clipboard_digest: Option<([u8; 16], [u8; 32])>,
    pub owned_clipboard_seq: u64,
    pub pending_clipboard_scrub: bool,
    pub ppv2_chain: &'static str,
    pub ppv2_pack_installed: bool,
    pub ppv2_ens_resolved: Option<(String, String)>,
    pub ppv2_unknown_outcome_pending: bool,
    pub railgun_viewing_key_revealed: Option<String>,
    pub railgun_self_link_warning: Option<String>,
    pub zcash_pack_installed: bool,
    pub zcash_synced_height: u64,
    pub zcash_tip_height: u64,
    pub zcash_unknown_outcome_txs: Vec<String>,
    pub pqai_devnet: PqaiDevnetChoice,
    pub pqai_dry_run_note: Option<String>,
    pub tacit_vanity_gen: u64,
    pub tacit_vanity_iterations: u64,
    pub tacit_vanity_best: Option<(String, u8, String)>,
    pub tacit_prover_binary_verified: bool,
    pub tacit_pool_mining_opt_in: bool,
    pub seal_backup_gate: SealBackupGate,
    pub seal_quote_ready: Option<String>,
    pub seal_quote_amount_snapshot: String,
    pub seal_quote_amount_exact: String,
    pub aztec_network: AztecNetworkChoice,
    pub aztec_pack_installed: bool,
    pub aztec_backup_exported: bool,
    pub aztec_revolut_step: u8,
    pub aztec_fiat_currency: &'static str,
    pub aztec_target_asset: &'static str,
    pub aztec_zktls_scheme: &'static str,
    pub aztec_revtag: String,
    pub aztec_handoff_qr: Option<String>,
    pub aztec_needs_reconcile: bool,
    pub zama_wrapper_valid: bool,
    pub zama_wrapper_revoked: bool,
    pub zama_unwrap_ready_to_finish: bool,
    pub zama_interrupted_reconcile_count: usize,
    pub zama_auditor_grant_active: bool,
    pub monerium_env: MoneriumEnvChoice,
    pub monerium_prod_opted_in: bool,
    pub monerium_oauth_connected: bool,
    pub monerium_iban_draft: String,
    pub monerium_eur_draft: String,
    pub monerium_sandbox_ledger: MoneriumDailyCapLedger,
    pub monerium_prod_ledger: MoneriumDailyCapLedger,
    pub gnosis_selected_dest: String,
    pub gnosis_connected: bool,
    pub gnosis_binaries_verified: bool,
    pub signer_sub_tab: NativeSignerSubTab,
    pub defi_module: LocalDefiModule,
    pub safe_use_mode: bool,
    pub safe_zodiac_cap_micro_usd: u64,
    pub allowances: Vec<AllowanceItem>,
    pub selected_item_id: Option<String>,
    pub pending_input_sync: Option<PrivateFundsRailId>,
    pub pending_modal_focus: bool,
}

impl Default for PrivateFundsUiState {
    fn default() -> Self {
        let mk_ledger = || MoneriumDailyCapLedger {
            daily_cap_cents: MONERIUM_DEFAULT_DAILY_CAP_CENTS,
            ..MoneriumDailyCapLedger::default()
        };
        Self {
            terms_accepted: false,
            overview_tab: OverviewTab::Balances,
            activity: ActivityView::default(),
            quote_source: BridgeAsset::BaseUsdc,
            quote_target: BridgeAsset::EthereumEth,
            swap_to_base: true,
            wallet_views: WalletViews::default(),
            slippage_bps: 50,
            #[cfg(any(test, feature = "fixture-pilot"))]
            fixture_vaults: BTreeMap::new(),
            active_rail: PrivateFundsRailId::Overview,
            rail_sidebar_open: true,
            privacy_shield_hidden: false,
            active_modal: ActivePrivateModal::None,
            ui_generation: 1,
            async_op_seq: 1,
            last_service_generation: 0,
            last_policy_epoch: 0,
            last_profile: None,
            last_offline: false,
            last_locked: false,
            last_tor_available: false,
            tor_probe_gen: None,
            status_banner: None,
            error_banner: None,
            clear_sign_plan: None,
            clear_sign_acks: BTreeSet::new(),
            clear_sign_mutated_banner: None,
            clear_sign_dry_run_confirmed: false,
            clear_sign_revision: 1,
            clear_sign_dispatch_gen: None,
            clear_sign_live_receipt: None,
            staged_effect: None,
            dry_run_records: Vec::new(),
            filter_query: String::new(),
            amount_draft: String::new(),
            recipient_draft: String::new(),
            memo_draft: String::new(),
            safe_address_draft: String::new(),
            inputs: None,
            rail_list_scroll: UniformListScrollHandle::new(),
            modal_allowance_scroll: UniformListScrollHandle::new(),
            hw_scan_gen: None,
            hw_scanned_once: false,
            hw_sidecar_staged: None,
            hw_live_devices: Vec::new(),
            hw_selected_device_id: None,
            hw_scan_status: None,
            hw_challenge_message: None,
            hw_derivation_path: None,
            allowance_scan_gen: None,
            allowance_scan_status: None,
            ens_resolve_gen: None,
            ens_last_result: None,
            seed_busy_gen: None,
            seed_phrase_revealed: None,
            zcash_seed_revealed: None,
            seed_import_draft: String::new(),
            vault_passphrase_draft: String::new(),
            vault_restore_path_draft: String::new(),
            vault_last_backup: None,
            seed_status_note: None,
            railgun_vk_busy_gen: None,
            rails_status_gen: None,
            rails_status_loaded: false,
            rails_runtime: AllRailsRuntimeStatus::default(),
            zcash_spendable_zatoshis: 0,
            zcash_unified_address: None,
            wallet_public_address: None,
            wallet_private_address: None,
            wallet_chain_id: None,
            seed_evm_chain_id: 11_155_111,
            allowance_chain_ids: BTreeMap::new(),
            owned_clipboard_digest: None,
            owned_clipboard_seq: 0,
            pending_clipboard_scrub: false,
            ppv2_chain: "Base",
            ppv2_pack_installed: false,
            ppv2_ens_resolved: None,
            ppv2_unknown_outcome_pending: false,
            railgun_viewing_key_revealed: None,
            railgun_self_link_warning: None,
            zcash_pack_installed: false,
            zcash_synced_height: 0,
            zcash_tip_height: 0,
            zcash_unknown_outcome_txs: Vec::new(),
            pqai_devnet: PqaiDevnetChoice::HegotaDevnet0,
            pqai_dry_run_note: None,
            tacit_vanity_gen: 0,
            tacit_vanity_iterations: 0,
            tacit_vanity_best: None,
            tacit_prover_binary_verified: false,
            tacit_pool_mining_opt_in: false,
            seal_backup_gate: SealBackupGate::NotExported,
            seal_quote_ready: None,
            seal_quote_amount_snapshot: String::new(),
            seal_quote_amount_exact: String::new(),
            aztec_network: AztecNetworkChoice::TestnetAlpha,
            aztec_pack_installed: false,
            aztec_backup_exported: false,
            aztec_revolut_step: 1,
            aztec_fiat_currency: "EUR",
            aztec_target_asset: "OXDAI",
            aztec_zktls_scheme: "peer_tee_nitro_v3",
            aztec_revtag: String::new(),
            aztec_handoff_qr: None,
            aztec_needs_reconcile: false,
            zama_wrapper_valid: false,
            zama_wrapper_revoked: false,
            zama_unwrap_ready_to_finish: false,
            zama_interrupted_reconcile_count: 0,
            zama_auditor_grant_active: false,
            monerium_env: MoneriumEnvChoice::Sandbox,
            monerium_prod_opted_in: false,
            monerium_oauth_connected: false,
            monerium_iban_draft: String::new(),
            monerium_eur_draft: String::new(),
            monerium_sandbox_ledger: mk_ledger(),
            monerium_prod_ledger: mk_ledger(),
            gnosis_selected_dest: String::new(),
            gnosis_connected: false,
            gnosis_binaries_verified: false,
            signer_sub_tab: NativeSignerSubTab::Allowances,
            defi_module: LocalDefiModule::LadderCowTwap,
            safe_use_mode: true,
            safe_zodiac_cap_micro_usd: 500_000_000,
            allowances: Vec::new(),
            selected_item_id: None,
            pending_input_sync: None,
            pending_modal_focus: false,
        }
    }
}

impl Drop for PrivateFundsUiState {
    fn drop(&mut self) {
        self.clear_revealed_secrets();
        if let Some((ref mut salt, ref mut digest)) = self.owned_clipboard_digest {
            for b in salt.iter_mut().chain(digest.iter_mut()) {
                // SAFETY: `b` points to an initialized byte inside `self`.
                unsafe { std::ptr::write_volatile(b, 0) };
            }
            compiler_fence(Ordering::SeqCst);
        }
    }
}

impl PrivateFundsUiState {
    pub fn select_overview(&mut self, tab: OverviewTab) {
        if self.overview_tab != tab {
            self.overview_tab = tab;
            self.activity = ActivityView::default();
            self.rail_list_scroll = UniformListScrollHandle::new();
            self.filter_query.clear();
            self.amount_draft.clear();
            self.recipient_draft.clear();
            self.pending_input_sync = Some(self.active_rail);
            self.invalidate_clear_sign("Review the new request.");
        }
    }

    pub fn apply_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
    ) -> Option<PrivateFundsRailId> {
        use ActivePrivateModal as Modal;
        let lower = sub.map(|s| s.trim().to_ascii_lowercase());
        let slug = lower.as_deref();
        let modal = match slug {
            Some("allowances") => Some(Modal::AllowanceManager),
            Some("hardware") => Some(Modal::HardwareSigner),
            Some("audit" | "vaultsaudit" | "vaults-audit") => Some(Modal::PrivacyAudit),
            Some("clear-sign" | "clearsign") => Some(Modal::ClearSign),
            Some("seed" | "vault" | "recovery" | "backup") => Some(Modal::SeedRecovery),
            _ => None,
        };
        let target_rail = if let Some(modal) = modal {
            self.active_modal = modal;
            None
        } else {
            slug.and_then(|key| {
                let route = match key {
                    "summary" | "" | "activity" | "fundai" | "fund-ai" | "swaps" => {
                        PrivateFundsSubRoute::Overview
                    }
                    "pool" | "privacy_pools_v2" => PrivateFundsSubRoute::PrivacyPools,
                    "pqai_ethereum" => PrivateFundsSubRoute::PqaiEthereum,
                    "sepa" => PrivateFundsSubRoute::Monerium,
                    "gnosis_vpn" | "vpn" => PrivateFundsSubRoute::GnosisVpn,
                    "native_signer_defi" => PrivateFundsSubRoute::HardwareCustody,
                    _ => PrivateFundsSubRoute::from_alias(key)?,
                };
                PrivateFundsRailId::ALL
                    .iter()
                    .copied()
                    .find(|r| r.key() == route.canonical_slug())
            })
        };
        let mut switched_to = None;
        if let Some(target) = target_rail
            && self.active_rail != target
        {
            switched_to = Some(target);
            self.force_volatile_teardown(None, true);
            self.filter_query.clear();
            self.active_modal = ActivePrivateModal::None;
            self.status_banner = None;
            self.error_banner = None;
            self.active_rail = target;
            self.pending_input_sync = Some(target);
        }
        if target_rail == Some(PrivateFundsRailId::Overview) {
            self.select_overview(match slug {
                Some("activity") => OverviewTab::Activity,
                Some("fundai" | "fund-ai") => OverviewTab::FundAi,
                Some("swaps") => OverviewTab::Swaps,
                _ => OverviewTab::Balances,
            });
        }
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_item_id = Some(id.to_owned());
        } else if switched_to.is_some() {
            self.selected_item_id = None;
        }
        switched_to
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.error_banner = None;
        self.status_banner = Some(msg.into());
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.status_banner = None;
        self.error_banner = Some(msg.into());
    }

    pub fn is_synthetic_preview_mode(mode: BreakUiMode) -> bool {
        matches!(
            mode,
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge
        )
    }

    pub fn on_break_ui_mode_changed(&mut self, prev: BreakUiMode, next: BreakUiMode) {
        self.clear_overview_data();
        if Self::is_synthetic_preview_mode(prev) && !Self::is_synthetic_preview_mode(next) {
            self.reset_aztec_handoff();
            if matches!(
                self.gnosis_selected_dest.as_str(),
                "ch-zurich-hopr-01" | "de-frankfurt-hopr-02" | "jp-tokyo-hopr-03"
            ) {
                self.gnosis_selected_dest.clear();
            }
            self.clear_sign_plan = None;
            self.clear_sign_acks.clear();
            self.clear_sign_mutated_banner = None;
            self.clear_sign_dry_run_confirmed = false;
            self.staged_effect = None;
            if self.active_modal == ActivePrivateModal::ClearSign {
                self.active_modal = ActivePrivateModal::None;
            }
        }
    }

    pub fn bump_generation(&mut self) -> u64 {
        self.rails_status_gen = None;
        self.wallet_views = WalletViews::default();
        self.discard_quote();
        self.ui_generation = self.ui_generation.saturating_add(1);
        self.ui_generation
    }

    pub fn next_async_seq(&mut self) -> u64 {
        self.async_op_seq = self.async_op_seq.saturating_add(1);
        self.async_op_seq
    }

    pub fn wallet_sidecar_ready(&self) -> bool {
        self.rails_runtime
            .wallet_sidecar
            .as_ref()
            .is_some_and(|s| s.staged && s.verified)
            || self.hw_sidecar_staged == Some(true)
    }

    pub fn selected_hardware_device(&self) -> Option<LiveHardwareDevice> {
        let wanted = self.hw_selected_device_id.as_deref()?;
        self.hw_live_devices
            .iter()
            .find(|d| d.device_id == wanted && d.version_allowed)
            .cloned()
    }

    pub fn rail_runtime_status(&self, rail: PrivateFundsRailId) -> Option<&RailRuntimeStatus> {
        self.rails_runtime.rails.iter().find(|r| r.rail == rail)
    }

    pub fn apply_rails_runtime_status(&mut self, status: AllRailsRuntimeStatus) {
        if self.wallet_public_address != status.wallet_opened_address
            || self.wallet_chain_id != status.wallet_chain_id
        {
            self.clear_overview_data();
        }
        self.zcash_spendable_zatoshis = status.zcash_spendable_zatoshis;
        self.zcash_synced_height = status.zcash_synced_height;
        self.zcash_tip_height = status.zcash_tip_height;
        self.zcash_unified_address = status.zcash_unified_address.clone();
        if status.zcash_unified_address.is_some() || !status.zcash_pending_txids.is_empty() {
            self.zcash_unknown_outcome_txs = status.zcash_pending_txids.clone();
        }
        self.wallet_public_address = status.wallet_opened_address.clone();
        self.wallet_private_address = status.wallet_private_address.clone();
        self.wallet_chain_id = status.wallet_chain_id;
        self.zama_wrapper_valid = status.zama_wrapper_valid && !self.zama_wrapper_revoked;
        self.zama_interrupted_reconcile_count = status.zama_interrupted_count;
        self.gnosis_binaries_verified = status.gnosis_binaries_verified;
        if let Some(ref zc) = status.zcash_sidecar {
            self.zcash_pack_installed = zc.staged && zc.verified;
        }
        if let Some(ref ws) = status.wallet_sidecar {
            self.hw_sidecar_staged = Some(ws.staged && ws.verified);
        }
        self.rails_status_loaded = true;
        self.rails_runtime = status;
    }

    pub fn clear_revealed_secrets(&mut self) {
        wipe_opt_secret(&mut self.railgun_viewing_key_revealed);
        wipe_opt_secret(&mut self.seed_phrase_revealed);
        wipe_opt_secret(&mut self.zcash_seed_revealed);
        wipe_secret_string(&mut self.seed_import_draft);
        wipe_secret_string(&mut self.vault_passphrase_draft);
    }

    pub fn active_monerium_ledger(&self) -> &MoneriumDailyCapLedger {
        self.monerium_ledger_for(self.monerium_env == MoneriumEnvChoice::Production)
    }

    pub fn monerium_ledger_for(&self, is_prod: bool) -> &MoneriumDailyCapLedger {
        if is_prod {
            &self.monerium_prod_ledger
        } else {
            &self.monerium_sandbox_ledger
        }
    }

    pub fn reset_aztec_handoff(&mut self) {
        self.aztec_handoff_qr = None;
        self.aztec_revolut_step = 1;
    }

    pub fn toggle_aztec_network(&mut self) {
        self.aztec_network = if self.aztec_network == AztecNetworkChoice::TestnetAlpha {
            AztecNetworkChoice::LocalSandbox
        } else {
            AztecNetworkChoice::TestnetAlpha
        };
        self.reset_aztec_handoff();
    }

    pub fn advance_aztec_stepper(&mut self, mode: BreakUiMode) {
        if !Self::is_synthetic_preview_mode(mode) {
            self.reset_aztec_handoff();
            self.set_status(
                "Handoff inputs passed PII and wire checks. Attach a verified Aztec custody \
                 sidecar to sign a live mobile QR pointer.",
            );
            return;
        }
        self.aztec_revolut_step = if self.aztec_revolut_step >= 4 {
            1
        } else {
            self.aztec_revolut_step + 1
        };
        let net = self.aztec_network.wire_name();
        self.aztec_handoff_qr = (self.aztec_revolut_step > 1).then(|| {
            format!(
                "regentsmobile://aztec-handoff?v=1&action=fund&network={net}&fp=9a8b7c6d5e4f3a2b"
            )
        });
    }

    pub fn toggle_monerium_env(&mut self) {
        self.monerium_env = if self.monerium_env == MoneriumEnvChoice::Sandbox {
            MoneriumEnvChoice::Production
        } else {
            self.monerium_prod_opted_in = false;
            MoneriumEnvChoice::Sandbox
        };
        self.monerium_oauth_connected = false;
        self.invalidate_clear_sign("Monerium environment changed — re-stage order.");
    }

    pub fn verify_seal_backup_on_disk(&mut self, data_dir: &Path) {
        const SEAL_DIRS: &[&str] = &["seal-sepolia-dev", "seal-sepolia", "seal", "binaries", ""];
        const BKP_DIRS: &[&str] = &["seal-sepolia-dev", "seal-sepolia", "seal", ""];
        const BKP_NAMES: &[&str] = &["seal-sepolia-backup.json", "seal-sepolia.cloakseal"];
        let bin_names: &[&str] = if cfg!(windows) {
            &["seal.exe", "seal-cli.exe"]
        } else {
            &["seal", "seal-cli"]
        };
        let seal_dir = data_dir.join("seal-sepolia-dev");
        let explicit_bkp = std::env::var("CLOAK_SEAL_BACKUP_PATH")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
        let backup_path = match explicit_bkp {
            Some(raw) => {
                let p = PathBuf::from(&raw);
                if !is_regular_non_symlink(&p) {
                    self.seal_backup_gate = SealBackupGate::NotExported;
                    self.set_error(format!(
                        "Refused CLOAK_SEAL_BACKUP_PATH ({}): must be a non-empty regular non-symlink file.",
                        p.display()
                    ));
                    return;
                }
                Some(p)
            }
            None => find_regular_in_dirs(data_dir, BKP_DIRS, BKP_NAMES),
        };
        let receipt = match backup_path {
            Some(ref bkp) => {
                let bkp_str = bkp.to_string_lossy();
                match verify_backup_file(&bkp_str) {
                    Ok(rec) => {
                        let owner_only =
                            u32::from_str_radix(&rec.mode_octal, 8).is_ok_and(|m| (m & 0o077) == 0);
                        if !owner_only {
                            self.seal_backup_gate = SealBackupGate::NotExported;
                            self.set_error(format!(
                                "Refused SEAL backup {} (mode {}): owner-only 0600 permissions required.",
                                bkp.display(),
                                rec.mode_octal
                            ));
                            return;
                        }
                        self.seal_backup_gate = SealBackupGate::ExportedUnverified {
                            backup_path: bkp_str.into_owned(),
                        };
                        Some(rec)
                    }
                    Err(e) => {
                        self.seal_backup_gate = SealBackupGate::NotExported;
                        self.set_error(format!("Invalid SEAL backup {}: {e}", bkp.display()));
                        return;
                    }
                }
            }
            None => {
                self.seal_backup_gate = SealBackupGate::NotExported;
                None
            }
        };
        let bin_path = locate_installed_sidecar(
            "CLOAK_SEAL_BIN",
            bin_names,
            SEAL_DIRS,
            SEAL_DIRS,
            &[],
            false,
        )
        .filter(|p| is_regular_non_symlink(p))
        .or_else(|| find_regular_in_dirs(data_dir, SEAL_DIRS, bin_names));
        let Some(bin) = bin_path else {
            self.set_error(format!(
                "SEAL binary not installed (checked {} and CLOAK_SEAL_BIN). \
                 Install a SHA-256 pinned seal-cli binary and export a 0600 backup.",
                seal_dir.display()
            ));
            return;
        };
        let env_sha = std::env::var("CLOAK_SEAL_BIN_SHA256").ok();
        let expected_sha = env_sha
            .as_deref()
            .map(str::trim)
            .map(|s| s.strip_prefix("sha256:").unwrap_or(s))
            .unwrap_or("");
        if expected_sha.is_empty() {
            self.set_error(format!(
                "SEAL binary found at {}, but no 64-hex SHA-256 pin is configured \
                 (set CLOAK_SEAL_BIN_SHA256).",
                bin.display()
            ));
            return;
        }
        let Some(bkp_rec) = receipt else {
            self.set_error(format!(
                "No encrypted 0600 SEAL backup found under {} \
                 (checked seal-sepolia-backup.json and seal-sepolia.cloakseal).",
                seal_dir.display()
            ));
            return;
        };
        let bin_str = bin.to_string_lossy();
        match verify_pinned_binary(&bin_str, expected_sha)
            .map_err(|e| e.to_string())
            .and_then(|v| SealBackupGate::verify_with_binary(&v.sha256_hex, &bkp_rec.sha256_hex))
        {
            Ok(v) => {
                self.seal_backup_gate = v;
                self.set_status(
                    "Verified pinned SEAL binary SHA-256 and encrypted 0600 backup on disk.",
                );
            }
            Err(e) => self.set_error(e),
        }
    }

    pub fn check_gnosis_binaries_on_disk(&mut self, data_dir: &Path) {
        const SUBS: &[&str] = &["gnosis-vpn", "binaries", ""];
        let ext = if cfg!(windows) { ".exe" } else { "" };
        let missing: Vec<String> = [
            ("CLOAK_GNOSIS_VPN_CTL_BIN", format!("gnosis_vpn-ctl{ext}")),
            ("CLOAK_GNOSIS_VPN_ROOT_BIN", format!("gnosis_vpn-root{ext}")),
            (
                "CLOAK_GNOSIS_VPN_WORKER_BIN",
                format!("gnosis_vpn-worker{ext}"),
            ),
        ]
        .into_iter()
        .filter_map(|(env, name)| {
            locate_and_verify_sidecar_binary(env, &[name.as_str()], data_dir, SUBS).err()
        })
        .collect();
        if missing.is_empty() {
            self.gnosis_binaries_verified = true;
            self.set_status("Verified SHA-256 pins for gnosis_vpn-{ctl,root,worker} on disk.");
        } else {
            self.gnosis_binaries_verified = false;
            self.gnosis_connected = false;
            self.set_error(format!(
                "Gnosis VPN binaries not verified ({}/3 missing or unpinned): {}",
                missing.len(),
                missing[0]
            ));
        }
    }

    pub fn record_local_preview(&mut self, p: &PrivateClearSignPlan) {
        self.dry_run_records.insert(
            0,
            LocalDryRunRecord {
                id: format!("dryrun-r{}-{}", p.revision, self.dry_run_records.len()),
                rail: p.rail,
                headline: p.headline.clone(),
                detail: format!(
                    "JCS {} · Chain {} · Not broadcast",
                    cloak_ui_kit::middle_truncate(&p.plan_jcs_sha256, 18),
                    p.chain_id
                ),
                amount_display: p.amount_display.clone(),
            },
        );
        self.dry_run_records.truncate(64);
    }

    pub fn discard_quote(&mut self) {
        self.wallet_views.quote = None;
        if matches!(self.wallet_views.pending, Some((WalletRead::Quote, _))) {
            self.wallet_views.pending = None;
        }
        if self
            .clear_sign_plan
            .as_ref()
            .is_some_and(|p| p.rail == PrivateFundsRailId::Overview)
        {
            self.clear_sign_plan = None;
            self.clear_sign_acks.clear();
            if self.active_modal == ActivePrivateModal::ClearSign {
                self.active_modal = ActivePrivateModal::None;
            }
        }
    }

    pub fn invalidate_clear_sign(&mut self, reason: &str) {
        self.discard_quote();
        self.staged_effect = None;
        self.clear_sign_live_receipt = None;
        self.clear_sign_dispatch_gen = None;
        if self.clear_sign_plan.is_some() {
            self.clear_sign_acks.clear();
            self.clear_sign_dry_run_confirmed = false;
            self.clear_sign_mutated_banner = Some(reason.to_owned());
        }
    }

    pub fn sync_with_session(&mut self, sess: &AppSession) {
        if self.active_modal != ActivePrivateModal::PrivacyAudit {
            self.wallet_views.vaults = None;
            self.wallet_views.sweep = None;
            if matches!(
                self.wallet_views.pending,
                Some((WalletRead::Vaults | WalletRead::Sweep(_), _))
            ) {
                self.wallet_views.pending = None;
            }
        }
        if self.active_modal != ActivePrivateModal::ClearSign {
            self.discard_quote();
        }
        if self.privacy_shield_hidden {
            self.activity.load = ActivityLoad::Idle;
            self.wallet_views = WalletViews::default();
            self.discard_quote();
        } else if self.clear_sign_plan.as_ref().is_some_and(|plan| {
            plan.rail == PrivateFundsRailId::Overview
                && quote_expiry(plan, self.wallet_views.quote.as_ref()).is_none()
        }) {
            self.discard_quote();
            self.set_status("Preview expired. Review the request again.");
        }
        let initial = self.last_profile.is_none();
        let restricted =
            sess.security_profile == SecurityProfile::LocalOnly || sess.offline_session_enforced;
        let was_restricted =
            self.last_offline || self.last_profile == Some(SecurityProfile::LocalOnly);
        let became_restricted = restricted && (initial || !was_restricted);
        let gen_changed = !initial && self.last_service_generation != sess.service_generation;
        let epoch_changed = !initial && self.last_policy_epoch != sess.policy_epoch;
        let became_locked = sess.locked && !self.last_locked;
        let profile_changed = !initial && self.last_profile != Some(sess.security_profile);
        let tor_dropped = !initial && self.last_tor_available && !sess.tor_available;

        if became_restricted || became_locked || gen_changed || epoch_changed || profile_changed {
            let notice = if sess.offline_session_enforced {
                Some("Offline Session enforced: rails, HOPR tunnel, and previews cleared.")
            } else if sess.security_profile == SecurityProfile::LocalOnly {
                Some("Local only active: rails, HOPR tunnel, and previews cleared.")
            } else if became_locked {
                Some("Private Funds locked: viewing keys, previews, and approvals cleared.")
            } else if epoch_changed || gen_changed {
                Some("Security posture or generation changed: prior approvals invalidated.")
            } else {
                None
            };
            self.force_volatile_teardown(notice, restricted || became_locked);
            if !(restricted || became_locked)
                && let Some(ref p) = self.clear_sign_plan
                && (p.service_generation != sess.service_generation
                    || p.policy_epoch != sess.policy_epoch)
            {
                self.clear_sign_mutated_banner =
                    Some("Posture or generation changed — acknowledgments cleared.".into());
            }
        } else if tor_dropped {
            self.bump_generation();
            self.tor_probe_gen = None;
            self.ens_resolve_gen = None;
            self.ens_last_result = None;
            self.allowance_scan_gen = None;
            self.clear_sign_dispatch_gen = None;
            self.rails_status_gen = None;
            self.seal_quote_ready = None;
            self.seal_quote_amount_snapshot.clear();
            self.seal_quote_amount_exact.clear();
            self.ppv2_ens_resolved = None;
            self.clear_sign_acks.clear();
            self.clear_sign_dry_run_confirmed = false;
            self.staged_effect = None;
            if self.clear_sign_plan.as_ref().is_some_and(|p| {
                p.rail.spec().transport_policy == PrivateTransportPolicy::MandatoryTor
            }) {
                self.clear_sign_mutated_banner =
                    Some("Tor circuit dropped — acknowledgments cleared.".into());
            }
            self.set_status("Tor circuit dropped: pending quotes paused.");
        } else if restricted || sess.locked {
            self.clear_revealed_secrets();
            if self.owned_clipboard_digest.is_some() {
                self.pending_clipboard_scrub = true;
            }
            self.gnosis_connected = false;
            self.monerium_oauth_connected = false;
            self.monerium_prod_opted_in = false;
            self.clear_sign_acks.clear();
            self.clear_sign_plan = None;
            self.clear_sign_mutated_banner = None;
            self.clear_sign_dispatch_gen = None;
            self.clear_sign_live_receipt = None;
            self.staged_effect = None;
            self.tor_probe_gen = None;
            self.hw_scan_gen = None;
            self.allowance_scan_gen = None;
            self.ens_resolve_gen = None;
            self.seed_busy_gen = None;
            self.railgun_vk_busy_gen = None;
            self.rails_status_gen = None;
            if matches!(
                self.active_modal,
                ActivePrivateModal::ClearSign | ActivePrivateModal::SeedRecovery
            ) {
                self.active_modal = ActivePrivateModal::None;
            }
        }
        if self.active_modal != ActivePrivateModal::SeedRecovery
            && (self.seed_phrase_revealed.is_some()
                || self.zcash_seed_revealed.is_some()
                || !self.seed_import_draft.is_empty()
                || !self.vault_passphrase_draft.is_empty())
        {
            wipe_opt_secret(&mut self.seed_phrase_revealed);
            wipe_opt_secret(&mut self.zcash_seed_revealed);
            wipe_secret_string(&mut self.seed_import_draft);
            wipe_secret_string(&mut self.vault_passphrase_draft);
            self.pending_input_sync = Some(self.active_rail);
            if self.owned_clipboard_digest.is_some() {
                self.pending_clipboard_scrub = true;
            }
        }
        if sess.security_profile != SecurityProfile::PrivateCloud || sess.offline_session_enforced {
            self.tacit_pool_mining_opt_in = false;
            self.gnosis_connected = false;
            self.monerium_oauth_connected = false;
        }
        self.mark_session_synced(sess);
    }

    pub fn mark_session_synced(&mut self, sess: &AppSession) {
        self.last_service_generation = sess.service_generation;
        self.last_policy_epoch = sess.policy_epoch;
        self.last_profile = Some(sess.security_profile);
        self.last_offline = sess.offline_session_enforced;
        self.last_locked = sess.locked;
        self.last_tor_available = sess.tor_available;
    }

    pub fn clear_overview_data(&mut self) {
        self.discard_quote();
        self.wallet_views = WalletViews::default();
        self.activity = ActivityView::default();
        #[cfg(any(test, feature = "fixture-pilot"))]
        self.fixture_vaults.clear();
    }

    pub fn force_volatile_teardown(&mut self, notice: Option<&str>, hard_disconnect: bool) {
        self.clear_overview_data();
        self.bump_generation();
        self.tor_probe_gen = None;
        self.hw_scan_gen = None;
        self.allowance_scan_gen = None;
        self.clear_sign_dispatch_gen = None;
        self.ens_resolve_gen = None;
        self.seed_busy_gen = None;
        self.railgun_vk_busy_gen = None;
        self.clear_revealed_secrets();
        if self.owned_clipboard_digest.is_some() {
            self.pending_clipboard_scrub = true;
        }
        self.railgun_self_link_warning = None;
        self.ppv2_ens_resolved = None;
        self.ens_last_result = None;
        self.clear_sign_acks.clear();
        self.clear_sign_dry_run_confirmed = false;
        self.clear_sign_live_receipt = None;
        self.staged_effect = None;
        self.seal_quote_ready = None;
        self.seal_quote_amount_snapshot.clear();
        self.seal_quote_amount_exact.clear();
        self.reset_aztec_handoff();
        if hard_disconnect {
            self.overview_tab = OverviewTab::Balances;
            self.filter_query.clear();
            self.gnosis_connected = false;
            self.monerium_oauth_connected = false;
            self.monerium_prod_opted_in = false;
            self.tacit_vanity_gen = 0;
            self.tacit_vanity_iterations = 0;
            self.tacit_vanity_best = None;
            self.clear_sign_plan = None;
            self.clear_sign_mutated_banner = None;
            self.hw_selected_device_id = None;
            self.hw_scanned_once = false;
            self.hw_derivation_path = None;
            self.hw_live_devices.clear();
            self.hw_scan_status = None;
            self.allowance_scan_status = None;
            self.allowances.clear();
            self.seed_status_note = None;
            self.vault_last_backup = None;
            self.pqai_dry_run_note = None;
            self.dry_run_records.clear();
            self.zama_wrapper_valid = false;
            self.zama_wrapper_revoked = false;
            self.zama_unwrap_ready_to_finish = false;
            self.zama_interrupted_reconcile_count = 0;
            self.zama_auditor_grant_active = false;
            self.wallet_public_address = None;
            self.wallet_private_address = None;
            self.wallet_chain_id = None;
            self.allowance_chain_ids.clear();
            self.rails_status_loaded = false;
            self.rails_runtime = AllRailsRuntimeStatus::default();
            self.zcash_unified_address = None;
            self.zcash_spendable_zatoshis = 0;
            self.zcash_synced_height = 0;
            self.zcash_tip_height = 0;
            self.zcash_unknown_outcome_txs.clear();
            self.amount_draft.clear();
            self.recipient_draft.clear();
            self.memo_draft.clear();
            self.safe_address_draft.clear();
            self.monerium_iban_draft.clear();
            self.monerium_eur_draft.clear();
            self.aztec_revtag.clear();
            self.vault_restore_path_draft.clear();
            self.pending_input_sync = Some(self.active_rail);
            if matches!(
                self.active_modal,
                ActivePrivateModal::ClearSign | ActivePrivateModal::SeedRecovery
            ) {
                self.active_modal = ActivePrivateModal::None;
            }
        } else if let Some(ref p) = self.clear_sign_plan
            && (p.service_generation != self.last_service_generation
                || p.policy_epoch != self.last_policy_epoch)
        {
            self.clear_sign_mutated_banner =
                Some("Posture or generation changed — acknowledgments cleared.".into());
        }
        if let Some(msg) = notice {
            self.set_status(msg);
        }
    }

    fn create_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut App,
        wid: String,
        weak_win: WeakEntity<WorkspaceWindow>,
    ) -> Vec<Subscription> {
        let mk = |ph: &'static str, init: &str, max_len: usize, w: &mut Window, cx: &mut App| {
            let val = init.to_owned();
            cx.new(|cx| {
                let mut st = cloak_ui_kit::capped_input(w, cx, ph, max_len);
                if !val.is_empty() {
                    st.set_value(val, w, cx);
                }
                st
            })
        };
        let init_amt = if self.active_rail == PrivateFundsRailId::Monerium {
            self.monerium_eur_draft.as_str()
        } else {
            self.amount_draft.as_str()
        };
        let init_rec = match self.active_rail {
            PrivateFundsRailId::Monerium => self.monerium_iban_draft.as_str(),
            PrivateFundsRailId::Aztec => self.aztec_revtag.as_str(),
            _ => self.recipient_draft.as_str(),
        };
        let filter = mk(
            "Filter rows, hashes, or exits…",
            &self.filter_query,
            256,
            window,
            cx,
        );
        let amount = mk("Exact amount (e.g. 25.00)", init_amt, 64, window, cx);
        let recipient = mk("IBAN, @revtag, 0x, or .eth…", init_rec, 256, window, cx);
        let memo = mk(
            "Memo (banking PII blocked)…",
            &self.memo_draft,
            512,
            window,
            cx,
        );
        let safe_addr = mk(
            "Safe v1.4.1 address (0x…)",
            &self.safe_address_draft,
            128,
            window,
            cx,
        );
        let seed_import = cx.new(|cx| {
            let mut st = cloak_ui_kit::capped_input(
                window,
                cx,
                "12-word EVM or 24-word Zcash seed phrase…",
                512,
            )
            .masked(true);
            if !self.seed_import_draft.is_empty() {
                st.set_value(self.seed_import_draft.clone(), window, cx);
            }
            st
        });
        let vault_passphrase = cx.new(|cx| {
            let mut st =
                cloak_ui_kit::capped_input(window, cx, "Backup passphrase (>= 12 chars)…", 256)
                    .masked(true);
            if !self.vault_passphrase_draft.is_empty() {
                st.set_value(self.vault_passphrase_draft.clone(), window, cx);
            }
            st
        });
        let vault_path = mk(
            "Path to .cloakvault backup file…",
            &self.vault_restore_path_draft,
            4_096,
            window,
            cx,
        );

        let sub = |ent: &Entity<InputState>,
                   wid: &str,
                   weak: WeakEntity<WorkspaceWindow>,
                   cx: &mut App,
                   f: fn(&mut PrivateFundsUiState, String)| {
            let w = wid.to_owned();
            cx.subscribe(ent, move |st, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = st.read(cx).value().to_string();
                    update_window_state(cx, &w, |s| f(s, v));
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
        };
        let subs = vec![
            sub(&filter, &wid, weak_win.clone(), cx, |s, v| {
                s.activity.page = 0;
                s.rail_list_scroll = UniformListScrollHandle::new();
                s.filter_query = v.chars().take(120).collect();
            }),
            sub(&amount, &wid, weak_win.clone(), cx, |s, v| {
                match s.active_rail {
                    PrivateFundsRailId::PrivacyPoolsV2 if s.amount_draft == v => return,
                    PrivateFundsRailId::Monerium => s.monerium_eur_draft = v,
                    PrivateFundsRailId::Aztec => {
                        s.amount_draft = v;
                        s.reset_aztec_handoff();
                    }
                    _ => s.amount_draft = v,
                }
                if s.seal_quote_ready.is_some() && s.seal_quote_amount_snapshot != s.amount_draft {
                    s.seal_quote_ready = None;
                }
                s.invalidate_clear_sign(
                    "Amount edited — re-stage clear-sign preview before confirming.",
                );
            }),
            sub(&recipient, &wid, weak_win.clone(), cx, |s, v| {
                match s.active_rail {
                    PrivateFundsRailId::Monerium => s.monerium_iban_draft = v,
                    PrivateFundsRailId::Aztec => {
                        s.aztec_revtag = v.chars().take(64).collect();
                        s.reset_aztec_handoff();
                    }
                    _ => s.recipient_draft = v,
                }
                s.railgun_self_link_warning = None;
                s.ppv2_ens_resolved = None;
                s.ens_resolve_gen = None;
                s.invalidate_clear_sign(
                    "Recipient edited — re-stage clear-sign preview before confirming.",
                );
            }),
            sub(&memo, &wid, weak_win.clone(), cx, |s, v| {
                s.memo_draft = v.chars().take(128).collect();
                s.invalidate_clear_sign(
                    "Memo edited — re-stage clear-sign preview before confirming.",
                );
                if s.active_rail == PrivateFundsRailId::Aztec
                    || contains_banking_pii_or_secret(&s.memo_draft)
                {
                    s.reset_aztec_handoff();
                }
            }),
            sub(&safe_addr, &wid, weak_win.clone(), cx, |s, v| {
                s.safe_address_draft = v;
                s.invalidate_clear_sign(
                    "Safe address edited — re-stage clear-sign preview before confirming.",
                );
            }),
            sub(&seed_import, &wid, weak_win.clone(), cx, |s, mut v| {
                wipe_secret_string(&mut s.seed_import_draft);
                s.seed_import_draft = v.chars().take(512).collect();
                wipe_secret_string(&mut v);
            }),
            sub(&vault_passphrase, &wid, weak_win.clone(), cx, |s, mut v| {
                wipe_secret_string(&mut s.vault_passphrase_draft);
                s.vault_passphrase_draft = v.chars().take(256).collect();
                wipe_secret_string(&mut v);
            }),
            sub(&vault_path, &wid, weak_win, cx, |s, v| {
                s.vault_restore_path_draft = v.chars().take(512).collect();
            }),
        ];
        let surface_focus = cx.focus_handle();
        self.inputs = Some(SharedInputs {
            filter,
            amount,
            recipient,
            memo,
            safe_addr,
            seed_import,
            vault_passphrase,
            vault_path,
            surface_focus,
        });
        subs
    }
}

cloak_ui_kit::impl_window_store_global!(tuple pub PrivateFundsUiRegistry, PrivateFundsUiState);

pub fn ensure_window_eviction(window_id: &str, window: &mut Window, cx: &mut App) {
    cloak_ui_kit::ensure_global_window_eviction_with::<PrivateFundsUiState, PrivateFundsUiRegistry>(
        window_id,
        window,
        cx,
        |st, cx| {
            st.force_volatile_teardown(None, true);
            st.pending_clipboard_scrub = false;
            if let Some(target) = st.owned_clipboard_digest.take() {
                scrub_clipboard_digest(cx, target);
            }
        },
    );
}

pub fn with_window_state<R>(
    cx: &mut App,
    window_id: &str,
    f: impl FnOnce(&mut PrivateFundsUiState) -> R,
) -> R {
    if !cx.has_global::<PrivateFundsUiRegistry>() {
        cx.set_global(PrivateFundsUiRegistry::default());
    }
    cx.update_global::<PrivateFundsUiRegistry, R>(|reg, _| f(reg.0.entry_mut(window_id)))
}

pub(crate) fn teardown_window_if_present(cx: &mut App, window_id: &str) {
    let target = if cx.has_global::<PrivateFundsUiRegistry>() {
        cx.update_global::<PrivateFundsUiRegistry, Option<([u8; 16], [u8; 32])>>(|reg, _| {
            let st = reg.0.windows.get_mut(window_id)?;
            st.force_volatile_teardown(None, true);
            st.pending_clipboard_scrub = false;
            st.owned_clipboard_digest.take()
        })
    } else {
        None
    };
    if let Some(t) = target {
        scrub_clipboard_digest(cx, t);
    }
}

pub fn update_window_state(
    cx: &mut App,
    window_id: &str,
    f: impl FnOnce(&mut PrivateFundsUiState),
) {
    with_window_state(cx, window_id, f);
}

pub fn ensure_window_inputs(
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
    window_id: &str,
) {
    ensure_window_eviction(window_id, window, cx);
    if !with_window_state(cx, window_id, |s| s.inputs.is_none()) {
        return;
    }
    let weak_win = cx.weak_entity();
    let mut snap = with_window_state(cx, window_id, |s| s.clone());
    let subs = snap.create_inputs(window, cx, window_id.to_owned(), weak_win);
    let created = snap.inputs.take();
    cx.update_global::<PrivateFundsUiRegistry, ()>(|reg, _| {
        if let Some(st) = reg.0.windows.get_mut(window_id)
            && st.inputs.is_none()
        {
            st.inputs = created;
            reg.0.extend_subscriptions(window_id, subs);
        }
    });
}

pub fn sync_inputs_for_rail(
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
    window_id: &str,
    rail: PrivateFundsRailId,
) {
    let payload = with_window_state(cx, window_id, |s| {
        let inp = s.inputs.clone()?;
        let amt = if rail == PrivateFundsRailId::Monerium {
            s.monerium_eur_draft.clone()
        } else {
            s.amount_draft.clone()
        };
        let rec = match rail {
            PrivateFundsRailId::Monerium => s.monerium_iban_draft.clone(),
            PrivateFundsRailId::Aztec => s.aztec_revtag.clone(),
            _ => s.recipient_draft.clone(),
        };
        Some((
            inp,
            amt,
            rec,
            s.memo_draft.clone(),
            s.safe_address_draft.clone(),
            s.seed_import_draft.clone(),
            s.vault_passphrase_draft.clone(),
            s.vault_restore_path_draft.clone(),
        ))
    });
    if let Some((inp, amt, rec, memo, safe_addr, seed_imp, vault_pass, vault_path)) = payload {
        let sync = |ent: &Entity<InputState>, val: String, w: &mut Window, cx: &mut App| {
            if ent.read(cx).value().as_str() != val {
                ent.update(cx, |i, cx| i.set_value(val, w, cx));
            }
        };
        sync(&inp.filter, String::new(), window, cx);
        sync(&inp.amount, amt, window, cx);
        sync(&inp.recipient, rec, window, cx);
        sync(&inp.memo, memo, window, cx);
        sync(&inp.safe_addr, safe_addr, window, cx);
        sync(&inp.seed_import, seed_imp, window, cx);
        sync(&inp.vault_passphrase, vault_pass, window, cx);
        sync(&inp.vault_path, vault_path, window, cx);
    }
}
