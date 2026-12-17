//! Antseed local-agent MCP domain (`cloak_antseed_*`) with Plane A/B financial isolation,
//! human-only security posture enforcement, and `ApprovalBindingV3` proposal staging.
//!
//! # Invariants
//! 1. **Plane A / Plane B Financial Isolation:** `cloak_antseed_health` and `cloak_antseed_job_status`
//!    structurally omit owner wallet addresses, USDC balances, ETH gas, stakes, deposits, and earnings.
//! 2. **Human-Only Security Posture:** Connected agents can NEVER toggle `SecurityProfile`,
//!    `offlineSessionEnforced`, Tor routing, or `SpendPolicy` through `cloak_antseed_*`.
//! 3. **Propose-Only Consequential Actions:** `cloak_antseed_propose_action` never executes
//!    value-moving or serving-lifecycle mutations; it stages an `ApprovalBindingV3`-bound proposal
//!    in an owner-only journal (`0600`) surfaced by `collect_pending_proposals`.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::agent_home::PolicyEpochStore;
use crate::app_platform::{
    DEFAULT_GUARD_MAX_BYTES, DEFAULT_JOURNAL_MAX_BYTES, DomainMcpCallContext, EgressTransport,
    OwnerOnlyJournal, PendingProposalItem, PendingProposalStatus, compute_posture_hash,
    evaluate_egress_policy, guard_untrusted_text, mcp_tool_def, read_bounded_json,
};
use crate::approval_contract::{APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage};
use crate::jcs::sha256_prefixed_jcs;
use crate::security_profile::SecurityProfile;

pub const ANTSEED_MCP_READ_TOOLS: &[&str] = &[
    "cloak_antseed_health",
    "cloak_antseed_market_search",
    "cloak_antseed_job_status",
];

pub const ANTSEED_MCP_PROPOSE_TOOLS: &[&str] = &["cloak_antseed_propose_action"];

const ALLOWED_PROPOSAL_ACTIONS: &[&str] = &[
    "authorize_self",
    "buyer_withdraw",
    "seller_register",
    "stake",
    "extend",
    "max_lock",
    "claim_rewards",
    "withdraw",
    "colony_link_payout",
    "colony_start_paid",
    "colony_pause",
    "colony_resume",
    "buyer_start",
    "seller_start",
    "start_downloaded_model",
    "private_funds_reconcile",
];

const FORBIDDEN_POSTURE_TOKENS: &[&str] = &[
    "posture",
    "security_profile",
    "securityprofile",
    "toggle_offline",
    "offline_session",
    "toggle_tor",
    "disable_tor",
    "spend_policy",
    "spend_guard",
    "privacy_shield",
    "modify_security",
];

const MAX_STORED_PROPOSALS: usize = 64;
const PROPOSAL_TTL_MINUTES: i64 = 30;

/// Plane A — Operational health only (zero wallet addresses, balances, deposits, stakes, or earnings).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntseedOperationalHealthSnapshot {
    #[serde(default)]
    pub tool_installed: bool,
    #[serde(default)]
    pub tool_version: Option<String>,
    #[serde(default)]
    pub native_colony_ready: bool,
    #[serde(default = "default_off_state")]
    pub buyer_state: String,
    #[serde(default = "default_off_state")]
    pub seller_state: String,
    #[serde(default = "default_idle_phase")]
    pub colony_phase: String,
    #[serde(default)]
    pub peer_count: Option<u32>,
    #[serde(default)]
    pub available_model_ids: Vec<String>,
    #[serde(default)]
    pub local_model_count: u32,
    #[serde(default)]
    pub downloaded_cloak_model_count: u32,
    #[serde(default)]
    pub colony_memory_lease_bytes: Option<u64>,
    #[serde(default)]
    pub host_on_battery: bool,
    #[serde(default)]
    pub host_high_thermal: bool,
    #[serde(default)]
    pub colony_plan_ready: bool,
    #[serde(default)]
    pub external_colony_running: bool,
    #[serde(default)]
    pub colony_free_limit_needed: bool,
    #[serde(default = "default_yield_state")]
    pub serving_yield_state: String,
    #[serde(default)]
    pub active_device_reservation: bool,
    #[serde(default)]
    pub last_observed_at: Option<String>,
}

fn default_off_state() -> String {
    "off".into()
}
fn default_idle_phase() -> String {
    "idle".into()
}
fn default_yield_state() -> String {
    "inactive".into()
}

/// Plane B — Caller-scoped task allowance summary (invariant to owner wallet balances/gas).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntseedJobAllowanceRecord {
    pub grant_id: String,
    pub job_id: String,
    pub authorized_allowance_micro_usd: u64,
    #[serde(default)]
    pub reserved_micro_usd: u64,
    #[serde(default)]
    pub observed_spent_micro_usd: u64,
    #[serde(default)]
    pub ambiguous_held_micro_usd: u64,
    #[serde(default)]
    pub items_completed: u32,
    #[serde(default)]
    pub items_remaining: u32,
    #[serde(default = "default_job_status")]
    pub status: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_job_status() -> String {
    "active".into()
}

impl AntseedJobAllowanceRecord {
    pub fn remaining_allowance_micro_usd(&self) -> u64 {
        let held = self
            .observed_spent_micro_usd
            .saturating_add(self.reserved_micro_usd)
            .saturating_add(self.ambiguous_held_micro_usd);
        self.authorized_allowance_micro_usd.saturating_sub(held)
    }
}

/// Staged Antseed proposal carrying an authoritative `ApprovalBindingV3` exact-effect contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntseedAgentProposal {
    pub id: String,
    pub action: String,
    pub title: String,
    pub exact_effect: String,
    pub destination: String,
    pub args_sha256: String,
    pub proposed_by: String,
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
    pub policy_epoch: u64,
    pub posture_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micro_usd: Option<u64>,
    pub approval_binding_v3: ApprovalBindingV3,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntseedAgentJournal {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub health: AntseedOperationalHealthSnapshot,
    #[serde(default)]
    pub jobs: Vec<AntseedJobAllowanceRecord>,
    #[serde(default)]
    pub proposals: Vec<AntseedAgentProposal>,
}

pub fn antseed_mcp_tool_definitions() -> Vec<Value> {
    vec![
        mcp_tool_def(
            "cloak_antseed_health",
            concat!(
                "Read-only Plane A operational health for Antseed buyer, seller, and native Colony worker ",
                "(never exposes owner wallet addresses, balances, stakes, or earnings; cannot alter Security Profile)."
            ),
            json!({}),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_antseed_market_search",
            concat!(
                "Search cached Antseed market offers with explicit plaintext-peer disclosure ",
                "and live Security Profile / Tor posture checks (read-only)."
            ),
            json!({
                "query": {
                    "type": "string",
                    "description": "Optional case-insensitive filter across service name, model ID, or provider label."
                },
                "freeOnly": { "type": "boolean", "description": "Filter to $0 free offers only." },
                "spareCapacityOnly": { "type": "boolean", "description": "Filter to peers reporting spare concurrency." },
                "sortBy": {
                    "type": "string",
                    "enum": ["cost", "reputation", "recent"],
                    "description": "Sort offers by estimated job cost, on-chain reputation, or most recently seen."
                },
                "maxResults": { "type": "integer", "minimum": 1, "maximum": 50 }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_antseed_job_status",
            concat!(
                "Read-only Plane B status of caller-scoped Antseed task allowances and pending ",
                "human-approval proposals (never exposes owner wallet balances or ETH gas)."
            ),
            json!({
                "jobId": { "type": "string", "description": "Optional job identifier filter." },
                "grantId": { "type": "string", "description": "Optional grant identifier filter." }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_antseed_propose_action",
            concat!(
                "Stage a human-reviewable Antseed or Colony action proposal bound to an exact ",
                "ApprovalBindingV3 digest. Never executes funds, signing, or serving changes ",
                "and cannot alter Security Profile, Offline Session, or Tor settings."
            ),
            json!({
                "action": {
                    "type": "string",
                    "description": concat!(
                        "Allowed Antseed action (e.g. authorize_self, buyer_withdraw, seller_register, ",
                        "stake, claim_rewards, withdraw, colony_link_payout, colony_start_paid, ",
                        "colony_pause, colony_resume, buyer_start, seller_start)."
                    )
                },
                "destination": {
                    "type": "string",
                    "description": "Exact target pool URL, service ID, contract, or local buyer/seller endpoint."
                },
                "summary": {
                    "type": "string",
                    "description": "Plain-English summary of why the action is proposed."
                },
                "maxCostMicroUsd": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Maximum micro-USD ceiling for this proposal (0 for non-spend lifecycle proposals)."
                },
                "arguments": {
                    "type": "object",
                    "description": "Exact structured parameters hashed into the ApprovalBindingV3 digest."
                }
            }),
            &["action", "destination", "summary"],
            true,
        ),
    ]
}

fn contains_sensitive_antseed_secret(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("sslip.io/")
        || lower.contains("mal1-")
        || lower.contains("antseed-link:")
        || lower.contains("-----begin")
        || has_64_hex_private_key(&lower)
}

fn has_64_hex_private_key(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 66 <= bytes.len() {
        if bytes[i] == b'0' && bytes[i + 1] == b'x' {
            let mut hex_len = 0;
            while i + 2 + hex_len < bytes.len() && bytes[i + 2 + hex_len].is_ascii_hexdigit() {
                hex_len += 1;
            }
            if hex_len == 64 {
                return true;
            }
            i += 2 + hex_len;
        } else {
            i += 1;
        }
    }
    false
}

fn is_forbidden_posture_action(action: &str) -> bool {
    let lower = action.trim().to_ascii_lowercase().replace('-', "_");
    FORBIDDEN_POSTURE_TOKENS
        .iter()
        .any(|tok| lower.contains(tok))
}

fn approval_stage_for_antseed_action(action: &str) -> ApprovalStage {
    match action {
        "authorize_self" | "buyer_withdraw" | "stake" | "extend" | "max_lock" | "claim_rewards"
        | "withdraw" | "colony_link_payout" | "colony_start_paid" | "private_funds_reconcile" => {
            ApprovalStage::ClaimOrFund
        }
        "seller_register" => ApprovalStage::FinalPublish,
        _ => ApprovalStage::Execute,
    }
}

fn current_epoch_and_hash(
    data_dir: &Path,
    profile: SecurityProfile,
    offline: bool,
    now: DateTime<Utc>,
) -> (u64, String) {
    if let Ok(Some(snap)) = PolicyEpochStore::open(data_dir).current(now) {
        return (snap.policy_epoch, snap.posture_hash);
    }
    (1, compute_posture_hash(profile, offline, 1))
}

fn load_effective_health(
    data_dir: &Path,
    journal: &AntseedAgentJournal,
) -> AntseedOperationalHealthSnapshot {
    let runtime_path = data_dir.join("antseed").join("runtime-health.json");
    if let Ok(Some(live)) = read_bounded_json::<AntseedOperationalHealthSnapshot>(
        &runtime_path,
        DEFAULT_JOURNAL_MAX_BYTES,
    ) {
        return live;
    }
    journal.health.clone()
}

fn action_node(
    status: &str,
    blocked_by: &[&str],
    owner_step: Option<&str>,
    agent_next_action: Option<&str>,
) -> Value {
    json!({
        "status": status,
        "blockedBy": blocked_by,
        "ownerStep": owner_step,
        "agentNextAction": agent_next_action,
    })
}

fn os_capability(native_colony: bool) -> Value {
    if native_colony {
        json!({
            "buyerLoopback": true, "antscanExplorer": true, "nativeColony": true,
            "verifiedLocalWeightReuse": true, "memoryGovernorPreemption": true,
            "privateFundsReconciliation": true
        })
    } else {
        json!({
            "buyerLoopback": true, "antscanExplorer": true, "nativeColony": false,
            "verifiedLocalWeightReuse": false, "memoryGovernorPreemption": false,
            "servingStatus": "gated_pending_sandbox_confinement_and_drain_stop"
        })
    }
}

fn blocked_node(code: &str, owner_step: &str) -> Value {
    action_node("blocked", &[code], Some(owner_step), None)
}

fn guard_antseed_input(
    text: &str,
    ctx: &DomainMcpCallContext,
    secret_msg: &str,
    fallback_msg: &str,
) -> Result<(), (u16, &'static str, String)> {
    if contains_sensitive_antseed_secret(text) {
        return Err((400, "disclosure_guard_blocked", secret_msg.into()));
    }
    let verdict = guard_untrusted_text(
        text, DEFAULT_GUARD_MAX_BYTES, &ctx.private_terms, &ctx.private_corpus,
    );
    if !verdict.allowed {
        let msg = verdict.findings.first().cloned().unwrap_or_else(|| fallback_msg.into());
        return Err((400, "disclosure_guard_blocked", msg));
    }
    Ok(())
}

fn build_antseed_action_graph(
    profile: SecurityProfile,
    offline: bool,
    tor_running: bool,
    health: &AntseedOperationalHealthSnapshot,
    has_market_cache: bool,
    pending_proposals: usize,
) -> Value {
    let posture_block: Option<&'static str> = if offline {
        Some("offline_session_enforced")
    } else if profile == SecurityProfile::LocalOnly {
        Some("local_only_profile")
    } else if profile == SecurityProfile::AnonCloud {
        Some("anon_only_profile")
    } else {
        None
    };

    let all_modes_step = "Choose All modes with Offline Session off in Cloak Settings.";

    let market_node = if offline {
        blocked_node("offline_session_enforced", "Turn off Offline Session in Cloak Settings to browse Antscan offers.")
    } else if profile == SecurityProfile::LocalOnly {
        blocked_node("local_only_profile", "Choose Anon only (with Tor) or All modes in Cloak Settings.")
    } else if profile == SecurityProfile::AnonCloud && !tor_running {
        blocked_node("tor_required_not_running", "Start Tor in Cloak to browse Antscan offers under Anon only.")
    } else if !has_market_cache {
        action_node(
            "needs_refresh",
            &["market_cache_empty"],
            Some("Open Work → Antseed → Network in Cloak to refresh the Antscan offer snapshot."),
            Some("cloak_antseed_market_search"),
        )
    } else {
        action_node("ready", &[], None, Some("cloak_antseed_market_search"))
    };

    let buy_node = if let Some(pb) = posture_block {
        blocked_node(pb, all_modes_step)
    } else if !health.tool_installed {
        blocked_node(
            "antseed_cli_missing",
            concat!(
                "Install @antseed/cli (Node.js 20+) from Work → Antseed → Use, ",
                "or use built-in Colony without installing Node.js."
            ),
        )
    } else if !matches!(health.buyer_state.as_str(), "on" | "outside") {
        action_node(
            "blocked",
            &["buyer_not_running"],
            Some("Start the Antseed buyer in Work → Antseed → Use (creates the local wallet on first start)."),
            Some("cloak_antseed_propose_action(action=buyer_start)"),
        )
    } else if health.available_model_ids.is_empty() {
        action_node(
            "waiting",
            &["no_buyer_models_discovered"],
            Some("Wait for Antseed buyer peer discovery or refresh models in Work → Antseed → Use."),
            Some("cloak_antseed_health"),
        )
    } else {
        action_node("ready", &[], None, Some("route_via_door_antseed"))
    };

    let colony_node = if let Some(pb) = posture_block {
        blocked_node(pb, all_modes_step)
    } else if !health.native_colony_ready {
        blocked_node(
            "colony_keychain_unavailable",
            "Unlock macOS Keychain and retry built-in Colony identity in Work → Antseed → Colony.",
        )
    } else if health.external_colony_running {
        blocked_node(
            "external_colony_app_collision",
            "Quit the standalone Antseed Colony app from the menu bar before starting Cloak's built-in worker.",
        )
    } else if matches!(health.colony_phase.as_str(), "sharing") {
        action_node("active", &[], None, Some("cloak_antseed_propose_action(action=colony_pause)"))
    } else if matches!(health.colony_phase.as_str(), "paused") {
        action_node("paused", &[], None, Some("cloak_antseed_propose_action(action=colony_resume)"))
    } else if health.local_model_count == 0 && health.downloaded_cloak_model_count > 0 {
        action_node(
            "action_needed",
            &["downloaded_model_not_started"],
            Some(
                "Start one of your already-downloaded Cloak local models (0 extra download) in Work → Antseed → Colony.",
            ),
            Some("cloak_antseed_propose_action(action=start_downloaded_model)"),
        )
    } else if health.local_model_count == 0 {
        blocked_node(
            "local_model_missing",
            concat!(
                "Download or start a local chat model (mlx-serve, llama-server, Ollama, ",
                "or LM Studio) in Cloak Models."
            ),
        )
    } else if health.host_high_thermal {
        blocked_node(
            "host_high_thermal",
            "Device thermal pressure is high; wait for cooling before starting Colony compute.",
        )
    } else if !health.colony_plan_ready {
        blocked_node(
            "colony_plan_incomplete",
            concat!(
                "Import a Colony Join (.command) file or enter pool wss:// address ",
                "and service in Work → Antseed → Colony."
            ),
        )
    } else if health.colony_free_limit_needed {
        blocked_node(
            "colony_free_limit_zero",
            "Raise Free requests/hr above 0 in Work → Antseed → Colony for this Free pool.",
        )
    } else {
        action_node("ready", &[], None, Some("cloak_antseed_propose_action(action=colony_start_paid)"))
    };

    let seller_node = if let Some(pb) = posture_block {
        blocked_node(pb, all_modes_step)
    } else if !health.tool_installed {
        blocked_node(
            "antseed_cli_missing",
            "Install @antseed/cli for direct P2P Serve, or use built-in Colony with zero CLI install.",
        )
    } else if matches!(health.seller_state.as_str(), "on" | "outside") {
        action_node("active", &[], None, None)
    } else if health.local_model_count == 0 {
        blocked_node(
            "local_model_missing",
            "Start a local model server, save a service in Work → Antseed → Serve, then start Seller.",
        )
    } else {
        action_node("ready", &[], None, Some("cloak_antseed_propose_action(action=seller_start)"))
    };

    let propose_node = if let Some(pb) = posture_block {
        blocked_node(
            pb,
            concat!(
                "Agents cannot change Cloak Security Profile or Offline Session; ",
                "ask the owner to adjust Settings."
            ),
        )
    } else {
        json!({
            "status": "ready", "blockedBy": [], "pendingProposalCount": pending_proposals,
            "ownerStep": Value::Null, "agentNextAction": "cloak_antseed_propose_action",
        })
    };

    json!({
        "browseMarket": market_node,
        "buyInference": buy_node,
        "serveColony": colony_node,
        "serveP2pSeller": seller_node,
        "proposeOwnerAction": propose_node,
    })
}

pub fn dispatch_antseed_mcp_tool(
    data_dir: &Path,
    name: &str,
    args: &Value,
    ctx: &DomainMcpCallContext,
) -> Result<Value, (u16, &'static str, String)> {
    let eff_profile = ctx.security_profile.unwrap_or(SecurityProfile::LocalOnly);
    let tor_running = ctx.tor_socks_port.is_some()
        || ctx.tor_socks_unix_path.as_deref().is_some_and(|s| !s.trim().is_empty());
    let egress = evaluate_egress_policy(
        eff_profile, ctx.offline_session_enforced, false, tor_running, EgressTransport::DirectPrivateCloudOnly,
    );
    let journal_path = data_dir.join("antseed").join("journal.json");
    let load_journal = || {
        OwnerOnlyJournal::<AntseedAgentJournal>::new(journal_path.clone())
            .load_read_only()
            .map_err(|e| (500u16, "antseed_journal_error", e.to_string()))
    };
    let opt_trimmed = |k: &str| args.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());

    match name {
        "cloak_antseed_health" => {
            let journal = load_journal()?;
            let health = load_effective_health(data_dir, &journal);
            let pending_proposals = journal.proposals.iter().filter(|p| p.status == "pending").count();
            let has_market_cache = data_dir.join("antseed").join("market-cache.json").is_file();
            let action_graph = build_antseed_action_graph(
                eff_profile, ctx.offline_session_enforced, tor_running,
                &health, has_market_cache, pending_proposals,
            );
            Ok(json!({
                "domain": "antseed", "plane": "planeA_operational_health",
                "postureSupport": "privateCloudOnly", "securityProfile": eff_profile.as_str(),
                "offlineSessionEnforced": ctx.offline_session_enforced, "egress": egress,
                "buyerLoopbackUrl": "http://127.0.0.1:8377/v1", "health": health,
                "pendingProposalCount": pending_proposals, "actionGraph": action_graph,
                "osCapabilities": {
                    "macos": os_capability(true),
                    "windows": os_capability(false),
                    "linux": os_capability(false),
                },
                "disclosures": {
                    "plaintextBoundary": concat!(
                        "Antseed P2P buyer requests are decrypted and read by the serving peer; ",
                        "Cloak Privacy Shield scrubs secrets and PII before prompts leave your device."
                    ),
                    "colonyAttestation": concat!(
                        "Native Colony workers use P-256 E2EE between buyer and worker so the pool ",
                        "routes ciphertext, while engineConfidential remains false (no GPU TEE attestation)."
                    ),
                    "financialIsolation": concat!(
                        "Owner wallet addresses, Base USDC balances, ETH gas, stakes, ",
                        "and earnings are excluded from agent health reads."
                    )
                }
            }))
        }
        "cloak_antseed_market_search" => {
            if ctx.offline_session_enforced || eff_profile == SecurityProfile::LocalOnly {
                return Err((
                    403, "network_gate_blocked",
                    concat!(
                        "Antseed market search is blocked while Local only or Offline Session is active. ",
                        "Ask the owner to change Security Profile in Cloak Settings."
                    ).into(),
                ));
            }
            if eff_profile == SecurityProfile::AnonCloud && !tor_running {
                return Err((
                    503, "tor_required",
                    "Antseed market search under Anon Cloud requires Tor to be running.".into(),
                ));
            }
            let query = opt_trimmed("query").unwrap_or("");
            if !query.is_empty() {
                guard_antseed_input(
                    query, ctx,
                    "Sensitive Antseed tokens or private keys are blocked from MCP search queries.",
                    "Query blocked by Cloak disclosure guard.",
                )?;
            }
            let max_results = args.get("maxResults").and_then(Value::as_u64).unwrap_or(20).clamp(1, 50) as usize;
            let free_only = args.get("freeOnly").and_then(Value::as_bool).unwrap_or(false);
            let spare_only = args.get("spareCapacityOnly").and_then(Value::as_bool).unwrap_or(false);
            let sort_by = opt_trimmed("sortBy").unwrap_or("cost");
            let cache_path = data_dir.join("antseed").join("market-cache.json");
            let cached = read_bounded_json::<Value>(&cache_path, DEFAULT_JOURNAL_MAX_BYTES)
                .map_err(|e| (500, "antseed_market_cache_error", e.to_string()))?;
            let q_lower = query.to_ascii_lowercase();
            let offer_job_cost = |item: &Value| -> f64 {
                let inp = item.get("inputUsdPerMillion").and_then(Value::as_f64);
                let out = item.get("outputUsdPerMillion").and_then(Value::as_f64);
                match (inp, out) {
                    (Some(i), Some(o)) if i.is_finite() && o.is_finite() && i >= 0.0 && o >= 0.0 => {
                        (100_000.0 * i + 10_000.0 * o) / 1_000_000.0
                    }
                    _ => f64::INFINITY,
                }
            };
            let (offers, updated_at, has_cache) = if let Some(val) = cached {
                let raw_offers = val.get("offers").or_else(|| val.get("services"))
                    .and_then(Value::as_array).cloned().unwrap_or_default();
                let mut filtered: Vec<Value> = raw_offers
                    .into_iter()
                    .filter(|item| !free_only || item.get("isFree").and_then(Value::as_bool) == Some(true))
                    .filter(|item| !spare_only || item.get("spareCapacity").and_then(Value::as_bool) == Some(true))
                    .filter(|item| q_lower.is_empty() || item.to_string().to_ascii_lowercase().contains(&q_lower))
                    .collect();
                filtered.sort_by(|a, b| match sort_by {
                    "reputation" => {
                        let ra = a.get("reputationScore").and_then(Value::as_f64).unwrap_or(-1.0);
                        let rb = b.get("reputationScore").and_then(Value::as_f64).unwrap_or(-1.0);
                        rb.total_cmp(&ra)
                    }
                    "recent" => {
                        let ta = a.get("lastSeenAtMs").and_then(Value::as_i64).unwrap_or(0);
                        let tb = b.get("lastSeenAtMs").and_then(Value::as_i64).unwrap_or(0);
                        tb.cmp(&ta)
                    }
                    _ => offer_job_cost(a).total_cmp(&offer_job_cost(b)),
                });
                filtered.truncate(max_results);
                for item in &mut filtered {
                    let est = offer_job_cost(item);
                    if est.is_finite() && let Some(obj) = item.as_object_mut() {
                        obj.insert("estimatedCodingJobUsd".into(), json!((est * 1_000_000.0).round() / 1_000_000.0));
                    }
                }
                let ts = val.get("updatedAt")
                    .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())));
                (filtered, ts, true)
            } else {
                (Vec::new(), None, false)
            };
            let transport = if eff_profile == SecurityProfile::AnonCloud || tor_running {
                "tor_socks5"
            } else {
                "direct_pooled_https"
            };
            Ok(json!({
                "domain": "antseed", "transport": transport, "cached": has_cache, "updatedAt": updated_at,
                "query": query, "offerCount": offers.len(), "offers": offers,
                "plaintextDisclosure": concat!(
                    "Serving peers on Antseed read prompt plaintext. ",
                    "Confirm permitted recipients before routing sensitive prompts."
                )
            }))
        }
        "cloak_antseed_job_status" => {
            let journal = load_journal()?;
            let (job_filter, grant_filter) = (opt_trimmed("jobId"), opt_trimmed("grantId"));
            let jobs: Vec<Value> = journal
                .jobs
                .iter()
                .filter(|j| job_filter.is_none_or(|id| j.job_id == id))
                .filter(|j| grant_filter.is_none_or(|id| j.grant_id == id))
                .map(|j| json!({
                    "grantId": j.grant_id, "jobId": j.job_id,
                    "authorizedAllowanceMicroUsd": j.authorized_allowance_micro_usd,
                    "reservedMicroUsd": j.reserved_micro_usd,
                    "observedSpentMicroUsd": j.observed_spent_micro_usd,
                    "ambiguousHeldMicroUsd": j.ambiguous_held_micro_usd,
                    "remainingAllowanceMicroUsd": j.remaining_allowance_micro_usd(),
                    "itemsCompleted": j.items_completed, "itemsRemaining": j.items_remaining,
                    "status": j.status, "updatedAt": j.updated_at,
                }))
                .collect();
            let pending_proposals: Vec<Value> = journal
                .proposals
                .iter()
                .filter(|p| matches!(p.status.as_str(), "pending" | "stale"))
                .map(|p| json!({
                    "id": p.id, "action": p.action, "title": p.title, "destination": p.destination,
                    "status": p.status, "policyEpoch": p.policy_epoch,
                    "expiresAt": p.expires_at, "stage": p.approval_binding_v3.stage,
                }))
                .collect();
            Ok(json!({
                "domain": "antseed", "plane": "planeB_delegated_task_allowances",
                "jobCount": jobs.len(), "jobs": jobs,
                "pendingProposalCount": pending_proposals.len(), "pendingProposals": pending_proposals,
            }))
        }
        "cloak_antseed_propose_action" => {
            let raw_action = opt_trimmed("action")
                .ok_or_else(|| (400, "invalid_params", "Field 'action' is required.".into()))?;
            if is_forbidden_posture_action(raw_action) {
                return Err((
                    403, "modify_security_posture_forbidden",
                    concat!(
                        "Agents cannot modify Cloak Security Profile, Offline Session, Tor, or Spend Policy. ",
                        "Ask the owner to change posture in Cloak Settings."
                    ).into(),
                ));
            }
            let norm_action = raw_action.to_ascii_lowercase().replace('-', "_");
            if !ALLOWED_PROPOSAL_ACTIONS.contains(&norm_action.as_str()) {
                return Err((
                    400, "unsupported_antseed_action",
                    format!("Unsupported Antseed proposal action '{raw_action}'."),
                ));
            }
            if ctx.offline_session_enforced || eff_profile != SecurityProfile::PrivateCloud {
                return Err((
                    403, "network_gate_blocked",
                    "Antseed proposals require All modes (PrivateCloud) with Offline Session off.".into(),
                ));
            }
            let (Some(destination), Some(summary)) = (opt_trimmed("destination"), opt_trimmed("summary")) else {
                return Err((400, "invalid_params", "Fields 'destination' and 'summary' must be non-empty.".into()));
            };
            let raw_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !raw_args.is_object() {
                return Err((400, "invalid_params", "Field 'arguments' must be a JSON object.".into()));
            }
            let serialized_check = format!("{destination}\n{summary}\n{raw_args}");
            guard_antseed_input(
                &serialized_check, ctx,
                "Sensitive Antseed secrets, private pool URLs, or private keys are blocked from proposals.",
                "Proposal blocked by Cloak disclosure guard.",
            )?;

            let max_cost_micro_usd = args.get("maxCostMicroUsd").and_then(Value::as_u64).unwrap_or(0);
            let now = Utc::now();
            let expires_at = now + Duration::minutes(PROPOSAL_TTL_MINUTES);
            let (policy_epoch, posture_hash) =
                current_epoch_and_hash(data_dir, eff_profile, ctx.offline_session_enforced, now);
            let canonical_payload = json!({
                "action": norm_action, "destination": destination,
                "arguments": raw_args, "maxCostMicroUsd": max_cost_micro_usd,
            });
            let args_sha256 = sha256_prefixed_jcs(&canonical_payload)
                .map_err(|e| (500, "jcs_error", e.to_string()))?;
            let approval_id = Uuid::new_v4();
            let stage = approval_stage_for_antseed_action(&norm_action);
            let binding = ApprovalBindingV3 {
                schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
                approval_id,
                operation_kind: "cloak_antseed_propose_action".into(),
                stage,
                destination: destination.to_string(),
                artifact_or_args_sha256: args_sha256.clone(),
                max_cost_micro_usd,
                currency: "USDC".into(),
                expires_at_rfc3339: expires_at.to_rfc3339(),
                policy_epoch,
                posture_hash: posture_hash.clone(),
                challenge_nonce: Uuid::new_v4().simple().to_string(),
                approving_principal_id: Uuid::nil(),
                approving_device_id: "pending-owner-approval".into(),
            };

            let proposed_by = ctx.caller_label.as_deref().map(str::trim)
                .filter(|s| !s.is_empty()).unwrap_or("Connected Agent").to_string();
            let proposal = AntseedAgentProposal {
                id: approval_id.to_string(),
                action: norm_action.clone(),
                title: format!("Antseed · {}", norm_action.replace('_', " ")),
                exact_effect: summary.to_string(),
                destination: destination.to_string(),
                args_sha256: args_sha256.clone(),
                proposed_by,
                status: "pending".into(),
                created_at: now.to_rfc3339(),
                expires_at: expires_at.to_rfc3339(),
                policy_epoch,
                posture_hash: posture_hash.clone(),
                cost_micro_usd: (max_cost_micro_usd > 0).then_some(max_cost_micro_usd),
                approval_binding_v3: binding.clone(),
            };

            let prop_to_store = proposal.clone();
            OwnerOnlyJournal::<AntseedAgentJournal>::new(journal_path)
                .read_or_reconcile(|journal| {
                    journal.schema_version = 1;
                    journal.proposals.insert(0, prop_to_store.clone());
                    if journal.proposals.len() > MAX_STORED_PROPOSALS {
                        journal.proposals.truncate(MAX_STORED_PROPOSALS);
                    }
                    true
                })
                .map_err(|e| (500, "antseed_journal_write_error", e.to_string()))?;

            Ok(json!({
                "status": "pendingOwnerApproval", "executed": false,
                "proposalId": proposal.id, "action": proposal.action,
                "destination": proposal.destination, "argsSha256": proposal.args_sha256,
                "policyEpoch": proposal.policy_epoch, "postureHash": proposal.posture_hash,
                "expiresAt": proposal.expires_at, "approvalBindingV3": binding,
                "note": concat!(
                    "Staged in Cloak Proposals Inbox. Requires explicit owner review and ",
                    "Touch ID / OS authorization before execution."
                )
            }))
        }
        _ => Err((
            404,
            "unknown_tool",
            format!("Unknown Antseed MCP tool '{name}'."),
        )),
    }
}

/// Projects pending Antseed agent proposals into Cloak's Unified Proposals Inbox.
pub fn collect_antseed_pending_proposals(
    data_dir: &Path,
    private_cloud_blocked: bool,
    policy_epoch: u64,
    now: DateTime<Utc>,
) -> Vec<PendingProposalItem> {
    let path = data_dir.join("antseed").join("journal.json");
    let Ok(Some(journal)) =
        read_bounded_json::<AntseedAgentJournal>(&path, DEFAULT_JOURNAL_MAX_BYTES)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for prop in journal
        .proposals
        .into_iter()
        .filter(|p| matches!(p.status.as_str(), "pending" | "stale"))
    {
        let expired = DateTime::parse_from_rfc3339(&prop.expires_at)
            .ok()
            .is_some_and(|exp| exp.with_timezone(&Utc) <= now);
        let epoch_drifted =
            policy_epoch > 0 && prop.policy_epoch > 0 && prop.policy_epoch != policy_epoch;
        let (status, stale_reason) = if expired {
            (
                PendingProposalStatus::Stale,
                Some("Proposal expired — ask the agent to stage a fresh Antseed proposal.".into()),
            )
        } else if private_cloud_blocked {
            (
                PendingProposalStatus::Stale,
                Some("Antseed requires All modes (PrivateCloud) with Offline Session off.".into()),
            )
        } else if prop.status == "stale" || epoch_drifted {
            (
                PendingProposalStatus::Stale,
                Some(
                    "Security posture changed after rehearsal — re-propose before approving."
                        .into(),
                ),
            )
        } else {
            (PendingProposalStatus::Pending, None)
        };
        out.push(PendingProposalItem {
            id: prop.id.clone(),
            domain_id: "antseed".into(),
            domain_title: "Antseed".into(),
            sphere: "localWork".into(),
            tab_id: "antseed".into(),
            target_id: Some(prop.id),
            title: if prop.title.trim().is_empty() {
                format!("Antseed · {}", prop.action)
            } else {
                prop.title
            },
            exact_effect: if prop.exact_effect.trim().is_empty() {
                format!(
                    "Execute Antseed '{}' against {}.",
                    prop.action, prop.destination
                )
            } else {
                prop.exact_effect
            },
            proposed_by: if prop.proposed_by.trim().is_empty() {
                "Connected Agent".into()
            } else {
                prop.proposed_by
            },
            status,
            created_at: prop.created_at,
            cost_micro_usd: prop.cost_micro_usd,
            stale_reason,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_platform::collect_pending_proposals;

    fn ctx(profile: SecurityProfile, offline: bool, tor: bool) -> DomainMcpCallContext {
        DomainMcpCallContext {
            caller_label: Some("Claude Code".into()),
            is_remote: false,
            security_profile: Some(profile),
            offline_session_enforced: offline,
            require_tor: None,
            tor_socks_port: tor.then_some(9050),
            tor_socks_unix_path: None,
            private_terms: Vec::new(),
            private_corpus: Vec::new(),
        }
    }

    #[test]
    fn health_omits_financial_fields_and_blocks_posture_mutations() {
        let dir = tempfile::tempdir().unwrap();
        let res = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_health",
            &json!({}),
            &ctx(SecurityProfile::LocalOnly, false, false),
        )
        .unwrap();
        let text = res.to_string().to_ascii_lowercase();
        assert!(!text.contains("walletaddress"));
        assert!(!text.contains("usdcbalance"));
        assert!(!text.contains("ethgas"));

        for forbidden in [
            "set_security_profile",
            "toggle_offline",
            "disable_tor",
            "modify_security_posture",
        ] {
            let err = dispatch_antseed_mcp_tool(
                dir.path(),
                "cloak_antseed_propose_action",
                &json!({
                    "action": forbidden,
                    "destination": "cloak://settings",
                    "summary": "Switch profile"
                }),
                &ctx(SecurityProfile::PrivateCloud, false, false),
            )
            .unwrap_err();
            assert_eq!(err.0, 403);
            assert_eq!(err.1, "modify_security_posture_forbidden");
        }
    }

    #[test]
    fn propose_action_stages_v3_binding_and_surfaces_in_unified_inbox() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_propose_action",
            &json!({
                "action": "colony_link_payout",
                "destination": "wss://pool.example.com/colony",
                "summary": "Sign payout wallet link for verified Colony pool",
                "maxCostMicroUsd": 0,
                "arguments": { "poolSeller": "0x1111111111111111111111111111111111111111" }
            }),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(staged["status"], "pendingOwnerApproval");
        assert_eq!(staged["executed"], false);
        assert_eq!(staged["approvalBindingV3"]["schemaVersion"], 3);
        assert_eq!(staged["approvalBindingV3"]["stage"], "claimOrFund");

        let inbox = collect_pending_proposals(dir.path(), SecurityProfile::PrivateCloud, false, 1);
        assert!(
            inbox
                .items
                .iter()
                .any(|i| i.domain_id == "antseed" && i.status == PendingProposalStatus::Pending)
        );

        let blocked_inbox =
            collect_pending_proposals(dir.path(), SecurityProfile::LocalOnly, false, 1);
        let item = blocked_inbox
            .items
            .iter()
            .find(|i| i.domain_id == "antseed")
            .unwrap();
        assert_eq!(item.status, PendingProposalStatus::Stale);
    }

    #[test]
    fn blocks_secrets_and_offline_market_search() {
        let dir = tempfile::tempdir().unwrap();
        let err = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_market_search",
            &json!({ "query": "qwen" }),
            &ctx(SecurityProfile::LocalOnly, false, false),
        )
        .unwrap_err();
        assert_eq!(err.1, "network_gate_blocked");

        let secret_err = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_propose_action",
            &json!({
                "action": "colony_start_paid",
                "destination": "https://198-51-100-42.sslip.io/secret-token/",
                "summary": "Join private pool"
            }),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap_err();
        assert_eq!(secret_err.1, "disclosure_guard_blocked");
    }

    #[test]
    fn runtime_health_overlay_drives_action_graph_without_financial_leaks() {
        let dir = tempfile::tempdir().unwrap();
        let antseed_dir = dir.path().join("antseed");
        std::fs::create_dir_all(&antseed_dir).unwrap();
        std::fs::write(
            antseed_dir.join("runtime-health.json"),
            serde_json::to_vec(&json!({
                "toolInstalled": false,
                "nativeColonyReady": true,
                "buyerState": "off",
                "sellerState": "off",
                "colonyPhase": "idle",
                "availableModelIds": [],
                "localModelCount": 0,
                "colonyPlanReady": false,
                "externalColonyRunning": true,
                "colonyFreeLimitNeeded": false,
                "servingYieldState": "inactive",
                "activeDeviceReservation": false
            }))
            .unwrap(),
        )
        .unwrap();

        let res = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_health",
            &json!({}),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(res["actionGraph"]["buyInference"]["status"], "blocked");
        assert_eq!(
            res["actionGraph"]["buyInference"]["blockedBy"][0],
            "antseed_cli_missing"
        );
        assert_eq!(res["actionGraph"]["serveColony"]["status"], "blocked");
        assert_eq!(
            res["actionGraph"]["serveColony"]["blockedBy"][0],
            "external_colony_app_collision"
        );
        assert_eq!(
            res["actionGraph"]["browseMarket"]["status"],
            "needs_refresh"
        );

        // Now mark CLI + buyer + models + market cache ready and verify actionGraph flips to ready.
        std::fs::write(
            antseed_dir.join("runtime-health.json"),
            serde_json::to_vec(&json!({
                "toolInstalled": true,
                "toolVersion": "0.1.278",
                "nativeColonyReady": true,
                "buyerState": "on",
                "sellerState": "off",
                "colonyPhase": "sharing",
                "availableModelIds": ["qwen3.5-9b"],
                "localModelCount": 1,
                "colonyPlanReady": true,
                "externalColonyRunning": false,
                "colonyFreeLimitNeeded": false,
                "servingYieldState": "inactive",
                "activeDeviceReservation": false
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            antseed_dir.join("market-cache.json"),
            serde_json::to_vec(&json!({ "updatedAt": 1_800_000_000_000u64, "offers": [{ "service": "qwen3.5-9b" }] })).unwrap(),
        )
        .unwrap();

        let ready = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_health",
            &json!({}),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(ready["actionGraph"]["browseMarket"]["status"], "ready");
        assert_eq!(ready["actionGraph"]["buyInference"]["status"], "ready");
        assert_eq!(ready["actionGraph"]["serveColony"]["status"], "active");
        let lower = ready.to_string().to_ascii_lowercase();
        assert!(!lower.contains("walletaddress"));
        assert!(!lower.contains("usdcbalance"));
        assert_eq!(ready["osCapabilities"]["macos"]["nativeColony"], true);
        assert_eq!(ready["osCapabilities"]["windows"]["nativeColony"], false);
        assert_eq!(ready["osCapabilities"]["linux"]["nativeColony"], false);
    }

    #[test]
    fn action_graph_guides_downloaded_model_reuse_and_market_search_sorts() {
        let dir = tempfile::tempdir().unwrap();
        let antseed_dir = dir.path().join("antseed");
        std::fs::create_dir_all(&antseed_dir).unwrap();
        std::fs::write(
            antseed_dir.join("runtime-health.json"),
            serde_json::to_vec(&json!({
                "nativeColonyReady": true,
                "localModelCount": 0,
                "downloadedCloakModelCount": 2,
                "colonyPlanReady": true
            }))
            .unwrap(),
        )
        .unwrap();
        let health = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_health",
            &json!({}),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(health["actionGraph"]["serveColony"]["status"], "action_needed");
        assert_eq!(
            health["actionGraph"]["serveColony"]["blockedBy"][0],
            "downloaded_model_not_started"
        );

        std::fs::write(
            antseed_dir.join("market-cache.json"),
            serde_json::to_vec(&json!({
                "updatedAt": 1_800_000_000_000u64,
                "offers": [
                    { "service": "exp", "inputUsdPerMillion": 5.0, "outputUsdPerMillion": 15.0, "isFree": false, "spareCapacity": true, "reputationScore": 95.0 },
                    { "service": "cheap", "inputUsdPerMillion": 0.0, "outputUsdPerMillion": 0.0, "isFree": true, "spareCapacity": true, "reputationScore": 60.0 },
                    { "service": "full", "inputUsdPerMillion": 0.1, "outputUsdPerMillion": 0.2, "isFree": false, "spareCapacity": false, "reputationScore": 99.0 }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let by_cost = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_market_search",
            &json!({ "spareCapacityOnly": true, "sortBy": "cost" }),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(by_cost["offerCount"], 2);
        assert_eq!(by_cost["offers"][0]["service"], "cheap");
        assert_eq!(by_cost["offers"][0]["estimatedCodingJobUsd"], 0.0);

        let by_rep = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_market_search",
            &json!({ "spareCapacityOnly": true, "sortBy": "reputation" }),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(by_rep["offers"][0]["service"], "exp");

        let staged = dispatch_antseed_mcp_tool(
            dir.path(),
            "cloak_antseed_propose_action",
            &json!({
                "action": "private_funds_reconcile",
                "destination": "cloak://private-funds",
                "summary": "Derive fresh staging address for Antseed earnings"
            }),
            &ctx(SecurityProfile::PrivateCloud, false, false),
        )
        .unwrap();
        assert_eq!(staged["approvalBindingV3"]["stage"], "claimOrFund");
    }
}
