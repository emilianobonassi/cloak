//! Explicit live `PolicySnapshot` builder for Windows & Linux Personal Agent Home (B7).
//!
//! Populates every supported `PolicyDimensions` field directly from live `CloakConfig` and
//! host runtime state (no `..Default::default()`), and documents deliberate fail-closed
//! contracts for dimensions unsupported on Windows/Linux.

use std::path::Path;

use chrono::{DateTime, Utc};
use cloak_core::{
    CloakConfig, FirewallLevel, FirewallRewriteMode, ModelTransferSource, PolicyDimensions,
    PolicyEpochStore, PolicySnapshot, PrivacyShieldPolicy, SecurityProfile,
    check_model_transfer_allowed,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default)]
pub(crate) struct HostPolicyContext {
    pub tor_running: bool,
    pub spend_daily_remaining_micro_usd: Option<u64>,
    pub active_device_reservations: Vec<String>,
}

pub(crate) fn host_policy_context(
    runtime: &crate::CloakRuntime,
    cfg: &CloakConfig,
) -> HostPolicyContext {
    let tor_running = runtime.tor_manager.socks_addr().is_some();
    let spend_daily_remaining_micro_usd = cfg.spend_policy.enabled.then(|| {
        runtime
            .door_state
            .spend_snapshot()
            .remaining_today_micro_usd(cfg.spend_policy.daily_limit_micro_usd)
    });
    let mem = runtime.memory_governor.snapshot();
    let mut reservations: Vec<String> = mem
        .active_work_leases
        .iter()
        .map(|w| format!("work:{:?}:{}", w.kind, w.lease_id))
        .collect();
    reservations.extend(
        mem.resident_heavy_slots
            .iter()
            .filter(|s| s.in_flight > 0)
            .map(|s| format!("heavy:{:?}:{}", s.kind, s.model_id)),
    );
    reservations.sort();
    HostPolicyContext {
        tor_running,
        spend_daily_remaining_micro_usd,
        active_device_reservations: reservations,
    }
}

pub(crate) fn private_terms_digest(raw_csv: &str) -> String {
    let mut terms = PrivacyShieldPolicy::parse_private_terms(raw_csv);
    terms.sort();
    terms.dedup();
    if terms.is_empty() {
        return String::new();
    }
    let mut hasher = Sha256::new();
    for term in terms {
        hasher.update(term.as_bytes());
        hasher.update([0u8]);
    }
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

/// Builds a complete live `PolicyDimensions` with zero defaulted fields.
/// Unsupported Windows/Linux host contract: `serving_enabled` is explicitly `false`
/// (background idle GPU serving is macOS Apple Silicon only in this release).
pub(crate) fn build_live_policy_dimensions(
    cfg: &CloakConfig,
    ctx: &HostPolicyContext,
) -> PolicyDimensions {
    let effective_profile = if cfg.offline_session_enforced {
        SecurityProfile::LocalOnly
    } else {
        cfg.security_profile()
    };
    let offline = cfg.offline_session_enforced;
    let require_tor =
        cfg.firewall_snapshot.token_tor || effective_profile == SecurityProfile::AnonCloud;
    let mut active_device_reservations = ctx.active_device_reservations.clone();
    active_device_reservations.sort();
    active_device_reservations.dedup();
    PolicyDimensions {
        security_profile: effective_profile,
        apps_paused: cfg.door_paused,
        offline_session_enforced: offline,
        tor_running: ctx.tor_running,
        require_tor_for_cloud: require_tor,
        require_tor_for_work: require_tor,
        cover_traffic_enabled: cfg.firewall_snapshot.cover
            && !offline
            && effective_profile != SecurityProfile::LocalOnly,
        local_rewriter_required: !matches!(
            cfg.firewall_snapshot.rewrite_mode,
            FirewallRewriteMode::Off
        ),
        allow_https_provisioning: check_model_transfer_allowed(
            effective_profile,
            offline,
            ModelTransferSource::HttpsProvisioning,
            "policy",
        )
        .is_ok(),
        allow_p2p_download: check_model_transfer_allowed(
            effective_profile,
            offline,
            ModelTransferSource::P2pDownload,
            "policy",
        )
        .is_ok(),
        allow_p2p_seeding: check_model_transfer_allowed(
            effective_profile,
            offline,
            ModelTransferSource::P2pSeeding,
            "policy",
        )
        .is_ok(),
        serving_enabled: false,
        active_device_reservations,
        firewall_level: format!("{:?}", FirewallLevel::detect(&cfg.firewall_snapshot))
            .to_lowercase(),
        neural_pii_fail_closed: cfg.firewall_snapshot.neural_pii_failure_policy_is_block,
        global_private_terms_digest: private_terms_digest(&cfg.private_words),
        spend_daily_remaining_micro_usd: ctx.spend_daily_remaining_micro_usd,
    }
}

pub(crate) fn observe_live_policy(
    dir: &Path,
    cfg: &CloakConfig,
    ctx: &HostPolicyContext,
    now: DateTime<Utc>,
) -> Result<PolicySnapshot, cloak_core::AgentHomeError> {
    PolicyEpochStore::open(dir).observe(build_live_policy_dimensions(cfg, ctx), now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_policy_dimensions_populates_every_field_explicitly() {
        let mut cfg = CloakConfig::default();
        cfg.set_security_profile(SecurityProfile::PrivateCloud);
        cfg.door_paused = true;
        cfg.private_words = "Project Orion,  Acme Corp, Project Orion".into();
        cfg.firewall_snapshot.cover = true;
        cfg.firewall_snapshot.rewrite_mode = FirewallRewriteMode::Automatic;
        cfg.firewall_snapshot.neural_pii_failure_policy_is_block = false;
        let ctx = HostPolicyContext {
            tor_running: true,
            spend_daily_remaining_micro_usd: Some(2_500_000),
            active_device_reservations: vec!["heavy:LocalChat:qwen".into()],
        };
        let dims = build_live_policy_dimensions(&cfg, &ctx);
        assert_eq!(dims.security_profile, SecurityProfile::PrivateCloud);
        assert!(dims.apps_paused && dims.tor_running && dims.cover_traffic_enabled);
        assert!(
            dims.local_rewriter_required
                && dims.allow_https_provisioning
                && dims.allow_p2p_download
                && dims.allow_p2p_seeding
        );
        assert!(!dims.serving_enabled);
        assert!(!dims.neural_pii_fail_closed);
        assert_eq!(dims.spend_daily_remaining_micro_usd, Some(2_500_000));
        assert_eq!(
            dims.active_device_reservations,
            vec!["heavy:LocalChat:qwen".to_string()]
        );
        assert!(dims.global_private_terms_digest.starts_with("sha256:"));
        assert_eq!(
            dims.global_private_terms_digest,
            private_terms_digest("Acme Corp, Project Orion")
        );

        // Offline Session forces LocalOnly and closes every network provisioning/P2P/cover dimension.
        cfg.offline_session_enforced = true;
        let off = build_live_policy_dimensions(&cfg, &ctx);
        assert_eq!(off.security_profile, SecurityProfile::LocalOnly);
        assert!(
            !off.cover_traffic_enabled
                && !off.allow_https_provisioning
                && !off.allow_p2p_download
                && !off.allow_p2p_seeding
        );
    }
}
