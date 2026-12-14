//! Shared 6-tool `cloak_pearl_*` MCP tool definitions and dispatcher used by both
//! Rust `cloak-door/src/context_api.rs` and macOS `LocalContextAPI.swift` (via FFI).

use std::path::Path;

use chrono::Utc;
use serde_json::{Value, json};

use crate::privacy_shield::PrivacyShield;
use crate::security_profile::SecurityProfile;

use super::{
    PEARL_DASHBOARD_URL, PearlError, PearlSpendCapDecision, canonicalize_and_gate_tool_call,
    check_pearl_spend_cap, enforce_pearl_profile, load_pearl_state, pearl_active_spend_summary,
    resolve_model_strict, validate_json_against_schema,
};

pub const PEARL_MCP_READ_TOOLS: &[&str] = &[
    "cloak_pearl_status",
    "cloak_pearl_list_models",
    "cloak_pearl_validate_json",
    "cloak_pearl_check_tool_call",
    "cloak_pearl_audit_receipts",
];

pub const PEARL_MCP_TOOLS: &[&str] = &[
    "cloak_pearl_status",
    "cloak_pearl_list_models",
    "cloak_pearl_validate_json",
    "cloak_pearl_check_tool_call",
    "cloak_pearl_propose_run",
    "cloak_pearl_audit_receipts",
];

pub struct PearlMcpDispatchContext<'a> {
    pub data_dir: &'a Path,
    pub security_profile: SecurityProfile,
    pub has_api_key: bool,
    pub is_remote_lease: bool,
    pub offline_session_enforced: bool,
}

fn tool_def(name: &str, desc: &str, required: &[&str], props: Value) -> Value {
    json!({
        "name": name,
        "description": desc,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        }
    })
}

pub fn pearl_mcp_tool_definitions() -> Vec<Value> {
    vec![
        tool_def("cloak_pearl_status", "Inspect Pearl Inference Platform connection posture, residency endpoint, Store prompts declaration, spend caps, and SecurityProfile allowance.", &[], json!({})),
        tool_def("cloak_pearl_list_models", "List dynamic Pearl models from the cached live GET /models catalog with optional search and capability filter.", &[], json!({
            "query": {"type": "string", "description": "Optional case-insensitive substring filter on model ID."},
            "capability": {"type": "string", "description": "Optional capability filter: chat, completions, vision, tools, reasoning, structuredJson."}
        })),
        tool_def("cloak_pearl_validate_json", "Locally validate a JSON payload against a bounded JSON Schema (returns 'validated by Cloak').", &["candidate", "schema"], json!({
            "candidate": {"description": "JSON value (or JSON-encoded string) to validate."},
            "schema": {"type": "object", "description": "JSON Schema object (max depth 32, bounded regex patterns)."}
        })),
        tool_def("cloak_pearl_check_tool_call", "Canonicalize, schema-check, secret-scan, and risk-gate a proposed Pearl tool call before execution.", &["name", "arguments"], json!({
            "name": {"type": "string"},
            "arguments": {"type": "string", "description": "JSON-encoded tool call arguments."},
            "schema": {"type": "object", "description": "Optional JSON Schema for tool arguments."}
        })),
        tool_def("cloak_pearl_propose_run", "Validate a proposed Pearl inference run against live catalog, residency, SecurityProfile, Privacy Shield, and spend caps without executing or spending.", &["model", "prompt"], json!({
            "model": {"type": "string"},
            "prompt": {"type": "string"},
            "estimated_micro_usd": {"type": "integer"}
        })),
        tool_def("cloak_pearl_audit_receipts", "Return recent redacted Pearl usage receipts and today's estimated spend.", &[], json!({
            "limit": {"type": "integer", "description": "Max receipts to return (1..100, default 20)."}
        })),
    ]
}

pub fn dispatch_pearl_mcp_tool(
    ctx: &PearlMcpDispatchContext<'_>,
    name: &str,
    args: &Value,
) -> Result<Value, PearlError> {
    if ctx.offline_session_enforced && (ctx.is_remote_lease || name == "cloak_pearl_propose_run") {
        return Err(PearlError::NetworkGateBlocked(
            "Strict Offline Session blocks Pearl cloud runs and remote MCP access.".into(),
        ));
    }
    let state = load_pearl_state(ctx.data_dir);
    let profile = &state.profile;
    let effective_profile = if ctx.offline_session_enforced {
        SecurityProfile::LocalOnly
    } else {
        ctx.security_profile
    };
    match name {
        "cloak_pearl_status" => Ok(json!({
            "provider": "pearl",
            "offlineSessionEnforced": ctx.offline_session_enforced,
            "allowedBySecurityProfile": !ctx.offline_session_enforced && enforce_pearl_profile(effective_profile).is_ok(),
            "securityProfile": effective_profile.as_str(),
            "hasApiKey": ctx.has_api_key,
            "residency": profile.residency,
            "residencyLabel": profile.residency.label(),
            "resolvedBaseUrl": profile.resolved_base_url().ok(),
            "storePrompts": profile.store_prompts,
            "storePromptsNotice": profile.store_prompts.honesty_label(),
            "dashboardUrl": PEARL_DASHBOARD_URL,
            "viaTor": profile.via_tor,
            "selectedModelId": profile.selected_model_id,
            "cachedModelCount": state.cached_catalog.as_ref().map_or(0, |c| c.models.len()),
            "spentTodayMicroUsd": pearl_active_spend_summary(ctx.data_dir, Utc::now()).settled_today_micro_usd,
            "inFlightReservedMicroUsd": pearl_active_spend_summary(ctx.data_dir, Utc::now()).in_flight_reserved_micro_usd,
            "dailySpendCapMicroUsd": profile.daily_spend_cap_micro_usd,
            "perRequestCapMicroUsd": profile.per_request_cap_micro_usd,
            "maxConcurrency": profile.effective_concurrency(),
            "quarantinedCorruptPath": state.quarantined_corrupt_path,
        })),
        "cloak_pearl_list_models" => {
            let q = args.get("query").and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
            let cap = args.get("capability").and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase());
            let Some(snap) = state.cached_catalog else {
                return Ok(json!({ "models": [], "cached": false, "message": "No cached Pearl catalog yet. Connect and refresh GET /models first." }));
            };
            let filtered: Vec<_> = snap.models.iter().filter(|m| {
                (q.is_empty() || m.id.to_ascii_lowercase().contains(&q))
                    && cap.as_deref().is_none_or(|c| m.capabilities.iter().any(|mc| format!("{mc:?}").to_ascii_lowercase() == c))
            }).cloned().collect();
            Ok(json!({
                "cached": true,
                "residency": snap.residency,
                "endpointOrigin": snap.endpoint_origin,
                "fetchedAt": snap.fetched_at,
                "count": filtered.len(),
                "models": filtered,
            }))
        }
        "cloak_pearl_validate_json" => {
            let schema = args.get("schema").ok_or_else(|| PearlError::BadRequest("Missing 'schema' object.".into()))?;
            let cand_val = match args.get("candidate").ok_or_else(|| PearlError::BadRequest("Missing 'candidate'.".into()))? {
                Value::String(s) => serde_json::from_str::<Value>(s).map_err(|e| PearlError::SchemaInvalid(format!("Invalid JSON string: {e}")))?,
                other => other.clone(),
            };
            serde_json::to_value(validate_json_against_schema(&cand_val, schema)).map_err(|e| PearlError::Storage(e.to_string()))
        }
        "cloak_pearl_check_tool_call" => {
            let tool_name = args.get("name").and_then(Value::as_str).ok_or_else(|| PearlError::BadRequest("Missing 'name' string.".into()))?;
            let tool_args = args.get("arguments").and_then(Value::as_str).unwrap_or("{}");
            serde_json::to_value(canonicalize_and_gate_tool_call(tool_name, tool_args, args.get("schema")))
                .map_err(|e| PearlError::Storage(e.to_string()))
        }
        "cloak_pearl_propose_run" => {
            enforce_pearl_profile(ctx.security_profile)?;
            if !ctx.has_api_key {
                return Err(PearlError::NotConfigured);
            }
            let base = profile.resolved_base_url()?;
            let model = args.get("model").and_then(Value::as_str).unwrap_or("").trim();
            let prompt = args.get("prompt").and_then(Value::as_str).unwrap_or("");
            let secrets = PrivacyShield::detect_secrets(prompt);
            if !secrets.is_empty() {
                let kinds: Vec<String> = secrets.into_iter().map(|s| s.kind).collect();
                return Err(PearlError::BadRequest(format!("Privacy Shield blocked detected secret(s): {}.", kinds.join(", "))));
            }
            let snap = state.cached_catalog.as_ref().ok_or_else(|| PearlError::ModelNotFound(model.into()))?;
            let rec = resolve_model_strict(snap, model)?;
            let est = args.get("estimated_micro_usd").and_then(Value::as_u64).unwrap_or(50_000);
            let spend = pearl_active_spend_summary(ctx.data_dir, Utc::now());
            let cap_decision = check_pearl_spend_cap(profile, spend.effective_today_micro_usd, est);
            if let PearlSpendCapDecision::Blocked { reason } = cap_decision {
                return Err(PearlError::SpendCapExceeded(reason));
            }
            Ok(json!({
                "status": "pendingHumanApproval",
                "requiresOwnerAuth": ctx.is_remote_lease || est >= 500_000,
                "model": rec.id,
                "residency": profile.residency,
                "endpoint": format!("{base}/chat/completions"),
                "storePromptsNotice": profile.store_prompts.honesty_label(),
                "estimatedMicroUsd": est,
                "capDecision": cap_decision,
            }))
        }
        "cloak_pearl_audit_receipts" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 100) as usize;
            let spend = pearl_active_spend_summary(ctx.data_dir, Utc::now());
            let items: Vec<_> = state.recent_receipts.into_iter().take(limit).collect();
            Ok(json!({
                "spentTodayMicroUsd": spend.settled_today_micro_usd,
                "inFlightReservedMicroUsd": spend.in_flight_reserved_micro_usd,
                "effectiveTodayMicroUsd": spend.effective_today_micro_usd,
                "dailySpendCapMicroUsd": profile.daily_spend_cap_micro_usd,
                "count": items.len(),
                "receipts": items,
            }))
        }
        _ => Err(PearlError::BadRequest(format!("Unknown Pearl MCP tool '{name}'."))),
    }
}
