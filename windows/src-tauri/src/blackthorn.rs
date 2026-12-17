//! Tauri v2 IPC bridge for Arcium Blackthorn (`Cloud AI -> Blackthorn`) on Windows and Linux.
//!
//! Enforces main-window origin checks, fresh live SecurityProfile / OfflineSession posture,
//! Tor SOCKS (including Linux Unix-socket Tor), bounded remote attestation verification,
//! and durable spend accounting separate from clearable receipt history.

use std::sync::Arc;

use chrono::Utc;
use cloak_core::{
    BlackthornMcpDispatchContext, DoorRoute, blackthorn_active_spend_summary,
    clear_blackthorn_receipts_preserving_spend, detect_blackthorn_cli,
    evaluate_blackthorn_readiness, fetch_and_verify_blackthorn_attestation,
    known_blackthorn_models, load_blackthorn_state, mutate_blackthorn_state,
    probe_blackthorn_bridge, run_blackthorn_cli_verify, validate_blackthorn_port,
};
use serde_json::{Value, json};
use tauri::{AppHandle, State, WebviewWindow};

use crate::{AppError, CloakRuntime, lock_state};

fn is_tor_running(rt: &CloakRuntime) -> bool {
    rt.tor_manager.socks_addr().is_some() || rt.tor_manager.status().unix_socks_path.is_some()
}

fn tor_socks_proxy_url(rt: &CloakRuntime) -> Option<String> {
    rt.tor_manager
        .socks_addr()
        .map(|addr| format!("socks5h://{addr}"))
        .or_else(|| rt.tor_manager.status().unix_socks_path)
}

fn has_blackthorn_key(rt: &CloakRuntime) -> bool {
    lock_state(&rt.credentials)
        .ok()
        .and_then(|c| {
            c.provider_api_key("blackthorn")
                .map(|s| !s.trim().is_empty())
        })
        .unwrap_or(false)
}

#[tauri::command]
pub async fn blackthorn_action(
    app: AppHandle,
    window: WebviewWindow,
    runtime: State<'_, Arc<CloakRuntime>>,
    action: String,
    params: Option<Value>,
) -> Result<Value, AppError> {
    if window.label() != "main" {
        return Err(AppError::SecurityProfileBlocked(
            "Blackthorn controls are restricted to the main Cloak window.".into(),
        ));
    }
    let p = params.unwrap_or_else(|| json!({}));
    let cfg = runtime.door_state.config();
    let profile = cfg.effective_security_profile();
    let offline = cfg.offline_session_enforced;
    let tor_running = is_tor_running(&runtime);
    let has_key = has_blackthorn_key(&runtime);

    match action.as_str() {
        "status" => {
            let state = load_blackthorn_state(&runtime.data_dir);
            let now = Utc::now();
            let spend = blackthorn_active_spend_summary(&state, now);
            let ctx = BlackthornMcpDispatchContext {
                data_dir: &runtime.data_dir,
                security_profile: profile,
                has_api_key: has_key,
                is_remote_lease: false,
                offline_session_enforced: offline,
                tor_running,
            };
            let readiness = evaluate_blackthorn_readiness(&ctx, &state, now);
            Ok(json!({
                "state": state,
                "spend": spend,
                "cli": detect_blackthorn_cli(),
                "knownModels": known_blackthorn_models(),
                "readiness": readiness,
                "hasApiKey": has_key,
                "doorPort": runtime.door_port(),
            }))
        }
        "save_config" => {
            let port_opt = p
                .get("bridgePort")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok());
            let model_opt = p
                .get("selectedModelId")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let via_tor_opt = p.get("viaTorAttestation").and_then(Value::as_bool);
            let req_att_opt = p.get("requireVerifiedAttestation").and_then(Value::as_bool);
            let daily_cap_opt = p.get("dailySpendCapMicroUsd").and_then(Value::as_u64);
            let per_req_cap_opt = p.get("perRequestCapMicroUsd").and_then(Value::as_u64);

            let next = mutate_blackthorn_state(&runtime.data_dir, |st| {
                if let Some(port) = port_opt {
                    st.config.bridge_port = validate_blackthorn_port(port)?;
                }
                if let Some(ref mid) = model_opt {
                    st.config.selected_model_id = mid.clone();
                }
                if let Some(vt) = via_tor_opt {
                    st.config.via_tor_attestation = vt;
                }
                if let Some(ra) = req_att_opt {
                    st.config.require_verified_attestation = ra;
                }
                if let Some(dc) = daily_cap_opt {
                    st.config.daily_spend_cap_micro_usd = dc;
                }
                if let Some(pr) = per_req_cap_opt {
                    st.config.per_request_cap_micro_usd = pr;
                }
                Ok(())
            })
            .map_err(|e| AppError::Runtime(e.to_string()))?;

            let _ = crate::update_cfg_and_emit(&app, &runtime, |c| {
                c.blackthorn_port = next.config.bridge_port;
                c.blackthorn_tor = next.config.via_tor_attestation;
                c.blackthorn_require_attestation = next.config.require_verified_attestation;
                c.chat_models
                    .insert(DoorRoute::Blackthorn, next.config.selected_model_id.clone());
            })?;
            runtime
                .door_state
                .invalidate_models_cache(Some(DoorRoute::Blackthorn));
            Ok(json!({ "state": next }))
        }
        "verify_live" => {
            let cur = load_blackthorn_state(&runtime.data_dir);
            let via_tor = p
                .get("viaTor")
                .and_then(Value::as_bool)
                .unwrap_or(cur.config.via_tor_attestation);
            let include_cli = p
                .get("includeCliVerify")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let proxy = tor_socks_proxy_url(&runtime);
            let mut bundle = fetch_and_verify_blackthorn_attestation(
                profile,
                offline,
                via_tor,
                proxy.as_deref(),
            )
            .await
            .map_err(|e| AppError::Runtime(e.to_string()))?;
            let live_cfg = runtime.door_state.config();
            let live_profile = live_cfg.effective_security_profile();
            let live_offline = live_cfg.offline_session_enforced;
            if live_profile != cloak_core::SecurityProfile::PrivateCloud || live_offline {
                return Err(AppError::SecurityProfileBlocked(
                    "Blackthorn attestation check cancelled after posture changed.".into(),
                ));
            }
            // Never invoke external `blackthorn` CLI when Tor routing is enabled.
            if include_cli && !via_tor {
                let cli_res = tokio::task::spawn_blocking(move || {
                    run_blackthorn_cli_verify(live_profile, live_offline)
                })
                .await
                .ok()
                .and_then(Result::ok);
                if let Some(checks) = cli_res {
                    bundle.cli_checks = checks;
                }
            }
            let saved = bundle.clone();
            let _ = mutate_blackthorn_state(&runtime.data_dir, |st| {
                st.last_attestation = Some(saved);
                Ok(())
            });
            Ok(json!({ "attestation": bundle }))
        }
        "probe_bridge" => {
            let cur = load_blackthorn_state(&runtime.data_dir);
            let port = p
                .get("bridgePort")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok())
                .unwrap_or(cur.config.bridge_port);
            let probe = probe_blackthorn_bridge(profile, offline, port)
                .await
                .map_err(|e| AppError::Runtime(e.to_string()))?;
            let models_copy = probe.models.clone();
            let checked_copy = probe.checked_at.clone();
            let _ = mutate_blackthorn_state(&runtime.data_dir, |st| {
                st.last_bridge_models = models_copy;
                st.last_bridge_checked_at = Some(checked_copy);
                Ok(())
            });
            Ok(json!({ "probe": probe }))
        }
        "clear_receipts" => {
            let next = clear_blackthorn_receipts_preserving_spend(&runtime.data_dir)
                .map_err(|e| AppError::Runtime(e.to_string()))?;
            Ok(json!({ "state": next }))
        }
        other => Err(AppError::Runtime(format!(
            "Unsupported Blackthorn action: {other}"
        ))),
    }
}
