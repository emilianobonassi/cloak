//! Pure local review transformations for Regents Cloak wallets.
//!
//! Boundary rules:
//! - Normalizes typed inputs, decodes EVM/Safe payloads locally, computes exact U256 decimal
//!   representations and RFC 8785 JCS digests, exposes stable error/risk codes, and projects
//!   audience-scoped views (`InboxProposalRef`, `OwnerReviewProjection`, `CallerStatusProjection`).
//! - Never fetches metadata, runs a prover, signs transactions, calls OS APIs, or depends on any
//!   GUI framework.

pub mod amount;
pub mod decode;
pub mod fixtures;
pub mod jcs;
pub mod types;

pub use amount::{
    AssetAmount, DecimalParseError, DisplayLocale, PrecisionProvenance, U256, format_exact_decimal,
    format_exact_decimal_with_locale, parse_checked_decimal, parse_localized_exact_decimal,
};
pub use decode::{
    DecodedEvmCall, MultiSendSubcall, SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxHashesCore,
    SafeTxInputCore, compute_safe_tx_hashes_pure, decode_evm_calldata_local,
    decode_multisend_call_only_local, diff_review_plans, eip55_checksum,
    parse_eip55_or_hex_address, parse_hex_bytes_strict,
};
pub use jcs::{
    DecisionKind, JcsError, MAX_JS_SAFE_INTEGER, canonical_jcs_bytes, canonical_jcs_string,
    decision_signing_payload, parse_strict_json_no_dups, sha256_prefixed_bytes,
    sha256_prefixed_jcs,
};
pub use types::{
    AccessibilityAnnouncement, CallerIdentity, CallerKind, CallerStatusProjection, ChainContext,
    DecisionRequest, DescriptorProvenance, DisclosureSummary, EffectiveRoute, ExecutionMode,
    FreshnessStatus, HoldKind, InboxProposalRef, NetworkClass, OperationCapability,
    OperationSnapshot, OwnerChoice, OwnerReviewProjection, PlanChangeDiff, Position, PositionHold,
    PrivacyContext, RailKind, RecoveryAction, RedactedEventSummary, RedactionClass,
    RequiredAcknowledgment, ReviewPlanV1, ReviewRisk, ReviewSemantics, RiskCode, RiskSeverity,
    SafeBatchSemantics, SignerRoute, SimulationObservation, SimulationStatus, TxObservation,
    TxStatus, TypedEffect, UntrustedSource, UntrustedText, ValuationQuote, VisibilityCode,
    project_for_accessibility, project_for_audit, project_for_caller, project_for_inbox,
    project_for_owner,
};
