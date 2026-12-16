//! Thin C-ABI JSON dispatcher for `cloak-agent-client` (`agent.*` ops) on macOS.
//!
//! Keeps all worker confinement, file grants, unified diff staging, ApprovalBindingV3
//! validation, atomic Apply, and cancellation in shared Rust (`cloak-agent-client`).

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use chrono::Utc;
use cloak_agent_client::{
    AgentClientError, AgentService, AgentServiceConfig, DoorHttpTransport, HostModelTransport,
};
use cloak_core::agent_home::{CapabilityScope, PolicyDimensions, PolicySnapshot};
use cloak_core::security_profile::SecurityProfile;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::ffi_runtime;
use crate::{FfiError, FfiResult, parse_params, val};

fn shared_agent_service() -> &'static Arc<AgentService> {
    static SVC: OnceLock<Arc<AgentService>> = OnceLock::new();
    SVC.get_or_init(|| Arc::new(AgentService::new(AgentServiceConfig::default())))
}

fn map_agent_err(err: AgentClientError) -> FfiError {
    FfiError::new(err.code(), err.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LivePolicyParams {
    #[serde(default = "default_policy_epoch")]
    policy_epoch: u64,
    #[serde(default)]
    security_profile: Option<SecurityProfile>,
    #[serde(default)]
    offline_session_enforced: bool,
    #[serde(default)]
    apps_paused: bool,
    #[serde(default)]
    posture_hash: Option<String>,
}

fn default_policy_epoch() -> u64 {
    1
}

fn build_policy_snapshot(p: &LivePolicyParams) -> Result<PolicySnapshot, FfiError> {
    let profile = if p.offline_session_enforced {
        SecurityProfile::LocalOnly
    } else {
        p.security_profile.unwrap_or(SecurityProfile::LocalOnly)
    };
    let dims = PolicyDimensions {
        security_profile: profile,
        apps_paused: p.apps_paused,
        offline_session_enforced: p.offline_session_enforced,
        tor_running: false,
        require_tor_for_cloud: profile == SecurityProfile::AnonCloud,
        require_tor_for_work: profile == SecurityProfile::AnonCloud,
        cover_traffic_enabled: false,
        local_rewriter_required: false,
        allow_https_provisioning: profile != SecurityProfile::LocalOnly
            && !p.offline_session_enforced,
        allow_p2p_download: false,
        allow_p2p_seeding: false,
        serving_enabled: false,
        active_device_reservations: Vec::new(),
        firewall_level: "standard".into(),
        neural_pii_fail_closed: false,
        global_private_terms_digest: String::new(),
        spend_daily_remaining_micro_usd: None,
        paranoid_mode_enabled: false,
    };
    let posture_hash = match p.posture_hash.as_deref().map(str::trim) {
        Some(h) if h.starts_with("sha256:") && h.len() == 71 => h.to_owned(),
        _ => dims
            .canonical_hash()
            .map_err(|e| FfiError::failed("policy_hash", e))?,
    };
    Ok(PolicySnapshot {
        policy_epoch: p.policy_epoch.max(1),
        posture_hash,
        dimensions: dims,
        hard_blocked_scopes: CapabilityScope::HARD_BLOCKED.to_vec(),
        captured_at: Utc::now(),
    })
}

pub(crate) fn dispatch_agent(op: &str, params: Value) -> FfiResult {
    let svc = shared_agent_service();
    match op {
        "agent.capabilities" => val(svc.capabilities()),
        "agent.observe" => val(svc.observe()),
        "agent.review" => val(svc.review()),
        "agent.choose_project" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                dir: PathBuf,
                pinned_model: String,
                #[serde(default)]
                model_label: String,
            }
            let p: P = parse_params(params)?;
            let snap = svc
                .choose_project(&p.dir, p.pinned_model, p.model_label)
                .map_err(map_agent_err)?;
            val(snap)
        }
        "agent.choose_sample" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                pinned_model: String,
                #[serde(default)]
                model_label: String,
            }
            let p: P = parse_params(params)?;
            let snap = svc
                .choose_sample_project(p.pinned_model, p.model_label)
                .map_err(map_agent_err)?;
            val(snap)
        }
        "agent.start_turn" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                prompt: String,
                door_base_url: String,
                door_token: String,
                #[serde(flatten)]
                policy: LivePolicyParams,
            }
            let p: P = parse_params(params)?;
            let snap_policy = build_policy_snapshot(&p.policy)?;
            let transport: Arc<dyn HostModelTransport> = Arc::new(
                DoorHttpTransport::new(p.door_base_url, p.door_token).map_err(map_agent_err)?,
            );
            let policy_fn: Arc<dyn Fn() -> PolicySnapshot + Send + Sync> =
                Arc::new(move || snap_policy.clone());
            let snap = ffi_runtime()
                .block_on(svc.start_turn(p.prompt, transport, policy_fn))
                .map_err(map_agent_err)?;
            val(snap)
        }
        "agent.stop" => {
            let snap = ffi_runtime().block_on(svc.stop()).map_err(map_agent_err)?;
            val(snap)
        }
        "agent.apply" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                operation_id: Uuid,
                #[serde(flatten)]
                policy: LivePolicyParams,
            }
            let p: P = parse_params(params)?;
            let live_policy = build_policy_snapshot(&p.policy)?;
            let outcome = svc
                .apply(p.operation_id, &live_policy)
                .map_err(map_agent_err)?;
            val(outcome)
        }
        "agent.discard" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct P {
                operation_id: Uuid,
            }
            let p: P = parse_params(params)?;
            let snap = svc.discard(p.operation_id).map_err(map_agent_err)?;
            val(snap)
        }
        "agent.clear" => {
            let snap = ffi_runtime().block_on(svc.clear());
            val(snap)
        }
        _ => Err(FfiError::new(
            "unknown_op",
            format!("unsupported agent op: {op}"),
        )),
    }
}
