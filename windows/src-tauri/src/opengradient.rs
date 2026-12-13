//! Tauri v2 IPC commands for dual-track OpenGradient (`opengradient_private` OHTTP & `opengradient_verified` `$OPG` x402).

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use cloak_core::{
    SecurityProfile, WalletKind, WalletSigningKey,
    opengradient::{OpenGradientError, OpenGradientSettlementMode, service::OpenGradientService},
};
use cloak_door::providers::shared_opengradient_service;
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::{AppError, CloakRuntime, funds, lock_state, sync_tray_and_emit};

fn map_og_err(e: OpenGradientError) -> AppError {
    match e {
        OpenGradientError::ProfileBlocked(msg) => AppError::SecurityProfileBlocked(msg),
        OpenGradientError::UnsupportedRequest(msg) | OpenGradientError::DisallowedUrl(msg) => AppError::InvalidInput(msg),
        other => AppError::Runtime(other.to_string()),
    }
}

fn cli_auth_listener_task() -> &'static Mutex<Option<tokio::task::JoinHandle<()>>> {
    static T: OnceLock<Mutex<Option<tokio::task::JoinHandle<()>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}

pub(crate) fn opengradient_service(rt: &CloakRuntime) -> Arc<OpenGradientService> {
    let tor = rt.tor_manager.socks_addr().map(|a| format!("socks5h://{a}"));
    shared_opengradient_service(rt.data_dir.clone(), tor)
}

pub(crate) fn opengradient_wallet(rt: &CloakRuntime) -> Result<Option<(String, WalletSigningKey)>, AppError> {
    let g = lock_state(&rt.credentials)?;
    Ok(g.wallet_address_for_kind(WalletKind::OpenGradient)
        .zip(g.wallet_private_key_for_kind(WalletKind::OpenGradient))
        .map(|(a, k)| (a.to_string(), WalletSigningKey::new(k.to_string()))))
}

#[tauri::command]
pub async fn opengradient_action(
    action: String,
    params: Option<Value>,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    let params = params.unwrap_or_else(|| json!({}));
    let rt = Arc::clone(&runtime);
    let cfg = rt.door_state.config();
    let profile = cfg.security_profile();
    let via_tor = params.get("viaTor").and_then(Value::as_bool).unwrap_or(cfg.firewall_snapshot.token_tor);
    let svc = opengradient_service(&rt);
    let wallet_addr = lock_state(&rt.credentials)?.wallet_address_for_kind(WalletKind::OpenGradient).map(str::to_string);

    match action.as_str() {
        "status" => Ok(serde_json::to_value(svc.suite_status(profile, wallet_addr)).unwrap_or_default()),
        "set_api_key" => {
            let key = params.get("apiKey").and_then(Value::as_str).map(str::to_string);
            svc.set_api_key(key).map_err(map_og_err)?;
            rt.door_state.invalidate_models_cache(Some(cloak_core::DoorRoute::OpenGradientPrivate));
            sync_tray_and_emit(&app, &rt.snapshot());
            Ok(serde_json::to_value(svc.suite_status(profile, wallet_addr)).unwrap_or_default())
        }
        "disconnect" => {
            svc.disconnect().map_err(map_og_err)?;
            sync_tray_and_emit(&app, &rt.snapshot());
            Ok(json!({ "disconnected": true }))
        }
        "start_cli_auth" => {
            if profile != SecurityProfile::PrivateCloud {
                return Err(AppError::SecurityProfileBlocked(profile.refusal_message("OpenGradient")));
            }
            let port = params.get("callbackPort").and_then(Value::as_u64).unwrap_or(17661) as u16;
            let prev = cli_auth_listener_task().lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(prev) = prev {
                prev.abort();
                tokio::task::yield_now().await;
            }
            let (listener, bound_port, auth_url) = OpenGradientService::bind_cli_auth_listener(port)
                .await
                .map_err(AppError::Runtime)?;
            let svc_bg = Arc::clone(&svc);
            let app_bg = app.clone();
            let rt_bg = Arc::clone(&rt);
            let handle = tokio::spawn(async move {
                if matches!(tokio::time::timeout(Duration::from_secs(120), OpenGradientService::accept_cli_auth_loopback(listener, svc_bg)).await, Ok(true)) {
                    sync_tray_and_emit(&app_bg, &rt_bg.snapshot());
                }
            });
            *cli_auth_listener_task().lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            let _ = app.opener().open_url(&auth_url, None::<&str>);
            Ok(json!({ "authUrl": auth_url, "callbackPort": bound_port }))
        }
        "ingest_cli_auth" => {
            let bundle = params.get("bundle").unwrap_or(&params);
            svc.ingest_cli_auth_bundle(bundle).map_err(map_og_err)?;
            sync_tray_and_emit(&app, &rt.snapshot());
            Ok(serde_json::to_value(svc.suite_status(profile, wallet_addr)).unwrap_or_default())
        }
        "list_models" => Ok(serde_json::to_value(svc.list_models()).unwrap_or_default()),
        "list_active_tees" => Ok(serde_json::to_value(svc.list_active_tees(profile, via_tor).await.map_err(map_og_err)?).unwrap_or_default()),
        "set_pcr_pin" => {
            let pin = params.get("pcrHash").and_then(Value::as_str).map(str::to_string);
            Ok(serde_json::to_value(svc.set_pcr_pin(pin).map_err(map_og_err)?).unwrap_or_default())
        }
        "set_settlement_mode" => {
            let raw = params.get("settlementMode").and_then(Value::as_str).unwrap_or("private");
            let mode = OpenGradientSettlementMode::parse(raw).ok_or_else(|| AppError::InvalidInput(format!("Invalid settlementMode '{raw}'")))?;
            Ok(serde_json::to_value(svc.set_settlement_mode(mode).map_err(map_og_err)?).unwrap_or_default())
        }
        "set_relay_url" => {
            let raw = params.get("relayUrl").and_then(Value::as_str).ok_or_else(|| AppError::InvalidInput("relayUrl is required".into()))?;
            Ok(serde_json::to_value(svc.set_relay_url(raw).map_err(map_og_err)?).unwrap_or_default())
        }
        "create_wallet" => {
            funds::ensure_wallet_terms(&cfg)?;
            let mut g = lock_state(&rt.credentials)?;
            let addr = if let Some(existing) = g.wallet_address_for_kind(WalletKind::OpenGradient) {
                existing.to_string()
            } else {
                g.create_wallet(WalletKind::OpenGradient, "OpenGradient Base")
                    .map_err(|e| AppError::Vault(e.to_string()))?
                    .address
            };
            drop(g);
            sync_tray_and_emit(&app, &rt.snapshot());
            Ok(json!({ "address": addr, "status": svc.suite_status(profile, Some(addr.clone())) }))
        }
        "opg_status" => {
            let addr = params
                .get("address")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(wallet_addr)
                .ok_or_else(|| AppError::NotFound("Create an OpenGradient Base wallet first.".into()))?;
            Ok(serde_json::to_value(svc.opg_wallet_status(profile, &addr, via_tor).await.map_err(map_og_err)?).unwrap_or_default())
        }
        "opg_approve_permit2" => {
            funds::ensure_wallet_terms(&cfg)?;
            let cap = params.get("opgCap").and_then(Value::as_str).unwrap_or("5.0");
            let (addr, key) = opengradient_wallet(&rt)?.ok_or_else(|| AppError::NotFound("Create an OpenGradient Base wallet first.".into()))?;
            svc.approve_opg_permit2(profile, &key, &addr, cap, via_tor).await.map_err(map_og_err)
        }
        "doctor" => svc.doctor(profile, wallet_addr.as_deref(), via_tor).await.map_err(map_og_err),
        "run_private_chat" => {
            let body = params.get("body").cloned().ok_or_else(|| AppError::InvalidInput("body JSON is required".into()))?;
            let res = svc.run_private_ohttp(profile, &body, via_tor, &cfg.spend_policy, Some(&rt.door_state)).await.map_err(map_og_err)?;
            Ok(serde_json::to_value(res).unwrap_or_default())
        }
        "run_verified_chat" => {
            funds::ensure_wallet_terms(&cfg)?;
            let body = params.get("body").cloned().ok_or_else(|| AppError::InvalidInput("body JSON is required".into()))?;
            let sm = params.get("settlementMode").and_then(Value::as_str).and_then(OpenGradientSettlementMode::parse);
            let (addr, key) = opengradient_wallet(&rt)?.ok_or_else(|| AppError::NotFound("Create an OpenGradient Base wallet first.".into()))?;
            let res = svc.run_verified_x402(profile, &body, &key, &addr, sm, via_tor, &cfg.spend_policy, Some(&rt.door_state)).await.map_err(map_og_err)?;
            Ok(serde_json::to_value(res).unwrap_or_default())
        }
        "recent_receipts" => Ok(serde_json::to_value(svc.recent_receipts()).unwrap_or_default()),
        "clear_payment_guard" => {
            svc.clear_expired_or_reconciled_guard();
            Ok(json!({ "cleared": true }))
        }
        _ => Err(AppError::InvalidInput(format!("Unknown opengradient action '{action}'"))),
    }
}
