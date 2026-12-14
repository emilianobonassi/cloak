//! Upstream privacy regression change-detection watcher (Q33).
//!
//! Tracks evidence source URL, retrieval timestamp, configuration snapshot hash, and
//! page/API digest. Emits alerts on detected changes; NEVER silently strengthens a
//! provider's trust classification on unchanged pages (an unchanged page cannot prove
//! actual upstream retention behavior).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyEvidenceSnapshot {
    pub provider_id: String,
    pub evidence_url: String,
    pub retrieved_at_rfc3339: String,
    pub config_snapshot_hash: String,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrivacyWatchOutcome {
    /// Content matched baseline. Does NOT prove upstream non-retention or upgrade trust tier.
    Unchanged { note: String },
    /// Change detected — requires human review before retaining or adjusting trust labels.
    ChangeAlert {
        provider_id: String,
        evidence_url: String,
        previous_sha256: String,
        current_sha256: String,
        auto_trust_upgrade_permitted: bool,
    },
}

pub fn evaluate_privacy_snapshot(
    baseline: &PrivacyEvidenceSnapshot,
    current: &PrivacyEvidenceSnapshot,
) -> PrivacyWatchOutcome {
    if baseline.content_sha256 == current.content_sha256
        && baseline.config_snapshot_hash == current.config_snapshot_hash
    {
        PrivacyWatchOutcome::Unchanged {
            note: "No page/flag diff detected; unchanged terms do not prove upstream retention behavior or upgrade trust tier.".into(),
        }
    } else {
        PrivacyWatchOutcome::ChangeAlert {
            provider_id: current.provider_id.clone(),
            evidence_url: current.evidence_url.clone(),
            previous_sha256: baseline.content_sha256.clone(),
            current_sha256: current.content_sha256.clone(),
            auto_trust_upgrade_permitted: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_never_upgrades_trust_and_changes_emit_review_alert() {
        let a = PrivacyEvidenceSnapshot {
            provider_id: "venice".into(),
            evidence_url: "https://venice.ai/privacy".into(),
            retrieved_at_rfc3339: "2026-12-13T00:00:00Z".into(),
            config_snapshot_hash: "cfg-1".into(),
            content_sha256: "a".repeat(64),
        };
        assert!(matches!(
            evaluate_privacy_snapshot(&a, &a),
            PrivacyWatchOutcome::Unchanged { .. }
        ));
        let mut b = a.clone();
        b.content_sha256 = "b".repeat(64);
        match evaluate_privacy_snapshot(&a, &b) {
            PrivacyWatchOutcome::ChangeAlert { auto_trust_upgrade_permitted, .. } => {
                assert!(!auto_trust_upgrade_permitted);
            }
            other => panic!("expected ChangeAlert, got {other:?}"),
        }
    }
}
