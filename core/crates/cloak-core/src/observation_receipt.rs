//! Bounded Observation Receipts (`ObservationReceiptV2`), Hardware Probe Evidence,
//! Sanitized Media Export Reports, and Opt-In Cohort Attribution Policy.
//!
//! # Claim Discipline
//! A signed observation receipt establishes who signed a record and whether it changed.
//! It does NOT prove upstream non-retention (`trace_capture=off` is a client preference),
//! does NOT prove zero disclosure (no detected secret != no secret leaked), and does NOT
//! claim whole-task coverage unless execution was strictly confined to the observed gateway.

use serde::{Deserialize, Serialize};

use crate::jcs::sha256_prefixed_jcs;
use crate::security_profile::SecurityProfile;

pub const OBSERVATION_RECEIPT_SCHEMA_VERSION: u32 = 2;

pub const DEFAULT_SCRUBBING_LIMITATION_NOTE: &str =
    "No detected secret does not establish absence of disclosure or novel secret formats.";
pub const DEFAULT_COVERAGE_CAVEAT: &str =
    "Covers only interfaces and requests routed through Cloak; unconfined OS processes are outside observation scope.";
pub const DEFAULT_RETENTION_CAVEAT: &str =
    "Client trace_capture=off settings and provider ZDR flags do not cryptographically prove upstream non-retention.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsageProvenance {
    Measured,
    ProviderReported,
    Estimated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedExecutionEvidence {
    pub kind: String,
    pub scope: String,
    pub verified_at_rfc3339: String,
    pub verifier_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundedUsageRecord {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_micro_usd: Option<u64>,
    pub provenance: UsageProvenance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrubbingObservation {
    pub detector_version: String,
    pub neural_pii_active: bool,
    pub secrets_blocked_count: u32,
    pub aliases_applied_count: u32,
    pub limitations_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingCoverage {
    pub observed_interfaces: Vec<String>,
    pub confined_execution: bool,
    pub caveat: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservationReceiptV2 {
    pub schema_version: u32,
    pub receipt_id: String,
    pub observed_at_rfc3339: String,
    pub provider_id: String,
    pub requested_model: String,
    pub provider_reported_model: Option<String>,
    pub verified_execution_evidence: Option<VerifiedExecutionEvidence>,
    pub usage: BoundedUsageRecord,
    pub scrubbing_result: ScrubbingObservation,
    pub recording_coverage: RecordingCoverage,
    pub retention_caveat: String,
}

impl ObservationReceiptV2 {
    pub fn canonical_sha256(&self) -> Result<String, crate::jcs::JcsError> {
        sha256_prefixed_jcs(self)
    }

    /// Guardrail verifying that bounded receipts never embed overclaiming language.
    pub fn validate_honesty_bounds(&self) -> Result<(), &'static str> {
        if self.schema_version != OBSERVATION_RECEIPT_SCHEMA_VERSION {
            return Err("observation_receipt_schema_mismatch");
        }
        if self.scrubbing_result.limitations_note.trim().is_empty() {
            return Err("missing_scrubbing_limitations_note");
        }
        if self.recording_coverage.caveat.trim().is_empty() {
            return Err("missing_recording_coverage_caveat");
        }
        if self.retention_caveat.trim().is_empty() {
            return Err("missing_retention_caveat");
        }
        let lower = format!(
            "{} {} {}",
            self.scrubbing_result.limitations_note,
            self.recording_coverage.caveat,
            self.retention_caveat
        )
        .to_ascii_lowercase();
        for forbidden in ["zero-secret-leak proof", "proves upstream non-retention", "guarantees anonymity"] {
            if lower.contains(forbidden) {
                return Err("overstated_receipt_claim_rejected");
            }
        }
        Ok(())
    }
}

/// Reproducible hardware probe evidence for reviewable dispute drafts (Q65).
/// Explicitly separated from independently attested hardware identity or proof of fraud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProbeEvidence {
    pub probe_version: String,
    pub host_environment: String,
    pub sample_count: u32,
    pub median_ms: u64,
    pub p95_ms: u64,
    pub limitations_note: String,
}

/// Shared sanitized media export record (Q62/Q63): preserves originals, isolates decoding,
/// inspects outputs, and makes provenance stripping explicit without promising anonymity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedMediaExportReport {
    pub original_preserved: bool,
    pub declared_format: String,
    pub isolated_decoder_used: bool,
    pub output_inspected: bool,
    pub provenance_fields_stripped: Vec<String>,
    pub output_sha256: String,
    pub limitations_note: String,
}

/// Opt-in application-cohort attribution discipline (Q32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributionCohortPolicy {
    pub user_opted_in: bool,
    pub app_cohort_header_value: String,
    pub policy_allows_attribution: bool,
}

impl AttributionCohortPolicy {
    /// Attribution is default OFF, prohibited under LocalOnly / AnonCloud or strict-ZDR policies,
    /// and strictly decoupled from route eligibility and ranking.
    pub fn effective_header_value(&self, profile: SecurityProfile, offline: bool) -> Option<&str> {
        if offline || profile != SecurityProfile::PrivateCloud {
            return None;
        }
        if !self.user_opted_in || !self.policy_allows_attribution {
            return None;
        }
        let trimmed = self.app_cohort_header_value.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_receipt() -> ObservationReceiptV2 {
        ObservationReceiptV2 {
            schema_version: OBSERVATION_RECEIPT_SCHEMA_VERSION,
            receipt_id: "rcpt-01".into(),
            observed_at_rfc3339: "2026-12-14T00:00:00Z".into(),
            provider_id: "phala".into(),
            requested_model: "qwen3-235b".into(),
            provider_reported_model: Some("qwen3-235b-instruct".into()),
            verified_execution_evidence: Some(VerifiedExecutionEvidence {
                kind: "intel_tdx_gateway".into(),
                scope: "Gateway hardware verified locally; downstream serving host vouched by gateway.".into(),
                verified_at_rfc3339: "2026-12-14T00:00:00Z".into(),
                verifier_version: "dcap-qvl-0.7.1".into(),
                pin_version: Some("v2026.12.11".into()),
            }),
            usage: BoundedUsageRecord {
                input_tokens: Some(420),
                output_tokens: Some(180),
                cost_micro_usd: Some(900),
                provenance: UsageProvenance::ProviderReported,
            },
            scrubbing_result: ScrubbingObservation {
                detector_version: "privacy-shield-v2".into(),
                neural_pii_active: true,
                secrets_blocked_count: 0,
                aliases_applied_count: 2,
                limitations_note: DEFAULT_SCRUBBING_LIMITATION_NOTE.into(),
            },
            recording_coverage: RecordingCoverage {
                observed_interfaces: vec!["cloak-door:127.0.0.1:8742".into()],
                confined_execution: false,
                caveat: DEFAULT_COVERAGE_CAVEAT.into(),
            },
            retention_caveat: DEFAULT_RETENTION_CAVEAT.into(),
        }
    }

    #[test]
    fn observation_receipt_validates_bounds_and_rejects_overstated_claims() {
        let mut r = sample_receipt();
        assert!(r.validate_honesty_bounds().is_ok());
        assert!(r.canonical_sha256().unwrap().starts_with("sha256:"));
        r.scrubbing_result.limitations_note = "This provides a zero-secret-leak proof.".into();
        assert_eq!(r.validate_honesty_bounds(), Err("overstated_receipt_claim_rejected"));
    }

    #[test]
    fn attribution_policy_defaults_off_and_blocks_outside_private_cloud() {
        let off = AttributionCohortPolicy {
            user_opted_in: false,
            app_cohort_header_value: "regents-cloak".into(),
            policy_allows_attribution: true,
        };
        assert_eq!(off.effective_header_value(SecurityProfile::PrivateCloud, false), None);

        let on = AttributionCohortPolicy { user_opted_in: true, ..off };
        assert_eq!(on.effective_header_value(SecurityProfile::LocalOnly, false), None);
        assert_eq!(on.effective_header_value(SecurityProfile::AnonCloud, false), None);
        assert_eq!(on.effective_header_value(SecurityProfile::PrivateCloud, true), None);
        assert_eq!(
            on.effective_header_value(SecurityProfile::PrivateCloud, false),
            Some("regents-cloak")
        );
    }
}
