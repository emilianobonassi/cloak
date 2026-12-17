//! Tauri v2 IPC bridge for `Private -> Monerium` (`monerium_action`).
//!
//! Delegates all protocol, clear-signing, IBAN validation, durable journaling,
//! and accounting logic to `cloak_core::monerium` while enforcing:
//! - Cloak global Security Profile (`PrivateCloud` required; `LocalOnly` / `AnonCloud` / `Offline` blocked)
//! - Tor SOCKS5h enforcement via `platform_io::tor_socks5h_proxy` + `resolve_via_tor`
//! - Native OS owner presence (Windows Hello / Linux Polkit) + live `PolicyEpochStore`
//!   revalidation via `taskmarket_auth::verify_owner_and_recheck_epoch`
//! - Pre-bound loopback OAuth callback listener (`127.0.0.1:47814`) with clean teardown.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use cloak_core::monerium::{
    BeginMoneriumExecutionInput, MONERIUM_API_V2_ACCEPT, MONERIUM_LOOPBACK_REDIRECT_URI,
    MoneriumAccountKind, MoneriumCallPosture, MoneriumChain, MoneriumClient, MoneriumEnvironment,
    MoneriumError, PrepareRedeemOrderInput, StartOAuthRequest, SubmitRedeemOrderRequest,
    begin_verified_monerium_execution, build_eip4361_siwe_message, clear_monerium_display_history,
    dismiss_monerium_draft, evaluate_monerium_egress, finalize_monerium_execution,
    format_eur_cents, format_iban_display, is_ambiguous_http_status,
    load_monerium_accounting_read_only, load_monerium_journal_read_only, parse_eur_to_cents,
    prepare_monerium_redeem_order, reconcile_monerium_interrupted_on_startup,
    record_monerium_sync_snapshot, update_monerium_daily_limit,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sha256_hex;
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

use crate::{AppError, CloakRuntime, platform_io, session_log, taskmarket_auth};

static LAST_OAUTH_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Stores the verified `PolicyEpoch` at which the human owner unlocked Production live EUR writes
/// via Windows Hello / Linux Polkit (`0` = locked). Never populated from untrusted IPC JSON.
static PRODUCTION_UNLOCKED_EPOCH: AtomicU64 = AtomicU64::new(0);

fn lock_production_state() {
    PRODUCTION_UNLOCKED_EPOCH.store(0, Ordering::SeqCst);
}

fn is_production_unlocked_at(profile: SecurityProfile, offline: bool, live_epoch: u64) -> bool {
    if offline || profile != SecurityProfile::PrivateCloud || live_epoch == 0 {
        return false;
    }
    let unlocked = PRODUCTION_UNLOCKED_EPOCH.load(Ordering::SeqCst);
    unlocked != 0 && unlocked == live_epoch
}

fn is_production_unlocked_for(rt: &CloakRuntime, cfg: &cloak_core::CloakConfig) -> bool {
    let profile = cfg.effective_security_profile();
    let offline = cfg.offline_session_enforced;
    if offline || profile != SecurityProfile::PrivateCloud {
        lock_production_state();
        return false;
    }
    let Ok(Some(snap)) =
        cloak_core::agent_home::PolicyEpochStore::open(&rt.data_dir).current(Utc::now())
    else {
        return false;
    };
    let ok = is_production_unlocked_at(profile, offline, snap.policy_epoch);
    if !ok && PRODUCTION_UNLOCKED_EPOCH.load(Ordering::SeqCst) != 0 {
        lock_production_state();
    }
    ok
}

fn oauth_listener_task() -> &'static Mutex<Option<tokio::task::JoinHandle<()>>> {
    static TASK: Mutex<Option<tokio::task::JoinHandle<()>>> = Mutex::new(None);
    &TASK
}

fn set_last_oauth_error(err: Option<String>) {
    if let Ok(mut g) = LAST_OAUTH_ERROR.lock() {
        *g = err;
    }
}

fn abort_oauth_listener() {
    if let Ok(mut guard) = oauth_listener_task().lock()
        && let Some(handle) = guard.take()
    {
        handle.abort();
    }
}

/// Cancels any active loopback OAuth callback listener and clears verified Production unlock
/// during `Local only` / `Offline` / `Anon` teardown.
pub(crate) fn abort_pending_oauth() {
    lock_production_state();
    abort_oauth_listener();
}

fn live_posture_and_client(
    rt: &CloakRuntime,
    env: MoneriumEnvironment,
    prefer_tor: bool,
) -> (MoneriumCallPosture, MoneriumClient) {
    let cfg_live = rt.door_state.config();
    let tor_live = platform_io::tor_socks5h_proxy(rt);
    let live_posture = MoneriumCallPosture {
        profile: cfg_live.effective_security_profile(),
        offline_enforced: cfg_live.offline_session_enforced,
        prefer_tor: tor_live.is_some() || prefer_tor,
        production_opted_in: env.is_production() && is_production_unlocked_for(rt, &cfg_live),
    };
    let live_client = MoneriumClient::new(rt.data_dir.clone(), env, tor_live);
    (live_posture, live_client)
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

fn parse_account_kind(p: &Value) -> Result<MoneriumAccountKind, AppError> {
    p.get("accountKind")
        .and_then(Value::as_str)
        .map(MoneriumAccountKind::parse)
        .transpose()
        .map_err(map_err)
        .map(|k| k.unwrap_or(MoneriumAccountKind::SelfCustodyEoa))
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
    let cfg_tor = tor_proxy.is_some();
    let prefer_tor = platform_io::resolve_via_tor(
        cfg_tor,
        &p,
        "Tor routing is active; refusing to downgrade Monerium requests to direct HTTPS.",
    )?;
    // Never trust client-supplied `productionOptedIn`; derive strictly from backend-verified state.
    let production_opted_in = env.is_production() && is_production_unlocked_for(&rt, &cfg);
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
            let journal = load_monerium_journal_read_only(&rt.data_dir, env).map_err(map_err)?;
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
                "productionUnlocked": production_opted_in,
                "ownerAuthMode": taskmarket_auth::owner_auth_mode_wire(),
                "ownerAuthLabel": taskmarket_auth::owner_auth_os_label(),
                "lastOauthError": last_oauth_error,
            }))
        }
        "unlock_production" => {
            if offline || profile != SecurityProfile::PrivateCloud {
                return Err(AppError::SecurityProfileBlocked(
                    "Production requires Connections set to All modes with Offline Session off."
                        .into(),
                ));
            }
            let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let prompt = taskmarket_auth::build_action_prompt(
                "Unlock Monerium Production (Live EUR Mainnet)",
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;
            let cfg_live = rt.door_state.config();
            if cfg_live.offline_session_enforced
                || cfg_live.effective_security_profile() != SecurityProfile::PrivateCloud
            {
                lock_production_state();
                return Err(AppError::SecurityProfileBlocked(
                    "Security posture changed during verification; Production stays locked.".into(),
                ));
            }
            PRODUCTION_UNLOCKED_EPOCH.store(policy_before.policy_epoch, Ordering::SeqCst);
            Ok(json!({ "productionUnlocked": true, "policyEpoch": policy_before.policy_epoch }))
        }
        "lock_production" => {
            lock_production_state();
            Ok(json!({ "productionUnlocked": false }))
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
            let (live_posture, live_client) = live_posture_and_client(&rt, env, prefer_tor);
            abort_oauth_listener();
            let listener = if redirect_uri == MONERIUM_LOOPBACK_REDIRECT_URI {
                Some(
                    MoneriumClient::bind_loopback_callback()
                        .await
                        .map_err(map_err)?,
                )
            } else {
                None
            };
            let started = live_client
                .start_pkce_oauth(
                    live_posture,
                    &StartOAuthRequest {
                        client_id: p.get("clientId").and_then(Value::as_str),
                        redirect_uri: Some(redirect_uri),
                        prefill_email: p.get("email").and_then(Value::as_str),
                        skip_kyc_sandbox: p
                            .get("skipKycSandbox")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    },
                    Utc::now(),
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
                            let (bg_posture, bg_client) =
                                live_posture_and_client(&rt_bg, env, prefer_tor);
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
                abort_oauth_listener();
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
            client.disconnect_local().await.map_err(map_err)?;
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
                &format!(
                    "Link {} wallet {} to Monerium {}",
                    chain.display_name(),
                    address,
                    env.display_name()
                ),
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;
            let (live_posture, live_client) = live_posture_and_client(&rt, env, prefer_tor);
            live_client
                .link_address(
                    live_posture,
                    profile_id,
                    address,
                    chain,
                    signature,
                    Utc::now(),
                )
                .await
                .map_err(map_err)
        }
        "provision_iban" => {
            let chain = parse_chain(&p)?;
            let address = req_str(&p, "address")?;
            let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let prompt = taskmarket_auth::build_action_prompt(
                &format!(
                    "Provision Monerium {} IBAN on {} for {}",
                    env.display_name(),
                    chain.display_name(),
                    address
                ),
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;
            let (live_posture, live_client) = live_posture_and_client(&rt, env, prefer_tor);
            live_client
                .provision_iban(live_posture, address, chain, Utc::now())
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
            let account_kind = parse_account_kind(&p)?;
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

            // Load the exact prepared intent BEFORE prompting so OS owner auth displays its true
            // environment, EUR amount, and recipient IBAN (never an untrusted caller label).
            let journal_snap =
                load_monerium_journal_read_only(&rt.data_dir, env).map_err(map_err)?;
            let preview_intent = journal_snap
                .intents
                .iter()
                .find(|i| i.intent_id == intent_id)
                .ok_or_else(|| {
                    AppError::InvalidInput(format!(
                        "Unknown Monerium order intent '{intent_id}' in {}",
                        env.display_name()
                    ))
                })?;
            if preview_intent.environment != env {
                return Err(AppError::InvalidInput(
                    "Requested environment does not match prepared intent environment.".into(),
                ));
            }
            let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let prompt = taskmarket_auth::build_action_prompt(
                &format!(
                    "Authorize Monerium {} SEPA wire: {} to {}",
                    preview_intent.environment.display_name(),
                    format_eur_cents(preview_intent.amount_cents),
                    format_iban_display(&preview_intent.recipient_iban),
                ),
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;

            let cfg_live = rt.door_state.config();
            let tor_live = platform_io::tor_socks5h_proxy(&rt);
            let live_prod_unlocked =
                env.is_production() && is_production_unlocked_for(&rt, &cfg_live);
            let locked = begin_verified_monerium_execution(
                &rt.data_dir,
                &BeginMoneriumExecutionInput {
                    env,
                    intent_id,
                    profile: cfg_live.effective_security_profile(),
                    offline_enforced: cfg_live.offline_session_enforced,
                    prefer_tor: tor_live.is_some() || prefer_tor,
                    tor_socks_proxy: tor_live.as_deref(),
                    production_opted_in: live_prod_unlocked,
                    risk_acknowledged,
                    owner_verified: true,
                },
                Utc::now(),
            )
            .map_err(map_err)?;
            if locked.environment != env {
                return Err(AppError::InvalidInput(
                    "Prepared intent environment mismatch.".into(),
                ));
            }

            if !submit_remote {
                return Ok(json!({ "intent": locked, "submittedRemote": false }));
            }
            let live_posture = MoneriumCallPosture {
                profile: cfg_live.effective_security_profile(),
                offline_enforced: cfg_live.offline_session_enforced,
                prefer_tor: tor_live.is_some() || prefer_tor,
                production_opted_in: live_prod_unlocked,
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
                        locked.environment,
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
                    if (400..500).contains(&status) && !is_ambiguous_http_status(status) =>
                {
                    let msg = format!("HTTP {status}: {message}");
                    let _ = finalize_monerium_execution(
                        &rt.data_dir,
                        locked.environment,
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
                        locked.environment,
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
            let draft = dismiss_monerium_draft(&rt.data_dir, env, draft_id).map_err(map_err)?;
            platform_io::to_json_value(draft)
        }
        "clear_history" => {
            let journal = clear_monerium_display_history(&rt.data_dir, env).map_err(map_err)?;
            platform_io::to_json_value(journal)
        }
        "update_daily_limit" => {
            let limit_eur = req_str(&p, "limitEur")?;
            let cents = parse_eur_to_cents(limit_eur).map_err(map_err)?;
            let policy_before = taskmarket_auth::observe_live_policy(&rt, &cfg)?;
            let prompt = taskmarket_auth::build_action_prompt(
                &format!(
                    "Set Monerium {} daily EUR limit to {}",
                    env.display_name(),
                    format_eur_cents(cents)
                ),
                &policy_before.posture_hash,
                policy_before.policy_epoch,
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&rt, &app, &prompt, &policy_before)
                .await?;
            let summary = update_monerium_daily_limit(&rt.data_dir, env, cents, Utc::now())
                .map_err(map_err)?;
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

    #[test]
    fn production_unlock_state_requires_matching_epoch_and_clears_on_teardown() {
        lock_production_state();
        assert!(!is_production_unlocked_at(
            SecurityProfile::PrivateCloud,
            false,
            7
        ));
        PRODUCTION_UNLOCKED_EPOCH.store(7, Ordering::SeqCst);
        assert!(is_production_unlocked_at(
            SecurityProfile::PrivateCloud,
            false,
            7
        ));
        assert!(!is_production_unlocked_at(
            SecurityProfile::PrivateCloud,
            false,
            8
        ));
        assert!(!is_production_unlocked_at(
            SecurityProfile::PrivateCloud,
            true,
            7
        ));
        assert!(!is_production_unlocked_at(
            SecurityProfile::LocalOnly,
            false,
            7
        ));
        abort_oauth_listener();
        assert!(is_production_unlocked_at(
            SecurityProfile::PrivateCloud,
            false,
            7
        ));
        abort_pending_oauth();
        assert!(!is_production_unlocked_at(
            SecurityProfile::PrivateCloud,
            false,
            7
        ));
        assert!(parse_account_kind(&json!({ "accountKind": "invalid" })).is_err());
    }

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
