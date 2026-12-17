//! Canonical review, position, decision, operation, and audience-projection contracts.

use crate::amount::{AssetAmount, DecimalParseError, DisplayLocale, U256};
use crate::jcs::{JcsError, canonical_jcs_string, sha256_prefixed_jcs};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const REVIEW_PLAN_SCHEMA_VERSION: u32 = 1;
pub const REVIEW_PLAN_PURPOSE: &str = "cloak.wallet.review.v1";
pub const GLOBAL_INBOX_WALLET_SUMMARY: &str = "Wallet review requested";
pub const UNCERTAIN_DISPATCH_MESSAGE: &str =
    "We couldn’t confirm whether it was sent. Check status before trying again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RailKind {
    Evm,
    ZcashShielded,
    PrivacyPools,
    Railgun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkClass {
    LocalFixture,
    LocalTestnet,
    PublicTestnet,
    Mainnet,
}

impl NetworkClass {
    pub const fn persistent_badge(self) -> &'static str {
        match self {
            Self::LocalFixture => "Offline Fixture",
            Self::LocalTestnet => "Local Testnet",
            Self::PublicTestnet => "Public Testnet",
            Self::Mainnet => "Mainnet",
        }
    }

    pub const fn is_test_environment(self) -> bool {
        !matches!(self, Self::Mainnet)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrivacyContext {
    Public,
    Shielded,
    IsolatedRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EffectiveRoute {
    OfflineFixture,
    LocalLoopback,
    TorOnion,
    DirectHttps,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationCapability {
    pub supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}

/// Canonical chain/network context separating chain ID from rail kind, fork instance, and route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainContext {
    /// CAIP-2 reference when available (e.g., `"eip155:31337"` or `"bip122:zcash-testnet"`).
    pub caip2: String,
    pub rail_kind: RailKind,
    pub network_class: NetworkClass,
    pub chain_name: String,
    /// Monotonic fork or local instance identifier (distinguishes fork resets sharing a chain ID).
    pub instance_generation: String,
    pub privacy_context: PrivacyContext,
    pub effective_route: EffectiveRoute,
    /// Per-operation support matrix keyed by stable operation kind (e.g., `"evm.transfer"`).
    #[serde(default)]
    pub operation_capabilities: BTreeMap<String, OperationCapability>,
}

impl ChainContext {
    pub fn capability_for(&self, operation_kind: &str) -> OperationCapability {
        self.operation_capabilities
            .get(operation_kind)
            .cloned()
            .unwrap_or(OperationCapability {
                supported: false,
                reason: Some(format!(
                    "Operation '{operation_kind}' is not enabled on {}.",
                    self.chain_name
                )),
                remedy: Some(
                    "Review details only or switch to a supported test environment.".into(),
                ),
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum FreshnessStatus {
    Fresh,
    Stale { reason: String },
    Unavailable { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HoldKind {
    Reserved,
    Pending,
    Locked,
    UnknownOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionHold {
    pub hold_id: String,
    pub operation_id: String,
    pub kind: HoldKind,
    pub amount: AssetAmount,
    /// True when the observed balance snapshot already reflects this hold on chain.
    pub reflected_in_observed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuationQuote {
    pub quote_source: String,
    pub quoted_at_rfc3339: String,
    pub micro_usd_per_unit: u64,
    pub fresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PositionError {
    #[error("invalid position amount: {0}")]
    Amount(#[from] DecimalParseError),
    #[error("hold asset mismatch against position asset")]
    AssetMismatch,
    #[error("arithmetic overflow while aggregating holds")]
    Overflow,
}

/// Account asset position separating observed state from linked holds and optional valuation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub account_id: String,
    pub privacy_context: PrivacyContext,
    pub observed: AssetAmount,
    pub observed_source: String,
    pub observed_block_ref: String,
    pub freshness: FreshnessStatus,
    #[serde(default)]
    pub holds: Vec<PositionHold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valuation: Option<ValuationQuote>,
}

impl Position {
    /// Total unresolved holds across reserved, pending, locked, and unknown-outcome obligations.
    pub fn total_unresolved_holds(&self) -> Result<U256, PositionError> {
        let mut total = U256::ZERO;
        for h in &self.holds {
            if !self.observed.same_asset(&h.amount) {
                return Err(PositionError::AssetMismatch);
            }
            let v = h.amount.atomic_u256()?;
            total = total.checked_add(v).ok_or(PositionError::Overflow)?;
        }
        Ok(total)
    }

    /// Holds not yet reflected in `observed`, preventing double-subtraction after inclusion.
    pub fn unreflected_holds(&self) -> Result<U256, PositionError> {
        let mut total = U256::ZERO;
        for h in &self.holds {
            if !self.observed.same_asset(&h.amount) {
                return Err(PositionError::AssetMismatch);
            }
            if !h.reflected_in_observed {
                let v = h.amount.atomic_u256()?;
                total = total.checked_add(v).ok_or(PositionError::Overflow)?;
            }
        }
        Ok(total)
    }

    /// Spendable balance = observed minus only unreflected holds (saturating at zero).
    pub fn available_spendable(&self) -> Result<U256, PositionError> {
        let obs = self.observed.atomic_u256()?;
        let unreflected = self.unreflected_holds()?;
        Ok(obs.saturating_sub(unreflected))
    }

    /// Upserts a hold idempotently by `hold_id` so repeated identical snapshots never double-count.
    pub fn upsert_hold(&mut self, hold: PositionHold) -> Result<(), PositionError> {
        if !self.observed.same_asset(&hold.amount) {
            return Err(PositionError::AssetMismatch);
        }
        if let Some(existing) = self.holds.iter_mut().find(|h| h.hold_id == hold.hold_id) {
            *existing = hold;
        } else {
            self.holds.push(hold);
        }
        Ok(())
    }

    /// Marks whether an existing hold is already reflected in `observed` (e.g. inclusion or reorg).
    pub fn set_hold_reflected(&mut self, hold_id: &str, reflected: bool) -> bool {
        if let Some(existing) = self.holds.iter_mut().find(|h| h.hold_id == hold_id) {
            existing.reflected_in_observed = reflected;
            true
        } else {
            false
        }
    }

    pub fn release_hold(&mut self, hold_id: &str) -> bool {
        let before = self.holds.len();
        self.holds.retain(|h| h.hold_id != hold_id);
        self.holds.len() != before
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UntrustedSource {
    CallerNote,
    TokenMetadata,
    ContractLabel,
    EnsLabel,
}

/// Caller- or chain-supplied display text explicitly separated from authenticated facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntrustedText {
    pub source: UntrustedSource,
    pub raw: String,
}

impl UntrustedText {
    pub fn new(source: UntrustedSource, raw: impl Into<String>) -> Self {
        Self {
            source,
            raw: raw.into(),
        }
    }

    /// Strips ASCII control chars and Unicode BiDi override/isolate controls for safe display.
    pub fn sanitized_display(&self) -> String {
        self.raw
            .chars()
            .filter(|&c| {
                let cp = c as u32;
                let is_ctrl = cp < 0x20 || cp == 0x7f;
                let is_bidi = matches!(
                    cp,
                    0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069
                );
                !is_ctrl && !is_bidi
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CallerKind {
    LocalGui,
    LocalCli,
    CodingAgent,
    McpClient,
    CompanionDevice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallerIdentity {
    pub authenticated_id: String,
    pub authenticated_label: String,
    pub caller_kind: CallerKind,
    pub grant_id: String,
    pub grant_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_note: Option<UntrustedText>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignerRoute {
    pub signer_id: String,
    pub signer_label: String,
    pub signer_address: String,
    pub simulated_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionMode {
    PreviewOnly,
    SimulatedTestTransfer,
    OwnerSignedTestnet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeBatchSemantics {
    pub safe_address: String,
    pub safe_tx_hash_hex: String,
    pub domain_separator_hex: String,
    pub struct_hash_hex: String,
    pub threshold: u32,
    pub owner_count: u32,
    pub nonce: u64,
    pub outer_target: String,
    pub outer_operation: u8,
    pub pinned_multisend_call_only: bool,
    pub executor_account: String,
    pub fee_payer_account: String,
    pub signer_set: Vec<String>,
    pub policy_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ReviewSemantics {
    EvmTransfer {
        from_label: String,
        from_address: String,
        to_label: String,
        to_address: String,
        token_contract: Option<String>,
        amount: AssetAmount,
    },
    EvmAllowanceChange {
        owner_address: String,
        token_contract: String,
        spender_address: String,
        spender_label: Option<String>,
        current_allowance: Option<AssetAmount>,
        requested_allowance: AssetAmount,
        remaining_rights_summary: String,
        is_unlimited: bool,
    },
    EvmUnknownCall {
        target_address: String,
        selector_hex: String,
        calldata_byte_len: usize,
        value_amount: AssetAmount,
    },
    SafeBatchV141(SafeBatchSemantics),
    PrivateMultiTx {
        account_label: String,
        public_effects_summary: String,
        private_effects_summary: String,
        expected_tx_count: u32,
        /// Always false: note secrets/commitments are excluded from review DTOs by construction.
        contains_note_material: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypedEffect {
    pub index: u32,
    pub action: String,
    pub counterparty_label: String,
    pub counterparty_address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<AssetAmount>,
    pub summary: String,
    pub verified_local_decode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DescriptorProvenance {
    pub source: String,
    pub verified_deployment_context: bool,
    pub local_decode_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SimulationStatus {
    Unavailable,
    SimulatedClean,
    SimulatedRevert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationObservation {
    pub status: SimulationStatus,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureSummary {
    pub caller_receives: String,
    pub network_services_see: String,
    pub becomes_public: String,
    #[serde(default)]
    pub online_checks_required: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskSeverity {
    Info,
    Warning,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskCode {
    BlindCalldata,
    UnlimitedApproval,
    ZeroAddressTarget,
    DangerousSelector,
    DelegatecallForbidden,
    SimulationUnavailable,
    UnverifiedTokenDecimals,
    RevisionMutated,
    UnknownDispatchOutcome,
    ForkInstanceChanged,
    SimulatedTestEnvironment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRisk {
    pub severity: RiskSeverity,
    pub code: RiskCode,
    pub title: String,
    pub detail: String,
    pub requires_ack: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityCode {
    OwnerFullEffects,
    InboxOpaqueReferenceOnly,
    CallerScopedResponseOnly,
    NoRemoteArtworkDuringReview,
    NoPrivateNoteMaterial,
    OfflineFixtureNoNetwork,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequiredAcknowledgment {
    pub ack_id: String,
    pub label: String,
    pub risk_code: RiskCode,
}

/// Canonical, purpose-tagged review intent frozen before display.
///
/// Deliberately excludes its own SHA-256 digest and the enclosing `ApprovalBindingV3`;
/// its JCS SHA-256 digest is placed into `ApprovalBindingV3.artifact_or_args_sha256`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewPlanV1 {
    pub schema_version: u32,
    pub purpose: String,
    pub proposal_id: String,
    pub operation_kind: String,
    pub headline: String,
    pub caller: CallerIdentity,
    pub account_id: String,
    pub account_role: String,
    pub signer_route: SignerRoute,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitting_account: Option<String>,
    pub chain_context: ChainContext,
    pub execution_mode: ExecutionMode,
    pub semantics: ReviewSemantics,
    pub effects: Vec<TypedEffect>,
    pub max_fees: Vec<AssetAmount>,
    pub descriptor_provenance: DescriptorProvenance,
    pub simulation: SimulationObservation,
    pub disclosure: DisclosureSummary,
    pub risks: Vec<ReviewRisk>,
    pub visibility_codes: Vec<VisibilityCode>,
    pub required_acknowledgments: Vec<RequiredAcknowledgment>,
    pub service_generation: u64,
    pub revision: u64,
}

impl ReviewPlanV1 {
    pub fn canonical_jcs(&self) -> Result<String, JcsError> {
        canonical_jcs_string(self)
    }

    pub fn canonical_digest_sha256(&self) -> Result<String, JcsError> {
        sha256_prefixed_jcs(self)
    }

    pub fn required_ack_ids(&self) -> BTreeSet<String> {
        self.required_acknowledgments
            .iter()
            .map(|r| r.ack_id.clone())
            .collect()
    }

    /// Formats the primary transfer amount (if any) in the given display locale without altering digest.
    pub fn formatted_primary_amount(&self, locale: DisplayLocale) -> Option<String> {
        match &self.semantics {
            ReviewSemantics::EvmTransfer { amount, .. } => amount.format_with_unit(locale).ok(),
            ReviewSemantics::EvmAllowanceChange {
                requested_allowance,
                ..
            } => requested_allowance.format_with_unit(locale).ok(),
            ReviewSemantics::EvmUnknownCall { value_amount, .. } => {
                value_amount.format_with_unit(locale).ok()
            }
            ReviewSemantics::SafeBatchV141(_) | ReviewSemantics::PrivateMultiTx { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OwnerChoice {
    Confirm,
    Decline,
}

/// UI-submitted decision intent. The service reloads the authoritative plan and performs
/// presence verification independently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionRequest {
    pub proposal_id: String,
    pub expected_revision: u64,
    pub expected_generation: u64,
    pub plan_digest_sha256: String,
    pub challenge_nonce: String,
    pub choice: OwnerChoice,
    #[serde(default)]
    pub acknowledged_risk_ids: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TxStatus {
    PreparedNotSent,
    Submitted,
    AwaitingConfirmation,
    Confirmed,
    RevertedWithFees,
    Expired,
    ReorgedMissing,
    OutcomeUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TxObservation {
    pub tx_ref: String,
    pub status: TxStatus,
    pub status_message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_charged: Option<AssetAmount>,
    pub principal_settled: bool,
    pub receipt_verified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecoveryAction {
    CheckStatus,
    RefreshObservation,
    InspectDetails,
    WaitForFinality,
    DismissFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RedactionClass {
    GlobalInboxOpaque,
    OwnerAuthorized,
    CallerScoped,
    AuditRedacted,
    AccessibilitySafe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationSnapshot {
    pub request_id: String,
    pub proposal_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    pub review_state: String,
    pub execution_stage: String,
    pub chain_instance_generation: String,
    pub transactions: Vec<TxObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_amount: Option<AssetAmount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_fee_charged: Option<AssetAmount>,
    pub recovery_actions: Vec<RecoveryAction>,
    pub status_summary: String,
    pub version: u64,
    pub sequence: u64,
    pub redaction_class: RedactionClass,
}

impl OperationSnapshot {
    pub fn has_uncertain_or_in_flight_tx(&self) -> bool {
        self.transactions.iter().any(|t| {
            matches!(
                t.status,
                TxStatus::Submitted
                    | TxStatus::AwaitingConfirmation
                    | TxStatus::OutcomeUnknown
                    | TxStatus::ReorgedMissing
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanChangeDiff {
    pub field: String,
    pub before: String,
    pub after: String,
}

/// Global Agent Home inbox row — strictly opaque, never carries amounts, recipients, or notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxProposalRef {
    pub proposal_id: String,
    pub revision: u64,
    pub service_generation: u64,
    pub summary_label: String,
    pub state: String,
    pub environment_badge: String,
    pub updated_at_rfc3339: String,
    pub redaction_class: RedactionClass,
}

/// Authorized owner detail projection loaded on demand when entering the wallet review surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerReviewProjection {
    pub plan: ReviewPlanV1,
    pub plan_digest_sha256: String,
    pub challenge_nonce: String,
    pub review_state: String,
    pub diff_from_previous: Vec<PlanChangeDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<OperationSnapshot>,
    pub can_execute: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_remedy: Option<String>,
    pub redaction_class: RedactionClass,
}

/// Caller-scoped response projection — returns only that caller's own request status and public refs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallerStatusProjection {
    pub caller_id: String,
    pub request_id: String,
    pub proposal_id: String,
    pub status: String,
    pub public_tx_refs: Vec<String>,
    pub status_message: String,
    pub redaction_class: RedactionClass,
}

/// Redacted log/event summary safe for diagnostics, telemetry, and cross-window streams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactedEventSummary {
    pub sequence: u64,
    pub proposal_id: String,
    pub revision: u64,
    pub event_kind: String,
    pub opaque_message: String,
    pub redaction_class: RedactionClass,
}

/// Screen-reader live announcement free of amounts, addresses, recipients, or note material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessibilityAnnouncement {
    pub proposal_id: String,
    pub text: String,
    pub redaction_class: RedactionClass,
}

/// Projects any review plan into the strictly redacted Agent Home inbox reference.
pub fn project_for_inbox(
    plan: &ReviewPlanV1,
    state: impl Into<String>,
    updated_at_rfc3339: impl Into<String>,
) -> InboxProposalRef {
    InboxProposalRef {
        proposal_id: plan.proposal_id.clone(),
        revision: plan.revision,
        service_generation: plan.service_generation,
        summary_label: GLOBAL_INBOX_WALLET_SUMMARY.to_owned(),
        state: state.into(),
        environment_badge: plan
            .chain_context
            .network_class
            .persistent_badge()
            .to_owned(),
        updated_at_rfc3339: updated_at_rfc3339.into(),
        redaction_class: RedactionClass::GlobalInboxOpaque,
    }
}

/// Projects a plan into the owner-authorized review view with explicit execution gating.
pub fn project_for_owner(
    plan: &ReviewPlanV1,
    challenge_nonce: impl Into<String>,
    review_state: impl Into<String>,
    diff_from_previous: Vec<PlanChangeDiff>,
    operation: Option<OperationSnapshot>,
) -> Result<OwnerReviewProjection, JcsError> {
    let digest = plan.canonical_digest_sha256()?;
    let state_str = review_state.into();
    let cap = plan.chain_context.capability_for(&plan.operation_kind);
    let (can_execute, blocked_reason, blocked_remedy) = match plan.execution_mode {
        ExecutionMode::PreviewOnly => (
            false,
            Some("Preview only — no execution action is available for this request.".into()),
            Some("Inspect the decoded details or decline the request.".into()),
        ),
        _ if !cap.supported => (false, cap.reason, cap.remedy),
        _ if state_str != "awaiting_review" => (
            false,
            Some(format!(
                "Request is in state '{state_str}' and cannot be confirmed again."
            )),
            Some("Check operation status or open the latest active revision.".into()),
        ),
        _ => (true, None, None),
    };
    Ok(OwnerReviewProjection {
        plan: plan.clone(),
        plan_digest_sha256: digest,
        challenge_nonce: challenge_nonce.into(),
        review_state: state_str,
        diff_from_previous,
        operation,
        can_execute,
        blocked_reason,
        blocked_remedy,
        redaction_class: RedactionClass::OwnerAuthorized,
    })
}

/// Projects status strictly for the authenticated caller who originated the request.
pub fn project_for_caller(
    requesting_caller_id: &str,
    plan: &ReviewPlanV1,
    request_id: &str,
    operation: Option<&OperationSnapshot>,
) -> Option<CallerStatusProjection> {
    if plan.caller.authenticated_id != requesting_caller_id {
        return None;
    }
    let (status, public_tx_refs, status_message) = match operation {
        Some(op) => {
            let refs = if plan.chain_context.privacy_context == PrivacyContext::Shielded {
                Vec::new()
            } else {
                op.transactions
                    .iter()
                    .filter(|t| {
                        matches!(
                            t.status,
                            TxStatus::Submitted
                                | TxStatus::AwaitingConfirmation
                                | TxStatus::Confirmed
                        )
                    })
                    .map(|t| t.tx_ref.clone())
                    .collect()
            };
            let msg = if op
                .transactions
                .iter()
                .any(|t| t.status == TxStatus::OutcomeUnknown)
            {
                UNCERTAIN_DISPATCH_MESSAGE.to_owned()
            } else {
                op.status_summary.clone()
            };
            (op.execution_stage.clone(), refs, msg)
        }
        None => (
            "awaiting_review".to_owned(),
            Vec::new(),
            "Waiting for owner review.".to_owned(),
        ),
    };
    Some(CallerStatusProjection {
        caller_id: requesting_caller_id.to_owned(),
        request_id: request_id.to_owned(),
        proposal_id: plan.proposal_id.clone(),
        status,
        public_tx_refs,
        status_message,
        redaction_class: RedactionClass::CallerScoped,
    })
}

/// Projects a redacted audit/log record carrying zero amounts, addresses, or notes.
pub fn project_for_audit(
    sequence: u64,
    proposal_id: impl Into<String>,
    revision: u64,
    event_kind: impl Into<String>,
    opaque_message: impl Into<String>,
) -> RedactedEventSummary {
    RedactedEventSummary {
        sequence,
        proposal_id: proposal_id.into(),
        revision,
        event_kind: event_kind.into(),
        opaque_message: opaque_message.into(),
        redaction_class: RedactionClass::AuditRedacted,
    }
}

/// Builds a short live screen-reader announcement containing no private financial details.
pub fn project_for_accessibility(
    proposal_id: impl Into<String>,
    state: &str,
) -> AccessibilityAnnouncement {
    let pid = proposal_id.into();
    let text = match state {
        "awaiting_review" => format!("Wallet review {pid} ready for owner inspection."),
        "mutated_review_required" => {
            format!(
                "Wallet review {pid} changed. Prior review invalidated; inspect updated revision."
            )
        }
        "declined" => format!("Wallet request {pid} declined."),
        "confirmed" => format!("Test wallet operation {pid} confirmed."),
        "outcome_unknown" => format!("Wallet operation {pid}: {UNCERTAIN_DISPATCH_MESSAGE}"),
        "locked" => "Wallet view locked. Re-authentication required.".to_owned(),
        other => format!("Wallet request {pid} updated: {other}."),
    };
    AccessibilityAnnouncement {
        proposal_id: pid,
        text,
        redaction_class: RedactionClass::AccessibilitySafe,
    }
}
