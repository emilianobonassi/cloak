//! TUF-style signed attestation-pin update validation (Q25).
//!
//! Two signature algorithms alone do not establish update freshness or compromise recovery.
//! This module enforces:
//! 1. Monotonic metadata version rollback protection.
//! 2. Explicit expiration / freshness checks.
//! 3. Trusted root epoch rotation and minimum verifier version gating.
//! 4. Append-only audit log of newly accepted enclave measurements.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementEntry {
    pub provider_id: String,
    pub measurement_id: String,
    pub digest_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinBundleMetadata {
    pub root_epoch: u64,
    pub version: u64,
    pub expires_at_rfc3339: String,
    pub min_verifier_version: u32,
    pub signature_threshold_met: bool,
    pub measurements: Vec<MeasurementEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedMeasurementLogEntry {
    pub accepted_at_rfc3339: String,
    pub bundle_version: u64,
    pub root_epoch: u64,
    pub measurement: MeasurementEntry,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinUpdateState {
    pub current_root_epoch: u64,
    pub current_version: u64,
    pub active_measurements: Vec<MeasurementEntry>,
    pub accepted_log: Vec<AcceptedMeasurementLogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PinUpdateError {
    #[error("pin bundle signature threshold not verified")]
    UnverifiedSignature,
    #[error("pin bundle root epoch {incoming} regressed below trusted epoch {current}")]
    RootEpochRollback { current: u64, incoming: u64 },
    #[error("pin bundle version {incoming} is not strictly newer than {current}")]
    VersionRollback { current: u64, incoming: u64 },
    #[error("pin bundle expired at {expires_at}")]
    Expired { expires_at: String },
    #[error("invalid pin bundle expiry timestamp")]
    InvalidExpiry,
    #[error("local verifier version {local} is below required minimum {required}")]
    VerifierTooOld { local: u32, required: u32 },
    #[error("pin bundle contains empty or invalid measurement digest")]
    InvalidMeasurement,
}

pub fn validate_and_apply_pin_update(
    state: &mut PinUpdateState,
    bundle: &PinBundleMetadata,
    local_verifier_version: u32,
    now: DateTime<Utc>,
) -> Result<usize, PinUpdateError> {
    if !bundle.signature_threshold_met {
        return Err(PinUpdateError::UnverifiedSignature);
    }
    if bundle.root_epoch < state.current_root_epoch {
        return Err(PinUpdateError::RootEpochRollback {
            current: state.current_root_epoch,
            incoming: bundle.root_epoch,
        });
    }
    if bundle.root_epoch == state.current_root_epoch && bundle.version <= state.current_version {
        return Err(PinUpdateError::VersionRollback {
            current: state.current_version,
            incoming: bundle.version,
        });
    }
    let expires = DateTime::parse_from_rfc3339(&bundle.expires_at_rfc3339)
        .map_err(|_| PinUpdateError::InvalidExpiry)?
        .with_timezone(&Utc);
    if now >= expires {
        return Err(PinUpdateError::Expired {
            expires_at: bundle.expires_at_rfc3339.clone(),
        });
    }
    if local_verifier_version < bundle.min_verifier_version {
        return Err(PinUpdateError::VerifierTooOld {
            local: local_verifier_version,
            required: bundle.min_verifier_version,
        });
    }
    if bundle.measurements.is_empty()
        || bundle.measurements.iter().any(|m| {
            m.provider_id.trim().is_empty()
                || m.measurement_id.trim().is_empty()
                || m.digest_sha256.len() != 64
                || !m.digest_sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    {
        return Err(PinUpdateError::InvalidMeasurement);
    }
    let mut newly_added = 0usize;
    let ts = now.to_rfc3339();
    for m in &bundle.measurements {
        if !state.active_measurements.contains(m) {
            newly_added += 1;
            state.accepted_log.push(AcceptedMeasurementLogEntry {
                accepted_at_rfc3339: ts.clone(),
                bundle_version: bundle.version,
                root_epoch: bundle.root_epoch,
                measurement: m.clone(),
            });
        }
    }
    state.current_root_epoch = bundle.root_epoch;
    state.current_version = bundle.version;
    state.active_measurements = bundle.measurements.clone();
    Ok(newly_added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn sample_bundle(root_epoch: u64, version: u64, now: DateTime<Utc>) -> PinBundleMetadata {
        PinBundleMetadata {
            root_epoch,
            version,
            expires_at_rfc3339: (now + Duration::days(7)).to_rfc3339(),
            min_verifier_version: 2,
            signature_threshold_met: true,
            measurements: vec![MeasurementEntry {
                provider_id: "near".into(),
                measurement_id: "tdx-mrtd-v4".into(),
                digest_sha256: "a".repeat(64),
            }],
        }
    }

    #[test]
    fn pin_update_enforces_rollback_expiry_verifier_floor_root_rotation_and_audit_log() {
        let now = Utc::now();
        let mut st = PinUpdateState::default();
        let b1 = sample_bundle(1, 5, now);
        assert_eq!(validate_and_apply_pin_update(&mut st, &b1, 2, now), Ok(1));
        assert_eq!(st.accepted_log.len(), 1);

        // Same version or rollback rejected.
        assert!(matches!(
            validate_and_apply_pin_update(&mut st, &sample_bundle(1, 5, now), 2, now),
            Err(PinUpdateError::VersionRollback { .. })
        ));
        // Verifier floor enforced.
        assert!(matches!(
            validate_and_apply_pin_update(&mut st, &sample_bundle(1, 6, now), 1, now),
            Err(PinUpdateError::VerifierTooOld { .. })
        ));
        // Expired metadata rejected.
        let mut exp = sample_bundle(1, 6, now);
        exp.expires_at_rfc3339 = (now - Duration::seconds(1)).to_rfc3339();
        assert!(matches!(
            validate_and_apply_pin_update(&mut st, &exp, 2, now),
            Err(PinUpdateError::Expired { .. })
        ));
        // Root rotation resets version cleanly while keeping accepted_log append-only.
        let mut rotated = sample_bundle(2, 1, now);
        rotated.measurements.push(MeasurementEntry {
            provider_id: "phala".into(),
            measurement_id: "aci-gateway-v1".into(),
            digest_sha256: "b".repeat(64),
        });
        assert_eq!(validate_and_apply_pin_update(&mut st, &rotated, 2, now), Ok(1));
        assert_eq!(st.current_root_epoch, 2);
        assert_eq!(st.accepted_log.len(), 2);
    }
}
