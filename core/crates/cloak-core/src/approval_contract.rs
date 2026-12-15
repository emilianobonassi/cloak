//! Exact-effect approval contract (`ApprovalBindingV3`) shared across Rust policy authority,
//! macOS/Windows/Linux desktop shells, Go `handoff/` bridge, and Regents Mobile (iOS/Android).
//!
//! # Invariants
//! 1. **Authentication != Authorization:** Biometric/owner presence does not authorize an arbitrary
//!    action; every consequential execution must bind to an exact `ApprovalBindingV3` digest.
//! 2. **Execution-Time Revalidation:** Immediately before signing, network dispatch, secret release,
//!    process launch, or publication (including after restarts or queued delays), the executor must
//!    revalidate `policy_epoch`, `posture_hash`, `artifact_or_args_sha256`, `destination`,
//!    `max_cost_micro_usd`, `stage`, and `expires_at_rfc3339` against live state.
//! 3. **Two-Stage Claim vs. Publish Separation:** A `ClaimOrFund` approval can never authorize
//!    `FinalPublish` when the final artifact did not exist at claim time.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::agent_home::{PolicyEpochStore, PolicySnapshot};
use crate::app_platform::OwnerOnlyJournal;
use crate::jcs::{canonical_jcs_bytes, sha256_prefixed_jcs};

pub const APPROVAL_BINDING_SCHEMA_VERSION: u32 = 3;
const MAX_STORED_APPROVAL_BINDINGS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalStage {
    ClaimOrFund,
    FinalPublish,
    Execute,
    Configure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalBindingV3 {
    pub schema_version: u32,
    pub approval_id: Uuid,
    pub operation_kind: String,
    pub stage: ApprovalStage,
    pub destination: String,
    pub artifact_or_args_sha256: String,
    pub max_cost_micro_usd: u64,
    pub currency: String,
    pub expires_at_rfc3339: String,
    pub policy_epoch: u64,
    pub posture_hash: String,
    pub challenge_nonce: String,
    pub approving_principal_id: Uuid,
    pub approving_device_id: String,
}

impl ApprovalBindingV3 {
    /// RFC 8785 JCS canonical UTF-8 bytes signed by desktop or mobile hardware keys.
    pub fn canonical_jcs_bytes(&self) -> Result<Vec<u8>, crate::jcs::JcsError> {
        canonical_jcs_bytes(self)
    }

    /// Deterministic `"sha256:<hex>"` digest over RFC 8785 JCS bytes.
    pub fn canonical_sha256(&self) -> Result<String, crate::jcs::JcsError> {
        sha256_prefixed_jcs(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionRevalidationInput<'a> {
    pub live_policy: &'a PolicySnapshot,
    pub expected_operation_kind: &'a str,
    pub expected_stage: ApprovalStage,
    pub expected_destination: &'a str,
    pub live_artifact_or_args_sha256: &'a str,
    pub actual_cost_micro_usd: u64,
    pub expected_currency: &'a str,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApprovalRevalidationError {
    #[error("unsupported approval schema version {0} (expected 3)")]
    UnsupportedSchema(u32),
    #[error("approval expired at {expires_at}")]
    Expired { expires_at: String },
    #[error("policy epoch drifted (approved={approved}, live={live})")]
    PolicyEpochDrift { approved: u64, live: u64 },
    #[error("policy posture hash drifted")]
    PostureHashDrift,
    #[error("operation kind mismatch (approved={approved}, expected={expected})")]
    OperationMismatch { approved: String, expected: String },
    #[error("approval stage mismatch (approved={approved:?}, expected={expected:?}); claim/funding cannot authorize final publication")]
    StageMismatch { approved: ApprovalStage, expected: ApprovalStage },
    #[error("destination mismatch")]
    DestinationMismatch,
    #[error("artifact or arguments SHA-256 digest mismatch")]
    ArtifactDigestMismatch,
    #[error("cost {actual} micro-USD exceeds approved ceiling {approved_max} micro-USD")]
    CostLimitExceeded { approved_max: u64, actual: u64 },
    #[error("currency mismatch (approved={approved}, expected={expected})")]
    CurrencyMismatch { approved: String, expected: String },
    #[error("invalid binding field: {0}")]
    InvalidField(&'static str),
}

impl ApprovalRevalidationError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedSchema(_) => "approval_schema_unsupported",
            Self::Expired { .. } => "approval_expired",
            Self::PolicyEpochDrift { .. } => "policy_epoch_drift",
            Self::PostureHashDrift => "posture_hash_drift",
            Self::OperationMismatch { .. } => "approval_operation_mismatch",
            Self::StageMismatch { .. } => "approval_stage_mismatch",
            Self::DestinationMismatch => "approval_destination_mismatch",
            Self::ArtifactDigestMismatch => "artifact_digest_mismatch",
            Self::CostLimitExceeded { .. } => "approval_cost_exceeded",
            Self::CurrencyMismatch { .. } => "approval_currency_mismatch",
            Self::InvalidField(_) => "approval_invalid_field",
        }
    }
}

fn is_valid_sha256_prefixed(raw: &str) -> bool {
    let Some(hex_part) = raw.strip_prefix("sha256:") else {
        return false;
    };
    hex_part.len() == 64 && hex_part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Fail-closed execution-time revalidation gate. Must run immediately prior to executing
/// any consequential effect, including after app restarts or queued approvals.
pub fn verify_approval_binding_for_execution(
    binding: &ApprovalBindingV3,
    input: &ExecutionRevalidationInput<'_>,
) -> Result<(), ApprovalRevalidationError> {
    if binding.schema_version != APPROVAL_BINDING_SCHEMA_VERSION {
        return Err(ApprovalRevalidationError::UnsupportedSchema(binding.schema_version));
    }
    if binding.challenge_nonce.trim().is_empty() {
        return Err(ApprovalRevalidationError::InvalidField("challenge_nonce"));
    }
    if binding.approving_device_id.trim().is_empty() {
        return Err(ApprovalRevalidationError::InvalidField("approving_device_id"));
    }
    if !is_valid_sha256_prefixed(&binding.artifact_or_args_sha256)
        || !is_valid_sha256_prefixed(input.live_artifact_or_args_sha256)
    {
        return Err(ApprovalRevalidationError::InvalidField("artifact_or_args_sha256"));
    }
    if !is_valid_sha256_prefixed(&binding.posture_hash) {
        return Err(ApprovalRevalidationError::InvalidField("posture_hash"));
    }
    let expires_at = DateTime::parse_from_rfc3339(&binding.expires_at_rfc3339)
        .map_err(|_| ApprovalRevalidationError::InvalidField("expires_at_rfc3339"))?
        .with_timezone(&Utc);
    if input.now >= expires_at {
        return Err(ApprovalRevalidationError::Expired {
            expires_at: binding.expires_at_rfc3339.clone(),
        });
    }
    if binding.policy_epoch != input.live_policy.policy_epoch {
        return Err(ApprovalRevalidationError::PolicyEpochDrift {
            approved: binding.policy_epoch,
            live: input.live_policy.policy_epoch,
        });
    }
    let live_posture_hash = input
        .live_policy
        .dimensions
        .canonical_hash()
        .map_err(|_| ApprovalRevalidationError::InvalidField("live_policy.dimensions"))?;
    if binding.posture_hash != input.live_policy.posture_hash
        || binding.posture_hash != live_posture_hash
    {
        return Err(ApprovalRevalidationError::PostureHashDrift);
    }
    if binding.operation_kind != input.expected_operation_kind {
        return Err(ApprovalRevalidationError::OperationMismatch {
            approved: binding.operation_kind.clone(),
            expected: input.expected_operation_kind.into(),
        });
    }
    if binding.stage != input.expected_stage {
        return Err(ApprovalRevalidationError::StageMismatch {
            approved: binding.stage,
            expected: input.expected_stage,
        });
    }
    if binding.destination != input.expected_destination {
        return Err(ApprovalRevalidationError::DestinationMismatch);
    }
    if binding.artifact_or_args_sha256 != input.live_artifact_or_args_sha256 {
        return Err(ApprovalRevalidationError::ArtifactDigestMismatch);
    }
    if !binding.currency.eq_ignore_ascii_case(input.expected_currency) {
        return Err(ApprovalRevalidationError::CurrencyMismatch {
            approved: binding.currency.clone(),
            expected: input.expected_currency.into(),
        });
    }
    if input.actual_cost_micro_usd > binding.max_cost_micro_usd {
        return Err(ApprovalRevalidationError::CostLimitExceeded {
            approved_max: binding.max_cost_micro_usd,
            actual: input.actual_cost_micro_usd,
        });
    }
    Ok(())
}

/// Exact effect being executed at the execution boundary (signing, network dispatch,
/// secret release, handoff commit, SIWA action execution, or queued job launch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalExecutionEffect {
    pub operation_kind: String,
    pub stage: ApprovalStage,
    pub destination: String,
    pub artifact_or_args_sha256: String,
    pub actual_cost_micro_usd: u64,
    pub currency: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalBindingState {
    ApprovedUnused,
    Consumed,
    Revoked,
    RejectedStale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredApprovalBinding {
    pub binding: ApprovalBindingV3,
    pub approval_digest: String,
    pub state: ApprovalBindingState,
    pub recorded_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_receipt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_rejection_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_rejection_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalExecutionProof {
    pub approval_id: Uuid,
    pub approval_digest: String,
    pub operation_kind: String,
    pub stage: ApprovalStage,
    pub destination: String,
    pub artifact_or_args_sha256: String,
    pub policy_epoch: u64,
    pub posture_hash: String,
    pub consumed_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_receipt_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApprovalLedgerError {
    #[error("approval ledger storage failed closed: {0}")]
    Storage(String),
    #[error("approval binding {0} not found")]
    NotFound(Uuid),
    #[error("approval binding {0} was already recorded")]
    DuplicateApprovalId(Uuid),
    #[error("approval binding {0} was already consumed (single-use replay blocked)")]
    AlreadyConsumed(Uuid),
    #[error("approval binding {0} was revoked")]
    Revoked(Uuid),
    #[error("approval binding {approval_id} is permanently stale ({reason})")]
    RejectedStale { approval_id: Uuid, reason: String },
    #[error("caller policy snapshot is stale against persisted PolicyEpochStore (caller={caller_epoch}, persisted={persisted_epoch})")]
    PersistedPolicyDrift { caller_epoch: u64, persisted_epoch: u64 },
    #[error("{0}")]
    Revalidation(#[from] ApprovalRevalidationError),
    #[error("invalid approval ledger input: {0}")]
    Invalid(String),
}

impl ApprovalLedgerError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Storage(_) => "approval_storage_failed_closed",
            Self::NotFound(_) => "approval_not_found",
            Self::DuplicateApprovalId(_) => "approval_duplicate_id",
            Self::AlreadyConsumed(_) => "approval_already_consumed",
            Self::Revoked(_) => "approval_revoked",
            Self::RejectedStale { .. } => "approval_rejected_stale",
            Self::PersistedPolicyDrift { .. } => "policy_epoch_drift",
            Self::Revalidation(e) => e.code(),
            Self::Invalid(_) => "approval_invalid_request",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedApprovalBindings {
    #[serde(default)]
    bindings: Vec<StoredApprovalBinding>,
}

/// Durable, symlink-safe, `0600` file-locked execution-boundary ledger for `ApprovalBindingV3`.
/// Survives app restarts and queued execution delays; enforces single-use replay resistance
/// and live `PolicyEpochStore` revalidation immediately prior to any consequential action.
#[derive(Debug, Clone)]
pub struct ApprovalBindingLedger {
    data_dir: PathBuf,
    journal: OwnerOnlyJournal<PersistedApprovalBindings>,
}

impl ApprovalBindingLedger {
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join("agent-home").join("approval-bindings.json");
        Self { data_dir: data_dir.to_path_buf(), journal: OwnerOnlyJournal::new(path) }
    }

    fn verify_live_policy_against_persisted(
        &self,
        live_policy: &PolicySnapshot,
        now: DateTime<Utc>,
    ) -> Result<(), ApprovalLedgerError> {
        if !live_policy.verify_hash() {
            return Err(ApprovalLedgerError::Revalidation(ApprovalRevalidationError::PostureHashDrift));
        }
        let persisted = PolicyEpochStore::open(&self.data_dir)
            .current(now)
            .map_err(|e| ApprovalLedgerError::Storage(e.to_string()))?;
        if let Some(p) = persisted {
            if p.policy_epoch != live_policy.policy_epoch {
                return Err(ApprovalLedgerError::PersistedPolicyDrift {
                    caller_epoch: live_policy.policy_epoch,
                    persisted_epoch: p.policy_epoch,
                });
            }
            if p.posture_hash != live_policy.posture_hash {
                return Err(ApprovalLedgerError::Revalidation(ApprovalRevalidationError::PostureHashDrift));
            }
        }
        Ok(())
    }

    /// Persists an owner-approved `ApprovalBindingV3` after validating it against `live_policy`.
    pub fn record_approved_binding(
        &self,
        binding: ApprovalBindingV3,
        live_policy: &PolicySnapshot,
        now: DateTime<Utc>,
    ) -> Result<StoredApprovalBinding, ApprovalLedgerError> {
        self.verify_live_policy_against_persisted(live_policy, now)?;
        let initial_check = ExecutionRevalidationInput {
            live_policy,
            expected_operation_kind: &binding.operation_kind,
            expected_stage: binding.stage,
            expected_destination: &binding.destination,
            live_artifact_or_args_sha256: &binding.artifact_or_args_sha256,
            actual_cost_micro_usd: binding.max_cost_micro_usd,
            expected_currency: &binding.currency,
            now,
        };
        verify_approval_binding_for_execution(&binding, &initial_check)?;
        let approval_digest = binding
            .canonical_sha256()
            .map_err(|e| ApprovalLedgerError::Invalid(format!("canonical digest failed: {e}")))?;
        let entry = StoredApprovalBinding {
            binding,
            approval_digest,
            state: ApprovalBindingState::ApprovedUnused,
            recorded_at: now,
            consumed_at: None,
            execution_receipt_id: None,
            last_rejection_code: None,
            last_rejection_reason: None,
            last_checked_at: Some(now),
        };
        let mut duplicate = None;
        self.journal
            .mutate(|state| {
                if state.bindings.iter().any(|b| b.binding.approval_id == entry.binding.approval_id) {
                    duplicate = Some(entry.binding.approval_id);
                    return Ok(());
                }
                state.bindings.insert(0, entry.clone());
                if state.bindings.len() > MAX_STORED_APPROVAL_BINDINGS {
                    state.bindings.truncate(MAX_STORED_APPROVAL_BINDINGS);
                }
                Ok(())
            })
            .map_err(|e| ApprovalLedgerError::Storage(e.to_string()))?;
        if let Some(id) = duplicate {
            return Err(ApprovalLedgerError::DuplicateApprovalId(id));
        }
        Ok(entry)
    }

    /// Execution-boundary gate: re-reads durable state from disk, validates live `PolicySnapshot`
    /// against persisted `PolicyEpochStore`, checks exact effect/TTL/epoch/posture/stage/cost,
    /// atomically consumes the single-use binding, and persists audit state on failure.
    pub fn revalidate_and_consume_for_execution(
        &self,
        approval_id: Uuid,
        live_policy: &PolicySnapshot,
        effect: &ApprovalExecutionEffect,
        execution_receipt_id: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<ApprovalExecutionProof, ApprovalLedgerError> {
        let persisted_check = self.verify_live_policy_against_persisted(live_policy, now);
        let outcome: Result<ApprovalExecutionProof, ApprovalLedgerError> = self
            .journal
            .mutate(|state| {
                let Some(entry) = state.bindings.iter_mut().find(|b| b.binding.approval_id == approval_id) else {
                    return Ok(Err(ApprovalLedgerError::NotFound(approval_id)));
                };
                match entry.state {
                    ApprovalBindingState::Consumed => {
                        return Ok(Err(ApprovalLedgerError::AlreadyConsumed(approval_id)));
                    }
                    ApprovalBindingState::Revoked => {
                        return Ok(Err(ApprovalLedgerError::Revoked(approval_id)));
                    }
                    ApprovalBindingState::RejectedStale => {
                        let reason = entry.last_rejection_reason.clone().unwrap_or_else(|| "binding previously invalidated".into());
                        return Ok(Err(ApprovalLedgerError::RejectedStale { approval_id, reason }));
                    }
                    ApprovalBindingState::ApprovedUnused => {}
                }
                entry.last_checked_at = Some(now);
                if let Err(err) = &persisted_check {
                    let permanently_stale = match err {
                        ApprovalLedgerError::PersistedPolicyDrift { persisted_epoch, .. } => {
                            entry.binding.policy_epoch != *persisted_epoch
                        }
                        ApprovalLedgerError::Revalidation(ApprovalRevalidationError::PostureHashDrift) => true,
                        _ => false,
                    };
                    if permanently_stale {
                        entry.state = ApprovalBindingState::RejectedStale;
                    }
                    entry.last_rejection_code = Some(err.code().into());
                    entry.last_rejection_reason = Some(err.to_string());
                    return Ok(Err(err.clone()));
                }
                let reval_in = ExecutionRevalidationInput {
                    live_policy,
                    expected_operation_kind: &effect.operation_kind,
                    expected_stage: effect.stage,
                    expected_destination: &effect.destination,
                    live_artifact_or_args_sha256: &effect.artifact_or_args_sha256,
                    actual_cost_micro_usd: effect.actual_cost_micro_usd,
                    expected_currency: &effect.currency,
                    now,
                };
                if let Err(reval_err) = verify_approval_binding_for_execution(&entry.binding, &reval_in) {
                    if matches!(
                        reval_err,
                        ApprovalRevalidationError::Expired { .. }
                            | ApprovalRevalidationError::PolicyEpochDrift { .. }
                            | ApprovalRevalidationError::PostureHashDrift
                    ) {
                        entry.state = ApprovalBindingState::RejectedStale;
                    }
                    entry.last_rejection_code = Some(reval_err.code().into());
                    entry.last_rejection_reason = Some(reval_err.to_string());
                    return Ok(Err(ApprovalLedgerError::Revalidation(reval_err)));
                }
                entry.state = ApprovalBindingState::Consumed;
                entry.consumed_at = Some(now);
                entry.execution_receipt_id = execution_receipt_id.clone();
                Ok(Ok(ApprovalExecutionProof {
                    approval_id,
                    approval_digest: entry.approval_digest.clone(),
                    operation_kind: effect.operation_kind.clone(),
                    stage: effect.stage,
                    destination: effect.destination.clone(),
                    artifact_or_args_sha256: effect.artifact_or_args_sha256.clone(),
                    policy_epoch: live_policy.policy_epoch,
                    posture_hash: live_policy.posture_hash.clone(),
                    consumed_at: now,
                    execution_receipt_id,
                }))
            })
            .map_err(|e| ApprovalLedgerError::Storage(e.to_string()))?;
        outcome
    }

    pub fn inspect(&self, approval_id: Uuid) -> Result<Option<StoredApprovalBinding>, ApprovalLedgerError> {
        let state = self.journal.load_read_only().map_err(|e| ApprovalLedgerError::Storage(e.to_string()))?;
        Ok(state.bindings.into_iter().find(|b| b.binding.approval_id == approval_id))
    }

    pub fn list(&self) -> Result<Vec<StoredApprovalBinding>, ApprovalLedgerError> {
        Ok(self.journal.load_read_only().map_err(|e| ApprovalLedgerError::Storage(e.to_string()))?.bindings)
    }

    pub fn revoke(&self, approval_id: Uuid, now: DateTime<Utc>) -> Result<StoredApprovalBinding, ApprovalLedgerError> {
        let res: Result<StoredApprovalBinding, ApprovalLedgerError> = self
            .journal
            .mutate(|state| {
                let Some(entry) = state.bindings.iter_mut().find(|b| b.binding.approval_id == approval_id) else {
                    return Ok(Err(ApprovalLedgerError::NotFound(approval_id)));
                };
                if entry.state == ApprovalBindingState::Consumed {
                    return Ok(Err(ApprovalLedgerError::AlreadyConsumed(approval_id)));
                }
                entry.state = ApprovalBindingState::Revoked;
                entry.last_checked_at = Some(now);
                entry.last_rejection_code = Some("approval_revoked".into());
                entry.last_rejection_reason = Some("Revoked before execution.".into());
                Ok(Ok(entry.clone()))
            })
            .map_err(|e| ApprovalLedgerError::Storage(e.to_string()))?;
        res
    }
}

/// Deterministic helper to build an `ApprovalBindingV3` from live policy and effect parameters
/// (reusable across Agent Home handoffs, SIWA typed action grants, Taskmarket, and Wallet-Signer).
#[allow(clippy::too_many_arguments)]
pub fn build_approval_binding_v3(
    approval_id: Uuid,
    effect: &ApprovalExecutionEffect,
    live_policy: &PolicySnapshot,
    expires_at: DateTime<Utc>,
    challenge_nonce: impl Into<String>,
    approving_principal_id: Uuid,
    approving_device_id: impl Into<String>,
) -> ApprovalBindingV3 {
    ApprovalBindingV3 {
        schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
        approval_id,
        operation_kind: effect.operation_kind.clone(),
        stage: effect.stage,
        destination: effect.destination.clone(),
        artifact_or_args_sha256: effect.artifact_or_args_sha256.clone(),
        max_cost_micro_usd: effect.actual_cost_micro_usd,
        currency: effect.currency.clone(),
        expires_at_rfc3339: expires_at.to_rfc3339(),
        policy_epoch: live_policy.policy_epoch,
        posture_hash: live_policy.posture_hash.clone(),
        challenge_nonce: challenge_nonce.into(),
        approving_principal_id,
        approving_device_id: approving_device_id.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_home::PolicyDimensions;
    use chrono::Duration;
    use serde_json::Value;

    const SHARED_JCS_VECTORS: &str =
        include_str!("../../../../reference/fixtures/jcs-policy-vectors.v1.json");

    fn sample_policy(epoch: u64) -> PolicySnapshot {
        let dims = PolicyDimensions::default();
        let hash = dims.canonical_hash().unwrap();
        PolicySnapshot {
            policy_epoch: epoch,
            posture_hash: hash,
            dimensions: dims,
            hard_blocked_scopes: crate::agent_home::CapabilityScope::HARD_BLOCKED.to_vec(),
            captured_at: Utc::now(),
        }
    }

    fn sample_binding(policy: &PolicySnapshot, now: DateTime<Utc>) -> ApprovalBindingV3 {
        ApprovalBindingV3 {
            schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
            approval_id: Uuid::nil(),
            operation_kind: "tm.claim".into(),
            stage: ApprovalStage::ClaimOrFund,
            destination: "base:0x1111111111111111111111111111111111111111".into(),
            artifact_or_args_sha256:
                "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
            max_cost_micro_usd: 2_500_000,
            currency: "USDC".into(),
            expires_at_rfc3339: (now + Duration::minutes(5)).to_rfc3339(),
            policy_epoch: policy.policy_epoch,
            posture_hash: policy.posture_hash.clone(),
            challenge_nonce: "nonce-test-1".into(),
            approving_principal_id: Uuid::nil(),
            approving_device_id: "mac-local-touchid".into(),
        }
    }

    #[test]
    fn shared_cross_language_jcs_vectors_match_rust_jcs_exactly() {
        use sha2::{Digest, Sha256};

        let doc: Value = serde_json::from_str(SHARED_JCS_VECTORS).expect("valid vectors json");
        let vectors = doc["vectors"].as_array().expect("vectors array");
        assert!(vectors.len() >= 9, "expected >= 9 cross-language JCS vectors");
        for v in vectors {
            let name = v["name"].as_str().unwrap();
            let expected_canon = v["canonicalJson"].as_str().unwrap();
            let expected_hash = v["sha256"].as_str().unwrap();
            let actual_canon = crate::jcs::canonical_jcs_string(&v["payload"]).unwrap();
            let actual_hash = sha256_prefixed_jcs(&v["payload"]).unwrap();
            assert_eq!(actual_canon, expected_canon, "canonical mismatch on {name}");
            assert_eq!(actual_hash, expected_hash, "sha256 mismatch on {name}");
            if let Some(signing_map) = v.get("decisionSigningPayloads").and_then(Value::as_object) {
                let binding: ApprovalBindingV3 =
                    serde_json::from_value(v["payload"].clone()).unwrap();
                let binding_canon = String::from_utf8(binding.canonical_jcs_bytes().unwrap()).unwrap();
                assert_eq!(binding_canon, expected_canon, "ApprovalBindingV3 canonical mismatch on {name}");
                assert_eq!(binding.canonical_sha256().unwrap(), expected_hash);
                for (decision, expected_sig) in signing_map {
                    let payload = format!("v3|{decision}|{binding_canon}");
                    assert_eq!(payload, expected_sig["payload"].as_str().unwrap(), "signing payload mismatch on {name}/{decision}");
                    let digest = format!("sha256:{}", hex::encode(Sha256::digest(payload.as_bytes())));
                    assert_eq!(digest, expected_sig["sha256"].as_str().unwrap(), "signing sha256 mismatch on {name}/{decision}");
                }
            }
        }
        // Verify default PolicyDimensions matches the vector directly.
        let default_vec = vectors
            .iter()
            .find(|v| v["name"].as_str() == Some("default_policy_dimensions"))
            .unwrap();
        assert_eq!(
            PolicyDimensions::default().canonical_hash().unwrap(),
            default_vec["sha256"].as_str().unwrap()
        );
        // Verify Unicode UTF-16BE key-ordering vector is present.
        assert!(vectors.iter().any(|v| v["name"].as_str() == Some("unicode_utf16be_key_ordering")));
        // Verify all negative invalidPayloads fail closed in Rust strict parser + JCS serializer.
        let invalids = doc["invalidPayloads"].as_array().expect("invalidPayloads array");
        assert!(invalids.len() >= 4);
        for bad in invalids {
            let name = bad["name"].as_str().unwrap();
            let raw = bad["rawJson"].as_str().unwrap().as_bytes();
            let expected_err = bad["expectedError"].as_str().unwrap();
            let res = crate::jcs::parse_strict_json_no_dups(raw)
                .and_then(|val| crate::jcs::canonical_jcs_bytes(&val));
            match expected_err {
                "duplicateKey" => assert!(matches!(res, Err(crate::jcs::JcsError::DuplicateKey(_))), "expected DuplicateKey on {name}"),
                "unsupportedNumber" => assert!(matches!(res, Err(crate::jcs::JcsError::UnsupportedNumber)), "expected UnsupportedNumber on {name}"),
                other => panic!("unexpected expectedError {other} on {name}"),
            }
        }
    }

    #[test]
    fn execution_revalidation_enforces_stage_epoch_digest_cost_and_expiry() {
        let now = Utc::now();
        let policy = sample_policy(7);
        let binding = sample_binding(&policy, now);
        let base_in = ExecutionRevalidationInput {
            live_policy: &policy,
            expected_operation_kind: "tm.claim",
            expected_stage: ApprovalStage::ClaimOrFund,
            expected_destination: "base:0x1111111111111111111111111111111111111111",
            live_artifact_or_args_sha256: &binding.artifact_or_args_sha256,
            actual_cost_micro_usd: 2_500_000,
            expected_currency: "USDC",
            now,
        };
        assert!(verify_approval_binding_for_execution(&binding, &base_in).is_ok());

        // ClaimOrFund can NEVER authorize FinalPublish.
        let mut publish_in = base_in.clone();
        publish_in.expected_stage = ApprovalStage::FinalPublish;
        assert_eq!(
            verify_approval_binding_for_execution(&binding, &publish_in).unwrap_err().code(),
            "approval_stage_mismatch"
        );

        // Policy epoch drift rejects cleanly.
        let bumped_policy = sample_policy(8);
        let mut drift_in = base_in.clone();
        drift_in.live_policy = &bumped_policy;
        assert_eq!(
            verify_approval_binding_for_execution(&binding, &drift_in).unwrap_err().code(),
            "policy_epoch_drift"
        );

        // Artifact digest drift rejects cleanly.
        let mut digest_in = base_in.clone();
        digest_in.live_artifact_or_args_sha256 =
            "sha256:0000000000000000000000000000000000000000000000000000000000000000";
        assert_eq!(
            verify_approval_binding_for_execution(&binding, &digest_in).unwrap_err().code(),
            "artifact_digest_mismatch"
        );

        // Cost above max rejects cleanly.
        let mut cost_in = base_in.clone();
        cost_in.actual_cost_micro_usd = 2_500_001;
        assert_eq!(
            verify_approval_binding_for_execution(&binding, &cost_in).unwrap_err().code(),
            "approval_cost_exceeded"
        );

        // Expired binding rejects cleanly.
        let mut exp_in = base_in.clone();
        exp_in.now = now + Duration::minutes(6);
        assert_eq!(
            verify_approval_binding_for_execution(&binding, &exp_in).unwrap_err().code(),
            "approval_expired"
        );
    }
}
