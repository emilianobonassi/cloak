//! Client for Orbio's 23 Hosted Tools (`GET /api/v1/tools`, `POST /api/v1/tools/<name>`).
//!
//! Enforces:
//! - `SecurityProfile::PrivateCloud` only
//! - `tools` OAuth scope (plus `social` scope + explicit `publish_confirmed: true` for publishing tools)
//! - `SpendLedger` budget admission before paid invocation
//! - Strictly outside the confidential enclave envelope (plain inputs are sent to the target tool).

use chrono::Utc;
use serde_json::Value;
use uuid::Uuid;

use super::{
    ORBIO_SCOPE_SOCIAL, ORBIO_SCOPE_TOOLS, OrbioError, OrbioSpendSink, OrbioToolCallRequest,
    OrbioToolCallResult, OrbioToolSpec, ReservationDropGuard, authorize_orbio_spend,
    broker::OrbioNetworkBroker, extract_upstream_error, format_micro_usd_credit,
    oauth::OrbioOAuthManager, parse_credit_to_micro_usd, parse_json_items,
    parse_object_args_and_max_cost, post_orbio_tool_json, settle_tool_cost, validate_tool_name,
    worker_get_bytes,
};
use crate::{
    security_profile::SecurityProfile,
    spend_guard::{SpendLedger, SpendPolicy},
};

fn is_publish_tool(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "social.post"
        || lower == "social.post.delete"
        || lower.starts_with("social.reply")
        || lower.starts_with("social.dm")
        || lower.contains("publish")
        || lower.contains(".delete")
}

/// Tools that require the `social` OAuth scope per Orbio's docs (`social.post`,
/// `social.post.status`, `social.post.delete`, and `social.accounts`).
fn requires_social_oauth_scope(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "social.post" | "social.post.status" | "social.post.delete" | "social.accounts"
    ) || is_publish_tool(name)
}

pub fn parse_tools_list(body: &[u8]) -> Result<Vec<OrbioToolSpec>, OrbioError> {
    let items = parse_json_items(body, "tools_parse", "data", "tools")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(name) = item.get("name").or_else(|| item.get("id")).and_then(Value::as_str) else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let category = item
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or_else(|| name.split('.').next().unwrap_or("general"))
            .to_string();
        let requires_publish_consent = is_publish_tool(name);
        let requires_social_scope = requires_social_oauth_scope(name);
        let estimated_cost_micro_usd = item
            .get("price")
            .and_then(|p| {
                let unit = p.get("credit_per_unit").and_then(parse_credit_to_micro_usd);
                let start = p.get("credit_to_start").and_then(parse_credit_to_micro_usd);
                match (start, unit) {
                    (Some(s), Some(u)) => Some(s.saturating_add(u)),
                    (Some(s), None) => Some(s),
                    (None, Some(u)) => Some(u),
                    (None, None) => parse_credit_to_micro_usd(p),
                }
            })
            .or_else(|| item.get("price_usd").and_then(parse_credit_to_micro_usd))
            .or_else(|| item.get("cost_usd").and_then(parse_credit_to_micro_usd));
        out.push(OrbioToolSpec {
            name: name.to_string(),
            description,
            category,
            requires_social_scope,
            requires_publish_consent,
            estimated_cost_micro_usd,
            input_schema: item.get("input_schema").or_else(|| item.get("parameters")).cloned(),
        });
    }
    Ok(out)
}

pub async fn list_tools(
    profile: SecurityProfile,
    oauth: &OrbioOAuthManager,
    broker: &OrbioNetworkBroker,
    api_v1_base: Option<&str>,
    via_tor: bool,
) -> Result<Vec<OrbioToolSpec>, OrbioError> {
    let bytes = worker_get_bytes(
        profile, "Orbio Tools", oauth, broker, api_v1_base, "/tools", false, "tools_list_failed", via_tor,
    ).await?;
    parse_tools_list(&bytes)
}

#[allow(clippy::too_many_arguments)]
pub async fn call_tool(
    profile: SecurityProfile,
    oauth: &OrbioOAuthManager,
    broker: &OrbioNetworkBroker,
    api_v1_base: Option<&str>,
    req: &OrbioToolCallRequest,
    spend_policy: &SpendPolicy,
    spend_ledger: &mut SpendLedger,
) -> Result<OrbioToolCallResult, OrbioError> {
    let sink = std::sync::Mutex::new(std::mem::replace(spend_ledger, SpendLedger::in_memory()));
    let res = call_tool_with_sink(profile, oauth, broker, api_v1_base, req, spend_policy, &sink).await;
    *spend_ledger = sink.into_inner().unwrap_or_else(|e| e.into_inner());
    res
}

#[allow(clippy::too_many_arguments)]
pub async fn call_tool_with_sink(
    profile: SecurityProfile,
    oauth: &OrbioOAuthManager,
    broker: &OrbioNetworkBroker,
    api_v1_base: Option<&str>,
    req: &OrbioToolCallRequest,
    spend_policy: &SpendPolicy,
    spend_sink: &dyn OrbioSpendSink,
) -> Result<OrbioToolCallResult, OrbioError> {
    if profile != SecurityProfile::PrivateCloud {
        return Err(OrbioError::ProfileBlocked(profile.refusal_message("Orbio Tools")));
    }
    let tool_name = validate_tool_name(&req.tool_name, "Orbio tool")?;
    let requires_publish = is_publish_tool(tool_name);
    let required_scope = if requires_social_oauth_scope(tool_name) {
        ORBIO_SCOPE_SOCIAL
    } else {
        ORBIO_SCOPE_TOOLS
    };
    if !oauth.has_scope(required_scope) {
        return Err(OrbioError::ScopeRequired(required_scope.into()));
    }
    if requires_publish && !req.publish_confirmed {
        return Err(OrbioError::ConsentRequired(format!(
            "Tool '{tool_name}' publishes or mutates public social content. Explicit user approval is required."
        )));
    }

    let (mut body_val, body_max_micro_usd) =
        parse_object_args_and_max_cost(&req.arguments, req.max_cost_micro_usd, "Orbio tool")?;

    let now = Utc::now();
    let operation_id = Uuid::new_v4();
    let idem = req
        .idempotency_key
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("orbio-tool-{operation_id}"));
    let max_micro_usd = match (req.max_cost_micro_usd, body_max_micro_usd) {
        (Some(r), Some(b)) => r.max(b),
        (Some(r), None) => r,
        (None, Some(b)) => b,
        (None, None) => 50_000,
    };

    let reservation_id = authorize_orbio_spend(
        spend_sink,
        spend_policy,
        &idem,
        format!("orbio.tool.{tool_name}"),
        max_micro_usd,
        format!("Plaintext tool arguments sent to Orbio tool '{tool_name}' (outside enclave)."),
        "Duplicate tool idempotency key already settled.",
        now,
    )?;

    let mut res_guard = ReservationDropGuard {
        journal: None,
        spend_sink,
        reservation_id: Some(reservation_id),
        dispatched: false,
        armed: true,
    };

    let token = oauth.access_token(profile, req.via_tor, now).await?;

    // Unconditionally stamp the SpendLedger-authorized ceiling so body `max_cost` can never exceed it.
    if let Some(obj) = body_val.as_object_mut() {
        obj.insert("max_cost".into(), Value::String(format_micro_usd_credit(max_micro_usd)));
    }
    let payload = serde_json::to_vec(&body_val).map_err(|e| OrbioError::BrokerBlocked(e.to_string()))?;

    res_guard.dispatched = true;
    let (status, parsed) = match post_orbio_tool_json(
        profile, broker, api_v1_base, &format!("/tools/{tool_name}"), &payload, &idem, token.as_str(), req.via_tor,
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            res_guard.armed = false;
            spend_sink.mark_ambiguous(reservation_id, None);
            return Err(e);
        }
    };
    res_guard.armed = false;
    if !(200..300).contains(&status) {
        if status < 500 {
            spend_sink.release(reservation_id, true);
        } else {
            spend_sink.mark_ambiguous(reservation_id, None);
        }
        return Err(extract_upstream_error(status, &parsed, "tool_error", "Orbio tool call failed"));
    }

    let cost_status = settle_tool_cost(spend_sink, reservation_id, &parsed, req.max_cost_micro_usd);
    Ok(OrbioToolCallResult {
        operation_id,
        tool_name: tool_name.to_string(),
        result: parsed.get("result").cloned().unwrap_or(parsed),
        cost_status,
        recorded_at: Utc::now(),
    })
}
