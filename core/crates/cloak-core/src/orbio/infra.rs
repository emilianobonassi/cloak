//! Client for Orbio Managed Agent Infrastructure (`GET /api/v1/infra/tools`,
//! `POST /api/v1/infra/tools/<name>` — E2B sandboxes, Vercel, Fly.io, Supabase, AgentMail).
//!
//! Enforces:
//! - `SecurityProfile::PrivateCloud` + `infra` OAuth scope
//! - Pre-dispatch persistence in `OperationJournal` with saved idempotency key
//! - Explicit user consent for funded mutations (`expiry_deletion_accepted`, `non_abortable_accepted`)
//! - On lost/ambiguous response after dispatch: marks `OperationState::OutcomeUnknown` +
//!   `CostStatus::CostPending` with `"Answer unavailable. Charge status pending."` (never auto-replays).

use std::{collections::BTreeMap, sync::Mutex};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    AMBIGUOUS_CHARGE_NOTICE, ORBIO_API_V1_BASE, ORBIO_SCOPE_INFRA, OrbioError,
    OrbioInfraCallRequest, OrbioInfraCallResult, OrbioInfraToolSpec, OrbioSpendSink,
    ReservationDropGuard, broker::{OrbioNetworkBroker, WorkerHttpRequest},
    extract_upstream_error, format_micro_usd_credit, oauth::OrbioOAuthManager,
    parse_json_items, parse_object_args_and_max_cost, settle_tool_cost, validate_tool_name,
    worker_get_bytes,
};
use crate::{
    provider_registry::ProviderId,
    security_profile::SecurityProfile,
    spend_guard::{SpendDecision, SpendFundingKind, SpendLedger, SpendPolicy, SpendQuote},
    state::sha256,
    task_grant::{CostStatus, OperationJournal, OperationState},
};

fn is_readonly_infra_tool(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "infra.status"
            | "infra.pricing"
            | "mail.pricing"
            | "resource.list"
            | "resource.get"
            | "resource.spending"
            | "resources.list"
            | "workspace.quote"
            | "workspace.file.read"
            | "workspace.file.stat"
            | "workspace.command.output"
            | "workspace.preview"
            | "operation.list"
            | "operation.get"
            | "funding.list"
            | "funding.get"
            | "mail.message.get"
            | "mail.inbox.list"
    ) || lower.ends_with(".list")
        || lower.ends_with(".get")
        || lower.ends_with(".status")
        || lower.ends_with(".quote")
        || lower.ends_with(".pricing")
        || lower.ends_with(".read")
        || lower.ends_with(".stat")
        || lower.ends_with(".spending")
}

fn item_requires_funded_mutation(name: &str, item: &Value) -> bool {
    let schema = item
        .get("inputSchema")
        .or_else(|| item.get("input_schema"))
        .or_else(|| item.get("parameters"));
    if let Some(req_arr) = schema.and_then(|s| s.get("required")).and_then(Value::as_array) {
        let reqs_idem_or_cost = req_arr
            .iter()
            .filter_map(Value::as_str)
            .any(|k| k == "idempotency_key" || k == "max_cost");
        if reqs_idem_or_cost {
            return true;
        }
    }
    if let Some(perm) = item.get("permission").and_then(Value::as_str)
        && perm.ends_with(".read")
    {
        return false;
    }
    !is_readonly_infra_tool(name)
}

pub fn parse_infra_tools(body: &[u8]) -> Result<Vec<OrbioInfraToolSpec>, OrbioError> {
    let items = parse_json_items(body, "infra_tools_parse", "tools", "data")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(name) = item.get("name").or_else(|| item.get("id")).and_then(Value::as_str) else {
            continue;
        };
        let mutates = item_requires_funded_mutation(name, &item);
        out.push(OrbioInfraToolSpec {
            name: name.to_string(),
            description: item.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
            mutates_remote_state: mutates,
            requires_expiry_consent: mutates,
            input_schema: item
                .get("inputSchema")
                .or_else(|| item.get("input_schema"))
                .or_else(|| item.get("parameters"))
                .cloned(),
        });
    }
    Ok(out)
}

pub async fn list_infra_tools(
    profile: SecurityProfile,
    oauth: &OrbioOAuthManager,
    broker: &OrbioNetworkBroker,
    api_v1_base: Option<&str>,
    via_tor: bool,
) -> Result<Vec<OrbioInfraToolSpec>, OrbioError> {
    let bytes = worker_get_bytes(
        profile, "Orbio Infrastructure", oauth, broker, api_v1_base, "/infra/tools", true, "infra_list_failed", via_tor,
    ).await?;
    parse_infra_tools(&bytes)
}

#[allow(clippy::too_many_arguments)]
pub async fn call_infra_tool(
    profile: SecurityProfile,
    oauth: &OrbioOAuthManager,
    broker: &OrbioNetworkBroker,
    api_v1_base: Option<&str>,
    req: &OrbioInfraCallRequest,
    journal: &Mutex<OperationJournal>,
    spend_policy: &SpendPolicy,
    spend_ledger: &mut SpendLedger,
) -> Result<OrbioInfraCallResult, OrbioError> {
    let sink = std::sync::Mutex::new(std::mem::replace(spend_ledger, SpendLedger::in_memory()));
    let res = call_infra_tool_with_sink(
        profile,
        oauth,
        broker,
        api_v1_base,
        req,
        journal,
        spend_policy,
        &sink,
        None,
    )
    .await;
    *spend_ledger = sink.into_inner().unwrap_or_else(|e| e.into_inner());
    res
}

#[allow(clippy::too_many_arguments)]
pub async fn call_infra_tool_with_sink(
    profile: SecurityProfile,
    oauth: &OrbioOAuthManager,
    broker: &OrbioNetworkBroker,
    api_v1_base: Option<&str>,
    req: &OrbioInfraCallRequest,
    journal: &Mutex<OperationJournal>,
    spend_policy: &SpendPolicy,
    spend_sink: &dyn OrbioSpendSink,
    cached_mutates_override: Option<bool>,
) -> Result<OrbioInfraCallResult, OrbioError> {
    if profile != SecurityProfile::PrivateCloud {
        return Err(OrbioError::ProfileBlocked(profile.refusal_message("Orbio Infrastructure")));
    }
    let tool_name = validate_tool_name(&req.tool_name, "Orbio infra tool")?;
    if !oauth.has_scope(ORBIO_SCOPE_INFRA) {
        return Err(OrbioError::ScopeRequired(ORBIO_SCOPE_INFRA.into()));
    }

    let mutates = cached_mutates_override.unwrap_or_else(|| !is_readonly_infra_tool(tool_name));
    if mutates && (!req.expiry_deletion_accepted || !req.non_abortable_accepted) {
        return Err(OrbioError::ConsentRequired(format!(
            "Orbio infra mutation '{tool_name}' requires explicit acknowledgment that local cancellation does not stop remote resources and that funded workspaces may be deleted upon expiry."
        )));
    }

    let (mut body_val, body_max_micro_usd) =
        parse_object_args_and_max_cost(&req.arguments, req.max_cost_micro_usd, "Orbio infra")?;
    let req_idem = req.idempotency_key.clone().filter(|s| !s.trim().is_empty());
    let body_idem = if let Some(v) = body_val.get("idempotency_key") {
        let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(OrbioError::BrokerBlocked("arguments.idempotency_key must be a non-empty string.".into()));
        };
        if let Some(ref rk) = req_idem && rk != s {
            return Err(OrbioError::BrokerBlocked("Conflicting idempotency_key between request and arguments.".into()));
        }
        Some(s.to_string())
    } else {
        None
    };

    let now = Utc::now();
    let idempotency_key = req_idem
        .or(body_idem)
        .unwrap_or_else(|| format!("orbio-infra-{}", Uuid::new_v4()));
    let max_micro_usd = match (req.max_cost_micro_usd, body_max_micro_usd) {
        (Some(r), Some(b)) => r.max(b),
        (Some(r), None) => r,
        (None, Some(b)) => b,
        (None, None) => 250_000,
    };

    // Unconditionally stamp the single canonical `idempotency_key` and SpendLedger-authorized `max_cost`.
    if mutates && let Some(obj) = body_val.as_object_mut() {
        obj.insert("idempotency_key".into(), Value::String(idempotency_key.clone()));
        obj.insert("max_cost".into(), Value::String(format_micro_usd_credit(max_micro_usd)));
    }
    let payload = serde_json::to_vec(&body_val).map_err(|e| OrbioError::BrokerBlocked(e.to_string()))?;
    let args_sha = hex::encode(sha256(&payload));

    let reservation_id = if mutates {
        let quote = SpendQuote {
            idempotency_key: idempotency_key.clone(),
            app_id: None,
            service: format!("orbio.infra.{tool_name}"),
            provider: "orbio_gateway".into(),
            recipient: None,
            network: None,
            expected_chain_id: None,
            asset: "Orbio USD".into(),
            max_micro_usd,
            leaves_this_device: format!("Funded Orbio managed infrastructure operation '{tool_name}'."),
            funding_kind: SpendFundingKind::AccountCredit,
        };
        match spend_sink.authorize(&quote, spend_policy, now) {
            SpendDecision::Approved { reservation_id } => Some(reservation_id),
            SpendDecision::IdempotentReplay { .. } => {
                return Err(OrbioError::BudgetRejected(
                    "Orbio infra operation with this idempotency key already settled.".into(),
                ));
            }
            SpendDecision::Rejected(rej) => return Err(OrbioError::BudgetRejected(rej.to_string())),
        }
    } else {
        None
    };

    // Persist pre-dispatch operation record BEFORE hitting network (lock never held across .await).
    let op_rec = match journal
        .lock()
        .map_err(|_| OrbioError::WorkerUnavailable("journal lock poisoned".into()))
        .and_then(|mut j| {
            j.begin(None, ProviderId::OrbioGateway, reservation_id, args_sha, now)
                .map_err(|e| OrbioError::BrokerBlocked(format!("operation journal persist failed: {e}")))
        }) {
        Ok(r) => r,
        Err(e) => {
            if let Some(rid) = reservation_id {
                spend_sink.release(rid, true);
            }
            return Err(e);
        }
    };

    let mut drop_guard = ReservationDropGuard {
        journal: Some((journal, op_rec.operation_id)),
        spend_sink,
        reservation_id,
        dispatched: false,
        armed: true,
    };

    let token = oauth.access_token(profile, req.via_tor, now).await?;

    // Mark Accepted before dispatching funded mutation so crash/disconnect leaves OutcomeUnknown.
    if let Ok(mut j) = journal.lock() {
        let _ = j.transition(op_rec.operation_id, OperationState::Accepted, Some(CostStatus::CostPending), Utc::now());
    }
    drop_guard.dispatched = true;

    let base = api_v1_base.unwrap_or(ORBIO_API_V1_BASE).trim_end_matches('/');
    let mut headers = BTreeMap::new();
    headers.insert("content-type".into(), "application/json".into());
    headers.insert("idempotency-key".into(), idempotency_key.clone());

    let http_req = WorkerHttpRequest {
        method: "POST".into(),
        url: format!("{base}/infra/tools/{tool_name}"),
        headers,
        body_base64: Some(BASE64.encode(&payload)),
    };

    let resp = match broker
        .execute_worker_request(profile, &http_req, Some(token.as_str()), req.via_tor)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            drop_guard.armed = false;
            if let Ok(mut j) = journal.lock() {
                let _ = j.transition(op_rec.operation_id, OperationState::OutcomeUnknown, Some(CostStatus::CostPending), Utc::now());
            }
            if let Some(rid) = reservation_id { spend_sink.mark_ambiguous(rid, None); }
            return Err(OrbioError::ChargeStatusPending {
                notice: AMBIGUOUS_CHARGE_NOTICE.into(),
                detail: format!("Orbio infra '{tool_name}' response lost ({e}). Reconcile via `operation.get` before retrying."),
                operation_id: op_rec.operation_id,
            });
        }
    };

    let bytes = BASE64.decode(&resp.body_base64).unwrap_or_default();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    drop_guard.armed = false;

    if !(200..300).contains(&resp.status) {
        let (st, cost) = if resp.status < 500 {
            (OperationState::Cancelled, None)
        } else {
            (OperationState::OutcomeUnknown, Some(CostStatus::CostPending))
        };
        if let Ok(mut j) = journal.lock() { let _ = j.transition(op_rec.operation_id, st, cost, Utc::now()); }
        if let Some(rid) = reservation_id {
            if resp.status < 500 { spend_sink.release(rid, true); } else { spend_sink.mark_ambiguous(rid, None); }
        }
        return Err(extract_upstream_error(resp.status, &parsed, "infra_error", "Orbio infra request failed"));
    }

    let cost_status = reservation_id
        .map(|rid| settle_tool_cost(spend_sink, rid, &parsed, req.max_cost_micro_usd))
        .unwrap_or(CostStatus::Settled);

    if let Ok(mut j) = journal.lock() {
        let _ = j.transition(op_rec.operation_id, OperationState::Completed, Some(cost_status), Utc::now());
    }

    Ok(OrbioInfraCallResult {
        operation_id: op_rec.operation_id,
        tool_name: tool_name.to_string(),
        idempotency_key,
        result: parsed.get("result").cloned().unwrap_or(parsed),
        cost_status,
        charge_notice: mutates.then(|| "Funded remote resource active; inspect `resource.list` / `funding.list` to monitor or clean up.".into()),
        recorded_at: Utc::now(),
    })
}
