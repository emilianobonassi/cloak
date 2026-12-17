//! Tauri v2 IPC bridge for `Private -> Monerium` (`monerium_action`).
//!
//! Delegates all protocol, clear-signing, IBAN validation, durable journaling,
//! and accounting logic to `cloak_core::monerium` while enforcing:
//! - Cloak global Security Profile (`PrivateCloud` required; `LocalOnly` / `AnonCloud` / `Offline` blocked)
//! - Tor SOCKS5h enforcement via `platform_io::tor_socks5h_proxy` + `resolve_via_tor`
//! - Native OS owner presence (Windows Hello / Linux Polkit) + live `PolicyEpochStore`
//!   revalidation via `taskmarket_auth::verify_owner_and_recheck_epoch`
//! - Pre-bound loopback OAuth callback listener (`127.0.0.1:47814`) with clean teardown.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use cloak_core::monerium::{
    BeginMoneriumExecutionInput, MONERIUM_API_V2_ACCEPT, MONERIUM_LOOPBACK_REDIRECT_URI,
    MoneriumAccountKind, MoneriumCallPosture, MoneriumChain, MoneriumClient, MoneriumEnvironment,
    MoneriumError, PrepareRedeemOrderInput, StartOAuthRequest, SubmitRedeemOrderRequest,
    begin_verified_monerium_execution, build_eip4361_siwe_message, clear_monerium_display_history,
    dismiss_monerium_draft, evaluate_monerium_egress, finalize_monerium_execution,
    load_monerium_accounting_read_only, load_monerium_journal_read_only, parse_eur_to_cents,
    prepare_monerium_redeem_order, reconcile_monerium_interrupted_on_startup,
    record_monerium_sync_snapshot, update_monerium_daily_limit,
};
use cloak_core::sha256_hex;
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

use crate::{AppError, CloakRuntime, platform_io, session_log, taskmarket_auth};

static LAST_OAUTH_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn oauth_listener_task() -> &'static Mutex<Option<tokio::task::JoinHandle<()>>> {
    static TASK: Mutex<Option<tokio::task::JoinHandle<()>>> = Mutex::new(None);
    &TASK
}

fn set_last_oauth_error(err: Option<String>) {
    if let Ok(mut g) = LAST_OAUTH_ERROR.lock() {
        *g = err;
    }
}

/// Cancels any active loopback OAuth callback listener during `Local only` / `Offline` teardown.
pub(crate) fn abort_pending_oauth() {
    if let Ok(mut guard) = oauth_listener_task().lock()
        && let Some(handle) = guard.take()
    {
        handle.abort();
    }
}

fn map_err(e: MoneriumError) -> AppError {
    match e {
        MoneriumError::PolicyBlocked { message, .. } => AppError::SecurityProfileBlocked(message),
        MoneriumError::ProductionOptInRequired => AppError::SecurityProfileBlocked(e.to_string()),
        MoneriumError::InvalidInput(msg)
        | MoneriumError::InvalidIban(msg)
        | MoneriumError::InvalidAmount(msg)
        | MoneriumError::DisallowedUrl(msg)
        | MoneriumError::DuplicateOrder(msg)
        | MoneriumError::DailyLimitExceeded(msg) => AppError::InvalidInput(msg),
        MoneriumError::InvalidAddress { .. }
        | MoneriumError::UnsupportedChain(_)
        | MoneriumError::ApprovalFailed { .. } => AppError::InvalidInput(e.to_string()),
        MoneriumError::StorageError(msg) => AppError::Storage(msg),
        other => AppError::Runtime(other.to_string()),
    }
}

fn parse_env(p: &Value) -> Result<MoneriumEnvironment, AppError> {
    p.get("environment")
        .and_then(Value::as_str)
        .map(MoneriumEnvironment::parse)
        .transpose()
        .map_err(map_err)
        .map(|v| v.unwrap_or(MoneriumEnvironment::Sandbox))
}

fn parse_chain(p: &Value) -> Result<MoneriumChain, AppError> {
    p.get("chain")
        .and_then(Value::as_str)
        .map(MoneriumChain::parse)
        .transpose()
        .map_err(map_err)
        .map(|v| v.unwrap_or(MoneriumChain::Gnosis))
}

fn parse_account_kind(p: &Value) -> MoneriumAccountKind {
    match p
        .get("accountKind")
        .and_then(Value::as_str)
        .unwrap_or("selfCustodyEoa")
        .trim()
    {
        "safeV141" | "safe" => MoneriumAccountKind::SafeV141,
        "privateFundsBridge" | "privateFunds" => MoneriumAccountKind::PrivateFundsBridge,
        _ => MoneriumAccountKind::SelfCustodyEoa,
    }
}

fn req_str<'a>(p: &'a Value, key: &str) -> Result<&'a str, AppError> {
    p.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::InvalidInput(format!("missing required parameter '{key}'")))
}

fn owner_principal_id(rt: &CloakRuntime) -> Uuid {
    let h = sha256_hex(platform_io::canonical_profile_path(&rt.data_dir).as_bytes());
    let formatted = format!(
        "{}-{}-5{}-8{}-{}",
        &h[0..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    );
    Uuid::parse_str(&formatted).unwrap_or_default()
}

#[tauri::command]
pub async fn monerium_action(
    action: String,
    params: Option<Value>,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    let rt = Arc::clone(&runtime);
    let p = params.unwrap_or_else(|| json!({}));
    let cfg = rt.door_state.config();
    let profile = cfg.effective_security_profile();
    let offline = cfg.offline_session_enforced;
    let env = parse_env(&p)?;
    let tor_proxy = platform_io::tor_socks5h_proxy(&rt);
    let prefer_tor = platform_io::resolve_via_tor(
        tor_proxy.is_some(),
        &p,
        "Tor routing is active; refusing to downgrade Monerium requests to direct HTTPS.",
    )?;
    let production_opted_in = p
        .get("productionOptedIn")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let posture = MoneriumCallPosture {
        profile,
        offline_enforced: offline,
        prefer_tor,
        production_opted_in,
    };
    let client = MoneriumClient::new(rt.data_dir.clone(), env, tor_proxy.clone());
    let now = Utc::now();

    match action.as_str() {
        "status" => {
            let egress = evaluate_monerium_egress(
                profile,
                offline,
                prefer_tor,
                tor_proxy.as_deref(),
                env,
                production_opted_in,
                false,
            );
            let session = client.session_status(now);
            let journal = load_monerium_journal_read_only(&rt.data_dir).map_err(map_err)?;
            let accounting = load_monerium_accounting_read_only(&rt.data_dir).map_err(map_err)?;
            let daily_spend = accounting.summary_for(env, now);
            let last_oauth_error = LAST_OAUTH_ERROR.lock().ok().and_then(|g| g.clone());
            let chains: Vec<Value> = MoneriumChain::ALL
                .iter()
                .map(|&c| {
                    json!({
                        "chain": c.api_name(),
                        "wireChain": c.wire_name_for(env),
                        "displayName": c.display_name(),
                        "chainId": c.chain_id(env),
                        "eureContract": c.eure_contract_address(env),
                    })
                })
                .collect();
            Ok(json!({
                "environment": env.as_str(),
                "apiBase": env.api_base(),
                "apiVersionHeader": MONERIUM_API_V2_ACCEPT,
                "egress": egress,
                "session": session,
                "journal": journal,
                "dailySpend": daily_spend,
                "supportedChains": chains,
                "ownerAuthMode": taskmarket_auth::owner_auth_mode_wire(),
                "ownerAuthLabel": taskmarket_auth::owner_auth_os_label(),
                "lastOauthError": last_oauth_error,
            }))
        }
        "reconcile_startup" => {
            let count =
                reconcile_monerium_interrupted_on_startup(&rt.data_dir, now).map_err(map_err)?;
            Ok(json!({ "reconciledCount": count }))
        }
        "start_oauth" => {
            set_last_oauth_error(None);
            if env.is_production() {
                let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
                let prompt = taskmarket_auth::build_action_prompt(
                    "Connect Monerium Production (Live EUR)",
                    &policy_before.posture_hash,
                    policy_before.policy_epoch,
                );
                taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                    .await?;
            }
            let redirect_uri = p
                .get("redirectUri")
                .and_then(Value::as_str)
                .unwrap_or(MONERIUM_LOOPBACK_REDIRECT_URI);
            abort_pending_oauth();
            let listener = if redirect_uri == MONERIUM_LOOPBACK_REDIRECT_URI {
                Some(
                    MoneriumClient::bind_loopback_callback()
                        .await
                        .map_err(map_err)?,
                )
            } else {
                None
            };
            let started = client
                .start_pkce_oauth(
                    posture,
                    &StartOAuthRequest {
                        client_id: p.get("clientId").and_then(Value::as_str),
                        redirect_uri: Some(redirect_uri),
                        prefill_email: p.get("email").and_then(Value::as_str),
                        skip_kyc_sandbox: p
                            .get("skipKycSandbox")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    },
                    now,
                )
                .map_err(map_err)?;
            if !started.auth_url.starts_with("https://") {
                return Err(AppError::InvalidInput(
                    "Refusing non-HTTPS Monerium authorization URL.".into(),
                ));
            }
            if let Some(listener) = listener {
                let (rt_bg, app_bg) = (Arc::clone(&rt), app.clone());
                let handle = tokio::spawn(async move {
                    let outcome = match MoneriumClient::await_loopback_callback(
                        listener,
                        Duration::from_secs(300),
                    )
                    .await
                    {
                        Ok((code, state)) => {
                            let cfg_now = rt_bg.door_state.config();
                            let tor_now = platform_io::tor_socks5h_proxy(&rt_bg);
                            let bg_client =
                                MoneriumClient::new(rt_bg.data_dir.clone(), env, tor_now.clone());
                            let bg_posture = MoneriumCallPosture {
                                profile: cfg_now.effective_security_profile(),
                                offline_enforced: cfg_now.offline_session_enforced,
                                prefer_tor: tor_now.is_some(),
                                production_opted_in,
                            };
                            bg_client
                                .exchange_oauth_code(bg_posture, &state, &code, Utc::now())
                                .await
                                .map(|_| ())
                        }
                        Err(e) => Err(e),
                    };
                    match outcome {
                        Ok(()) => set_last_oauth_error(None),
                        Err(err) => {
                            let msg = err.to_string();
                            session_log::note("monerium", format!("OAuth callback failed: {msg}"));
                            set_last_oauth_error(Some(msg));
                        }
                    }
                    crate::emit_snapshot(&app_bg, &rt_bg);
                });
                *oauth_listener_task()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(handle);
            }
            if let Err(err) = app.opener().open_url(&started.auth_url, None::<&str>) {
                abort_pending_oauth();
                return Err(AppError::Runtime(format!(
                    "Failed to open browser for Monerium sign-in: {err}"
                )));
            }
            platform_io::to_json_value(started)
        }
        "complete_oauth" => {
            let state = req_str(&p, "state")?;
            let code = req_str(&p, "code")?;
            let status = client
                .exchange_oauth_code(posture, state, code, now)
                .await
                .map_err(map_err)?;
            set_last_oauth_error(None);
            platform_io::to_json_value(status)
        }
        "disconnect" => {
            abort_pending_oauth();
            set_last_oauth_error(None);
            client.disconnect_local().map_err(map_err)?;
            platform_io::to_json_value(client.session_status(now))
        }
        "build_siwe_link" => {
            let chain = parse_chain(&p)?;
            let address = req_str(&p, "address")?;
            let nonce = p
                .get("nonce")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| Uuid::new_v4().simple().to_string());
            let challenge = build_eip4361_siwe_message(
                env,
                chain,
                address,
                &nonce,
                now,
                now + ChronoDuration::minutes(10),
            )
            .map_err(map_err)?;
            platform_io::to_json_value(challenge)
        }
        "link_address" => {
            let chain = parse_chain(&p)?;
            let profile_id = req_str(&p, "profileId")?;
            let address = req_str(&p, "address")?;
            let signature = req_str(&p, "signature")?;
            let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let prompt = taskmarket_auth::build_action_prompt(
                "Link wallet address to Monerium IBAN",
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;
            client
                .link_address(posture, profile_id, address, chain, signature, now)
                .await
                .map_err(map_err)
        }
        "provision_iban" => {
            let chain = parse_chain(&p)?;
            let address = req_str(&p, "address")?;
            client
                .provision_iban(posture, address, chain, now)
                .await
                .map_err(map_err)
        }
        "sync" => {
            let fallback = p.get("fallbackAddress").and_then(Value::as_str);
            let snap = client
                .sync_snapshot(posture, fallback, now)
                .await
                .map_err(map_err)?;
            let journal = record_monerium_sync_snapshot(&rt.data_dir, &snap).map_err(map_err)?;
            Ok(json!({ "snapshot": snap, "journal": journal }))
        }
        "prepare_order" => {
            let _ = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let chain = parse_chain(&p)?;
            let account_kind = parse_account_kind(&p);
            let source_address = req_str(&p, "sourceAddress")?;
            let recipient_name = req_str(&p, "recipientName")?;
            let recipient_iban = req_str(&p, "recipientIban")?;
            let amount_eur = req_str(&p, "amountEur")?;
            let amount_cents = parse_eur_to_cents(amount_eur).map_err(map_err)?;
            let memo = p.get("memo").and_then(Value::as_str);
            let source_draft_id = p.get("sourceDraftId").and_then(Value::as_str);
            let device_id = format!("tauri-{}", platform_io::platform_wire_name());
            let prepared = prepare_monerium_redeem_order(
                &rt.data_dir,
                &PrepareRedeemOrderInput {
                    env,
                    chain,
                    account_kind,
                    source_address,
                    recipient_name,
                    recipient_iban,
                    amount_cents,
                    memo,
                    source_draft_id,
                    approving_principal_id: owner_principal_id(&rt),
                    approving_device_id: &device_id,
                    via_tor: prefer_tor,
                    ttl_seconds: 300,
                },
                now,
            )
            .map_err(map_err)?;
            platform_io::to_json_value(prepared)
        }
        "execute_order" => {
            let intent_id = req_str(&p, "intentId")?;
            let signature = req_str(&p, "signature")?;
            let risk_acknowledged = p
                .get("riskAcknowledged")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let submit_remote = p
                .get("submitRemote")
                .and_then(Value::as_bool)
                .unwrap_or(true);

            let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let prompt = taskmarket_auth::build_action_prompt(
                &format!("Authorize Monerium {} SEPA wire", env.display_name()),
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;

            let cfg_live = rt.door_state.config();
            let tor_live = platform_io::tor_socks5h_proxy(&rt);
            let locked = begin_verified_monerium_execution(
                &rt.data_dir,
                &BeginMoneriumExecutionInput {
                    intent_id,
                    profile: cfg_live.effective_security_profile(),
                    offline_enforced: cfg_live.offline_session_enforced,
                    prefer_tor: tor_live.is_some() || prefer_tor,
                    tor_socks_proxy: tor_live.as_deref(),
                    production_opted_in,
                    risk_acknowledged,
                    owner_verified: true,
                },
                Utc::now(),
            )
            .map_err(map_err)?;

            if !submit_remote {
                return Ok(json!({ "intent": locked, "submittedRemote": false }));
            }
            let live_posture = MoneriumCallPosture {
                profile: cfg_live.effective_security_profile(),
                offline_enforced: cfg_live.offline_session_enforced,
                prefer_tor: tor_live.is_some() || prefer_tor,
                production_opted_in,
            };
            let live_client =
                MoneriumClient::new(rt.data_dir.clone(), locked.environment, tor_live);
            match live_client
                .submit_redeem_order(
                    live_posture,
                    &SubmitRedeemOrderRequest {
                        chain: locked.chain,
                        address: &locked.source_address,
                        amount_cents: locked.amount_cents,
                        recipient_iban: &locked.recipient_iban,
                        recipient_name: &locked.recipient_name,
                        memo: locked.memo.as_deref(),
                        message: &locked.preview.place_order_message,
                        signature,
                    },
                    Utc::now(),
                )
                .await
            {
                Ok(order) => {
                    let done = finalize_monerium_execution(
                        &rt.data_dir,
                        &locked.intent_id,
                        Some(&order),
                        None,
                        None,
                        Utc::now(),
                    )
                    .map_err(map_err)?;
                    Ok(json!({ "intent": done, "order": order, "submittedRemote": true }))
                }
                Err(MoneriumError::ApiError { status, message })
                    if (400..500).contains(&status) =>
                {
                    let msg = format!("HTTP {status}: {message}");
                    let _ = finalize_monerium_execution(
                        &rt.data_dir,
                        &locked.intent_id,
                        None,
                        None,
                        Some(&msg),
                        Utc::now(),
                    );
                    Err(AppError::Runtime(format!(
                        "Order rejected by Monerium: {msg}"
                    )))
                }
                Err(err) => {
                    let msg = err.to_string();
                    let _ = finalize_monerium_execution(
                        &rt.data_dir,
                        &locked.intent_id,
                        None,
                        Some(&msg),
                        None,
                        Utc::now(),
                    );
                    Err(map_err(err))
                }
            }
        }
        "dismiss_draft" => {
            let draft_id = req_str(&p, "draftId")?;
            let draft = dismiss_monerium_draft(&rt.data_dir, draft_id).map_err(map_err)?;
            platform_io::to_json_value(draft)
        }
        "clear_history" => {
            let journal = clear_monerium_display_history(&rt.data_dir).map_err(map_err)?;
            platform_io::to_json_value(journal)
        }
        "update_daily_limit" => {
            let limit_eur = req_str(&p, "limitEur")?;
            let cents = parse_eur_to_cents(limit_eur).map_err(map_err)?;
            let summary =
                update_monerium_daily_limit(&rt.data_dir, env, cents, now).map_err(map_err)?;
            platform_io::to_json_value(summary)
        }
        other => Err(AppError::InvalidInput(format!(
            "Unknown monerium_action '{other}'"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cloak_core::security_profile::SecurityProfile;

    #[test]
    fn monerium_tor_setting_cannot_be_downgraded_and_policy_enforced() {
        let check = |tor_running, p| {
            platform_io::resolve_via_tor(
                tor_running,
                &p,
                "Tor routing is active; refusing to downgrade Monerium requests to direct HTTPS.",
            )
        };
        assert!(matches!(
            check(true, json!({ "viaTor": false })),
            Err(AppError::SecurityProfileBlocked(_))
        ));
        assert!(check(true, json!({})).unwrap());
        assert!(!check(false, json!({})).unwrap());

        let local_dec = evaluate_monerium_egress(
            SecurityProfile::LocalOnly,
            false,
            false,
            None,
            MoneriumEnvironment::Sandbox,
            false,
            false,
        );
        assert!(!local_dec.allowed);
        assert_eq!(local_dec.code, "local_only_profile");
    }
}
