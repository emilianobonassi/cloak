//! Shared Financial Query Contract (Milestone B).
//!
//! Composes Cloak's heterogeneous financial read models (public EVM operating wallets,
//! cross-rail bridge journals, shielded-wallet snapshots, and provider credits / payment channels)
//! behind one canonical, secret-free, fail-closed Rust query contract shared across
//! macOS (`CloakFFI`), Windows/Linux (`tauri`), `cloak` CLI, and permitted local MCP tools.
//!
//! # Invariants
//! 1. **Exact Base Units & Canonical Asset Identity:** On-chain balances stay in canonical base-10
//!    atomic integers qualified by chain/contract (`eip155:<chainId>/...`), never display symbols
//!    or floats. Fiat valuation is carried separately with its own timestamp and source.
//! 2. **A Failed or Missing Refresh Never Looks Like `$0`:** Every rail carries explicit
//!    `FreshnessState` (`current`, `cached`, `partial`, `unknown`, `blockedByPolicy`,
//!    `reconciliationRequired`) and `CoverageStatus`. Failed refreshes preserve cached balances
//!    as `estimatedStale` (`spendableNow = false`) or report `unknown`.
//! 3. **Generation & Policy Fencing:** Observations older than `expectedGeneration` cannot present
//!    themselves as current. `LocalOnly` and `offlineSessionEnforced` mark cloud/chain rails
//!    `blockedByPolicy` instead of `$0`.
//! 4. **Zero Secret Leakage & Remote MCP Hard-Block:** Structurally carries no private keys,
//!    seeds, viewing keys, or note secrets. MCP tools (`cloak_funds_*`) are strictly local-only
//!    (`remote_safe = false`) so Remote MCP Bridge leases can never read financial state.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app_platform::{DEFAULT_JOURNAL_MAX_BYTES, mcp_tool_def, read_bounded_json};
use crate::bridge::{ArcBridgeSnapshot, BridgeAsset, BridgeTransferRecord};
use crate::security_profile::SecurityProfile;

pub const FINANCIAL_QUERY_SCHEMA_VERSION: u32 = 1;
pub const FINANCIAL_QUERY_MCP_READ_TOOLS: &[&str] = &[
    "cloak_funds_overview",
    "cloak_funds_explain_balance",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrivacyCompartment {
    PublicOperating,
    BridgeTransit,
    ProviderAccount,
    PrivatePoolEvm,
    PrivatePoolUtxo,
    DevExperimental,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustodyKind {
    LocalIsolatedWallet,
    ShieldedPool,
    PaymentChannel,
    ProviderCreditAccount,
    BridgeEscrow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRef {
    pub compartment: PrivacyCompartment,
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_id: Option<u64>,
    pub label: String,
    pub custody_kind: CustodyKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetId {
    pub canonical_id: String,
    pub display_symbol: String,
    pub decimals: u8,
    #[serde(default)]
    pub is_usd_pegged_unit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExactQuantity {
    pub atomic: String,
    pub decimals: u8,
    pub formatted: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd_micro_equivalent: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiatValuation {
    pub usd_micro: u64,
    pub observed_at: DateTime<Utc>,
    pub source: String,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FreshnessState {
    Current,
    Cached,
    Partial,
    Unknown,
    BlockedByPolicy,
    ReconciliationRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BalanceCategory {
    Available,
    Reserved,
    ChannelLocked,
    AwaitingSettlement,
    ShieldedPendingConditions,
    RefundableAfterDelay,
    ProviderCredit,
    EstimatedStale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CoverageStatus {
    Queried,
    QueriedEmpty,
    NeverQueried,
    RefreshFailedPreservedCache,
    RefreshFailedNoCache,
    BlockedByPolicy,
    StaleSnapshot,
    ReconciliationRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageRecord {
    pub source: String,
    pub compartment: PrivacyCompartment,
    pub status: CoverageStatus,
    pub freshness: FreshnessState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_checkpoint: Option<String>,
    pub policy_epoch: u64,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinancialPosition {
    pub position_id: String,
    pub account: AccountRef,
    pub asset: AssetId,
    pub category: BalanceCategory,
    pub quantity: ExactQuantity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiat_valuation: Option<FiatValuation>,
    pub freshness: FreshnessState,
    pub spendable_now: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restrictions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_action: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttentionSeverity {
    Info,
    Warning,
    ActionRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinancialAttentionItem {
    pub code: String,
    pub severity: AttentionSeverity,
    pub compartment: PrivacyCompartment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_id: Option<String>,
    pub summary: String,
    pub recovery_action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryUsdTotals {
    pub available_micro_usd: u64,
    pub reserved_micro_usd: u64,
    pub channel_locked_micro_usd: u64,
    pub awaiting_settlement_micro_usd: u64,
    pub shielded_pending_conditions_micro_usd: u64,
    pub refundable_after_delay_micro_usd: u64,
    pub provider_credit_micro_usd: u64,
    pub estimated_stale_micro_usd: u64,
    pub total_spendable_now_micro_usd: u64,
}

// ---- 4 Narrow Concrete Adapter Inputs ----

/// Adapter 1: Public EVM operating wallet observation (Arc, Base, Tempo, Ethereum, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicEvmWalletObservation {
    pub account: AccountRef,
    pub asset: AssetId,
    pub source: String,
    #[serde(default)]
    pub queried: bool,
    #[serde(default)]
    pub refresh_failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_number: Option<u64>,
    #[serde(default = "default_stale_secs")]
    pub stale_after_secs: i64,
    #[serde(default)]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fiat_valuation: Option<FiatValuation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BridgeLegStatus {
    PendingSource,
    SourceConfirmedAwaitingDestination,
    AttestationReadyToMint,
    Completed,
    AmbiguousSubmission,
    FailedNeedsReconciliation,
}

/// Adapter 2: Cross-rail bridge operation observation (Arc CCTP, Circle Gateway, Relay.link).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeOperationObservation {
    pub operation_id: String,
    pub rail: String,
    pub source_account: AccountRef,
    pub source_asset: AssetId,
    pub destination_asset: AssetId,
    pub amount_atomic: String,
    pub status: BridgeLegStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_tx_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_tx_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

/// Adapter 3: Private-pool read model observation (EVM private pools, UTXO shielded pools).
/// Mirrors `wallet/engine/src/protocol.rs` read models without ever accepting secrets or viewing keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivatePoolObservation {
    pub protocol: String,
    pub account: AccountRef,
    pub asset: AssetId,
    #[serde(default)]
    pub queried: bool,
    #[serde(default)]
    pub refresh_failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spendable_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_conditions_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_reason: Option<String>,
    #[serde(default)]
    pub synced_block: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_unix: Option<i64>,
    #[serde(default = "default_stale_secs")]
    pub stale_after_secs: i64,
    #[serde(default)]
    pub stale_snapshot: bool,
    #[serde(default)]
    pub pending_recovery_count: usize,
    #[serde(default)]
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderBalanceKind {
    ProviderCredit,
    PaymentChannel,
}

/// Adapter 4: Provider-credit or payment-channel balance observation (Venice, Boundless Tempo MPP, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCreditOrChannelObservation {
    pub provider_id: String,
    pub account: AccountRef,
    pub kind: ProviderBalanceKind,
    pub asset: AssetId,
    #[serde(default)]
    pub queried: bool,
    #[serde(default)]
    pub refresh_failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_locked_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refundable_after_delay_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refund_unlock_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(default = "default_stale_secs")]
    pub stale_after_secs: i64,
    #[serde(default)]
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinancialQueryInput {
    #[serde(default = "default_profile")]
    pub security_profile: SecurityProfile,
    #[serde(default)]
    pub offline_session_enforced: bool,
    #[serde(default)]
    pub policy_epoch: u64,
    #[serde(default)]
    pub expected_generation: u64,
    #[serde(default)]
    pub evm_wallets: Vec<PublicEvmWalletObservation>,
    #[serde(default)]
    pub bridge_operations: Vec<BridgeOperationObservation>,
    #[serde(default)]
    pub private_pools: Vec<PrivatePoolObservation>,
    #[serde(default)]
    pub provider_balances: Vec<ProviderCreditOrChannelObservation>,
}

impl Default for FinancialQueryInput {
    fn default() -> Self {
        Self {
            security_profile: SecurityProfile::LocalOnly,
            offline_session_enforced: false,
            policy_epoch: 0,
            expected_generation: 0,
            evm_wallets: Vec::new(),
            bridge_operations: Vec::new(),
            private_pools: Vec::new(),
            provider_balances: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinancialQuerySnapshot {
    pub schema_version: u32,
    pub computed_at: DateTime<Utc>,
    pub security_profile: SecurityProfile,
    pub offline_session_enforced: bool,
    pub policy_epoch: u64,
    pub expected_generation: u64,
    pub overall_freshness: FreshnessState,
    pub has_uncertain_or_missing_sources: bool,
    pub usd_totals: CategoryUsdTotals,
    pub positions: Vec<FinancialPosition>,
    pub coverage: Vec<CoverageRecord>,
    pub attention_items: Vec<FinancialAttentionItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainBalanceRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_canonical_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<PrivacyCompartment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needed_atomic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needed_micro_usd: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceExplanation {
    pub can_fund_now: bool,
    pub overall_freshness: FreshnessState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_canonical_id: Option<String>,
    pub spendable_now_atomic: String,
    pub spendable_now_micro_usd: u64,
    pub non_spendable_by_category_micro_usd: BTreeMap<String, u64>,
    pub matching_position_ids: Vec<String>,
    pub blocking_reasons: Vec<String>,
    pub recommended_recovery_actions: Vec<String>,
}

fn default_stale_secs() -> i64 {
    300
}
fn default_profile() -> SecurityProfile {
    SecurityProfile::LocalOnly
}

pub fn parse_atomic_u128(raw: &str) -> Option<u128> {
    let t = raw.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<u128>().ok()
}

pub fn format_atomic_decimal(atomic: u128, decimals: u8) -> String {
    if decimals == 0 {
        return atomic.to_string();
    }
    let scale = 10u128.checked_pow(u32::from(decimals)).unwrap_or(1);
    let whole = atomic / scale;
    let frac = atomic % scale;
    let mut frac_str = format!("{frac:0width$}", width = usize::from(decimals));
    while frac_str.len() > 2 && frac_str.ends_with('0') {
        frac_str.pop();
    }
    if decimals <= 2 {
        format!("{whole}.{frac_str}")
    } else if frac == 0 {
        format!("{whole}.00")
    } else {
        format!("{whole}.{frac_str}")
    }
}

pub fn usd_micro_from_atomic(atomic: u128, asset: &AssetId) -> Option<u64> {
    if !asset.is_usd_pegged_unit {
        return None;
    }
    let micros = if asset.decimals == 6 {
        atomic
    } else if asset.decimals > 6 {
        let div = 10u128.checked_pow(u32::from(asset.decimals - 6))?;
        atomic / div
    } else {
        let mul = 10u128.checked_pow(u32::from(6 - asset.decimals))?;
        atomic.checked_mul(mul)?
    };
    Some(micros.min(u128::from(u64::MAX)) as u64)
}

pub fn make_exact_quantity(atomic: u128, asset: &AssetId) -> ExactQuantity {
    ExactQuantity {
        atomic: atomic.to_string(),
        decimals: asset.decimals,
        formatted: format_atomic_decimal(atomic, asset.decimals),
        usd_micro_equivalent: usd_micro_from_atomic(atomic, asset),
    }
}

fn is_stale(observed_at: Option<DateTime<Utc>>, stale_after_secs: i64, now: DateTime<Utc>) -> bool {
    match observed_at {
        Some(ts) => (now - ts).num_seconds() > stale_after_secs.max(1),
        None => true,
    }
}

fn rail_allowed_by_policy(profile: SecurityProfile, offline: bool, compartment: PrivacyCompartment) -> bool {
    if offline {
        return false;
    }
    match profile {
        SecurityProfile::LocalOnly => false,
        SecurityProfile::AnonCloud => matches!(
            compartment,
            PrivacyCompartment::PrivatePoolEvm | PrivacyCompartment::PrivatePoolUtxo
        ),
        SecurityProfile::PrivateCloud => true,
    }
}

fn merge_freshness(states: &[FreshnessState]) -> FreshnessState {
    if states.is_empty() {
        return FreshnessState::Unknown;
    }
    if states.contains(&FreshnessState::ReconciliationRequired) {
        return FreshnessState::ReconciliationRequired;
    }
    if states.iter().all(|s| *s == FreshnessState::BlockedByPolicy) {
        return FreshnessState::BlockedByPolicy;
    }
    if states.iter().all(|s| *s == FreshnessState::Current) {
        return FreshnessState::Current;
    }
    if states.iter().all(|s| *s == FreshnessState::Unknown) {
        return FreshnessState::Unknown;
    }
    if states.iter().all(|s| matches!(s, FreshnessState::Cached | FreshnessState::Current)) {
        return FreshnessState::Cached;
    }
    FreshnessState::Partial
}

struct OverviewBuilder {
    policy_epoch: u64,
    positions: Vec<FinancialPosition>,
    coverage: Vec<CoverageRecord>,
    attention_items: Vec<FinancialAttentionItem>,
}

impl OverviewBuilder {
    fn new(policy_epoch: u64) -> Self {
        Self {
            policy_epoch,
            positions: Vec::new(),
            coverage: Vec::new(),
            attention_items: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_coverage(
        &mut self,
        source: impl Into<String>,
        compartment: PrivacyCompartment,
        status: CoverageStatus,
        freshness: FreshnessState,
        observed_at: Option<DateTime<Utc>>,
        confirmed_checkpoint: Option<String>,
        generation: u64,
        failure_reason: Option<String>,
    ) {
        self.coverage.push(CoverageRecord {
            source: source.into(),
            compartment,
            status,
            freshness,
            observed_at,
            confirmed_checkpoint,
            policy_epoch: self.policy_epoch,
            generation,
            failure_reason,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_position(
        &mut self,
        position_id: String,
        account: AccountRef,
        asset: AssetId,
        category: BalanceCategory,
        atomic: u128,
        fiat_valuation: Option<FiatValuation>,
        freshness: FreshnessState,
        spendable_now: bool,
        restrictions: Vec<String>,
        recovery_action: Option<String>,
        evidence_refs: Vec<String>,
        source: String,
    ) {
        let quantity = make_exact_quantity(atomic, &asset);
        self.positions.push(FinancialPosition {
            position_id,
            account,
            asset,
            category,
            quantity,
            fiat_valuation,
            freshness,
            spendable_now,
            restrictions,
            recovery_action,
            evidence_refs,
            source,
        });
    }

    fn push_attention(
        &mut self,
        code: impl Into<String>,
        severity: AttentionSeverity,
        compartment: PrivacyCompartment,
        position_id: Option<String>,
        summary: String,
        recovery_action: impl Into<String>,
    ) {
        self.attention_items.push(FinancialAttentionItem {
            code: code.into(),
            severity,
            compartment,
            position_id,
            summary,
            recovery_action: recovery_action.into(),
        });
    }
}

/// Pure, deterministic reducer producing canonical financial facts across all platforms.
pub fn build_financial_overview(input: &FinancialQueryInput, now: DateTime<Utc>) -> FinancialQuerySnapshot {
    let mut b = OverviewBuilder::new(input.policy_epoch);

    // 1. Public EVM Operating Wallets
    for w in &input.evm_wallets {
        let pos_prefix = format!("evm:{}:{}", w.account.account_id, w.asset.canonical_id);
        let checkpoint = w.block_number.map(|n| format!("block:{n}"));
        if !rail_allowed_by_policy(input.security_profile, input.offline_session_enforced, w.account.compartment) {
            b.push_coverage(&w.source, w.account.compartment, CoverageStatus::BlockedByPolicy, FreshnessState::BlockedByPolicy, w.observed_at, checkpoint, w.generation, Some("Blocked by Local only or Offline Session policy.".into()));
            b.push_attention("rail_blocked_by_policy", AttentionSeverity::Info, w.account.compartment, Some(pos_prefix), format!("{} ({}) is paused by active security policy ({:?}).", w.account.label, w.asset.display_symbol, input.security_profile), "Switch Allowed connections to Cloud allowed and turn off Offline Session to inspect or use this wallet.");
            continue;
        }
        let gen_stale = input.expected_generation > 0 && w.generation < input.expected_generation;
        let avail_val = w.available_atomic.as_deref().and_then(parse_atomic_u128);
        let reserved_val = w.reserved_atomic.as_deref().and_then(parse_atomic_u128).unwrap_or(0);
        let time_stale = is_stale(w.observed_at, w.stale_after_secs, now);

        if w.refresh_failed {
            if let Some(cached) = avail_val {
                let cid = format!("{pos_prefix}:cached");
                b.push_coverage(&w.source, w.account.compartment, CoverageStatus::RefreshFailedPreservedCache, FreshnessState::Cached, w.observed_at, checkpoint.clone(), w.generation, w.failure_reason.clone());
                b.push_position(cid.clone(), w.account.clone(), w.asset.clone(), BalanceCategory::EstimatedStale, cached, w.fiat_valuation.clone(), FreshnessState::Cached, false, vec!["Last refresh failed; cached balance preserved until RPC confirms.".into()], Some("Retry balance refresh before sending funds.".into()), checkpoint.into_iter().collect(), w.source.clone());
                b.push_attention("refresh_failed_cached_preserved", AttentionSeverity::Warning, w.account.compartment, Some(cid), format!("{} refresh failed ({}); showing last verified cached balance.", w.account.label, w.failure_reason.as_deref().unwrap_or("RPC unreachable")), "Check network/Tor connectivity and refresh balances.");
            } else {
                b.push_coverage(&w.source, w.account.compartment, CoverageStatus::RefreshFailedNoCache, FreshnessState::Unknown, w.observed_at, checkpoint, w.generation, w.failure_reason.clone());
                b.push_attention("refresh_failed_balance_unknown", AttentionSeverity::Warning, w.account.compartment, Some(pos_prefix), format!("{} balance is unknown because refresh failed ({}).", w.account.label, w.failure_reason.as_deref().unwrap_or("RPC unreachable")), "Retry balance refresh; do not assume balance is zero.");
            }
            continue;
        }
        if !w.queried && avail_val.is_none() {
            b.push_coverage(&w.source, w.account.compartment, CoverageStatus::NeverQueried, FreshnessState::Unknown, None, None, w.generation, Some("Balance has not been queried yet.".into()));
            b.push_attention("balance_unknown_never_queried", AttentionSeverity::Info, w.account.compartment, Some(pos_prefix), format!("{} ({}) has not been queried yet.", w.account.label, w.asset.display_symbol), "Trigger a balance refresh to verify on-chain funds.");
            continue;
        }
        let atomic = avail_val.unwrap_or(0);
        let stale = gen_stale || time_stale;
        let freshness = if stale { FreshnessState::Cached } else { FreshnessState::Current };
        let cov_status = if stale { CoverageStatus::StaleSnapshot } else if atomic == 0 && reserved_val == 0 { CoverageStatus::QueriedEmpty } else { CoverageStatus::Queried };
        b.push_coverage(&w.source, w.account.compartment, cov_status, freshness, w.observed_at, checkpoint.clone(), w.generation, gen_stale.then(|| format!("Stale generation {} < expected {}.", w.generation, input.expected_generation)));
        if gen_stale {
            b.push_attention("stale_generation_observation", AttentionSeverity::Warning, w.account.compartment, Some(format!("{pos_prefix}:available")), format!("{} observation belongs to an older account/policy generation ({} < {}).", w.account.label, w.generation, input.expected_generation), "Refresh balances under the current account/policy generation.");
        }
        if atomic > 0 || reserved_val == 0 {
            b.push_position(
                format!("{pos_prefix}:available"),
                w.account.clone(),
                w.asset.clone(),
                if stale { BalanceCategory::EstimatedStale } else { BalanceCategory::Available },
                atomic,
                w.fiat_valuation.clone(),
                freshness,
                !stale && atomic > 0,
                if stale { vec!["Observation is stale; refresh before spending.".into()] } else { Vec::new() },
                stale.then(|| "Refresh balance to confirm live chain state.".into()),
                checkpoint.clone().into_iter().collect(),
                w.source.clone(),
            );
        }
        if reserved_val > 0 {
            b.push_position(format!("{pos_prefix}:reserved"), w.account.clone(), w.asset.clone(), BalanceCategory::Reserved, reserved_val, None, freshness, false, vec!["Reserved for an in-flight approved operation.".into()], Some("Wait for the active operation to settle or cancel it.".into()), checkpoint.into_iter().collect(), w.source.clone());
        }
    }

    // 2. Bridge Operations (Arc CCTP, Circle Gateway, Relay.link)
    for br in &input.bridge_operations {
        let pos_id = format!("bridge:{}:{}", br.rail, br.operation_id);
        let source = format!("bridge_journal:{}", br.rail);
        let amount = parse_atomic_u128(&br.amount_atomic).unwrap_or(0);
        let mut refs = Vec::new();
        if let Some(ref h) = br.origin_tx_hash { refs.push(format!("origin_tx:{h}")); }
        if let Some(ref h) = br.destination_tx_hash { refs.push(format!("dest_tx:{h}")); }
        if !rail_allowed_by_policy(input.security_profile, input.offline_session_enforced, PrivacyCompartment::BridgeTransit) {
            b.push_coverage(source, PrivacyCompartment::BridgeTransit, CoverageStatus::BlockedByPolicy, FreshnessState::BlockedByPolicy, br.updated_at, br.origin_tx_hash.clone(), br.generation, Some("Cross-rail bridge reconciliation requires Cloud allowed with Offline Session off.".into()));
            continue;
        }
        match br.status {
            BridgeLegStatus::Completed => {
                b.push_coverage(source, PrivacyCompartment::BridgeTransit, CoverageStatus::Queried, FreshnessState::Current, br.updated_at, br.destination_tx_hash.clone().or_else(|| br.origin_tx_hash.clone()), br.generation, None);
            }
            BridgeLegStatus::PendingSource | BridgeLegStatus::SourceConfirmedAwaitingDestination | BridgeLegStatus::AttestationReadyToMint => {
                let is_mint_ready = br.status == BridgeLegStatus::AttestationReadyToMint;
                let recovery = if is_mint_ready {
                    format!("Complete destination mint for {} ({}) on {}.", br.operation_id, br.destination_asset.display_symbol, br.rail)
                } else {
                    format!("Wait for destination settlement or run bridge status reconciliation for {}.", br.operation_id)
                };
                b.push_coverage(&source, PrivacyCompartment::BridgeTransit, CoverageStatus::Queried, FreshnessState::Current, br.updated_at, br.origin_tx_hash.clone(), br.generation, None);
                b.push_position(pos_id.clone(), br.source_account.clone(), br.destination_asset.clone(), BalanceCategory::AwaitingSettlement, amount, None, FreshnessState::Current, false, vec![if is_mint_ready { "Bridge attestation ready; destination mint required before funds are spendable.".into() } else { "In transit across chains; awaiting destination settlement.".into() }], Some(recovery.clone()), refs, source);
                b.push_attention(if is_mint_ready { "bridge_attestation_ready" } else { "bridge_awaiting_destination_leg" }, if is_mint_ready { AttentionSeverity::ActionRequired } else { AttentionSeverity::Info }, PrivacyCompartment::BridgeTransit, Some(pos_id), format!("Bridge {} ({} -> {}) is {:?}.", br.operation_id, br.source_asset.display_symbol, br.destination_asset.display_symbol, br.status), recovery);
            }
            BridgeLegStatus::AmbiguousSubmission | BridgeLegStatus::FailedNeedsReconciliation => {
                let recovery = format!("Reconcile source/destination receipts for bridge {} before retrying; do not double-submit.", br.operation_id);
                b.push_coverage(&source, PrivacyCompartment::BridgeTransit, CoverageStatus::ReconciliationRequired, FreshnessState::ReconciliationRequired, br.updated_at, br.origin_tx_hash.clone(), br.generation, br.failure_reason.clone().or_else(|| Some("Bridge outcome requires reconciliation.".into())));
                b.push_position(pos_id.clone(), br.source_account.clone(), br.source_asset.clone(), BalanceCategory::AwaitingSettlement, amount, None, FreshnessState::ReconciliationRequired, false, vec!["Bridge submission outcome is ambiguous or failed; reconciliation required.".into()], Some(recovery.clone()), refs, source);
                b.push_attention("bridge_reconciliation_required", AttentionSeverity::ActionRequired, PrivacyCompartment::BridgeTransit, Some(pos_id), format!("Bridge {} requires reconciliation ({}).", br.operation_id, br.failure_reason.as_deref().unwrap_or("destination leg missing")), recovery);
            }
        }
    }

    // 3. Private-Pool Read Models (protocol-agnostic shielded pool observations)
    for sw in &input.private_pools {
        let pos_prefix = format!("shielded:{}:{}:{}", sw.protocol, sw.account.account_id, sw.asset.canonical_id);
        let source = format!("shielded_wallet:{}", sw.protocol);
        let observed_at = sw.as_of_unix.and_then(|u| DateTime::<Utc>::from_timestamp(u, 0));
        let checkpoint = (sw.synced_block > 0).then(|| format!("block:{}", sw.synced_block));
        if !rail_allowed_by_policy(input.security_profile, input.offline_session_enforced, sw.account.compartment) {
            b.push_coverage(source, sw.account.compartment, CoverageStatus::BlockedByPolicy, FreshnessState::BlockedByPolicy, observed_at, checkpoint, sw.generation, Some("Shielded wallet sync is blocked by Local only / Offline Session policy.".into()));
            continue;
        }
        let spendable = sw.spendable_atomic.as_deref().and_then(parse_atomic_u128);
        let pending = sw.pending_conditions_atomic.as_deref().and_then(parse_atomic_u128).unwrap_or(0);
        let needs_recovery = sw.pending_recovery_count > 0 || sw.stale_snapshot;
        let gen_stale = input.expected_generation > 0 && sw.generation < input.expected_generation;
        let time_stale = is_stale(observed_at, sw.stale_after_secs, now);

        if sw.refresh_failed && spendable.is_none() && pending == 0 {
            b.push_coverage(source, sw.account.compartment, CoverageStatus::RefreshFailedNoCache, FreshnessState::Unknown, observed_at, checkpoint, sw.generation, sw.failure_reason.clone());
            b.push_attention("shielded_sync_failed_unknown", AttentionSeverity::Warning, sw.account.compartment, Some(pos_prefix), format!("{} shielded sync failed ({}); shielded balance is unknown.", sw.account.label, sw.failure_reason.as_deref().unwrap_or("sync error")), "Reconnect RPC/Tor and re-sync shielded notes.");
            continue;
        }
        if !sw.queried && spendable.is_none() && pending == 0 {
            b.push_coverage(source, sw.account.compartment, CoverageStatus::NeverQueried, FreshnessState::Unknown, None, None, sw.generation, Some("Shielded wallet has not synced yet.".into()));
            continue;
        }
        let freshness = if needs_recovery { FreshnessState::ReconciliationRequired } else if sw.refresh_failed || gen_stale || time_stale { FreshnessState::Cached } else { FreshnessState::Current };
        let cov_status = if needs_recovery { CoverageStatus::ReconciliationRequired } else if sw.refresh_failed { CoverageStatus::RefreshFailedPreservedCache } else if gen_stale || time_stale { CoverageStatus::StaleSnapshot } else if spendable.unwrap_or(0) == 0 && pending == 0 { CoverageStatus::QueriedEmpty } else { CoverageStatus::Queried };
        let reason = sw.failure_reason.clone().or_else(|| {
            if sw.stale_snapshot { Some("Persisted shielded snapshot is flagged stale; re-sync before spending.".into()) }
            else if sw.pending_recovery_count > 0 { Some(format!("{} pending shielded recovery record(s) require reconciliation.", sw.pending_recovery_count)) }
            else { None }
        });
        b.push_coverage(&source, sw.account.compartment, cov_status, freshness, observed_at, checkpoint.clone(), sw.generation, reason);
        if let Some(sp) = spendable {
            let stale_or_rec = freshness != FreshnessState::Current;
            b.push_position(
                format!("{pos_prefix}:spendable"),
                sw.account.clone(),
                sw.asset.clone(),
                if stale_or_rec { BalanceCategory::EstimatedStale } else { BalanceCategory::Available },
                sp,
                None,
                freshness,
                !stale_or_rec && sp > 0,
                if stale_or_rec { vec!["Shielded snapshot is stale or has pending recovery records; re-sync before spending.".into()] } else { Vec::new() },
                stale_or_rec.then(|| "Run shielded wallet sync & recovery reconciliation.".into()),
                checkpoint.clone().into_iter().collect(),
                source.clone(),
            );
        }
        if pending > 0 {
            let reason = sw.pending_reason.clone().unwrap_or_else(|| "Awaiting POI standby, ASP approval, or block confirmations.".into());
            let pid = format!("{pos_prefix}:pending");
            b.push_position(pid.clone(), sw.account.clone(), sw.asset.clone(), BalanceCategory::ShieldedPendingConditions, pending, None, freshness, false, vec![reason.clone()], Some("Wait for ASP/POI eligibility or use Ragequit where supported.".into()), checkpoint.into_iter().collect(), source);
            b.push_attention("shielded_notes_pending_conditions", AttentionSeverity::Info, sw.account.compartment, Some(pid), format!("{} has shielded notes awaiting spend conditions ({reason}).", sw.account.label), "Wait for ASP/POI standby completion or inspect note status in Private Funds.");
        }
        if needs_recovery {
            b.push_attention(if sw.pending_recovery_count > 0 { "shielded_recovery_incomplete" } else { "shielded_snapshot_stale" }, AttentionSeverity::ActionRequired, sw.account.compartment, Some(format!("{pos_prefix}:spendable")), format!("{} requires shielded reconciliation (staleSnapshot={}, pendingRecovery={}).", sw.account.label, sw.stale_snapshot, sw.pending_recovery_count), "Open Private Funds and run full shielded sync/reconciliation before sending.");
        }
    }

    // 4. Provider Credits & Payment Channels (Venice DIEM/USD, Boundless Tempo MPP, etc.)
    for pb in &input.provider_balances {
        let pos_prefix = format!("provider:{}:{}:{}", pb.provider_id, pb.account.account_id, pb.asset.canonical_id);
        let source = format!("provider:{}", pb.provider_id);
        if !rail_allowed_by_policy(input.security_profile, input.offline_session_enforced, pb.account.compartment) {
            b.push_coverage(source, pb.account.compartment, CoverageStatus::BlockedByPolicy, FreshnessState::BlockedByPolicy, pb.observed_at, None, pb.generation, Some("Provider credit/channel rail is blocked by Local only or Offline Session policy.".into()));
            continue;
        }
        let avail = pb.available_atomic.as_deref().and_then(parse_atomic_u128);
        let locked = pb.channel_locked_atomic.as_deref().and_then(parse_atomic_u128).unwrap_or(0);
        let refundable = pb.refundable_after_delay_atomic.as_deref().and_then(parse_atomic_u128).unwrap_or(0);
        let gen_stale = input.expected_generation > 0 && pb.generation < input.expected_generation;
        let time_stale = is_stale(pb.observed_at, pb.stale_after_secs, now);

        if pb.refresh_failed && avail.is_none() && locked == 0 && refundable == 0 {
            b.push_coverage(source, pb.account.compartment, CoverageStatus::RefreshFailedNoCache, FreshnessState::Unknown, pb.observed_at, None, pb.generation, pb.failure_reason.clone());
            b.push_attention("provider_balance_unknown", AttentionSeverity::Warning, pb.account.compartment, Some(pos_prefix), format!("{} balance check failed ({}); balance is unknown.", pb.account.label, pb.failure_reason.as_deref().unwrap_or("request failed")), "Retry provider balance check before assuming zero credit.");
            continue;
        }
        if !pb.queried && avail.is_none() && locked == 0 && refundable == 0 {
            b.push_coverage(source, pb.account.compartment, CoverageStatus::NeverQueried, FreshnessState::Unknown, None, None, pb.generation, Some("Provider balance has not been queried yet.".into()));
            continue;
        }
        let stale = pb.refresh_failed || gen_stale || time_stale;
        let freshness = if stale { FreshnessState::Cached } else { FreshnessState::Current };
        let cov_status = if pb.refresh_failed { CoverageStatus::RefreshFailedPreservedCache } else if stale { CoverageStatus::StaleSnapshot } else if avail.unwrap_or(0) == 0 && locked == 0 && refundable == 0 { CoverageStatus::QueriedEmpty } else { CoverageStatus::Queried };
        b.push_coverage(&source, pb.account.compartment, cov_status, freshness, pb.observed_at, None, pb.generation, pb.failure_reason.clone());

        if let Some(av) = avail {
            let cat = if stale { BalanceCategory::EstimatedStale } else if pb.kind == ProviderBalanceKind::ProviderCredit { BalanceCategory::ProviderCredit } else { BalanceCategory::Available };
            b.push_position(
                format!("{pos_prefix}:available"),
                pb.account.clone(),
                pb.asset.clone(),
                cat,
                av,
                None,
                freshness,
                !stale && av > 0,
                if pb.kind == ProviderBalanceKind::ProviderCredit { vec![format!("Provider credit usable only with {}.", pb.provider_id)] } else { Vec::new() },
                stale.then(|| format!("Refresh {} balance.", pb.provider_id)),
                Vec::new(),
                source.clone(),
            );
        }
        if locked > 0 {
            b.push_position(format!("{pos_prefix}:channel_locked"), pb.account.clone(), pb.asset.clone(), BalanceCategory::ChannelLocked, locked, None, freshness, false, vec![format!("Locked in active {} payment channel; close channel to withdraw to wallet.", pb.provider_id)], Some(format!("Close the {} payment channel when done to reclaim unused funds.", pb.provider_id)), Vec::new(), source.clone());
        }
        if refundable > 0 {
            let unlock_desc = pb.refund_unlock_at.map(|t| format!("Refundable after {}", t.to_rfc3339())).unwrap_or_else(|| "Refundable after settlement delay.".into());
            let rid = format!("{pos_prefix}:refundable");
            b.push_position(rid.clone(), pb.account.clone(), pb.asset.clone(), BalanceCategory::RefundableAfterDelay, refundable, None, freshness, false, vec![unlock_desc.clone()], Some(format!("Claim refund from {} once unlock window passes.", pb.provider_id)), Vec::new(), source);
            b.push_attention("channel_refund_pending_delay", AttentionSeverity::Info, pb.account.compartment, Some(rid), format!("{} has funds awaiting refund unlock ({unlock_desc}).", pb.account.label), format!("Wait until unlock window completes and claim refund in {}.", pb.provider_id));
        }
    }

    let (positions, coverage, attention_items) = (b.positions, b.coverage, b.attention_items);

    // Compute exact integer USD totals by operational category (only USD-pegged assets!).
    let mut usd_totals = CategoryUsdTotals::default();
    for pos in &positions {
        let Some(micros) = pos.quantity.usd_micro_equivalent else {
            continue;
        };
        match pos.category {
            BalanceCategory::Available => {
                usd_totals.available_micro_usd = usd_totals.available_micro_usd.saturating_add(micros);
                if pos.spendable_now {
                    usd_totals.total_spendable_now_micro_usd = usd_totals.total_spendable_now_micro_usd.saturating_add(micros);
                }
            }
            BalanceCategory::Reserved => {
                usd_totals.reserved_micro_usd = usd_totals.reserved_micro_usd.saturating_add(micros);
            }
            BalanceCategory::ChannelLocked => {
                usd_totals.channel_locked_micro_usd = usd_totals.channel_locked_micro_usd.saturating_add(micros);
            }
            BalanceCategory::AwaitingSettlement => {
                usd_totals.awaiting_settlement_micro_usd = usd_totals.awaiting_settlement_micro_usd.saturating_add(micros);
            }
            BalanceCategory::ShieldedPendingConditions => {
                usd_totals.shielded_pending_conditions_micro_usd = usd_totals.shielded_pending_conditions_micro_usd.saturating_add(micros);
            }
            BalanceCategory::RefundableAfterDelay => {
                usd_totals.refundable_after_delay_micro_usd = usd_totals.refundable_after_delay_micro_usd.saturating_add(micros);
            }
            BalanceCategory::ProviderCredit => {
                usd_totals.provider_credit_micro_usd = usd_totals.provider_credit_micro_usd.saturating_add(micros);
                if pos.spendable_now {
                    usd_totals.total_spendable_now_micro_usd = usd_totals.total_spendable_now_micro_usd.saturating_add(micros);
                }
            }
            BalanceCategory::EstimatedStale => {
                usd_totals.estimated_stale_micro_usd = usd_totals.estimated_stale_micro_usd.saturating_add(micros);
            }
        }
    }

    let cov_states: Vec<FreshnessState> = coverage.iter().map(|c| c.freshness).collect();
    let overall_freshness = merge_freshness(&cov_states);
    let has_uncertain_or_missing_sources = coverage.iter().any(|c| {
        matches!(
            c.status,
            CoverageStatus::NeverQueried
                | CoverageStatus::RefreshFailedNoCache
                | CoverageStatus::RefreshFailedPreservedCache
                | CoverageStatus::StaleSnapshot
                | CoverageStatus::ReconciliationRequired
        )
    });

    FinancialQuerySnapshot {
        schema_version: FINANCIAL_QUERY_SCHEMA_VERSION,
        computed_at: now,
        security_profile: input.security_profile,
        offline_session_enforced: input.offline_session_enforced,
        policy_epoch: input.policy_epoch,
        expected_generation: input.expected_generation,
        overall_freshness,
        has_uncertain_or_missing_sources,
        usd_totals,
        positions,
        coverage,
        attention_items,
    }
}

/// Deterministic explanation answering: "Why can or can't this balance fund my next action?"
pub fn explain_balance(snapshot: &FinancialQuerySnapshot, req: &ExplainBalanceRequest) -> BalanceExplanation {
    let matching: Vec<&FinancialPosition> = snapshot
        .positions
        .iter()
        .filter(|p| req.asset_canonical_id.as_deref().is_none_or(|id| p.asset.canonical_id == id))
        .filter(|p| req.compartment.is_none_or(|c| p.account.compartment == c))
        .collect();

    let mut spendable_atomic: u128 = 0;
    let mut spendable_micro_usd: u64 = 0;
    let mut non_spendable: BTreeMap<String, u64> = BTreeMap::new();
    let mut blocking_reasons = Vec::new();
    let mut recovery_actions = Vec::new();

    for pos in &matching {
        let amt = parse_atomic_u128(&pos.quantity.atomic).unwrap_or(0);
        if pos.spendable_now {
            spendable_atomic = spendable_atomic.saturating_add(amt);
            if let Some(m) = pos.quantity.usd_micro_equivalent {
                spendable_micro_usd = spendable_micro_usd.saturating_add(m);
            }
        } else {
            let cat_key = serde_json::to_value(pos.category)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "other".into());
            if let Some(m) = pos.quantity.usd_micro_equivalent {
                *non_spendable.entry(cat_key).or_insert(0) += m;
            }
            for r in &pos.restrictions {
                if !blocking_reasons.contains(r) {
                    blocking_reasons.push(r.clone());
                }
            }
            if let Some(ref act) = pos.recovery_action
                && !recovery_actions.contains(act)
            {
                recovery_actions.push(act.clone());
            }
        }
    }

    for cov in &snapshot.coverage {
        if req.compartment.is_some_and(|c| c != cov.compartment) {
            continue;
        }
        match cov.status {
            CoverageStatus::BlockedByPolicy => {
                let msg = cov.failure_reason.clone().unwrap_or_else(|| "Blocked by active SecurityProfile or Offline Session.".into());
                if !blocking_reasons.contains(&msg) {
                    blocking_reasons.push(msg);
                }
            }
            CoverageStatus::NeverQueried | CoverageStatus::RefreshFailedNoCache => {
                let msg = format!("{} balance is unknown ({:?}).", cov.source, cov.status);
                if !blocking_reasons.contains(&msg) {
                    blocking_reasons.push(msg);
                }
            }
            CoverageStatus::ReconciliationRequired => {
                let msg = cov.failure_reason.clone().unwrap_or_else(|| format!("{} requires reconciliation before spending.", cov.source));
                if !blocking_reasons.contains(&msg) {
                    blocking_reasons.push(msg);
                }
            }
            _ => {}
        }
    }

    for item in &snapshot.attention_items {
        if req.compartment.is_some_and(|c| c != item.compartment) {
            continue;
        }
        if !recovery_actions.contains(&item.recovery_action) {
            recovery_actions.push(item.recovery_action.clone());
        }
    }

    let meets_atomic = req
        .needed_atomic
        .as_deref()
        .and_then(parse_atomic_u128)
        .is_none_or(|need| spendable_atomic >= need);
    let meets_usd = req.needed_micro_usd.is_none_or(|need| spendable_micro_usd >= need);
    let blocked_by_policy = snapshot.overall_freshness == FreshnessState::BlockedByPolicy;
    let can_fund_now = !blocked_by_policy && meets_atomic && meets_usd && (spendable_atomic > 0 || (req.needed_atomic.is_none() && req.needed_micro_usd.is_none() && !matching.is_empty()));

    if !meets_atomic || !meets_usd {
        blocking_reasons.push("Immediately spendable balance is below the requested amount.".into());
    }

    BalanceExplanation {
        can_fund_now,
        overall_freshness: snapshot.overall_freshness,
        asset_canonical_id: req.asset_canonical_id.clone(),
        spendable_now_atomic: spendable_atomic.to_string(),
        spendable_now_micro_usd: spendable_micro_usd,
        non_spendable_by_category_micro_usd: non_spendable,
        matching_position_ids: matching.iter().map(|p| p.position_id.clone()).collect(),
        blocking_reasons,
        recommended_recovery_actions: recovery_actions,
    }
}

/// Reads persisted local bridge journals read-only (zero writes) into a `FinancialQueryInput`
/// so CLI, Tauri, macOS, and permitted local MCP tools inspect live on-disk transit state cleanly.
pub fn collect_local_journal_financial_input(
    data_dir: &Path,
    security_profile: SecurityProfile,
    offline_session_enforced: bool,
    policy_epoch: u64,
    expected_generation: u64,
) -> FinancialQueryInput {
    let mut input = FinancialQueryInput {
        security_profile,
        offline_session_enforced,
        policy_epoch,
        expected_generation,
        ..Default::default()
    };

    let arc_asset = AssetId {
        canonical_id: "eip155:5042002/native".into(),
        display_symbol: "USDC".into(),
        decimals: 6,
        is_usd_pegged_unit: true,
    };
    let base_usdc = AssetId {
        canonical_id: "eip155:8453/erc20:0x833589fcd6edb6e08f4c7c32d4f71b54bda02913".into(),
        display_symbol: "USDC".into(),
        decimals: 6,
        is_usd_pegged_unit: true,
    };
    let arc_account = AccountRef {
        compartment: PrivacyCompartment::BridgeTransit,
        account_id: "bridge:arc".into(),
        chain_id: Some(5042002),
        label: "Arc Bridge".into(),
        custody_kind: CustodyKind::BridgeEscrow,
    };

    let arc_path = data_dir.join("wallet").join("arc-bridge-journal.json");
    match read_bounded_json::<ArcBridgeSnapshot>(&arc_path, DEFAULT_JOURNAL_MAX_BYTES) {
        Ok(Some(snap)) => {
            for burn in snap.pending_cctp_burns {
                input.bridge_operations.push(BridgeOperationObservation {
                    operation_id: burn.burn_tx_hash.clone(),
                    rail: "arc_cctp".into(),
                    source_account: arc_account.clone(),
                    source_asset: arc_asset.clone(),
                    destination_asset: base_usdc.clone(),
                    amount_atomic: burn.amount_micro_units.to_string(),
                    status: BridgeLegStatus::SourceConfirmedAwaitingDestination,
                    origin_tx_hash: Some(burn.burn_tx_hash),
                    destination_tx_hash: None,
                    updated_at: Some(burn.created_at),
                    generation: expected_generation,
                    failure_reason: None,
                });
            }
            for gw in snap.recent_gateway_transfers {
                let status = match gw.status.to_ascii_lowercase().as_str() {
                    "completed" | "success" => BridgeLegStatus::Completed,
                    "failed" | "error" => BridgeLegStatus::FailedNeedsReconciliation,
                    _ => BridgeLegStatus::SourceConfirmedAwaitingDestination,
                };
                input.bridge_operations.push(BridgeOperationObservation {
                    operation_id: gw.transfer_id,
                    rail: "circle_gateway".into(),
                    source_account: arc_account.clone(),
                    source_asset: arc_asset.clone(),
                    destination_asset: base_usdc.clone(),
                    amount_atomic: gw.amount_micro_units.to_string(),
                    status,
                    origin_tx_hash: None,
                    destination_tx_hash: gw.mint_tx_hash,
                    updated_at: Some(gw.created_at),
                    generation: expected_generation,
                    failure_reason: (status == BridgeLegStatus::FailedNeedsReconciliation).then(|| format!("Gateway transfer reported status '{}'.", gw.status)),
                });
            }
        }
        Ok(None) => {}
        Err(err) => {
            input.bridge_operations.push(BridgeOperationObservation {
                operation_id: "arc-bridge-journal-corrupt".into(),
                rail: "arc_cctp".into(),
                source_account: arc_account.clone(),
                source_asset: arc_asset.clone(),
                destination_asset: base_usdc.clone(),
                amount_atomic: "0".into(),
                status: BridgeLegStatus::FailedNeedsReconciliation,
                origin_tx_hash: None,
                destination_tx_hash: None,
                updated_at: None,
                generation: expected_generation,
                failure_reason: Some(format!("Arc bridge journal failed integrity load: {err}")),
            });
        }
    }

    let relay_path = data_dir.join("wallet").join("bridge-journal.json");
    if let Ok(Some(records)) = read_bounded_json::<Vec<BridgeTransferRecord>>(&relay_path, DEFAULT_JOURNAL_MAX_BYTES) {
        for rec in records {
            let status = match rec.status.to_ascii_lowercase().as_str() {
                "success" | "completed" => BridgeLegStatus::Completed,
                "failed" | "refunded" | "reverted" => BridgeLegStatus::FailedNeedsReconciliation,
                _ if rec.origin_tx_hash.is_some() && rec.destination_tx_hash.is_none() => BridgeLegStatus::SourceConfirmedAwaitingDestination,
                _ => BridgeLegStatus::PendingSource,
            };
            let asset_of = |a: BridgeAsset| match a {
                BridgeAsset::ArcUsdc => AssetId {
                    canonical_id: "eip155:5042002/native".into(),
                    display_symbol: "USDC".into(),
                    decimals: 18,
                    is_usd_pegged_unit: true,
                },
                BridgeAsset::BaseUsdc => base_usdc.clone(),
                BridgeAsset::TempoUsdce => AssetId {
                    canonical_id: "eip155:4217/erc20:0x20c000000000000000000000b9537d11c60e8b50".into(),
                    display_symbol: "USDC.e".into(),
                    decimals: 6,
                    is_usd_pegged_unit: true,
                },
                BridgeAsset::EthereumEth => AssetId {
                    canonical_id: "eip155:1/native".into(),
                    display_symbol: "ETH".into(),
                    decimals: 18,
                    is_usd_pegged_unit: false,
                },
            };
            let dst = asset_of(rec.destination);
            let atomic = rec.destination.parse_atomic_amount(&rec.amount_out_formatted).unwrap_or_else(|| "0".into());
            input.bridge_operations.push(BridgeOperationObservation {
                operation_id: rec.request_id,
                rail: "relay".into(),
                source_account: arc_account.clone(),
                source_asset: asset_of(rec.origin),
                destination_asset: dst,
                amount_atomic: atomic,
                status,
                origin_tx_hash: rec.origin_tx_hash,
                destination_tx_hash: rec.destination_tx_hash,
                updated_at: Some(rec.updated_at),
                generation: expected_generation,
                failure_reason: (status == BridgeLegStatus::FailedNeedsReconciliation).then(|| format!("Relay transfer reported status '{}'.", rec.status)),
            });
        }
    }

    input
}

/// Permitted local-only MCP tool definitions (strictly `remote_safe = false`; NEVER exposed to Remote MCP Bridge).
pub fn financial_query_mcp_tool_definitions() -> Vec<Value> {
    vec![
        mcp_tool_def(
            "cloak_funds_overview",
            "Read-only local financial overview answering what funds exist, spendable vs locked/in-transit/pending categories, freshness, coverage, and reconciliation needs. Local-only (hard-blocked on Remote MCP Bridge leases; never exposes private keys or viewing keys).",
            json!({
                "input": { "type": "object", "description": "Optional canonical FinancialQueryInput snapshot to normalize; omit to inspect local persisted bridge/journal state read-only." },
                "nowRfc3339": { "type": "string", "description": "Optional RFC 3339 timestamp for deterministic freshness evaluation." }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_funds_explain_balance",
            "Explain deterministically whether a balance can fund an operation now, what funds are locked/pending/stale/blocked, and what recovery action is needed. Local-only (hard-blocked on Remote MCP Bridge leases).",
            json!({
                "input": { "type": "object", "description": "Optional canonical FinancialQueryInput snapshot; omit to inspect local persisted bridge/journal state." },
                "nowRfc3339": { "type": "string", "description": "Optional RFC 3339 timestamp for deterministic freshness evaluation." },
                "assetCanonicalId": { "type": "string" },
                "compartment": { "type": "string" },
                "neededAtomic": { "type": "string" },
                "neededMicroUsd": { "type": "integer" }
            }),
            &[],
            true,
        ),
    ]
}

pub fn dispatch_financial_query_mcp_tool(
    data_dir: &Path,
    name: &str,
    args: &Value,
    is_remote: bool,
    security_profile: Option<SecurityProfile>,
    offline_session_enforced: bool,
) -> Result<Value, (u16, &'static str, String)> {
    if is_remote {
        return Err((
            403,
            "remote_mcp_tool_forbidden",
            "Financial query tools are hard-blocked on Remote MCP Bridge leases (readFinancialInfo).".into(),
        ));
    }
    let now = args
        .get("nowRfc3339")
        .and_then(Value::as_str)
        .map(|s| DateTime::parse_from_rfc3339(s).map(|dt| dt.with_timezone(&Utc)))
        .transpose()
        .map_err(|e| (400, "invalid_request", format!("Invalid nowRfc3339: {e}")))?
        .unwrap_or_else(Utc::now);

    let eff_profile = if offline_session_enforced {
        SecurityProfile::LocalOnly
    } else {
        security_profile.unwrap_or(SecurityProfile::LocalOnly)
    };
    let mut input: FinancialQueryInput = if let Some(raw_input) = args.get("input") {
        serde_json::from_value(raw_input.clone())
            .map_err(|e| (400, "invalid_request", format!("Invalid FinancialQueryInput: {e}")))?
    } else {
        let epoch = crate::agent_home::PolicyEpochStore::open(data_dir)
            .current(now)
            .ok()
            .flatten()
            .map(|s| s.policy_epoch)
            .unwrap_or(0);
        collect_local_journal_financial_input(data_dir, eff_profile, offline_session_enforced, epoch, 1)
    };
    // Enforce live caller posture (input cannot widen offline, LocalOnly, or AnonCloud posture).
    if offline_session_enforced {
        input.offline_session_enforced = true;
    }
    match eff_profile {
        SecurityProfile::LocalOnly => input.security_profile = SecurityProfile::LocalOnly,
        SecurityProfile::AnonCloud if input.security_profile == SecurityProfile::PrivateCloud => {
            input.security_profile = SecurityProfile::AnonCloud;
        }
        _ => {}
    }

    let snapshot = build_financial_overview(&input, now);
    match name {
        "cloak_funds_overview" => serde_json::to_value(snapshot)
            .map_err(|e| (500, "serialize_error", e.to_string())),
        "cloak_funds_explain_balance" => {
            let req = ExplainBalanceRequest {
                asset_canonical_id: args.get("assetCanonicalId").and_then(Value::as_str).map(ToOwned::to_owned),
                compartment: args.get("compartment").cloned().map(serde_json::from_value).transpose()
                    .map_err(|e| (400, "invalid_request", format!("Invalid compartment: {e}")))?,
                needed_atomic: args.get("neededAtomic").and_then(Value::as_str).map(ToOwned::to_owned),
                needed_micro_usd: args.get("neededMicroUsd").and_then(Value::as_u64),
            };
            let explanation = explain_balance(&snapshot, &req);
            serde_json::to_value(explanation).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        _ => Err((404, "unknown_tool", format!("Unknown financial query MCP tool '{name}'."))),
    }
}
