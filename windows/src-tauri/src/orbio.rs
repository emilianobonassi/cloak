//! Tauri IPC bridge for the Full Orbio Suite (delegates shared actions to `cloak_core::orbio::service`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use cloak_core::orbio::{
    ORBIO_LOOPBACK_REDIRECT_URI, OrbioError,
    oauth::OrbioOAuthManager,
    service::{OrbioDispatchCtx, OrbioService},
};
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::{AppError, CloakRuntime, session_log};

pub(crate) fn shared_orbio(data_dir: PathBuf, tor_socks: Option<String>) -> Arc<OrbioService> {
    let svc = OrbioService::shared(data_dir);
    svc.set_tor_socks_proxy(tor_socks);
    svc
}

fn last_oauth_error_slot() -> &'static Mutex<Option<String>> {
    static ERR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    ERR.get_or_init(|| Mutex::new(None))
}

fn set_last_oauth_error(err: Option<String>) {
    if let Ok(mut g) = last_oauth_error_slot().lock() {
        *g = err;
    }
}

fn oauth_listener_task() -> &'static Mutex<Option<tokio::task::JoinHandle<()>>> {
    static TASK: OnceLock<Mutex<Option<tokio::task::JoinHandle<()>>>> = OnceLock::new();
    TASK.get_or_init(|| Mutex::new(None))
}

fn resolve_via_tor(cfg_tor: bool, p: &Value) -> Result<bool, AppError> {
    let req = p.get("viaTor").or_else(|| p.get("via_tor")).and_then(Value::as_bool);
    if cfg_tor && req == Some(false) {
        return Err(AppError::SecurityProfileBlocked("Orbio Tor routing is enabled; refusing to downgrade to Direct HTTPS.".into()));
    }
    Ok(req.unwrap_or(cfg_tor))
}

fn json_val<T: serde::Serialize>(v: T) -> Result<Value, AppError> {
    serde_json::to_value(v).map_err(|e| AppError::Runtime(e.to_string()))
}

fn map_err(e: OrbioError) -> AppError {
    match e {
        OrbioError::ProfileBlocked(msg) => AppError::SecurityProfileBlocked(msg),
        OrbioError::InvalidRequest(msg) => AppError::InvalidInput(msg),
        other => AppError::Runtime(other.to_string()),
    }
}

#[tauri::command]
pub async fn orbio_action(
    action: String,
    params: Option<Value>,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    let (rt, p) = (Arc::clone(&runtime), params.unwrap_or_else(|| json!({})));
    let cfg = rt.door_state.config();
    let profile = cfg.security_profile();
    let tor_proxy = rt.tor_manager.socks_addr().map(|addr| format!("socks5h://{addr}"));
    let via_tor = resolve_via_tor(cfg.orbio_tor, &p)?;
    let svc = shared_orbio(rt.data_dir.clone(), tor_proxy);

    if matches!(action.as_str(), "start_oauth" | "complete_oauth" | "refresh_key_info" | "revoke_upstream" | "list_private_models" | "list_gateway_models" | "doctor" | "run_private_text" | "list_tools" | "call_tool" | "list_infra_tools" | "call_infra") {
        crate::require_clearnet_session(&cfg, "Orbio")?;
    }
    match action.as_str() {
        "status" => {
            let mut val = json_val(svc.suite_status(profile))?;
            if let Some(obj) = val.as_object_mut()
                && let Some(err) = last_oauth_error_slot().lock().ok().and_then(|g| g.clone())
            {
                obj.insert("lastOauthError".into(), Value::String(err));
            }
            Ok(val)
        }
        "start_oauth" => {
            if profile != cloak_core::SecurityProfile::PrivateCloud {
                return Err(AppError::SecurityProfileBlocked(profile.refusal_message("Orbio")));
            }
            set_last_oauth_error(None);
            let redirect_uri = p.get("redirectUri").and_then(Value::as_str).unwrap_or(ORBIO_LOOPBACK_REDIRECT_URI);
            let extra_scopes: Vec<String> = p.get("extraScopes").and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            let prev = (redirect_uri == ORBIO_LOOPBACK_REDIRECT_URI)
                .then(|| oauth_listener_task().lock().unwrap_or_else(|e| e.into_inner()).take())
                .flatten();
            if let Some(prev) = prev {
                prev.abort();
                tokio::task::yield_now().await;
            }
            // Bind loopback port BEFORE opening the browser so fast callbacks never race listener setup.
            let listener = if redirect_uri == ORBIO_LOOPBACK_REDIRECT_URI {
                Some(OrbioOAuthManager::bind_loopback_callback().await.map_err(map_err)?)
            } else {
                None
            };
            let pending = svc
                .start_oauth(profile, redirect_uri, &extra_scopes)
                .await
                .map_err(map_err)?;
            let auth_url = pending.auth_url.clone();
            if !auth_url.starts_with("https://") {
                return Err(AppError::InvalidInput("Refusing non-HTTPS Orbio authorization URL.".into()));
            }
            if let Some(listener) = listener {
                let (svc_bg, app_bg, rt_bg) = (Arc::clone(&svc), app.clone(), Arc::clone(&rt));
                let handle = tokio::spawn(async move {
                    let outcome = match OrbioOAuthManager::await_loopback_callback_on(listener, Duration::from_secs(300)).await {
                        Ok((code, state, iss)) => {
                            let cfg_now = rt_bg.door_state.config();
                            if cfg_now.offline_session_enforced {
                                Err(cloak_core::OrbioError::ProfileBlocked("Orbio sign-in is disabled while Offline Session is enabled.".into()))
                            } else {
                                svc_bg.set_tor_socks_proxy(rt_bg.tor_manager.socks_addr().map(|a| format!("socks5h://{a}")));
                                svc_bg.complete_oauth(cfg_now.security_profile(), &state, &code, iss.as_deref(), cfg_now.orbio_tor).await.map(|_| ())
                            }
                        }
                        Err(e) => Err(e),
                    };
                    match outcome {
                        Ok(()) => set_last_oauth_error(None),
                        Err(err) => {
                            let msg = err.to_string();
                            session_log::note("orbio", format!("OAuth callback failed: {msg}"));
                            set_last_oauth_error(Some(msg));
                        }
                    }
                    crate::emit_snapshot(&app_bg, &rt_bg);
                });
                *oauth_listener_task().lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            }
            if let Err(err) = app.opener().open_url(&auth_url, None::<&str>) {
                if let Some(h) = oauth_listener_task().lock().unwrap_or_else(|e| e.into_inner()).take() { h.abort(); }
                return Err(AppError::Runtime(format!("Failed to open browser for Orbio sign-in: {err}")));
            }
            json_val(pending)
        }
        other => {
            let ctx = OrbioDispatchCtx::fail_closed(profile, via_tor, &cfg.spend_policy, &rt.door_state);
            svc.dispatch_shared_action(other, &p, &ctx)
                .await
                .map_err(map_err)?
                .ok_or_else(|| AppError::InvalidInput(format!("Unknown orbio_action '{other}'")))
        }

    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orbio_tor_setting_cannot_be_downgraded_by_ipc_param() {
        assert!(matches!(resolve_via_tor(true, &json!({ "viaTor": false })), Err(AppError::SecurityProfileBlocked(_))));
        assert!(matches!(resolve_via_tor(true, &json!({ "via_tor": false })), Err(AppError::SecurityProfileBlocked(_))));
        assert!(resolve_via_tor(true, &json!({})).unwrap());
        assert!(resolve_via_tor(false, &json!({ "viaTor": true })).unwrap());
        assert!(!resolve_via_tor(false, &json!({})).unwrap());
    }
}
