//! Tauri v2 IPC commands for dual-track OpenGradient (`opengradient_private` OHTTP & `opengradient_verified` `$OPG` x402).

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use cloak_core::{
    PaymentNetworkId, SecurityProfile, WalletKind, WalletSigningKey,
    opengradient::{
        OpenGradientError, opg_decimal_to_wei_string_allowing_zero,
        service::{OpenGradientDispatchCtx, OpenGradientService},
    },
};
use cloak_door::providers::shared_opengradient_service;
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::{AppError, CloakRuntime, funds, lock_state, platform_io, sync_tray_and_emit};

static CLI_AUTH_LISTENER_TASK: Mutex<Option<tokio::task::JoinHandle<()>>> = Mutex::new(None);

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

pub(crate) fn opengradient_service(rt: &CloakRuntime) -> Arc<OpenGradientService> {
    shared_opengradient_service(rt.data_dir.clone(), platform_io::tor_socks5h_proxy(rt))
}

pub(crate) fn opengradient_wallet(
    rt: &CloakRuntime,
) -> Result<Option<(String, WalletSigningKey)>, AppError> {
    let g = lock_state(&rt.credentials)?;
    Ok(g.wallet_address_for_kind(WalletKind::OpenGradient)
        .zip(g.wallet_private_key_for_kind(WalletKind::OpenGradient))
        .map(|(a, k)| (a.to_string(), WalletSigningKey::new(k.to_string()))))
}

fn parse_callback_port(p: &Value) -> Result<u16, AppError> {
    match p.get("callbackPort") {
        None | Some(Value::Null) => Ok(17661),
        Some(v) => v.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|&n| n > 0)
            .ok_or_else(|| AppError::InvalidInput("callbackPort must be an integer between 1 and 65535.".into())),
    }
}

fn abort_cli_auth_listener() -> bool {
    if let Some(prev) = CLI_AUTH_LISTENER_TASK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        prev.abort();
        true
    } else {
        false
    }
}

fn validate_cli_auth_url(raw: &str, bound_port: u16) -> Result<(), AppError> {
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| {
        AppError::InvalidInput("Refusing invalid OpenGradient authorization URL.".into())
    })?;
    if url.scheme() != "https"
        || url.host_str() != Some("chat.opengradient.ai")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/cli-auth"
        || url.fragment().is_some()
    {
        return Err(AppError::InvalidInput(
            "Refusing OpenGradient authorization URL outside https://chat.opengradient.ai/cli-auth.".into(),
        ));
    }
    let callbacks: Vec<_> = url
        .query_pairs()
        .filter(|(k, _)| k == "callback")
        .map(|(_, v)| v.into_owned())
        .collect();
    if callbacks.len() != 1 {
        return Err(AppError::InvalidInput(
            "Refusing OpenGradient authorization URL without a single loopback callback.".into(),
        ));
    }
    let cb = reqwest::Url::parse(&callbacks[0]).map_err(|_| {
        AppError::InvalidInput("Refusing OpenGradient authorization URL with invalid callback.".into())
    })?;
    if cb.scheme() != "http"
        || cb.host_str() != Some("127.0.0.1")
        || cb.port() != Some(bound_port)
        || cb.path() != "/callback"
        || !cb.username().is_empty()
        || cb.password().is_some()
        || cb.query().is_some()
        || cb.fragment().is_some()
    {
        return Err(AppError::InvalidInput(
            "Refusing OpenGradient authorization URL with non-loopback or mismatched callback.".into(),
        ));
    }
    Ok(())
}

fn validate_opg_cap(raw: &str) -> Result<(&str, bool), AppError> {
    let t = raw.trim();
    if t.is_empty() || t.starts_with('+') || t.starts_with('-') {
        return Err(AppError::InvalidInput(
            "opgCap must be 0 (revoke) or a decimal up to 1,000,000 OPG.".into(),
        ));
    }
    let wei = opg_decimal_to_wei_string_allowing_zero(t).map_err(|_| {
        AppError::InvalidInput(
            "opgCap must be 0 (revoke) or a decimal up to 1,000,000 OPG (up to 18 decimals).".into(),
        )
    })?;
    let v: f64 = t.parse().unwrap_or(f64::NAN);
    if !v.is_finite() || !(0.0..=1_000_000.0).contains(&v) {
        return Err(AppError::InvalidInput(
            "opgCap must be 0 (revoke) or at most 1,000,000 OPG.".into(),
        ));
    }
    Ok((t, wei == "0"))
}

fn ensure_permit2_confirmed(params: &Value) -> Result<(), AppError> {
    if let Some(v) = params.get("confirmed")
        && v != &Value::Bool(true)
    {
        return Err(AppError::InvalidInput(
            "Permit2 spending cap update requires explicit confirmation.".into(),
        ));
    }
    Ok(())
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
    let profile = cfg.effective_security_profile();
    let svc = opengradient_service(&rt);
    let wallet_addr = lock_state(&rt.credentials)?
        .wallet_address_for_kind(WalletKind::OpenGradient)
        .map(str::to_string);

    if matches!(action.as_str(), "start_cli_auth" | "list_active_tees" | "opg_status" | "opg_approve_permit2" | "doctor" | "run_private_chat" | "run_verified_chat") {
        crate::require_clearnet_session(&cfg, "OpenGradient")?;
    }
    match action.as_str() {
        "set_api_key" | "ingest_cli_auth" => {
            abort_cli_auth_listener();
            if action == "set_api_key" {
                svc.set_api_key(str_opt("apiKey").map(str::to_string)).map_err(map_og_err)?;
                rt.door_state.invalidate_models_cache(Some(cloak_core::DoorRoute::OpenGradientPrivate));
            } else {
                svc.ingest_cli_auth_bundle(params.get("bundle").unwrap_or(&params)).map_err(map_og_err)?;
            }
            sync_tray_and_emit(&app, &rt.snapshot());
            platform_io::to_json_value(svc.suite_status(profile, wallet_addr))
        }
        "disconnect" => {
            abort_cli_auth_listener();
            svc.disconnect().map_err(map_og_err)?;
            sync_tray_and_emit(&app, &rt.snapshot());
            Ok(json!({ "disconnected": true }))
        }
        "cancel_cli_auth" => Ok(json!({ "canceled": abort_cli_auth_listener() })),
        "start_cli_auth" => {
            if profile != SecurityProfile::PrivateCloud {
                return Err(AppError::SecurityProfileBlocked(
                    profile.refusal_message("OpenGradient"),
                ));
            }
            let port = parse_callback_port(&params)?;
            if abort_cli_auth_listener() {
                tokio::task::yield_now().await;
            }
            let (listener, bound_port, auth_url) = OpenGradientService::bind_cli_auth_listener(port).await.map_err(AppError::Runtime)?;
            validate_cli_auth_url(&auth_url, bound_port)?;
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
            *CLI_AUTH_LISTENER_TASK.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            let open_browser = params
                .get("openBrowser")
                .and_then(Value::as_bool)
                .or_else(|| params.get("confirmed").and_then(Value::as_bool))
                .unwrap_or(false);
            if open_browser
                && let Err(err) = app.opener().open_url(&auth_url, None::<&str>)
            {
                abort_cli_auth_listener();
                return Err(AppError::Runtime(format!(
                    "Failed to open browser for OpenGradient sign-in: {err}"
                )));
            }
            Ok(json!({ "authUrl": auth_url, "callbackPort": bound_port, "opened": open_browser }))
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
            let mut is_permit2_revoke = false;
            let mut expected_og_addr: Option<String> = None;
            if needs_key {
                crate::require_clearnet_session(&cfg, "OpenGradient")?;
                funds::ensure_wallet_terms(&cfg)?;
                if profile != SecurityProfile::PrivateCloud {
                    return Err(AppError::SecurityProfileBlocked(
                        profile.refusal_message("OpenGradient"),
                    ));
                }
                let (prompt, cancel) = if other == "opg_approve_permit2" {
                    ensure_permit2_confirmed(&params)?;
                    let (cap, is_revoke) = validate_opg_cap(str_opt("opgCap").unwrap_or("5.0"))?;
                    is_permit2_revoke = is_revoke;
                    if !is_revoke {
                        funds::ensure_spend_networks(&cfg, &[PaymentNetworkId::Base])?;
                    }
                    let p = if is_revoke {
                        "Confirm it's you to revoke your OpenGradient $OPG Permit2 allowance on Base.".to_string()
                    } else {
                        format!("Confirm it's you to approve a {cap} $OPG Permit2 spending cap on Base.")
                    };
                    (
                        p,
                        "Owner verification was canceled, so the $OPG Permit2 transaction was not sent.",
                    )
                } else {
                    funds::ensure_spend_networks(&cfg, &[PaymentNetworkId::Base])?;
                    (
                        "Confirm it's you to authorize a paid Base $OPG x402 OpenGradient inference turn.".to_string(),
                        "Owner verification was canceled, so the paid OpenGradient turn was not sent.",
                    )
                };
                let (addr, _) = opengradient_wallet(&rt)?
                    .ok_or_else(|| map_og_err(OpenGradientError::WalletMissing))?;
                expected_og_addr = Some(addr);
                funds::require_owner(&app, &prompt, cancel).await?;
            }
            let cfg = rt.door_state.config();
            let profile = cfg.effective_security_profile();
            let via_tor = platform_io::resolve_via_tor(
                cfg.firewall_snapshot.token_tor,
                &params,
                "Tor routing is enabled for cloud requests; refusing to downgrade to Direct HTTPS.",
            )?;
            if needs_key {
                crate::require_clearnet_session(&cfg, "OpenGradient")?;
                if profile != SecurityProfile::PrivateCloud {
                    return Err(AppError::SecurityProfileBlocked(
                        profile.refusal_message("OpenGradient"),
                    ));
                }
                funds::ensure_wallet_terms(&cfg)?;
                if !is_permit2_revoke {
                    funds::ensure_spend_networks(&cfg, &[PaymentNetworkId::Base])?;
                }
            }
            let wallet_pair = if needs_key {
                let pair = opengradient_wallet(&rt)?
                    .ok_or_else(|| map_og_err(OpenGradientError::WalletMissing))?;
                if let Some(exp) = expected_og_addr.as_deref()
                    && !pair.0.eq_ignore_ascii_case(exp)
                {
                    return Err(AppError::InvalidInput(
                        "OpenGradient wallet changed during verification. Review again.".into(),
                    ));
                }
                Some(pair)
            } else {
                None
            };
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
            let mut result = svc
                .dispatch_shared_action(other, &params, &ctx)
                .await
                .map_err(map_og_err)?
                .ok_or_else(|| AppError::InvalidInput(format!("Unknown opengradient action '{other}'")))?;
            if other == "opg_approve_permit2"
                && let Some(confirmed) = params.get("confirmed").and_then(Value::as_bool)
                && let Some(obj) = result.as_object_mut()
                && !obj.contains_key("confirmed")
            {
                obj.insert("confirmed".into(), Value::Bool(confirmed));
            }
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opengradient_ipc_guards_reject_tor_downgrade_bad_port_and_bad_cap() {
        let check = |cfg_tor, p| platform_io::resolve_via_tor(cfg_tor, &p, "Tor routing is enabled for cloud requests; refusing to downgrade to Direct HTTPS.");
        assert!(matches!(check(true, json!({ "viaTor": false })), Err(AppError::SecurityProfileBlocked(_))));
        assert!(matches!(check(true, json!({ "via_tor": false })), Err(AppError::SecurityProfileBlocked(_))));
        assert!(check(true, json!({})).unwrap());
        assert_eq!(parse_callback_port(&json!({})).unwrap(), 17661);
        assert!(parse_callback_port(&json!({ "callbackPort": 0 })).is_err() && parse_callback_port(&json!({ "callbackPort": 70000 })).is_err());
        assert_eq!(validate_opg_cap("0").unwrap(), ("0", true));
        assert_eq!(validate_opg_cap("0.0").unwrap(), ("0.0", true));
        assert_eq!(validate_opg_cap("5.0").unwrap(), ("5.0", false));
        assert!(validate_opg_cap("-1").is_err() && validate_opg_cap("-0").is_err() && validate_opg_cap("1e5").is_err() && validate_opg_cap("1000001").is_err());
        assert!(ensure_permit2_confirmed(&json!({})).is_ok());
        assert!(ensure_permit2_confirmed(&json!({ "confirmed": true })).is_ok());
        assert!(ensure_permit2_confirmed(&json!({ "confirmed": false })).is_err());
        assert!(ensure_permit2_confirmed(&json!({ "confirmed": "yes" })).is_err());
        let good_url = OpenGradientService::build_cli_auth_url(17661);
        assert!(validate_cli_auth_url(&good_url, 17661).is_ok());
        assert!(validate_cli_auth_url(&good_url, 17662).is_err());
        for bad in [
            "http://chat.opengradient.ai/cli-auth?callback=http%3A%2F%2F127.0.0.1%3A17661%2Fcallback",
            "https://evil.opengradient.ai/cli-auth?callback=http%3A%2F%2F127.0.0.1%3A17661%2Fcallback",
            "https://chat.opengradient.ai/other?callback=http%3A%2F%2F127.0.0.1%3A17661%2Fcallback",
            "https://chat.opengradient.ai/cli-auth?callback=https%3A%2F%2Fevil.example%2Fcallback",
            "https://chat.opengradient.ai/cli-auth?callback=http%3A%2F%2F127.0.0.1%3A17661%2Fwrong",
            "https://chat.opengradient.ai/cli-auth",
        ] {
            assert!(validate_cli_auth_url(bad, 17661).is_err(), "expected reject for {bad}");
        }
    }
}
