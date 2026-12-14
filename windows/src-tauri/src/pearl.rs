//! Tauri v2 IPC bridge for Pearl Inference Platform (`Work → Pearl` & `Cloud → Pearl`)
//! on Windows and Linux. Delegates all policy, residency SSRF, catalog, schema, tool-gate,
//! spend-cap, and redacted-receipt logic to `cloak_core::pearl` and `cloak_door`.

use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use cloak_core::{
    AgentAutoWirer, DoorRoute, NormalizedTokenUsage, PEARL_DASHBOARD_URL, PEARL_MAX_RECEIPTS,
    PearlConnectionProfile, PearlPersistedState, PearlReceiptInput, PearlResidency,
    PearlSpendCapDecision, PearlUsageReceipt, canonicalize_and_gate_tool_call,
    check_pearl_spend_cap, enforce_pearl_profile, key_fingerprint_prefix, load_pearl_state,
    parse_models_response, save_pearl_state, validate_custom_base_url,
    validate_json_against_schema,
};
use cloak_door::CloudRouteSettings;
use serde_json::{Value, json};
use tauri::{AppHandle, State, WebviewWindow};

use crate::{AppError, CloakRuntime, lock_state};

const PEARL_CODING_AGENTS: &[(&str, &str)] = &[
    ("opencode", "OpenCode"),
    ("aider", "Aider"),
    ("continue", "Continue"),
    ("cline", "Cline"),
];

fn wired_pearl_agents(rt: &CloakRuntime) -> Vec<String> {
    let base = format!("http://127.0.0.1:{}", rt.door_port());
    let openai = format!("{base}/v1");
    PEARL_CODING_AGENTS
        .iter()
        .filter(|(id, _)| AgentAutoWirer::is_wired(id, &base, &openai, &rt.home_dir))
        .map(|(id, _)| (*id).to_string())
        .collect()
}

fn https_host_of(raw: &str) -> String {
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority
        .split(':')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(raw)
        .to_string()
}

fn spent_today_micro_usd(receipts: &[PearlUsageReceipt]) -> u64 {
    let today = Utc::now().date_naive();
    receipts
        .iter()
        .filter(|r| r.timestamp.date_naive() == today)
        .filter_map(|r| r.estimated_micro_usd)
        .fold(0u64, u64::saturating_add)
}

fn is_tor_running(rt: &CloakRuntime) -> bool {
    rt.tor_manager.socks_addr().is_some() || rt.tor_manager.status().unix_socks_path.is_some()
}

pub(crate) fn is_pearl_pre_charge_code(code: &str) -> bool {
    matches!(
        code,
        "pearl_not_configured"
            | "pearl_unauthorized"
            | "pearl_credit_exhausted"
            | "pearl_residency_mismatch"
            | "pearl_profile_blocked"
            | "pearl_model_not_found"
            | "pearl_bad_request"
            | "pearl_spend_cap_exceeded"
            | "pearl_tor_required"
            | "pearl_redirect_refused"
            | "pearl_schema_invalid"
            | "pearl_unsupported_control"
            | "network_gate_blocked"
    )
}

fn estimate_turn_micro_usd(
    state: &PearlPersistedState,
    model_id: &str,
    prompt_tokens: u64,
    completion_tokens: u64,
) -> Option<u64> {
    let model = state
        .cached_catalog
        .as_ref()?
        .models
        .iter()
        .find(|m| m.id == model_id)?;
    let (in_rate, out_rate) = (model.input_usd_per_mtok?, model.output_usd_per_mtok?);
    if !in_rate.is_finite() || !out_rate.is_finite() || in_rate < 0.0 || out_rate < 0.0 {
        return None;
    }
    // USD per 1M tokens numerically equals micro-USD per single token (1e6 / 1e6 cancels).
    let micro_usd = (prompt_tokens as f64) * in_rate + (completion_tokens as f64) * out_rate;
    if !micro_usd.is_finite() || micro_usd < 0.0 {
        return None;
    }
    let micro = micro_usd.round();
    if micro >= (u64::MAX as f64) {
        Some(u64::MAX)
    } else {
        let total = micro as u64;
        (total > 0).then_some(total)
    }
}

pub(crate) fn precheck_pearl_chat_turn(
    data_dir: &std::path::Path,
    model_id: &str,
    body_bytes: usize,
) -> Result<(), String> {
    let state = load_pearl_state(data_dir);
    let est_prompt = ((body_bytes / 4).max(1)) as u64;
    let estimated = estimate_turn_micro_usd(&state, model_id, est_prompt, 1_024).unwrap_or(50_000);
    let spent_today = spent_today_micro_usd(&state.recent_receipts);
    match check_pearl_spend_cap(&state.profile, spent_today, estimated) {
        PearlSpendCapDecision::Blocked { reason } => Err(reason),
        PearlSpendCapDecision::Allowed { .. } | PearlSpendCapDecision::NearCap { .. } => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn record_pearl_chat_receipt(
    data_dir: &std::path::Path,
    model_id: &str,
    served_host: Option<&str>,
    upstream_request_id: Option<&str>,
    usage: Option<&NormalizedTokenUsage>,
    status: &str,
    partial_stream: bool,
    client_stopped: bool,
    raw_summary: &str,
) {
    let mut state = load_pearl_state(data_dir);
    let fallback_host = state
        .profile
        .resolved_base_url()
        .map(|u| https_host_of(&u))
        .unwrap_or_else(|_| "inference.pearlresearch.ai".into());
    let endpoint_host = served_host
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_host.as_str());
    let estimated_micro_usd = usage.and_then(|u| {
        estimate_turn_micro_usd(
            &state,
            model_id,
            u.prompt_tokens.unwrap_or(0),
            u.completion_tokens.unwrap_or(0),
        )
    });
    let receipt = PearlUsageReceipt::new_redacted(
        &state.profile,
        PearlReceiptInput {
            endpoint_host,
            model_id,
            upstream_request_id,
            usage,
            estimated_micro_usd,
            status,
            partial_stream,
            client_stopped,
            raw_summary,
        },
    );
    state.recent_receipts.insert(0, receipt);
    state.recent_receipts.truncate(PEARL_MAX_RECEIPTS);
    let _ = save_pearl_state(data_dir, &state);
}

pub(crate) fn sync_pearl_tor_setting(
    data_dir: &std::path::Path,
    via_tor: bool,
) -> Result<(), AppError> {
    let mut state = load_pearl_state(data_dir);
    if state.profile.via_tor != via_tor {
        state.profile.via_tor = via_tor;
        save_pearl_state(data_dir, &state).map_err(|e| AppError::Storage(e.to_string()))?;
    }
    Ok(())
}

fn pearl_snapshot_json(rt: &CloakRuntime) -> Result<Value, AppError> {
    let cfg = rt.door_state.config();
    let mut state = load_pearl_state(&rt.data_dir);
    state.profile.via_tor = cfg.pearl_tor || state.profile.via_tor;
    let has_api_key = lock_state(&rt.credentials)?
        .provider_api_key("pearl")
        .is_some();
    let allowed =
        !cfg.offline_session_enforced && enforce_pearl_profile(cfg.security_profile()).is_ok();
    let tor_running = is_tor_running(rt);
    let spent_today = spent_today_micro_usd(&state.recent_receipts);
    Ok(json!({
        "state": state,
        "hasApiKey": has_api_key,
        "allowedBySecurityProfile": allowed,
        "securityProfile": cfg.security_profile().as_str(),
        "offlineSessionEnforced": cfg.offline_session_enforced,
        "torRunning": tor_running,
        "doorAddress": format!("http://127.0.0.1:{}/v1", rt.door_port()),
        "dashboardUrl": PEARL_DASHBOARD_URL,
        "spentTodayMicroUsd": spent_today,
        "wiredAgents": wired_pearl_agents(rt),
    }))
}

#[tauri::command]
pub async fn pearl_action(
    action: String,
    params: Option<Value>,
    window: WebviewWindow,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    if window.label() != "main" {
        return Err(AppError::SecurityProfileBlocked(
            "Open Pearl in the main Cloak window.".into(),
        ));
    }
    let rt = Arc::clone(&runtime);
    let p = params.unwrap_or_else(|| json!({}));
    match action.as_str() {
        "load_state" => pearl_snapshot_json(&rt),
        "save_profile" => {
            let mut profile: PearlConnectionProfile =
                serde_json::from_value(p.get("profile").cloned().unwrap_or_else(|| json!({})))
                    .map_err(|e| AppError::InvalidInput(format!("Invalid Pearl profile: {e}")))?;
            if profile.residency == PearlResidency::EnterpriseCustom {
                let raw = profile.custom_base_url.as_deref().unwrap_or("");
                let normalized = validate_custom_base_url(raw)
                    .map_err(|e| AppError::InvalidInput(e.to_string()))?;
                profile.custom_base_url = Some(normalized);
            }
            profile.max_concurrency = profile.effective_concurrency();
            let mut state = load_pearl_state(&rt.data_dir);
            if state.profile.residency != profile.residency
                || state.profile.custom_base_url != profile.custom_base_url
            {
                state.cached_catalog = None;
            }
            state.profile = profile.clone();
            save_pearl_state(&rt.data_dir, &state).map_err(|e| AppError::Runtime(e.to_string()))?;

            let _ = crate::update_cfg_and_emit(&app, &rt, |cfg| {
                cfg.pearl_residency = profile.residency;
                cfg.pearl_custom_base_url = profile.custom_base_url.clone();
                cfg.pearl_store_prompts = profile.store_prompts;
                cfg.pearl_tor = profile.via_tor;
                if let Some(ref mid) = profile.selected_model_id
                    && !mid.trim().is_empty()
                {
                    cfg.chat_models
                        .insert(DoorRoute::Pearl, mid.trim().to_string());
                }
            })?;
            rt.door_state
                .invalidate_models_cache(Some(DoorRoute::Pearl));
            pearl_snapshot_json(&rt)
        }
        "refresh_models" => {
            let cfg = rt.door_state.config();
            if cfg.offline_session_enforced {
                return Err(AppError::SecurityProfileBlocked(
                    "Strict Offline Session is active — Pearl cloud requests are paused.".into(),
                ));
            }
            enforce_pearl_profile(cfg.security_profile())
                .map_err(|e| AppError::SecurityProfileBlocked(e.to_string()))?;
            let mut state = load_pearl_state(&rt.data_dir);
            let resolved_url = state
                .profile
                .resolved_base_url()
                .map_err(|e| AppError::InvalidInput(e.to_string()))?;
            let api_key = lock_state(&rt.credentials)?
                .provider_api_key("pearl")
                .map(str::to_string)
                .ok_or_else(|| {
                    AppError::InvalidInput("Save a Pearl API key before refreshing models.".into())
                })?;
            let via_tor = crate::platform_io::resolve_via_tor(
                state.profile.via_tor || cfg.pearl_tor,
                &p,
                "Pearl Tor routing is enabled; refusing to downgrade to Direct HTTPS.",
            )?;
            if via_tor && !is_tor_running(&rt) {
                return Err(AppError::Runtime(
                    "Pearl is configured to route through Tor, and Tor is stopped. Start Tor or turn off Tor routing.".into(),
                ));
            }
            let started = Instant::now();
            let tr =
                crate::compat_transport(&rt, via_tor, cloak_door::fresh_64_hex_identity()).await?;
            let mut route_settings = CloudRouteSettings::from_config(&cfg);
            route_settings.pearl_residency = state.profile.residency;
            route_settings.pearl_custom_base_url = state.profile.custom_base_url.clone();
            route_settings.pearl_tor = via_tor;
            let raw = cloak_door::compat_list_models(
                DoorRoute::Pearl,
                &route_settings,
                Some(&api_key),
                tr,
            )
            .await
            .map_err(|e| AppError::Runtime(e.message))?;
            let origin = https_host_of(&resolved_url);
            let snap = parse_models_response(
                &raw,
                state.profile.residency,
                origin,
                key_fingerprint_prefix(&api_key),
                Utc::now(),
            )
            .map_err(|e| AppError::Runtime(e.to_string()))?;
            let latency_ms = started.elapsed().as_millis().max(1) as u64;
            state.cached_catalog = Some(snap);
            save_pearl_state(&rt.data_dir, &state).map_err(|e| AppError::Runtime(e.to_string()))?;
            let mut out = pearl_snapshot_json(&rt)?;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("latencyMs".into(), json!(latency_ms));
            }
            Ok(out)
        }
        "validate_json" => {
            let schema = p
                .get("schema")
                .ok_or_else(|| AppError::InvalidInput("Schema JSON object is required.".into()))?;
            let candidate = match p.get("candidate") {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s).map_err(|e| {
                    AppError::InvalidInput(format!("Candidate is not valid JSON: {e}"))
                })?,
                Some(v) => v.clone(),
                None => return Err(AppError::InvalidInput("Candidate JSON is required.".into())),
            };
            let res = validate_json_against_schema(&candidate, schema);
            serde_json::to_value(res).map_err(|e| AppError::Runtime(e.to_string()))
        }
        "gate_tool_call" => {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("");
            let args = p.get("arguments").and_then(Value::as_str).unwrap_or("{}");
            let gate = canonicalize_and_gate_tool_call(name, args, p.get("schema"));
            serde_json::to_value(gate).map_err(|e| AppError::Runtime(e.to_string()))
        }
        "approve_tool_call" => {
            let tool_name = p
                .get("toolName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::InvalidInput("Missing toolName.".into()))?;
            let risk_label = p
                .get("riskLabel")
                .and_then(Value::as_str)
                .unwrap_or("mutating");
            let prompt = format!("Approve Pearl tool call '{tool_name}' ({risk_label})");
            match crate::funds::confirm_owner_for(&app, &prompt).await {
                Ok(true) => Ok(json!({ "approved": true })),
                Ok(false) => Err(AppError::Vault(
                    "Owner authentication was cancelled — tool call was not approved.".into(),
                )),
                Err(err) => Err(err),
            }
        }
        "clear_receipts" => {
            let mut state = load_pearl_state(&rt.data_dir);
            let removed = state.recent_receipts.len();
            state.recent_receipts.clear();
            save_pearl_state(&rt.data_dir, &state).map_err(|e| AppError::Runtime(e.to_string()))?;
            let mut out = pearl_snapshot_json(&rt)?;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("removedCount".into(), json!(removed));
            }
            Ok(out)
        }
        "wire_agent" => {
            let tool_id = p
                .get("toolId")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing toolId.".into()))?
                .to_string();
            if !PEARL_CODING_AGENTS.iter().any(|(id, _)| *id == tool_id) {
                return Err(AppError::InvalidInput(format!(
                    "Unsupported Pearl coding agent '{tool_id}'."
                )));
            }
            let r = Arc::clone(&rt);
            let tid = tool_id.clone();
            let outcome =
                tokio::task::spawn_blocking(move || r.wire_coding_tool_internal(&tid)).await??;
            if let Some(app_id) = rt
                .tool_app_links
                .lock()
                .ok()
                .and_then(|m| m.get(&tool_id).copied())
            {
                let _ = rt.update_app_policy(app_id, |pol| {
                    pol.route = Some(DoorRoute::Pearl);
                    pol.local_only = false;
                });
            }
            let mut out = pearl_snapshot_json(&rt)?;
            if let Some(obj) = out.as_object_mut() {
                obj.insert(
                    "wireOutcome".into(),
                    serde_json::to_value(outcome).unwrap_or(Value::Null),
                );
            }
            Ok(out)
        }
        "unwire_agent" => {
            let tool_id = p
                .get("toolId")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing toolId.".into()))?
                .to_string();
            if !PEARL_CODING_AGENTS.iter().any(|(id, _)| *id == tool_id) {
                return Err(AppError::InvalidInput(format!(
                    "Unsupported Pearl coding agent '{tool_id}'."
                )));
            }
            let r = Arc::clone(&rt);
            let _ = tokio::task::spawn_blocking(move || r.unwire_coding_tool_internal(&tool_id))
                .await??;
            pearl_snapshot_json(&rt)
        }
        other => Err(AppError::InvalidInput(format!(
            "Unknown Pearl action '{other}'."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cloak_core::SecurityProfile;

    #[test]
    fn pearl_snapshot_reports_honest_posture_and_validates_custom_urls() {
        let dir = tempfile::tempdir().unwrap();
        let rt = CloakRuntime::open_in_dir(dir.path().join("data"), dir.path().join("home"));
        let snap = pearl_snapshot_json(&rt).unwrap();
        assert_eq!(snap["hasApiKey"], false);
        assert_eq!(snap["dashboardUrl"], PEARL_DASHBOARD_URL);
        assert_eq!(snap["state"]["profile"]["residency"], "global");
        assert!(validate_custom_base_url("http://127.0.0.1:8080/v1").is_err());
        assert!(validate_custom_base_url("https://eu-proxy.pearl.example.com/v1").is_ok());

        let mut st = PearlPersistedState::default();
        st.profile.residency = PearlResidency::EnterpriseEu;
        save_pearl_state(&rt.data_dir, &st).unwrap();
        let snap2 = pearl_snapshot_json(&rt).unwrap();
        assert_eq!(snap2["state"]["profile"]["residency"], "enterpriseEu");
        assert!(enforce_pearl_profile(SecurityProfile::LocalOnly).is_err());
        assert_eq!(
            https_host_of("https://inference-eu.pearlresearch.ai:8443/v1"),
            "inference-eu.pearlresearch.ai"
        );
        assert!(matches!(
            crate::platform_io::resolve_via_tor(true, &json!({ "viaTor": false }), "refused"),
            Err(AppError::SecurityProfileBlocked(_))
        ));
        sync_pearl_tor_setting(&rt.data_dir, true).unwrap();
        assert!(load_pearl_state(&rt.data_dir).profile.via_tor);
        sync_pearl_tor_setting(&rt.data_dir, false).unwrap();
        assert!(!load_pearl_state(&rt.data_dir).profile.via_tor);
        assert!(!is_tor_running(&rt));
        assert!(is_pearl_pre_charge_code("pearl_credit_exhausted"));
        assert!(is_pearl_pre_charge_code("pearl_spend_cap_exceeded"));
        assert!(!is_pearl_pre_charge_code("pearl_upstream_error"));

        let mut capped = load_pearl_state(&rt.data_dir);
        capped.profile.per_request_cap_micro_usd = 10_000;
        save_pearl_state(&rt.data_dir, &capped).unwrap();
        assert!(precheck_pearl_chat_turn(&rt.data_dir, "demo-model", 256).is_err());

        capped.profile.per_request_cap_micro_usd = 2_000_000;
        capped.profile.daily_spend_cap_micro_usd = 25_000_000;
        save_pearl_state(&rt.data_dir, &capped).unwrap();
        assert!(precheck_pearl_chat_turn(&rt.data_dir, "demo-model", 256).is_ok());

        record_pearl_chat_receipt(
            &rt.data_dir,
            "demo-model",
            Some("inference-eu.pearlresearch.ai"),
            Some("req_123"),
            Some(&NormalizedTokenUsage {
                prompt_tokens: Some(120),
                completion_tokens: Some(80),
                ..Default::default()
            }),
            "completed",
            false,
            false,
            "Completed with leaked sk-prl-infapi-secret1234567890",
        );
        let after = load_pearl_state(&rt.data_dir);
        assert_eq!(after.recent_receipts.len(), 1);
        assert!(
            !after.recent_receipts[0]
                .redacted_summary
                .contains("sk-prl-infapi-")
        );
    }
}
