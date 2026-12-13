//! Tauri v2 IPC commands for dual-track OpenGradient (`opengradient_private` OHTTP & `opengradient_verified` `$OPG` x402).

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use cloak_core::{
    SecurityProfile, WalletKind, WalletSigningKey,
    opengradient::{
        OpenGradientError,
        service::{OpenGradientDispatchCtx, OpenGradientDispatchError, OpenGradientService},
    },
};
use cloak_door::providers::shared_opengradient_service;
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::{AppError, CloakRuntime, funds, lock_state, sync_tray_and_emit};

fn map_og_err(e: OpenGradientError) -> AppError {
    match e {
        OpenGradientError::ProfileBlocked(msg) => AppError::SecurityProfileBlocked(msg),
        OpenGradientError::WalletMissing => {
            AppError::NotFound("Create an OpenGradient Base wallet first.".into())
        }
        OpenGradientError::UnsupportedRequest(msg) | OpenGradientError::DisallowedUrl(msg) => {
            AppError::InvalidInput(msg)
        }
        other => AppError::Runtime(other.to_string()),
    }
}

fn map_og_dispatch_err(e: OpenGradientDispatchError) -> AppError {
    match e {
        OpenGradientDispatchError::InvalidParams(msg) => AppError::InvalidInput(msg),
        OpenGradientDispatchError::Core(err) => map_og_err(err),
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

pub(crate) fn opengradient_wallet(
    rt: &CloakRuntime,
) -> Result<Option<(String, WalletSigningKey)>, AppError> {
    let g = lock_state(&rt.credentials)?;
    Ok(g.wallet_address_for_kind(WalletKind::OpenGradient)
        .zip(g.wallet_private_key_for_kind(WalletKind::OpenGradient))
        .map(|(a, k)| (a.to_string(), WalletSigningKey::new(k.to_string()))))
}

fn og_val<T: serde::Serialize>(v: T) -> Result<Value, AppError> {
    Ok(serde_json::to_value(v).unwrap_or_default())
}

#[tauri::command]
pub async fn opengradient_action(
    action: String,
    params: Option<Value>,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    let (params, rt) = (params.unwrap_or_else(|| json!({})), Arc::clone(&runtime));
    let str_opt = |k: &str| params.get(k).and_then(Value::as_str);
    let cfg = rt.door_state.config();
    let profile = cfg.security_profile();
    // Authoritative host config only (`allow_param_via_tor = false`): WebView params cannot override Tor.
    let via_tor = cfg.firewall_snapshot.token_tor;
    let svc = opengradient_service(&rt);
    let wallet_addr = lock_state(&rt.credentials)?
        .wallet_address_for_kind(WalletKind::OpenGradient)
        .map(str::to_string);

    match action.as_str() {
        "set_api_key" => {
            svc.set_api_key(str_opt("apiKey").map(str::to_string)).map_err(map_og_err)?;
            rt.door_state.invalidate_models_cache(Some(cloak_core::DoorRoute::OpenGradientPrivate));
            sync_tray_and_emit(&app, &rt.snapshot());
            og_val(svc.suite_status(profile, wallet_addr))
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
            let (listener, bound_port, auth_url) =
                OpenGradientService::bind_cli_auth_listener(port).await.map_err(AppError::Runtime)?;
            let (svc_bg, app_bg, rt_bg) = (Arc::clone(&svc), app.clone(), Arc::clone(&rt));
            let handle = tokio::spawn(async move {
                if matches!(
                    tokio::time::timeout(
                        Duration::from_secs(120),
                        OpenGradientService::accept_cli_auth_loopback(listener, svc_bg),
                    )
                    .await,
                    Ok(true)
                ) {
                    sync_tray_and_emit(&app_bg, &rt_bg.snapshot());
                }
            });
            *cli_auth_listener_task().lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            let _ = app.opener().open_url(&auth_url, None::<&str>);
            Ok(json!({ "authUrl": auth_url, "callbackPort": bound_port }))
        }
        "ingest_cli_auth" => {
            svc.ingest_cli_auth_bundle(params.get("bundle").unwrap_or(&params)).map_err(map_og_err)?;
            sync_tray_and_emit(&app, &rt.snapshot());
            og_val(svc.suite_status(profile, wallet_addr))
        }
        "create_wallet" => {
            funds::ensure_wallet_terms(&cfg)?;
            let mut g = lock_state(&rt.credentials)?;
            let addr = match g.wallet_address_for_kind(WalletKind::OpenGradient) {
                Some(existing) => existing.to_string(),
                None => g
                    .create_wallet(WalletKind::OpenGradient, "OpenGradient Base")
                    .map_err(|e| AppError::Vault(e.to_string()))?
                    .address,
            };
            drop(g);
            sync_tray_and_emit(&app, &rt.snapshot());
            Ok(json!({ "address": addr, "status": svc.suite_status(profile, Some(addr.clone())) }))
        }
        other => {
            let needs_key = matches!(other, "opg_approve_permit2" | "run_verified_chat");
            if needs_key {
                funds::ensure_wallet_terms(&cfg)?;
            }
            let wallet_pair = if needs_key { opengradient_wallet(&rt)? } else { None };
            let effective_addr = wallet_pair.as_ref().map(|(a, _)| a.as_str()).or(wallet_addr.as_deref());
            let effective_key = wallet_pair.as_ref().map(|(_, k)| k.as_str());
            let ctx = OpenGradientDispatchCtx::fail_closed(
                profile,
                via_tor,
                effective_addr,
                effective_key,
                &cfg.spend_policy,
                Some(&rt.door_state),
            );
            svc.dispatch_shared_action(other, &params, &ctx)
                .await
                .map_err(map_og_dispatch_err)?
                .ok_or_else(|| AppError::InvalidInput(format!("Unknown opengradient action '{other}'")))
        }
    }
}
