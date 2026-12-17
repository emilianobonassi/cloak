//! ONE parameterized `CloudProviderDetailView` driven by `CloudProviderSchema`,
//! resolving routes strictly by stable `route_id` (zero silent fallback to Blackthorn)
//! and storing input subscriptions in `CloudSphereGlobal` for clean per-window eviction.

use super::break_ui::preview_near_traces;
use super::overview::render_privacy_tag_chip;
use super::schema::{
    BLACKTHORN_EXPECTED_POLICY_SHA256, BLACKTHORN_LIVE_POLICY, BLACKTHORN_PINNED_MPC_PARTIES,
    CloudProviderKey, CloudProviderSchema, CloudTab, account_linkage_label, cancellation_label,
    compute_blackthorn_policy_sha256, execution_location_label, is_cloud_tab_allowed,
    plaintext_access_label, tor_support_label, verification_status_label,
};
use super::state::{
    CloudPostureStamp, CloudSphereGlobal, CloudUiState, OpenGradientTab, OrbioModeTab,
    ProviderHealthReport, ProviderVaultSnapshot, StampedNote, VeniceLiveRateRow,
    VeniceLiveSnapshot, discover_live_tor_proxy_in, mask_secret_hint,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::cloud_usage::VeniceAccountStatus;
use cloak_core::credentials::{EncryptedCredentialStore, WalletSigningKey as SecretBuf};
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::opengradient::registry::fetch_active_tees;
use cloak_core::opengradient::x402::fetch_opg_wallet_status;
use cloak_core::opengradient::{
    OG_BASE_MAINNET_RPC, OG_DEFAULT_EXCLUDED_TEE_IDS, OG_REGISTRY_RPC_URL, OG_TEE_REGISTRY_ADDRESS,
};
use cloak_core::orbio::broker::OrbioNetworkBroker;
use cloak_core::orbio::oauth::OrbioOAuthManager;
use cloak_core::orbio::{ORBIO_API_V1_BASE, ORBIO_MAC_REDIRECT_URI, OrbioConnectionState};
use cloak_core::pearl::{PearlResidency, StorePromptsPosture, validate_custom_base_url};
use cloak_core::provider_registry::{
    EvaluatedPrivacyTaxonomy, PaymentVisibility, ProviderAuthType, ProviderDefinition,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::constant_time_eq;
use cloak_core::storage::{SecretStore, read_bounded_regular_file_if_present, reject_symlink_path};
use cloak_core::vault::WalletKind;
use cloak_core::{TorSocksResolver, build_strict_loopback_client};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_group, action_row, banner, btn, btn_pair,
    check_row, choice_btn, choice_strip, col, empty_group, end_truncate, format_thousands,
    format_usd_micros, grouped_rows, human_plural, kv_row, kv_sub, maybe_group_rows, metrics_rows,
    middle_truncate, padded_quiet, pick, quiet_value, row_sub, row_wrap, scroll_pane,
    section_heading_xs, section_sub, selectable_mono, selectable_row, selectable_text, switch_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    input::{Input, InputEvent},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_CLOUD_HTTP_BYTES: usize = 2 * 1024 * 1024;
const MAX_VAULT_FILE_BYTES: u64 = 4 * 1024 * 1024;
const DEFAULT_NEAR_ATTEST_MODEL: &str = "deepseek-ai/DeepSeek-V3.1";

macro_rules! read_http_body_bounded {
    ($resp:expr, $limit:expr) => {{
        let mut _buf = Vec::new();
        let mut _err: Option<String> = None;
        if $resp.content_length().is_some_and(|n| n > ($limit as u64)) {
            _err = Some("Upstream response exceeded 2 MiB safety limit.".to_owned());
        } else {
            loop {
                match $resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if _buf.len().saturating_add(chunk.len()) > $limit {
                            _err =
                                Some("Upstream response exceeded 2 MiB safety limit.".to_owned());
                            break;
                        }
                        _buf.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(e) => {
                        _err = Some(redact_diagnostic_text(&e.to_string()));
                        break;
                    }
                }
            }
        }
        match _err {
            Some(msg) => Err(msg),
            None => Ok(_buf),
        }
    }};
}

fn provider_vault_route_id(key: CloudProviderKey, ui: &CloudUiState) -> &'static str {
    match key {
        CloudProviderKey::Orbio => "orbio_gateway",
        CloudProviderKey::OpenGradient => key.active_route_id(ui.orbio_mode, ui.og_mode),
        _ => key.id(),
    }
}

fn provider_wallet_kind(key: CloudProviderKey) -> Option<WalletKind> {
    match key {
        CloudProviderKey::Venice => Some(WalletKind::Venice),
        CloudProviderKey::Surplus => Some(WalletKind::Surplus),
        CloudProviderKey::Boundless => Some(WalletKind::Tempo),
        CloudProviderKey::OpenGradient => Some(WalletKind::OpenGradient),
        _ => None,
    }
}

fn provider_accepts_api_key(key: CloudProviderKey, def_opt: Option<&ProviderDefinition>) -> bool {
    if key == CloudProviderKey::Orbio {
        return true;
    }
    def_opt.is_some_and(|d| {
        matches!(
            d.auth_type,
            ProviderAuthType::BearerApiKey | ProviderAuthType::KeyOrWallet
        )
    })
}

/// Strictly side-effect-free inspection of `<data_dir>/credentials.enc` and Orbio OAuth status.
/// Never creates files, mutates records, or exposes raw API keys or private keys.
pub(super) fn inspect_credentials_vault_readonly(
    data_dir: &Path,
    profile: SecurityProfile,
) -> ProviderVaultSnapshot {
    let mut snap = ProviderVaultSnapshot {
        loaded: true,
        configured_keys: BTreeMap::new(),
        wallet_addresses: BTreeMap::new(),
        backing_label: SecretStore::new(data_dir).backing().label().to_owned(),
        orbio_oauth_state: None,
        orbio_balance_label: None,
        opengradient_auth_present: false,
        vault_error: None,
    };

    let cred_path = data_dir.join("credentials.enc");
    match read_bounded_regular_file_if_present(&cred_path, MAX_VAULT_FILE_BYTES, "credentials.enc")
    {
        Ok(Some(_)) => match EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
        {
            Ok(store) => {
                snap.backing_label = store.secret_backing_status().label;
                for pid in store.configured_provider_ids() {
                    if let Some(raw) = store.provider_api_key(&pid) {
                        snap.configured_keys.insert(pid, mask_secret_hint(raw));
                    }
                }
                for wallet in store.list_wallets() {
                    snap.wallet_addresses
                        .entry(wallet.kind.title().to_owned())
                        .or_insert(wallet.address);
                }
            }
            Err(err) => {
                snap.vault_error = Some(redact_diagnostic_text(&err.to_string()));
            }
        },
        Ok(None) => {}
        Err(err) => {
            snap.vault_error = Some(redact_diagnostic_text(&err.to_string()));
        }
    }

    let orbio_path = data_dir.join("orbio-oauth.sealed");
    if read_bounded_regular_file_if_present(&orbio_path, MAX_VAULT_FILE_BYTES, "orbio-oauth.sealed")
        .is_ok_and(|v| v.is_some())
    {
        // Use OrbioOAuthManager directly so read-only scans never open OperationJournal.
        let status = OrbioOAuthManager::new(data_dir.to_path_buf()).status(profile);
        snap.orbio_oauth_state = Some(
            match status.state {
                OrbioConnectionState::Disconnected => "Disconnected",
                OrbioConnectionState::Connected => "Connected (rotating OAuth PKCE)",
                OrbioConnectionState::SuspendedByProfile => "Suspended by Security Profile",
                OrbioConnectionState::RefreshUncertain => "Refresh uncertain — reconnect",
                OrbioConnectionState::Revoked => "Revoked — reconnect",
            }
            .to_owned(),
        );
        if let Some(info) = status.key_info
            && let Some(bal) = info.balance_usd.filter(|b| b.is_finite() && *b >= 0.0)
        {
            snap.orbio_balance_label = Some(format!("${bal:.2} Orbio credit"));
        }
    }

    let og_path = data_dir.join("opengradient-auth.sealed");
    snap.opengradient_auth_present = read_bounded_regular_file_if_present(
        &og_path,
        MAX_VAULT_FILE_BYTES,
        "opengradient-auth.sealed",
    )
    .is_ok_and(|v| v.is_some());
    snap
}

fn save_provider_api_key_in(
    data_dir: &Path,
    route_id: &str,
    raw_key: SecretBuf,
) -> Result<String, String> {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return Err("Enter a non-empty API key before saving.".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("API key must not contain control or newline characters.".into());
    }
    let cred_path = data_dir.join("credentials.enc");
    cloak_core::storage::with_file_lock(&cred_path, || {
        Ok::<Result<String, String>, std::io::Error>((|| {
            read_bounded_regular_file_if_present(
                &cred_path,
                MAX_VAULT_FILE_BYTES,
                "credentials.enc",
            )
            .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            reject_symlink_path(&cred_path).map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            let mut store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
                .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            store
                .set_provider_api_key(route_id, Some(trimmed.to_owned()))
                .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            Ok(mask_secret_hint(trimmed))
        })())
    })
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
}

fn clear_provider_api_key_in(data_dir: &Path, route_id: &str) -> Result<(), String> {
    let cred_path = data_dir.join("credentials.enc");
    cloak_core::storage::with_file_lock(&cred_path, || {
        Ok::<Result<(), String>, std::io::Error>((|| {
            if read_bounded_regular_file_if_present(
                &cred_path,
                MAX_VAULT_FILE_BYTES,
                "credentials.enc",
            )
            .map_err(|e| redact_diagnostic_text(&e.to_string()))?
            .is_none()
            {
                return Ok(());
            }
            let mut store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
                .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            store
                .set_provider_api_key(route_id, None)
                .map_err(|e| redact_diagnostic_text(&e.to_string()))
        })())
    })
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
}

fn load_provider_key_readonly(
    data_dir: &Path,
    route_id: &str,
) -> Result<Option<SecretBuf>, String> {
    let cred_path = data_dir.join("credentials.enc");
    if read_bounded_regular_file_if_present(&cred_path, MAX_VAULT_FILE_BYTES, "credentials.enc")
        .map_err(|e| redact_diagnostic_text(&e.to_string()))?
        .is_none()
    {
        return Ok(None);
    }
    let store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
        .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
    Ok(store
        .provider_api_key(route_id)
        .map(|k| SecretBuf::new(k.to_owned())))
}

fn load_wallet_address_readonly(data_dir: &Path, kind: WalletKind) -> Option<String> {
    let cred_path = data_dir.join("credentials.enc");
    read_bounded_regular_file_if_present(&cred_path, MAX_VAULT_FILE_BYTES, "credentials.enc")
        .ok()??;
    let store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir)).ok()?;
    store
        .list_wallets()
        .into_iter()
        .find(|w| w.kind == kind)
        .map(|w| w.address)
}

fn extract_http_error_summary(status: u16, body: &[u8]) -> String {
    let parsed_msg = serde_json::from_slice::<Value>(body).ok().and_then(|v| {
        v.pointer("/error/message")
            .or_else(|| v.get("message"))
            .or_else(|| v.get("detail"))
            .or_else(|| v.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    });
    let detail = parsed_msg
        .map(|m| redact_diagnostic_text(&m))
        .unwrap_or_else(|| match status {
            401 => "Unauthorized — API key or OAuth session was rejected.".into(),
            402 => "Insufficient account credits (HTTP 402).".into(),
            403 => "Forbidden by provider policy or key scope.".into(),
            404 => "Health/balance endpoint returned HTTP 404.".into(),
            429 => "Rate limited by upstream provider.".into(),
            _ => format!("Upstream returned HTTP {status}."),
        });
    format!("HTTP {status}: {}", end_truncate(&detail, 140))
}

fn parse_venice_rate_limits_body(
    body: &[u8],
    via_tor: bool,
    stamp: CloudPostureStamp,
) -> Option<(VeniceLiveSnapshot, bool)> {
    let parsed = VeniceAccountStatus::parse_rate_limits_body(body, via_tor)?;
    let mut tiers = BTreeMap::new();
    if let Ok(root) = serde_json::from_slice::<Value>(body) {
        let list = root
            .pointer("/data/rateLimits")
            .or_else(|| root.get("rateLimits"))
            .and_then(Value::as_array);
        for entry in list.into_iter().flatten() {
            if let (Some(id), Some(tier)) = (
                entry.get("apiModelId").and_then(Value::as_str),
                entry
                    .get("tier")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                tiers.insert(id.to_owned(), tier.to_owned());
            }
        }
    }
    let diem = parsed
        .diem_balance
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|f| format!("{f:.2} DIEM"));
    let usd = parsed
        .usd_balance
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|f| format!("${f:.2}"));
    let rates = parsed
        .rate_limits
        .into_iter()
        .take(32)
        .map(|r| {
            let tier = tiers
                .get(&r.api_model_id)
                .cloned()
                .unwrap_or_else(|| "Private ZDR".to_owned());
            VeniceLiveRateRow {
                model_id: r.api_model_id,
                tier,
                rpm: r.rpm,
                tpm: r.tpm,
            }
        })
        .collect();
    Some((
        VeniceLiveSnapshot {
            diem_balance: diem,
            usd_balance: usd,
            rates,
            stamp,
        },
        parsed.access_permitted,
    ))
}

fn percent_encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn verify_openrouter_callback_state(expected: &str, returned: Option<&str>) -> bool {
    returned
        .filter(|s| !s.is_empty() && !expected.is_empty())
        .is_some_and(|got| constant_time_eq(expected.as_bytes(), got.as_bytes()))
}

fn parse_openrouter_key_summary(json: &Value) -> (String, Option<String>) {
    let data = json.get("data").unwrap_or(json);
    let label = data
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(redact_diagnostic_text);
    let num = |k: &str| {
        data.get(k)
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
            })
            .filter(|f| f.is_finite() && *f >= 0.0)
    };
    let mut parts = Vec::new();
    if let Some(rem) = num("limit_remaining") {
        parts.push(format!("Remaining ${rem:.2}"));
    }
    if let Some(usage) = num("usage") {
        parts.push(format!("Used ${usage:.2}"));
    }
    if let Some(limit) = num("limit") {
        parts.push(format!("Limit ${limit:.2}"));
    }
    if data.get("is_free_tier").and_then(Value::as_bool) == Some(true) {
        parts.push("Free tier".into());
    }
    let summary = match label {
        Some(lbl) => format!("OpenRouter key '{lbl}' verified"),
        None => "OpenRouter API key verified".into(),
    };
    let detail = (!parts.is_empty()).then(|| parts.join(" · "));
    (summary, detail)
}

fn extract_https_host(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://")?;
    let host_port = rest.split('/').next()?;
    let host = host_port.split(':').next()?.trim();
    (!host.is_empty()).then(|| host.to_owned())
}

fn count_models_in_json(body: &[u8]) -> Option<usize> {
    let val: Value = serde_json::from_slice(body).ok()?;
    val.get("data")
        .and_then(Value::as_array)
        .or_else(|| val.get("models").and_then(Value::as_array))
        .or_else(|| val.as_array())
        .map(Vec::len)
}

struct ProviderProbeContext {
    key: CloudProviderKey,
    route_id: &'static str,
    base_url: String,
    data_dir: PathBuf,
    stamp: CloudPostureStamp,
    via_tor: bool,
    tor_proxy: Option<String>,
    chutes_e2ee_enabled: bool,
    blackthorn_port: u16,
    blackthorn_rekor_index: i64,
    near_model_hint: Option<String>,
}

struct ProviderProbeOutcome {
    report: ProviderHealthReport,
    venice_live: Option<VeniceLiveSnapshot>,
    near_verified: bool,
    pearl_verified_host: Option<String>,
    blackthorn_verified: bool,
    refresh_vault: bool,
}

async fn probe_provider_health_live(ctx: ProviderProbeContext) -> ProviderProbeOutcome {
    let fail = |summary: String, detail: Option<String>| ProviderProbeOutcome {
        report: ProviderHealthReport {
            ok: false,
            summary,
            detail,
            stamp: ctx.stamp,
        },
        venice_live: None,
        near_verified: false,
        pearl_verified_host: None,
        blackthorn_verified: false,
        refresh_vault: false,
    };

    if ctx.stamp.offline || ctx.stamp.effective_profile == SecurityProfile::LocalOnly {
        return fail(
            "Blocked by Local only / Offline Session".into(),
            Some("Zero network requests were sent.".into()),
        );
    }
    if ctx.stamp.effective_profile == SecurityProfile::AnonCloud
        && ctx.key != CloudProviderKey::Zkapi
    {
        return fail(
            "Blocked under Anonymous cloud".into(),
            Some("Only Anon Inference (zkAPI over Tor) is allowed in Anonymous cloud.".into()),
        );
    }
    if ctx.key == CloudProviderKey::Chutes && ctx.chutes_e2ee_enabled {
        return fail(
            "Chutes ML-KEM-768 E2EE is not active yet".into(),
            Some("Stopped cleanly instead of downgrading to standard HTTPS.".into()),
        );
    }

    if ctx.key == CloudProviderKey::Antseed {
        let client = match build_strict_loopback_client(
            Some(Duration::from_secs(2)),
            Duration::from_secs(6),
        ) {
            Ok(c) => c,
            Err(e) => {
                return fail(
                    "Loopback client unavailable".into(),
                    Some(redact_diagnostic_text(&e.to_string())),
                );
            }
        };
        let url = format!("{}/models", ctx.base_url.trim_end_matches('/'));
        return match client
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(mut resp) => {
                let code = resp.status().as_u16();
                match read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES) {
                    Ok(bytes) if (200..300).contains(&code) => {
                        let count = count_models_in_json(&bytes);
                        let summary = match count {
                            Some(n) => format!(
                                "Antseed loopback proxy reachable ({})",
                                cloak_ui_kit::human_plural(n, "model", "models")
                            ),
                            None => "Antseed loopback proxy reachable (HTTP 200)".into(),
                        };
                        ProviderProbeOutcome {
                            report: ProviderHealthReport {
                                ok: true,
                                summary,
                                detail: Some(url),
                                stamp: ctx.stamp,
                            },
                            venice_live: None,
                            near_verified: false,
                            pearl_verified_host: None,
                            blackthorn_verified: false,
                            refresh_vault: false,
                        }
                    }
                    Ok(bytes) => fail(extract_http_error_summary(code, &bytes), Some(url)),
                    Err(e) => fail(format!("Antseed read error: {e}"), Some(url)),
                }
            }
            Err(e) => fail(
                "Antseed loopback proxy unreachable".into(),
                Some(redact_diagnostic_text(&e.to_string())),
            ),
        };
    }

    if ctx.key == CloudProviderKey::Blackthorn {
        let digest = compute_blackthorn_policy_sha256(BLACKTHORN_LIVE_POLICY.as_bytes());
        if digest != BLACKTHORN_EXPECTED_POLICY_SHA256 {
            return fail(
                "Blackthorn policy SHA-256 mismatch".into(),
                Some(format!("Computed {digest} != pinned expected digest.")),
            );
        }
        if ctx.via_tor && ctx.tor_proxy.is_none() {
            return fail(
                "Tor required for Blackthorn control plane, but Tor is stopped".into(),
                Some("Clearnet fallback blocked.".into()),
            );
        }
        let client = match build_strict_loopback_client(
            Some(Duration::from_secs(2)),
            Duration::from_secs(6),
        ) {
            Ok(c) => c,
            Err(e) => {
                return fail(
                    "Loopback client unavailable".into(),
                    Some(redact_diagnostic_text(&e.to_string())),
                );
            }
        };
        let url = format!("http://127.0.0.1:{}/v1/models", ctx.blackthorn_port);
        return match client
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(mut resp) => {
                let code = resp.status().as_u16();
                match read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES) {
                    Ok(bytes) if (200..300).contains(&code) => {
                        let count = count_models_in_json(&bytes).unwrap_or(0);
                        ProviderProbeOutcome {
                            report: ProviderHealthReport {
                                ok: true,
                                summary: format!(
                                    "Blackthorn local policy SHA-256 matched & bridge reachable ({})",
                                    cloak_ui_kit::human_plural(count, "model", "models")
                                ),
                                detail: Some(format!(
                                    "Loopback 127.0.0.1:{} · Pinned Rekor #{} \
                                     (local SHA-256 check only)",
                                    ctx.blackthorn_port,
                                    format_thousands(ctx.blackthorn_rekor_index.max(0) as u64)
                                )),
                                stamp: ctx.stamp,
                            },
                            venice_live: None,
                            near_verified: false,
                            pearl_verified_host: None,
                            blackthorn_verified: true,
                            refresh_vault: false,
                        }
                    }
                    Ok(bytes) => fail(
                        format!(
                            "Policy SHA-256 matched, but loopback bridge returned {}",
                            extract_http_error_summary(code, &bytes)
                        ),
                        Some(url),
                    ),
                    Err(e) => fail(format!("Blackthorn bridge read error: {e}"), Some(url)),
                }
            }
            Err(e) => fail(
                "Policy SHA-256 matched, but Blackthorn loopback bridge is not running".into(),
                Some(format!("{url}: {}", redact_diagnostic_text(&e.to_string()))),
            ),
        };
    }

    if ctx.via_tor && ctx.tor_proxy.is_none() {
        return fail(
            "Tor routing is required, but no live managed Tor proxy is available".into(),
            Some("Requests stopped cleanly instead of falling back to direct HTTPS.".into()),
        );
    }

    if ctx.key == CloudProviderKey::Orbio {
        let orbio_path = ctx.data_dir.join("orbio-oauth.sealed");
        match read_bounded_regular_file_if_present(
            &orbio_path,
            MAX_VAULT_FILE_BYTES,
            "orbio-oauth.sealed",
        ) {
            Err(e) => {
                return fail(
                    "Orbio session file invalid".into(),
                    Some(redact_diagnostic_text(&e.to_string())),
                );
            }
            Ok(Some(_)) => {
                let oauth = OrbioOAuthManager::with_broker(
                    ctx.data_dir.clone(),
                    OrbioNetworkBroker::new(ctx.tor_proxy.clone()),
                );
                let st = oauth.status(ctx.stamp.effective_profile);
                if st.state == OrbioConnectionState::Connected {
                    return match oauth
                        .refresh_key_info(
                            ctx.stamp.effective_profile,
                            ctx.via_tor,
                            chrono::Utc::now(),
                        )
                        .await
                    {
                        Ok(info) => {
                            let mut parts = Vec::new();
                            if let Some(bal) =
                                info.balance_usd.filter(|b| b.is_finite() && *b >= 0.0)
                            {
                                parts.push(format!("Balance ${bal:.2}"));
                            }
                            if let Some(used) =
                                info.usage_usd.filter(|u| u.is_finite() && *u >= 0.0)
                            {
                                parts.push(format!("Used ${used:.2}"));
                            }
                            if !info.scopes.is_empty() {
                                parts.push(format!("Scopes: {}", info.scopes.join(", ")));
                            }
                            ProviderProbeOutcome {
                                report: ProviderHealthReport {
                                    ok: true,
                                    summary: "Orbio OAuth session & balance verified".into(),
                                    detail: (!parts.is_empty()).then(|| parts.join(" · ")),
                                    stamp: ctx.stamp,
                                },
                                venice_live: None,
                                near_verified: false,
                                pearl_verified_host: None,
                                blackthorn_verified: false,
                                refresh_vault: true,
                            }
                        }
                        Err(e) => fail(
                            "Orbio live balance check failed".into(),
                            Some(redact_diagnostic_text(&e.to_string())),
                        ),
                    };
                }
            }
            Ok(None) => {}
        }
    }

    let api_key = match load_provider_key_readonly(&ctx.data_dir, ctx.route_id) {
        Ok(k) => k,
        Err(e) => return fail("Vault read failed".into(), Some(e)),
    };

    let tor = TorSocksResolver::new(ctx.tor_proxy.clone());
    let client = match tor.build_http_client(
        ctx.via_tor,
        Duration::from_secs(12),
        Some("Regents-Cloak-Desktop/1.0"),
        "Start Tor before probing this provider over Tor.",
        |e| e,
        |e| redact_diagnostic_text(&e),
    ) {
        Ok(c) => c,
        Err(e) => return fail("Transport setup blocked".into(), Some(e)),
    };

    let route_via = pick(ctx.via_tor, "via Tor", "direct HTTPS");
    match ctx.key {
        CloudProviderKey::OpenRouter => {
            if let Some(key) = api_key {
                let url = "https://openrouter.ai/api/v1/key";
                return match client
                    .get(url)
                    .bearer_auth(key.as_str())
                    .header("Accept", "application/json")
                    .send()
                    .await
                {
                    Ok(mut resp) => {
                        let code = resp.status().as_u16();
                        match read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES) {
                            Ok(bytes) if (200..300).contains(&code) => {
                                let (summary, detail) = serde_json::from_slice::<Value>(&bytes)
                                    .map(|v| parse_openrouter_key_summary(&v))
                                    .unwrap_or_else(|_| {
                                        ("OpenRouter key verified (HTTP 200)".into(), None)
                                    });
                                ProviderProbeOutcome {
                                    report: ProviderHealthReport {
                                        ok: true,
                                        summary: format!("{summary} ({route_via})"),
                                        detail,
                                        stamp: ctx.stamp,
                                    },
                                    venice_live: None,
                                    near_verified: false,
                                    pearl_verified_host: None,
                                    blackthorn_verified: false,
                                    refresh_vault: false,
                                }
                            }
                            Ok(bytes) => {
                                fail(extract_http_error_summary(code, &bytes), Some(url.into()))
                            }
                            Err(e) => fail(format!("OpenRouter read error: {e}"), None),
                        }
                    }
                    Err(e) => fail(
                        "OpenRouter health check failed".into(),
                        Some(redact_diagnostic_text(&e.to_string())),
                    ),
                };
            }
        }
        CloudProviderKey::Venice => {
            if let Some(key) = api_key {
                let url = "https://api.venice.ai/api/v1/api_keys/rate_limits";
                return match client
                    .get(url)
                    .bearer_auth(key.as_str())
                    .header("Accept", "application/json")
                    .send()
                    .await
                {
                    Ok(mut resp) => {
                        let code = resp.status().as_u16();
                        match read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES) {
                            Ok(bytes) if (200..300).contains(&code) => {
                                let Some((live, access_permitted)) =
                                    parse_venice_rate_limits_body(&bytes, ctx.via_tor, ctx.stamp)
                                else {
                                    return fail(
                                        "Venice rate-limits response was unreadable JSON".into(),
                                        Some(url.into()),
                                    );
                                };
                                let detail = format!(
                                    "DIEM: {} · USD: {} · {} rate limit(s)",
                                    live.diem_balance.as_deref().unwrap_or("—"),
                                    live.usd_balance.as_deref().unwrap_or("—"),
                                    live.rates.len()
                                );
                                let summary = if access_permitted {
                                    format!("Venice API key & rate limits synced ({route_via})")
                                } else {
                                    format!(
                                        "Venice API key restricted (accessPermitted=false, \
                                         {route_via})"
                                    )
                                };
                                ProviderProbeOutcome {
                                    report: ProviderHealthReport {
                                        ok: access_permitted,
                                        summary,
                                        detail: Some(detail),
                                        stamp: ctx.stamp,
                                    },
                                    venice_live: Some(live),
                                    near_verified: false,
                                    pearl_verified_host: None,
                                    blackthorn_verified: false,
                                    refresh_vault: false,
                                }
                            }
                            Ok(bytes) => {
                                fail(extract_http_error_summary(code, &bytes), Some(url.into()))
                            }
                            Err(e) => fail(format!("Venice read error: {e}"), None),
                        }
                    }
                    Err(e) => fail(
                        "Venice balance check failed".into(),
                        Some(redact_diagnostic_text(&e.to_string())),
                    ),
                };
            }
        }
        CloudProviderKey::OpenGradient => {
            let tees_res = fetch_active_tees(
                &client,
                OG_REGISTRY_RPC_URL,
                OG_TEE_REGISTRY_ADDRESS,
                OG_DEFAULT_EXCLUDED_TEE_IDS,
            )
            .await;
            let wallet_addr = load_wallet_address_readonly(&ctx.data_dir, WalletKind::OpenGradient);
            let opg_res = match wallet_addr.as_deref() {
                Some(addr) => {
                    Some(fetch_opg_wallet_status(&client, OG_BASE_MAINNET_RPC, addr).await)
                }
                None => None,
            };
            return match tees_res {
                Ok(tees) => {
                    let mut parts = vec![format!("{} active TEE(s) on-chain", tees.len())];
                    match opg_res {
                        Some(Ok(opg)) => {
                            parts.push(format!("OPG: {}", opg.opg_balance_display));
                            parts.push(format!("Permit2: {}", opg.permit2_allowance_display));
                        }
                        Some(Err(e)) => {
                            parts.push(format!(
                                "Base OPG error: {}",
                                redact_diagnostic_text(&e.to_string())
                            ));
                        }
                        None => {}
                    }
                    let ok = !tees.is_empty();
                    let summary = if ok {
                        format!("OpenGradient TEE registry reachable ({route_via})")
                    } else {
                        format!("OpenGradient TEE registry returned 0 active TEEs ({route_via})")
                    };
                    ProviderProbeOutcome {
                        report: ProviderHealthReport {
                            ok,
                            summary,
                            detail: Some(parts.join(" · ")),
                            stamp: ctx.stamp,
                        },
                        venice_live: None,
                        near_verified: false,
                        pearl_verified_host: None,
                        blackthorn_verified: false,
                        refresh_vault: false,
                    }
                }
                Err(e) => fail(
                    "OpenGradient TEE registry check failed".into(),
                    Some(redact_diagnostic_text(&e.to_string())),
                ),
            };
        }
        CloudProviderKey::Near => {
            let base = ctx.base_url.trim_end_matches('/');
            let model = ctx
                .near_model_hint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_NEAR_ATTEST_MODEL);
            let nonce = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            let att_url = format!(
                "{base}/attestation/report?model={}&provider=near&signing_algo=ed25519\
                 &include_tls_fingerprint=true&nonce={nonce}",
                percent_encode_query_component(model)
            );
            let mut req = client
                .get(&att_url)
                .header("Accept", "application/json")
                .header("x-no-aliasing", "true");
            if let Some(ref key) = api_key {
                req = req.bearer_auth(key.as_str());
            }
            return match req.send().await {
                Ok(mut resp) => {
                    let code = resp.status().as_u16();
                    match read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES) {
                        Ok(bytes) if (200..300).contains(&code) => {
                            let valid =
                                serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| {
                                    let has_quote = v
                                        .get("intel_quote")
                                        .or_else(|| v.get("nvidia_payload"))
                                        .or_else(|| v.get("signing_address"))
                                        .or_else(|| v.pointer("/model_attestations/0"))
                                        .is_some();
                                    let signer = v
                                        .get("signing_address")
                                        .and_then(Value::as_str)
                                        .map(|s| middle_truncate(s, 20));
                                    has_quote.then_some(signer)
                                });
                            if let Some(signer) = valid {
                                let detail = match signer {
                                    Some(s) => format!(
                                        "Enclave signer {s} · model {model} \
                                         (full TDX/Ed25519 appraisal runs in cloak-near)"
                                    ),
                                    None => format!(
                                        "model {model} (full TDX/Ed25519 appraisal runs in \
                                         cloak-near)"
                                    ),
                                };
                                ProviderProbeOutcome {
                                    report: ProviderHealthReport {
                                        ok: true,
                                        summary: format!(
                                            "NEAR Stage 1 attestation report received ({route_via})"
                                        ),
                                        detail: Some(detail),
                                        stamp: ctx.stamp,
                                    },
                                    venice_live: None,
                                    near_verified: true,
                                    pearl_verified_host: None,
                                    blackthorn_verified: false,
                                    refresh_vault: false,
                                }
                            } else {
                                fail(
                                    "NEAR attestation response missing enclave quote fields".into(),
                                    Some(format!("model {model}")),
                                )
                            }
                        }
                        Ok(bytes) => fail(
                            extract_http_error_summary(code, &bytes),
                            Some(format!("model {model}")),
                        ),
                        Err(e) => fail(format!("NEAR attestation read error: {e}"), None),
                    }
                }
                Err(e) => fail(
                    "NEAR attestation endpoint unreachable".into(),
                    Some(redact_diagnostic_text(&e.to_string())),
                ),
            };
        }
        _ => {}
    }

    let base = if ctx.key == CloudProviderKey::Orbio {
        ORBIO_API_V1_BASE.to_owned()
    } else {
        ctx.base_url.trim_end_matches('/').to_owned()
    };
    if base.is_empty() {
        return fail("No endpoint URL configured for this provider".into(), None);
    }
    let models_url = format!("{base}/models");
    let mut req = client.get(&models_url).header("Accept", "application/json");
    let had_key = api_key.is_some();
    if let Some(ref key) = api_key {
        req = req.bearer_auth(key.as_str());
    }
    match req.send().await {
        Ok(mut resp) => {
            let code = resp.status().as_u16();
            match read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES) {
                Ok(bytes) if (200..300).contains(&code) => {
                    let count = count_models_in_json(&bytes);
                    let pearl_host = (ctx.key == CloudProviderKey::Pearl)
                        .then(|| extract_https_host(&base))
                        .flatten();
                    let auth_note = pick(had_key, "authenticated", "unauthenticated probe");
                    let summary = match count {
                        Some(n) => format!(
                            "{} reachable · {n} live models ({auth_note}, {route_via})",
                            ctx.key.short_label()
                        ),
                        None => format!(
                            "{} reachable · HTTP {code} ({auth_note}, {route_via})",
                            ctx.key.short_label()
                        ),
                    };
                    ProviderProbeOutcome {
                        report: ProviderHealthReport {
                            ok: true,
                            summary,
                            detail: Some(models_url),
                            stamp: ctx.stamp,
                        },
                        venice_live: None,
                        near_verified: false,
                        pearl_verified_host: pearl_host,
                        blackthorn_verified: false,
                        refresh_vault: false,
                    }
                }
                Ok(bytes) => fail(extract_http_error_summary(code, &bytes), Some(models_url)),
                Err(e) => fail(format!("Provider read error: {e}"), Some(models_url)),
            }
        }
        Err(e) => fail(
            format!("{} endpoint unreachable", ctx.key.short_label()),
            Some(redact_diagnostic_text(&e.to_string())),
        ),
    }
}

fn attested_shell(
    provider: &str,
    tor_blocked: bool,
    verified: bool,
    head: (&str, &str, &str),
    group_id: &'static str,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let tone = if verified {
        NoticeTone::LiveGreen
    } else {
        NoticeTone::InfoBlue
    };
    col()
        .when(tor_blocked, |el| el.child(tor_blocked_banner(provider, cx)))
        .child(banner(tone, pick(verified, head.0, head.1), head.2, cx))
        .child(grouped_rows(group_id, rows, cx))
}

fn tor_blocked_banner(provider: &str, cx: &App) -> Div {
    banner(
        NoticeTone::SecurityOrange,
        format!("{provider} Tor routing enabled, but Tor is stopped"),
        "Requests stop cleanly instead of falling back to direct HTTPS.",
        cx,
    )
}

fn pearl_draft_text(ui: &CloudUiState, cx: &App) -> String {
    ui.pearl_url_input
        .as_ref()
        .map(|i| i.read(cx).value().to_string())
        .unwrap_or_else(|| ui.pearl_custom_url_draft.clone())
}

type StaticKvRow = (&'static str, &'static str, &'static str);

fn static_provider_rows(
    key: CloudProviderKey,
    stamp: CloudPostureStamp,
    ui: &CloudUiState,
) -> Option<(&'static str, Vec<StaticKvRow>)> {
    use CloudProviderKey as K;
    Some(match key {
        K::Zkapi => (
            "zkapi-panel",
            vec![
                (
                    "Tor circuit requirement",
                    "zkAPI unconditionally requires Tor; never falls back to direct HTTPS.",
                    pick(stamp.tor_available, "Tor ready", "Tor stopped (blocked)"),
                ),
                (
                    "Unlinkable ETH ticket pool",
                    "Each prompt spends a fresh one-time ZK ticket with zero account linkage.",
                    "Auto-withdraw 3d pre-expiry",
                ),
            ],
        ),
        K::Phala => (
            "phala-panel",
            vec![(
                "Attested Gateway & Signed Per-Reply Receipts",
                "Cloak verifies Phala gateway hardware locally and checks a signed receipt per reply; ZDR is contractual.",
                "ACI Verified",
            )],
        ),
        K::Boundless => (
            "boundless-panel",
            vec![(
                "Tempo MPP Channel (Chain 4217 · USDC.e)",
                "Accountless pay-per-prompt; Tempo channel/wallet remains linkable and turns are non-cancellable once accepted.",
                pick(ui.terms_accepted, "Terms accepted", "Accept Terms Gate"),
            )],
        ),
        K::DeepInfra => (
            "deepinfra-panel",
            vec![(
                "DeepInfra Direct API",
                "Direct hosted models document ZDR with exceptions; third-party models are excluded and not filtered automatically.",
                "Direct HTTPS",
            )],
        ),
        K::AkashMl => (
            "akashml-panel",
            vec![(
                "AkashML Managed Credits",
                "Transient inputs carry up to a 30-day error-log retention exception (not strict ZDR). No AKT wallet required.",
                "Direct HTTPS",
            )],
        ),
        _ => return None,
    })
}

impl WorkspaceWindow {
    fn live_cloud_stamp(&self, st: &CloudUiState, cx: &Context<Self>) -> CloudPostureStamp {
        let s = self.session.read(cx);
        let eff = if s.offline_session_enforced {
            SecurityProfile::LocalOnly
        } else {
            s.security_profile
        };
        st.live_stamp(
            s.policy_epoch,
            s.service_generation,
            eff,
            s.offline_session_enforced,
            s.tor_available,
        )
    }

    fn live_cloud_ctx(&self, cx: &mut Context<Self>) -> (CloudUiState, CloudPostureStamp) {
        let snap = cx
            .default_global::<CloudSphereGlobal>()
            .read_for(&self.window_id);
        let live = self.live_cloud_stamp(&snap, cx);
        (snap, live)
    }

    fn cloud_sw(
        &self,
        id: &'static str,
        title: &'static str,
        sub: &'static str,
        checked: bool,
        mutate: fn(&mut CloudUiState, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        switch_row(
            title,
            sub,
            (id, checked, false),
            cx.listener(move |this, v: &bool, _, cx| {
                this.update_cloud_ui(cx, |st| mutate(st, *v));
            }),
            cx,
        )
    }

    fn cloud_tor_sw(
        &self,
        id: &'static str,
        title: &'static str,
        sub: &'static str,
        checked: bool,
        on_toggle: fn(&mut CloudUiState, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        switch_row(
            title,
            sub,
            (id, checked, false),
            cx.listener(move |this, v: &bool, _, cx| {
                this.update_cloud_ui(cx, |st| {
                    on_toggle(st, *v);
                    st.refresh_generation = st.refresh_generation.saturating_add(1);
                });
            }),
            cx,
        )
    }

    fn cloud_ch<T: Copy + PartialEq + 'static>(
        &self,
        title: &'static str,
        sub: impl Into<SharedString>,
        spec: (&'static str, &[(T, &'static str)], T),
        mutate: fn(&mut CloudUiState, T),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (wid, weak) = (self.window_id.clone(), cx.weak_entity());
        row_sub(
            title,
            sub,
            choice_strip(spec.0, spec.1, spec.2, move |val, _, cx| {
                mutate(
                    cx.default_global::<CloudSphereGlobal>().entry_mut(&wid),
                    val,
                );
                let _ = weak.update(cx, |_, cx| cx.notify());
            }),
            cx,
        )
    }

    pub(super) fn ensure_cloud_session_observer(&self, cx: &mut Context<Self>) {
        let locked = self.session.read(cx).locked;
        let already_bound = cx
            .try_global::<CloudSphereGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .is_some_and(|st| st.session_observer_bound);
        if !already_bound {
            let sub = cx.observe(&self.session, |this, s, cx| {
                let snap = s.read(cx).clone();
                let eff = if snap.offline_session_enforced {
                    SecurityProfile::LocalOnly
                } else {
                    snap.security_profile
                };
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                let prev_locked = st.last_observed_locked;
                let mut changed = false;
                if st.needs_reconcile(
                    snap.policy_epoch,
                    snap.service_generation,
                    eff,
                    snap.offline_session_enforced,
                    snap.tor_available,
                ) {
                    st.reconcile_posture_persistent(
                        snap.policy_epoch,
                        snap.service_generation,
                        eff,
                        snap.offline_session_enforced,
                        snap.tor_available,
                    );
                    changed = true;
                }
                if snap.locked {
                    let dirty = prev_locked != Some(true)
                        || !st.provider_key_inputs.is_empty()
                        || st.vault_passphrase_input.is_some()
                        || st.vault_confirm_input.is_some()
                        || st.openrouter_pending_pkce.is_some()
                        || st.orbio_auth_url.is_some();
                    if dirty {
                        st.on_session_locked();
                        changed = true;
                    }
                } else if prev_locked != Some(false) {
                    if prev_locked == Some(true) {
                        st.vault_snapshot.loaded = false;
                    }
                    st.last_observed_locked = Some(false);
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            });
            let g = cx.default_global::<CloudSphereGlobal>();
            let st = g.entry_mut(&self.window_id);
            st.session_observer_bound = true;
            st.last_observed_locked = Some(locked);
            g.add_subscription(&self.window_id, sub);
        }
        if locked {
            let needs_clear = cx
                .try_global::<CloudSphereGlobal>()
                .and_then(|g| g.0.windows.get(&self.window_id))
                .is_some_and(|st| {
                    st.last_observed_locked != Some(true)
                        || !st.provider_key_inputs.is_empty()
                        || st.vault_passphrase_input.is_some()
                        || st.vault_confirm_input.is_some()
                        || st.openrouter_pending_pkce.is_some()
                        || st.orbio_auth_url.is_some()
                });
            if needs_clear {
                cx.default_global::<CloudSphereGlobal>()
                    .entry_mut(&self.window_id)
                    .on_session_locked();
            }
        }
    }

    pub(super) fn trigger_cloud_vault_scan(&self, force: bool, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let profile = self.session.read(cx).security_profile;
        let data_dir = self.service.data_dir();
        let scan_gen = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            if !force && st.vault_scan_busy {
                return;
            }
            st.vault_scan_gen = st.vault_scan_gen.saturating_add(1);
            st.vault_scan_busy = true;
            st.vault_scan_gen
        };
        cx.spawn(async move |weak, cx| {
            let snap = cx
                .background_executor()
                .spawn(async move { inspect_credentials_vault_readonly(&data_dir, profile) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.vault_scan_gen != scan_gen {
                    return;
                }
                st.vault_scan_busy = false;
                if locked {
                    return;
                }
                st.vault_snapshot = snap;
                cx.notify();
            });
        })
        .detach();
    }

    fn save_provider_key_action(
        &self,
        route_id: &'static str,
        raw_key: SecretBuf,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice("Unlock Cloak before saving provider API keys.", stamp);
            });
        }
        let data_dir = self.service.data_dir();
        let svc = self.service.clone();
        let profile = self.session.read(cx).security_profile;
        let op_gen = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.provider_key_gen = st.provider_key_gen.saturating_add(1);
            st.provider_key_busy = true;
            st.provider_key_gen
        };
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let masked = save_provider_api_key_in(&data_dir, route_id, raw_key)?;
                    svc.door_gateway_reload_credentials();
                    let snap = inspect_credentials_vault_readonly(&data_dir, profile);
                    Ok::<(String, ProviderVaultSnapshot), String>((masked, snap))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live = {
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .read_for(&this.window_id);
                    this.live_cloud_stamp(&st, cx)
                };
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_key_gen != op_gen {
                    return;
                }
                st.provider_key_busy = false;
                if locked {
                    return cx.notify();
                }
                match res {
                    Ok((masked, snap)) => {
                        st.vault_snapshot = snap;
                        st.set_notice(
                            format!(
                                "Saved {route_id} API key ({masked}) to encrypted SecretStore."
                            ),
                            live,
                        );
                    }
                    Err(err) => {
                        st.set_notice(format!("Could not save {route_id} API key: {err}"), live);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_provider_key_action(
        &self,
        route_id: &'static str,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice("Unlock Cloak before clearing provider API keys.", stamp);
            });
        }
        let data_dir = self.service.data_dir();
        let svc = self.service.clone();
        let profile = self.session.read(cx).security_profile;
        let op_gen = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.provider_key_gen = st.provider_key_gen.saturating_add(1);
            st.provider_key_busy = true;
            st.provider_key_gen
        };
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    clear_provider_api_key_in(&data_dir, route_id)?;
                    svc.door_gateway_reload_credentials();
                    Ok::<ProviderVaultSnapshot, String>(inspect_credentials_vault_readonly(
                        &data_dir, profile,
                    ))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live = {
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .read_for(&this.window_id);
                    this.live_cloud_stamp(&st, cx)
                };
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_key_gen != op_gen {
                    return;
                }
                st.provider_key_busy = false;
                if locked {
                    return cx.notify();
                }
                match res {
                    Ok(snap) => {
                        st.vault_snapshot = snap;
                        st.venice_live = if route_id == "venice" {
                            None
                        } else {
                            st.venice_live.clone()
                        };
                        st.set_notice(
                            format!("Removed {route_id} API key from encrypted SecretStore."),
                            live,
                        );
                    }
                    Err(err) => {
                        st.set_notice(format!("Could not remove {route_id} API key: {err}"), live);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_provider_health_probe(
        &self,
        key: CloudProviderKey,
        base_url: String,
        near_model_hint: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.ensure_cloud_session_observer(cx);
        let (snap_ui, live) = self.live_cloud_ctx(cx);
        if self.session.read(cx).locked {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice(
                    "Unlock Cloak before running live provider health checks.",
                    live,
                );
            });
        }
        if live.offline || live.effective_profile == SecurityProfile::LocalOnly {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice(
                    "Blocked by Local only or Offline Session (0 bytes sent).",
                    live,
                );
            });
        }
        if !is_cloud_tab_allowed(
            CloudTab::Provider(key),
            live.effective_profile,
            live.offline,
        ) {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice(
                    "This provider is not allowed under the active Security Profile.",
                    live,
                );
            });
        }
        let route_id = provider_vault_route_id(key, &snap_ui);
        let data_dir = self.service.data_dir();
        let via_tor = snap_ui.provider_uses_tor(key, live.effective_profile);
        let tor_proxy = discover_live_tor_proxy_in(&data_dir, live.tor_available);
        let chutes_e2ee = snap_ui.chutes_e2ee_enabled;
        let blackthorn_port = snap_ui.blackthorn_loopback_port;
        let blackthorn_rekor_index = snap_ui.blackthorn_rekor_index;

        let (op_gen, abort_slot) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.provider_health_abort.abort_now();
            st.provider_health_gen = st.provider_health_gen.saturating_add(1);
            st.provider_health_busy = Some(key);
            (st.provider_health_gen, st.provider_health_abort.clone())
        };
        cx.notify();

        let (tx, rx) = smol::channel::bounded(1);
        let probe_ctx = ProviderProbeContext {
            key,
            route_id,
            base_url,
            data_dir,
            stamp: live,
            via_tor,
            tor_proxy,
            chutes_e2ee_enabled: chutes_e2ee,
            blackthorn_port,
            blackthorn_rekor_index,
            near_model_hint,
        };
        let join = self.service.runtime_bridge().spawn(async move {
            let out = probe_provider_health_live(probe_ctx).await;
            let _ = tx.send(out).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(out) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let (cur_ui, now_live) = this.live_cloud_ctx(cx);
                let _ = cur_ui;
                let locked = this.session.read(cx).locked;
                let refresh_vault = out.refresh_vault;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_health_gen != op_gen {
                    return;
                }
                st.provider_health_abort.disarm();
                st.provider_health_busy = None;
                if locked
                    || now_live != live
                    || now_live.offline
                    || now_live.effective_profile == SecurityProfile::LocalOnly
                {
                    return cx.notify();
                }
                if let Some(venice) = out.venice_live {
                    st.venice_live = Some(venice);
                }
                if key == CloudProviderKey::Near {
                    st.near_proof_verified_stamp = out.near_verified.then_some(now_live);
                    if out.near_verified {
                        st.near_proof_inspector_open = true;
                    }
                }
                if key == CloudProviderKey::Pearl {
                    if let Some(host) = out.pearl_verified_host {
                        st.pearl_residency_verified_host = Some(host);
                        st.pearl_residency_verified_stamp = Some(now_live);
                    } else {
                        st.pearl_residency_verified_host = None;
                        st.pearl_residency_verified_stamp = None;
                    }
                }
                if key == CloudProviderKey::Blackthorn {
                    st.blackthorn_policy_verified_stamp =
                        out.blackthorn_verified.then_some(now_live);
                    if out.blackthorn_verified {
                        st.blackthorn_verify_details_open = true;
                    }
                }
                if st.active_tab == CloudTab::Provider(key) {
                    st.set_notice(out.report.summary.clone(), now_live);
                }
                st.provider_health.insert(key, out.report);
                cx.notify();
                if refresh_vault {
                    this.trigger_cloud_vault_scan(true, cx);
                }
            });
        })
        .detach();
    }

    fn start_orbio_oauth_action(&self, cx: &mut Context<Self>) {
        let (_, live) = self.live_cloud_ctx(cx);
        if self.session.read(cx).locked {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice("Unlock Cloak before connecting Orbio OAuth.", live);
            });
        }
        if live.offline || live.effective_profile != SecurityProfile::PrivateCloud {
            return self.update_cloud_ui(cx, |st| {
                st.set_notice(
                    "Orbio OAuth requires Private cloud with Offline Session off.",
                    live,
                );
            });
        }
        let data_dir = self.service.data_dir();
        let (op_gen, abort_slot) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.provider_health_abort.abort_now();
            st.provider_health_gen = st.provider_health_gen.saturating_add(1);
            st.provider_health_busy = Some(CloudProviderKey::Orbio);
            (st.provider_health_gen, st.provider_health_abort.clone())
        };
        cx.notify();

        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let oauth = OrbioOAuthManager::new(data_dir);
            let res = oauth
                .start_oauth(
                    SecurityProfile::PrivateCloud,
                    ORBIO_MAC_REDIRECT_URI,
                    &[],
                    chrono::Utc::now(),
                )
                .await
                .map(|p| p.auth_url)
                .map_err(|e| redact_diagnostic_text(&e.to_string()));
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let (_, now_live) = this.live_cloud_ctx(cx);
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_health_gen != op_gen {
                    return;
                }
                st.provider_health_abort.disarm();
                st.provider_health_busy = None;
                if now_live != live || locked {
                    return cx.notify();
                }
                match res {
                    Ok(auth_url) => {
                        st.orbio_auth_url = Some(StampedNote {
                            text: auth_url,
                            stamp: now_live,
                        });
                        st.orbio_pkce_status = Some(StampedNote {
                            text: concat!(
                                "Orbio PKCE S256 session started; open the auth link in your ",
                                "browser, then click Complete Callback."
                            )
                            .into(),
                            stamp: now_live,
                        });
                    }
                    Err(err) => {
                        st.orbio_pkce_status = Some(StampedNote {
                            text: format!("Could not start Orbio OAuth: {err}"),
                            stamp: now_live,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn complete_orbio_oauth_action(&self, cx: &mut Context<Self>) {
        let (snap_ui, live) = self.live_cloud_ctx(cx);
        if self.session.read(cx).locked
            || live.offline
            || live.effective_profile != SecurityProfile::PrivateCloud
        {
            return;
        }
        let Some(cb) = self.service.take_pending_oauth_callback("orbio") else {
            return self.update_cloud_ui(cx, |st| {
                st.orbio_pkce_status = Some(StampedNote {
                    text: "No pending cloak://oauth/orbio/callback handoff in memory.".into(),
                    stamp: live,
                });
            });
        };
        if let Some(err) = cb.error() {
            let desc = cb
                .error_description()
                .map(|d| format!(": {}", redact_diagnostic_text(d)))
                .unwrap_or_default();
            return self.update_cloud_ui(cx, |st| {
                st.orbio_pkce_status = Some(StampedNote {
                    text: format!(
                        "Orbio OAuth returned error '{}'{}",
                        redact_diagnostic_text(err),
                        desc
                    ),
                    stamp: live,
                });
            });
        }
        let (Some(code), Some(state)) =
            (cb.code().map(str::to_owned), cb.state().map(str::to_owned))
        else {
            return self.update_cloud_ui(cx, |st| {
                st.orbio_pkce_status = Some(StampedNote {
                    text: "Orbio OAuth callback was missing required code or state.".into(),
                    stamp: live,
                });
            });
        };
        let iss = cb.iss().map(str::to_owned);
        let via_tor = snap_ui.orbio_tor;
        let data_dir = self.service.data_dir();
        let tor_proxy = discover_live_tor_proxy_in(&data_dir, live.tor_available);
        if via_tor && tor_proxy.is_none() {
            return self.update_cloud_ui(cx, |st| {
                st.orbio_pkce_status = Some(StampedNote {
                    text: "Orbio Tor routing is enabled, but Tor is stopped; callback exchange blocked.".into(),
                    stamp: live,
                });
            });
        }
        let (op_gen, abort_slot) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.provider_health_abort.abort_now();
            st.provider_health_gen = st.provider_health_gen.saturating_add(1);
            st.provider_health_busy = Some(CloudProviderKey::Orbio);
            (st.provider_health_gen, st.provider_health_abort.clone())
        };
        cx.notify();

        let reload_tx = self.spawn_deferred_credential_reload(cx);
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let oauth =
                OrbioOAuthManager::with_broker(data_dir, OrbioNetworkBroker::new(tor_proxy));
            let res = oauth
                .complete_oauth(
                    SecurityProfile::PrivateCloud,
                    &state,
                    &code,
                    iss.as_deref(),
                    via_tor,
                    chrono::Utc::now(),
                )
                .await
                .map(|status| {
                    format!(
                        "Orbio connected ({} granted).",
                        cloak_ui_kit::human_plural(status.granted_scopes.len(), "scope", "scopes")
                    )
                })
                .map_err(|e| redact_diagnostic_text(&e.to_string()));
            if res.is_ok() {
                let _ = reload_tx.try_send(());
            }
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let (_, now_live) = this.live_cloud_ctx(cx);
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_health_gen != op_gen {
                    return;
                }
                st.provider_health_abort.disarm();
                st.provider_health_busy = None;
                if now_live != live || locked {
                    return cx.notify();
                }
                match res {
                    Ok(msg) => {
                        st.orbio_auth_url = None;
                        st.orbio_pkce_status = Some(StampedNote {
                            text: msg.clone(),
                            stamp: now_live,
                        });
                        if st.active_tab == CloudTab::Provider(CloudProviderKey::Orbio) {
                            st.set_notice(msg, now_live);
                        }
                        cx.notify();
                        this.trigger_cloud_vault_scan(true, cx);
                    }
                    Err(err) => {
                        st.orbio_pkce_status = Some(StampedNote {
                            text: format!("Orbio token exchange failed: {err}"),
                            stamp: now_live,
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn disconnect_orbio_oauth_action(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let data_dir = self.service.data_dir();
        let (op_gen, abort_slot) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.provider_health_abort.abort_now();
            st.provider_health_gen = st.provider_health_gen.saturating_add(1);
            st.provider_health_busy = Some(CloudProviderKey::Orbio);
            (st.provider_health_gen, st.provider_health_abort.clone())
        };
        cx.notify();

        let reload_tx = self.spawn_deferred_credential_reload(cx);
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let oauth = OrbioOAuthManager::new(data_dir);
            let res = oauth
                .disconnect_local()
                .await
                .map_err(|e| redact_diagnostic_text(&e.to_string()));
            if res.is_ok() {
                let _ = reload_tx.try_send(());
            }
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let (_, now_live) = this.live_cloud_ctx(cx);
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_health_gen != op_gen {
                    return;
                }
                st.provider_health_abort.disarm();
                st.provider_health_busy = None;
                if locked {
                    return cx.notify();
                }
                st.orbio_auth_url = None;
                st.orbio_pkce_status = Some(StampedNote {
                    text: match res {
                        Ok(()) => "Cleared local Orbio rotating OAuth session.".into(),
                        Err(e) => format!("Could not disconnect Orbio locally: {e}"),
                    },
                    stamp: now_live,
                });
                cx.notify();
                this.trigger_cloud_vault_scan(true, cx);
            });
        })
        .detach();
    }

    fn start_openrouter_pkce_action(&self, cx: &mut Context<Self>) {
        let (_, live) = self.live_cloud_ctx(cx);
        if self.session.read(cx).locked
            || live.offline
            || live.effective_profile != SecurityProfile::PrivateCloud
        {
            return;
        }
        let (verifier, challenge) = match cloak_core::regents_account::generate_pkce_pair() {
            Ok(pair) => pair,
            Err(err) => {
                return self.update_cloud_ui(cx, |st| {
                    st.openrouter_pkce_status = Some(StampedNote {
                        text: format!("PKCE generation failed: {err}"),
                        stamp: live,
                    });
                });
            }
        };
        let state = uuid::Uuid::new_v4().to_string();
        let auth_url = format!(
            "https://openrouter.ai/auth?callback_url=cloak%3A%2F%2Foauth%2Fopenrouter%2Fcallback\
             &code_challenge={challenge}&code_challenge_method=S256&state={state}"
        );
        let expires = chrono::Utc::now().timestamp() + 300;
        let pending = super::state::OpenRouterPendingPkce::new(auth_url, state, expires, verifier);
        self.update_cloud_ui(cx, |st| {
            if let Some(old) = st.openrouter_pending_pkce.take() {
                old.clear();
            }
            st.openrouter_pending_pkce = Some(pending);
            st.openrouter_pkce_status = Some(StampedNote {
                text: "OpenRouter PKCE S256 ready (5m TTL); copy the auth link, finish in browser, then click Exchange Callback.".into(),
                stamp: live,
            });
        });
    }

    /// Detached off-Tokio listener so `door_gateway_reload_credentials` still runs if the window
    /// entity drops after a Tokio OAuth/PKCE task commits credentials to disk.
    fn spawn_deferred_credential_reload(&self, cx: &Context<Self>) -> smol::channel::Sender<()> {
        let (tx, rx) = smol::channel::bounded(1);
        let svc = self.service.clone();
        cx.background_executor()
            .spawn(async move {
                if rx.recv().await.is_ok() {
                    svc.door_gateway_reload_credentials();
                }
            })
            .detach();
        tx
    }

    fn complete_openrouter_pkce_action(&self, cx: &mut Context<Self>) {
        let (snap_ui, live) = self.live_cloud_ctx(cx);
        if self.session.read(cx).locked
            || live.offline
            || live.effective_profile != SecurityProfile::PrivateCloud
        {
            return;
        }
        let Some(cb) = self.service.take_pending_oauth_callback("openrouter") else {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "No pending cloak://oauth/openrouter/callback handoff in memory.".into(),
                    stamp: live,
                });
            });
        };
        if let Some(err) = cb.error() {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pkce_status = Some(StampedNote {
                    text: format!("OpenRouter OAuth error: {}", redact_diagnostic_text(err)),
                    stamp: live,
                });
            });
        }
        let Some(code) = cb.code().map(str::to_owned) else {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "OpenRouter callback missing authorization code.".into(),
                    stamp: live,
                });
            });
        };
        let Some(pending) = snap_ui.openrouter_pending_pkce.clone() else {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "Start OpenRouter PKCE first so a matching verifier is active.".into(),
                    stamp: live,
                });
            });
        };
        if chrono::Utc::now().timestamp() >= pending.expires_at_unix {
            pending.clear();
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pending_pkce = None;
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "OpenRouter PKCE session expired; start a new link.".into(),
                    stamp: live,
                });
            });
        }
        if !verify_openrouter_callback_state(&pending.state, cb.state()) {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "OpenRouter PKCE state missing or mismatch — callback rejected.".into(),
                    stamp: live,
                });
            });
        }
        let data_dir = self.service.data_dir();
        let via_tor =
            snap_ui.provider_uses_tor(CloudProviderKey::OpenRouter, live.effective_profile);
        let tor_proxy = discover_live_tor_proxy_in(&data_dir, live.tor_available);
        if via_tor && tor_proxy.is_none() {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "Tor routing is required for OpenRouter, but Tor is stopped; callback exchange blocked."
                        .into(),
                    stamp: live,
                });
            });
        }
        let Some(verifier) = pending.take_verifier() else {
            return self.update_cloud_ui(cx, |st| {
                st.openrouter_pending_pkce = None;
                st.openrouter_pkce_status = Some(StampedNote {
                    text: "OpenRouter PKCE verifier already consumed; start a fresh link.".into(),
                    stamp: live,
                });
            });
        };

        let reload_tx = self.spawn_deferred_credential_reload(cx);
        let (op_gen, abort_slot) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.openrouter_pending_pkce = None;
            st.provider_health_abort.abort_now();
            st.provider_health_gen = st.provider_health_gen.saturating_add(1);
            st.provider_health_busy = Some(CloudProviderKey::OpenRouter);
            (st.provider_health_gen, st.provider_health_abort.clone())
        };
        cx.notify();

        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let tor = TorSocksResolver::new(tor_proxy);
            let res: Result<String, String> = async {
                let client = tor.build_http_client(
                    via_tor,
                    Duration::from_secs(12),
                    Some("Regents-Cloak-Desktop/1.0"),
                    "Start Tor before completing OpenRouter sign-in over Tor.",
                    |e| e,
                    |e| redact_diagnostic_text(&e),
                )?;
                let mut resp = client
                    .post("https://openrouter.ai/api/v1/auth/keys")
                    .header("Accept", "application/json")
                    .json(&json!({
                        "code": code,
                        "code_verifier": verifier.as_str(),
                        "code_challenge_method": "S256",
                    }))
                    .send()
                    .await
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
                let status = resp.status().as_u16();
                let bytes = read_http_body_bounded!(resp, MAX_CLOUD_HTTP_BYTES)?;
                if !(200..300).contains(&status) {
                    return Err(extract_http_error_summary(status, &bytes));
                }
                let parsed: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "OpenRouter key exchange returned unreadable JSON.".to_owned())?;
                let api_key = SecretBuf::new(
                    parsed
                        .get("key")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| "OpenRouter response missing key field.".to_owned())?
                        .to_owned(),
                );
                save_provider_api_key_in(&data_dir, "openrouter", api_key)
            }
            .await;
            if res.is_ok() {
                let _ = reload_tx.try_send(());
            }
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let (_, now_live) = this.live_cloud_ctx(cx);
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.provider_health_gen != op_gen {
                    return;
                }
                st.provider_health_abort.disarm();
                st.provider_health_busy = None;
                if now_live != live || locked {
                    return cx.notify();
                }
                match res {
                    Ok(masked) => {
                        let msg = format!(
                            "OpenRouter PKCE complete: saved key ({masked}) to encrypted SecretStore."
                        );
                        st.openrouter_pkce_status = Some(StampedNote {
                            text: msg.clone(),
                            stamp: now_live,
                        });
                        if st.active_tab == CloudTab::Provider(CloudProviderKey::OpenRouter) {
                            st.set_notice(msg, now_live);
                        }
                        cx.notify();
                        this.trigger_cloud_vault_scan(true, cx);
                    }
                    Err(err) => {
                        st.openrouter_pkce_status = Some(StampedNote {
                            text: format!("OpenRouter PKCE exchange failed: {err}"),
                            stamp: now_live,
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn render_provider_vault_and_health_group(
        &self,
        schema: &CloudProviderSchema,
        def_opt: Option<&ProviderDefinition>,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess_locked = self.session.read(cx).locked;
        let key = schema.key;
        let route_id = provider_vault_route_id(key, ui);
        let accepts_key = provider_accepts_api_key(key, def_opt);
        let saved_mask = ui.vault_snapshot.configured_keys.get(route_id).cloned();
        let wallet_addr = provider_wallet_kind(key)
            .and_then(|wk| ui.vault_snapshot.wallet_addresses.get(wk.title()).cloned());
        let health = ui
            .provider_health
            .get(&key)
            .filter(|r| r.stamp == stamp)
            .cloned();
        let probe_busy = ui.provider_health_busy == Some(key);
        let any_probe_busy = ui.provider_health_busy.is_some();
        let (base_url, pearl_endpoint_err) = if key == CloudProviderKey::Pearl {
            match ui.pearl_active_endpoint() {
                Ok(u) => (u, None),
                Err(err) => (String::new(), Some(err)),
            }
        } else {
            (
                def_opt.map(|d| d.base_url.clone()).unwrap_or_default(),
                None,
            )
        };
        let can_probe = !sess_locked
            && !stamp.offline
            && stamp.effective_profile != SecurityProfile::LocalOnly
            && pearl_endpoint_err.is_none()
            && is_cloud_tab_allowed(
                CloudTab::Provider(key),
                stamp.effective_profile,
                stamp.offline,
            )
            && !(ui.provider_uses_tor(key, stamp.effective_profile) && !stamp.tor_available);

        let vault_sub = if let Some(ref err) = ui.vault_snapshot.vault_error {
            format!("Vault read error: {err}")
        } else if key == CloudProviderKey::Orbio {
            let oauth_lbl = ui
                .vault_snapshot
                .orbio_oauth_state
                .as_deref()
                .unwrap_or("Disconnected");
            let bal = ui
                .vault_snapshot
                .orbio_balance_label
                .as_deref()
                .map(|b| format!(" · {b}"))
                .unwrap_or_default();
            let gw = saved_mask
                .as_deref()
                .map(|m| format!(" · Gateway key {m}"))
                .unwrap_or_default();
            format!(
                "OAuth: {oauth_lbl}{bal}{gw} · Backing: {}",
                ui.vault_snapshot.backing_label
            )
        } else {
            let mut parts = Vec::new();
            if accepts_key {
                parts.push(match saved_mask.as_deref() {
                    Some(m) => format!("API key {m} (shared with Chat & Agent runtime)"),
                    None => "No API key saved in encrypted SecretStore".into(),
                });
            }
            if let Some(ref addr) = wallet_addr {
                parts.push(format!("Wallet {}", middle_truncate(addr, 18)));
            }
            if key == CloudProviderKey::OpenGradient && ui.vault_snapshot.opengradient_auth_present
            {
                parts.push("OpenGradient CLI-auth session present".into());
            }
            if parts.is_empty() {
                parts.push(match def_opt.map(|d| d.auth_type) {
                    Some(ProviderAuthType::None) => "No API key required (loopback proxy)".into(),
                    Some(ProviderAuthType::ZkTicket) => {
                        "One-time unlinkable ETH ticket pool".into()
                    }
                    Some(ProviderAuthType::Wallet) => {
                        "Self-custodial wallet (none created yet)".into()
                    }
                    _ => "Managed via local encrypted SecretStore".into(),
                });
            }
            parts.push(format!("Backing: {}", ui.vault_snapshot.backing_label));
            parts.join(" · ")
        };

        let mut rows: Vec<AnyElement> = vec![action_row(
            format!("Encrypted SecretStore · route '{route_id}'"),
            vault_sub,
            (
                format!("cloud-vault-refresh-{}", key.id()),
                "Refresh Vault",
                Btn::Ghost,
                sess_locked || ui.provider_key_busy || ui.vault_scan_busy,
            ),
            cx.listener(|this, _, _, cx| this.trigger_cloud_vault_scan(true, cx)),
            cx,
        )];

        if accepts_key {
            let existing_inp = ui.provider_key_inputs.get(route_id).cloned();
            let key_controls = row_wrap()
                .gap_1()
                .child(btn(
                    format!("cloud-key-edit-{}", key.id()),
                    pick(
                        existing_inp.is_some(),
                        "Focus Key Field",
                        pick(saved_mask.is_some(), "Rotate API Key…", "Add API Key…"),
                    ),
                    Btn::Ghost,
                    sess_locked || ui.provider_key_busy,
                    cx.listener(move |this, _, window, cx| {
                        if this.session.read(cx).locked {
                            return;
                        }
                        let existing = cx
                            .default_global::<CloudSphereGlobal>()
                            .entry_mut(&this.window_id)
                            .provider_key_inputs
                            .get(route_id)
                            .cloned();
                        let inp = existing.unwrap_or_else(|| {
                            let created = cx.new(|cx| {
                                cloak_ui_kit::capped_input(
                                    window,
                                    cx,
                                    format!("Paste {route_id} API key…"),
                                    512,
                                )
                                .masked(true)
                            });
                            cx.default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .provider_key_inputs
                                .insert(route_id.to_owned(), created.clone());
                            created
                        });
                        let fh = inp.focus_handle(cx);
                        window.focus(&fh, cx);
                        cx.notify();
                    }),
                ))
                .when(saved_mask.is_some(), |row| {
                    row.child(btn(
                        format!("cloud-key-clear-{}", key.id()),
                        "Clear Key",
                        Btn::Danger,
                        sess_locked || ui.provider_key_busy,
                        cx.listener(move |this, _, window, cx| {
                            if let Some(inp) = cx
                                .default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .provider_key_inputs
                                .get(route_id)
                                .cloned()
                            {
                                inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                            }
                            let (_, live) = this.live_cloud_ctx(cx);
                            this.clear_provider_key_action(route_id, live, cx);
                        }),
                    ))
                });
            rows.push(row_sub(
                "Provider API Key (Masked)",
                pick(
                    sess_locked,
                    "Unlock Cloak to save or remove provider API keys.",
                    "Stored encrypted in credentials.enc (exact store read by live inference). Raw keys are never logged or displayed.",
                ),
                key_controls,
                cx,
            ));
            if let Some(inp) = existing_inp.filter(|_| !sess_locked) {
                let inp_for_save = inp.clone();
                let inp_for_cancel = inp.clone();
                rows.push(
                    v_flex()
                        .id(format!("cloud-key-editor-{}", key.id()))
                        .px_3()
                        .py_2()
                        .gap_1p5()
                        .child(
                            Input::new(&inp)
                                .id(format!("cloud-key-input-{}", key.id()))
                                .mask_toggle()
                                .w_full(),
                        )
                        .child(btn_pair(
                            btn(
                                format!("cloud-key-save-{}", key.id()),
                                pick(ui.provider_key_busy, "Saving…", "Save to SecretStore"),
                                Btn::Primary,
                                sess_locked || ui.provider_key_busy,
                                cx.listener(move |this, _, window, cx| {
                                    let raw =
                                        SecretBuf::new(inp_for_save.read(cx).value().to_string());
                                    inp_for_save.update(cx, |s, cx| {
                                        s.set_value(String::new(), window, cx);
                                    });
                                    let (_, live) = this.live_cloud_ctx(cx);
                                    this.save_provider_key_action(route_id, raw, live, cx);
                                }),
                            ),
                            act_btn(
                                format!("cloud-key-close-{}", key.id()),
                                "Close",
                                Btn::Ghost,
                                cx.listener(move |this, _, window, cx| {
                                    inp_for_cancel.update(cx, |s, cx| {
                                        s.set_value(String::new(), window, cx);
                                    });
                                    cx.default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .provider_key_inputs
                                        .remove(route_id);
                                    cx.notify();
                                }),
                            ),
                        ))
                        .into_any_element(),
                );
            }
        }

        let probe_sub = match &health {
            Some(r) => match &r.detail {
                Some(d) => format!("{} · {}", r.summary, end_truncate(d, 92)),
                None => r.summary.clone(),
            },
            None => {
                if let Some(ref err) = pearl_endpoint_err {
                    err.clone()
                } else {
                    let via = pick(
                        ui.provider_uses_tor(key, stamp.effective_profile),
                        "Tor circuit",
                        "direct HTTPS",
                    );
                    format!(
                        "Run a live off-UI-thread balance & endpoint check ({via}; blocked in \
                         Local only / Offline)."
                    )
                }
            }
        };
        let base_for_probe = base_url.clone();
        let near_hint = (key == CloudProviderKey::Near)
            .then(|| schema.models.first().map(|m| m.upstream_model_id.clone()))
            .flatten();
        let probe_btns = h_flex()
            .gap_1()
            .child(btn(
                format!("cloud-health-probe-{}", key.id()),
                pick(probe_busy, "Checking…", "Check Health & Balance"),
                Btn::Primary,
                !can_probe || any_probe_busy,
                cx.listener(move |this, _, _, cx| {
                    this.trigger_provider_health_probe(
                        key,
                        base_for_probe.clone(),
                        near_hint.clone(),
                        cx,
                    );
                }),
            ))
            .when(probe_busy, |row| {
                row.child(act_btn(
                    format!("cloud-health-cancel-{}", key.id()),
                    "Cancel",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let (_, live) = this.live_cloud_ctx(cx);
                        this.update_cloud_ui(cx, |st| {
                            st.abort_in_flight_network_ops();
                            st.set_notice("Cancelled live provider health check.", live);
                        });
                    }),
                ))
            });
        rows.push(row_sub(
            "Live Endpoint Health & Balance",
            probe_sub,
            probe_btns,
            cx,
        ));

        col()
            .when_some(health, |el, r| {
                let tone = if r.ok {
                    NoticeTone::LiveGreen
                } else {
                    NoticeTone::ErrorRed
                };
                el.child(banner(
                    tone,
                    r.summary,
                    r.detail
                        .unwrap_or_else(|| "Verified live against endpoint.".into()),
                    cx,
                ))
            })
            .child(grouped_rows(format!("vault-health-{}", key.id()), rows, cx))
    }

    pub(super) fn render_provider_detail(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        taxonomy: &EvaluatedPrivacyTaxonomy,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.ensure_cloud_session_observer(cx);
        if !self.session.read(cx).locked && !ui.vault_snapshot.loaded && !ui.vault_scan_busy {
            self.trigger_cloud_vault_scan(false, cx);
        }
        let dark = cx.theme().is_dark();
        let active_id = schema.key.active_route_id(ui.orbio_mode, ui.og_mode);
        let def_opt = schema.route_def_by_id(active_id);
        let header_sub = match def_opt {
            Some(d) => format!(
                "{} · Active route: {} ({})",
                schema.subtitle, d.display_name, d.id
            ),
            None => format!(
                "{} · Route '{active_id}' unavailable in registry",
                schema.subtitle
            ),
        };

        scroll_pane(format!("provider-detail-{}", schema.key.id()))
            .gap_4()
            .child(section_sub(schema.display_name.clone(), header_sub, cx))
            .when(self.break_ui_mode(cx) == BreakUiMode::WorstCase, |el| {
                let err_diag = "HTTP 503 upstream_zdr_pool_exhausted: organization/enterprise-eu-\
                    strict-zero-retention-confidential-inference-v4-llama-405b-fp8-\
                    instruct-20261216-canary returned no verified enclave host; \
                    stopped cleanly with zero silent failover.";
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2p5()
                        .gap_1()
                        .rounded(px(10.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(rgb(NoticeTone::ErrorRed.border_hex(dark)))
                        .child(section_heading_xs(
                            "Worst-Case Upstream Error & Long Model ID Stress Check",
                        ))
                        .child(selectable_text("cloud-worst-error-diag", err_diag, cx)),
                )
            })
            .when_some(schema.platform_note.clone(), |el, note| {
                let tone = if schema.platform_supported {
                    NoticeTone::Neutral
                } else {
                    NoticeTone::SecurityOrange
                };
                el.child(banner(tone, "Platform & Runtime Scope", note, cx))
            })
            .when(def_opt.is_none(), |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    format!("Route '{active_id}' unavailable"),
                    "This provider route is not present in the bundled registry. Cloak refuses to substitute another provider.",
                    cx,
                ))
            })
            .child(self.render_provider_modes_group(schema, taxonomy, dark, cx))
            .child(self.render_provider_vault_and_health_group(schema, def_opt, ui, stamp, cx))
            .child(self.render_provider_specific_panel(schema, def_opt, ui, stamp, cx))
            .when_some(def_opt, |el, def| {
                let (pm, cap) = (&def.privacy_matrix, &def.capabilities);
                let payment = match &pm.payment_visibility {
                    PaymentVisibility::FreeLocal => "Free on this device".into(),
                    PaymentVisibility::UnlinkableEthDeposit => "Unlinkable ETH deposit".into(),
                    PaymentVisibility::OnchainWallet => "Self-custodial on-chain wallet".into(),
                    PaymentVisibility::AccountBilled { metering_delay_note } => metering_delay_note
                        .clone()
                        .unwrap_or_else(|| "Billed to provider account".into()),
                };
                let pm_rows = [
                    kv_row("Execution location", None, execution_location_label(pm.execution_location), cx),
                    kv_row("Account linkage", None, account_linkage_label(pm.account_linkage), cx),
                    kv_row("Plaintext visibility", None, plaintext_access_label(pm.plaintext_access), cx),
                    kv_row("Verification status", None, verification_status_label(pm.verification_status), cx),
                    kv_sub("Tor & cancellation", tor_support_label(def.tor_support), cancellation_label(def.cancellation_semantics), cx),
                    selectable_row(
                        format!("cloud-endpoint-{}", def.id),
                        "Billing & endpoint",
                        format!(
                            "{} ({} origin(s)) · {}",
                            def.base_url,
                            def.allowed_origins.len(),
                            end_truncate(&payment, 96)
                        ),
                        true,
                        quiet_value("Selectable URL", cx),
                        cx,
                    ),
                ];
                el.child(action_group(
                    format!("pm-{}", schema.key.id()),
                    "6-Axis Privacy Fact Matrix",
                    Some(
                        format!(
                            "Checked {} · {}",
                            pm.retention_policy.checked_at,
                            end_truncate(&pm.retention_policy.policy_source, 96)
                        )
                        .into(),
                    ),
                    pm_rows,
                    cx,
                ))
                .child(section_sub(
                    format!(
                        "Capabilities & Catalog Models ({})",
                        human_plural(schema.models.len(), "model", "models")
                    ),
                    format!(
                        "Streaming: {} · Tools: {} · Vision: {} · Prompt cache: {} · ZDR param: {}",
                        pick(cap.streaming, "Yes", "No"),
                        pick(cap.tools, "Yes", "No"),
                        pick(cap.vision, "Yes", "No"),
                        pick(cap.prompt_caching, "Yes", "No"),
                        pick(cap.zdr_parameter, "Yes", "No"),
                    ),
                    cx,
                ))
                .child(self.render_provider_models_group(schema, cx))
            })
    }

    fn render_provider_modes_group(
        &self,
        schema: &CloudProviderSchema,
        taxonomy: &EvaluatedPrivacyTaxonomy,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = schema.modes.iter().map(|mode| {
            let chips = row_wrap()
                .gap_1()
                .children(mode.enforced_tags.iter().filter_map(|tag| {
                    taxonomy
                        .tags
                        .iter()
                        .find(|t| t.id == *tag)
                        .map(|m| render_privacy_tag_chip(m, dark))
                }));
            let st = pick(mode.runnable, "Active", "Unavailable / Toggle off");
            let sub = match (&mode.non_privacy_badge, &mode.caveat) {
                (Some(b), Some(c)) => format!("{b} — {c}"),
                (None, Some(c)) => c.clone(),
                (Some(b), None) => b.clone(),
                (None, None) => st.to_owned(),
            };
            row_sub(format!("{} · {st}", mode.label), sub, chips, cx)
        });
        grouped_rows(format!("modes-{}", schema.key.id()), rows, cx)
    }

    fn render_provider_models_group(
        &self,
        schema: &CloudProviderSchema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows: Vec<AnyElement> = schema
            .models
            .iter()
            .map(|m| {
                let price = match m
                    .pricing
                    .as_ref()
                    .and_then(|p| p.input_usd_per_mtok.zip(p.output_usd_per_mtok))
                {
                    Some((0.0, 0.0)) => "Free tier".into(),
                    Some((i, o)) => format!("${i:.2} / ${o:.2} per 1M tok"),
                    None => "Pricing live on connect".into(),
                };
                kv_sub(
                    m.display_name.clone(),
                    format!(
                        "{} · {} ctx · {}",
                        middle_truncate(&m.upstream_model_id, 46),
                        format_thousands(m.context_window),
                        pick(m.tools, "Tools", "Text only")
                    ),
                    price,
                    cx,
                )
            })
            .collect();
        maybe_group_rows(
            format!("models-{}", schema.key.id()),
            "Live GET /v1/models discovery loads dynamically once connected.",
            rows,
            cx,
        )
    }

    fn render_provider_specific_panel(
        &self,
        schema: &CloudProviderSchema,
        def_opt: Option<&ProviderDefinition>,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use CloudProviderKey as K;
        match schema.key {
            K::Antseed => {
                let Some(def) = def_opt else {
                    return empty_group(
                        "antseed-panel",
                        "Antseed route is unavailable in the bundled provider registry.",
                        cx,
                    )
                    .into_any_element();
                };
                let auth_lbl = match def.auth_type {
                    ProviderAuthType::None => "none",
                    ProviderAuthType::BearerApiKey => "bearerApiKey",
                    ProviderAuthType::Wallet => "wallet",
                    ProviderAuthType::KeyOrWallet => "keyOrWallet",
                    ProviderAuthType::ZkTicket => "zkTicket",
                    ProviderAuthType::OAuthPkceRotating => "oauthPkceRotating",
                };
                return grouped_rows(
                    "antseed-panel",
                    [
                        selectable_row(
                            format!("antseed-endpoint-{}", def.id),
                            def.display_name.clone(),
                            format!(
                                "{} · route_id: {} · authType: {auth_lbl} · headers: x-antseed-peer, x-antseed-service · {}",
                                def.base_url,
                                def.id,
                                plaintext_access_label(def.privacy_matrix.plaintext_access)
                            ),
                            true,
                            quiet_value("Loopback Proxy", cx),
                            cx,
                        ),
                        kv_sub(
                            "Tor & Settlement Boundary",
                            format!(
                                "{} · Self-custodial Base wallet managed in Work → Antseed.",
                                tor_support_label(def.tor_support)
                            ),
                            "Direct P2P Only",
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element();
            }
            K::Near => {
                return self
                    .render_near_panel(schema, def_opt, ui, stamp, cx)
                    .into_any_element();
            }
            K::Venice => return self.render_venice_panel(ui, stamp, cx).into_any_element(),
            K::Pearl => return self.render_pearl_panel(ui, stamp, cx).into_any_element(),
            K::Malibu => {
                return self
                    .render_malibu_panel(schema, ui, stamp, cx)
                    .into_any_element();
            }
            K::Blackthorn => {
                return self
                    .render_blackthorn_panel(ui, stamp, cx)
                    .into_any_element();
            }
            K::Chutes => {
                return col()
                    .when(ui.chutes_e2ee_enabled, |el| {
                        el.child(banner(
                            NoticeTone::SecurityOrange,
                            "Attested ML-KEM-768 E2EE blocks requests until wired",
                            "Live ML-KEM-768 E2EE negotiation is not yet active; Cloak stops \
                             Chutes requests instead of silently downgrading to HTTPS.",
                            cx,
                        ))
                    })
                    .child(grouped_rows(
                        "chutes-panel",
                        [self.cloud_sw(
                            "chutes-e2ee-switch",
                            "Require Attested ML-KEM-768 E2EE",
                            "Standard HTTPS is active by default (selecting a TEE model over HTTPS does not add client-side E2EE).",
                            ui.chutes_e2ee_enabled,
                            |st, v| st.chutes_e2ee_enabled = v,
                            cx,
                        )],
                        cx,
                    ))
                    .into_any_element();
            }
            _ => {}
        }
        if let Some((gid, kv)) = static_provider_rows(schema.key, stamp, ui) {
            return grouped_rows(gid, kv.into_iter().map(|r| kv_sub(r.0, r.1, r.2, cx)), cx)
                .into_any_element();
        }
        let (group_id, rows): (&'static str, Vec<AnyElement>) = match schema.key {
            K::Orbio => {
                let sess_locked = self.session.read(cx).locked;
                let orbio_can = !sess_locked
                    && !stamp.offline
                    && stamp.effective_profile == SecurityProfile::PrivateCloud;
                let orbio_sub = ui
                    .orbio_pkce_status
                    .as_ref()
                    .and_then(|n| n.current(stamp))
                    .unwrap_or("OAuth 2.1 PKCE rotating session sealed in orbio-oauth.sealed.")
                    .to_owned();
                let auth_url = ui
                    .orbio_auth_url
                    .as_ref()
                    .and_then(|n| n.current(stamp))
                    .map(str::to_owned);
                let orbio_connected = ui
                    .vault_snapshot
                    .orbio_oauth_state
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Connected"));
                let mut orbio_rows = vec![
                    self.cloud_ch(
                        "Active Orbio route",
                        "Switch between Attested Incognito TEE (keyCustodyAppraised=false) and 737-Model Gateway.",
                        (
                            "orbio-mode",
                            &[(OrbioModeTab::Incognito, "Incognito TEE"), (OrbioModeTab::Gateway, "737-Model Gateway")],
                            ui.orbio_mode,
                        ),
                        |st, m| st.orbio_mode = m,
                        cx,
                    ),
                    self.cloud_sw(
                        "orbio-tor-switch",
                        "Route Orbio over Tor",
                        "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                        ui.orbio_tor,
                        |st, v| st.orbio_tor = v,
                        cx,
                    ),
                    row_sub(
                        "OAuth PKCE rotating session",
                        orbio_sub,
                        row_wrap()
                            .gap_1()
                            .child(btn(
                                "orbio-start-pkce-btn",
                                "Start OAuth…",
                                Btn::Primary,
                                !orbio_can || ui.provider_health_busy.is_some(),
                                cx.listener(|this, _, _, cx| this.start_orbio_oauth_action(cx)),
                            ))
                            .child(btn(
                                "orbio-consume-pkce-btn",
                                "Complete Callback",
                                Btn::Ghost,
                                !orbio_can || ui.provider_health_busy.is_some(),
                                cx.listener(|this, _, _, cx| this.complete_orbio_oauth_action(cx)),
                            ))
                            .when(orbio_connected, |r| {
                                r.child(btn(
                                    "orbio-disconnect-btn",
                                    "Disconnect",
                                    Btn::Danger,
                                    sess_locked,
                                    cx.listener(|this, _, _, cx| {
                                        this.disconnect_orbio_oauth_action(cx);
                                    }),
                                ))
                            }),
                        cx,
                    ),
                ];
                if let Some(url) = auth_url {
                    let url_copy = url.clone();
                    orbio_rows.push(selectable_row(
                        "orbio-auth-url-row",
                        "Orbio Authorization URL (copy & open in browser)",
                        middle_truncate(&url, 84),
                        true,
                        act_btn(
                            "orbio-copy-auth-url",
                            "Copy Link",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                                let (_, live) = this.live_cloud_ctx(cx);
                                this.update_cloud_ui(cx, |st| {
                                    st.set_notice("Copied Orbio OAuth link to clipboard.", live);
                                });
                            }),
                        ),
                        cx,
                    ));
                }
                ("orbio-panel", orbio_rows)
            }
            K::OpenGradient => (
                "og-panel",
                vec![
                    self.cloud_ch(
                        "OpenGradient route mode",
                        "OHTTP oblivious relay vs Base $OPG Permit2 x402 (commercial upstreams receive plaintext).",
                        (
                            "og-mode",
                            &[(OpenGradientTab::PrivateOhttp, "Private (OHTTP)"), (OpenGradientTab::VerifiedX402, "Verified ($OPG x402)")],
                            ui.og_mode,
                        ),
                        |st, m| st.og_mode = m,
                        cx,
                    ),
                    self.cloud_sw(
                        "og-private-settlement-switch",
                        "PRIVATE settlement mode (default)",
                        "Avoids posting prompt/output hashes on-chain while verifying registry RSA-PSS signatures.",
                        ui.og_settlement_private,
                        |st, v| st.og_settlement_private = v,
                        cx,
                    ),
                ],
            ),
            K::Surplus => (
                "surplus-panel",
                vec![
                    self.cloud_sw(
                        "surplus-zdr-switch",
                        "Strict Zero Retention (:zdr)",
                        "Sends x-si-require: data.zdr on /zdr route and stops if no ZDR provider is available.",
                        ui.surplus_require_zdr,
                        |st, v| st.surplus_require_zdr = v,
                        cx,
                    ),
                    kv_sub(
                        "Base USDC Permit2 approval cap",
                        "Bounded Permit2 allowance; never grants unlimited ERC-20 approval.",
                        format_usd_micros(ui.surplus_permit2_cap_micro_usd),
                        cx,
                    ),
                ],
            ),
            K::PrimeInference => (
                "prime-panel",
                vec![
                    self.cloud_sw(
                        "prime-gateway-switch",
                        "Show Prime Gateway third-party models",
                        "Prime Hosted runs directly on Prime; Prime Gateway routes to third-party hosts.",
                        ui.prime_show_gateway,
                        |st, v| st.prime_show_gateway = v,
                        cx,
                    ),
                    self.cloud_sw(
                        "prime-tor-switch",
                        "Route Prime Inference over Tor",
                        "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                        ui.prime_tor,
                        |st, v| st.prime_tor = v,
                        cx,
                    ),
                    kv_sub(
                        "Optional team header & local spend cap",
                        "Supports x-prime-team-id. Cloak spend cap applies locally only.",
                        "Cloak-side cap only",
                        cx,
                    ),
                ],
            ),
            K::OpenRouter => {
                let sess_locked = self.session.read(cx).locked;
                let or_can = !sess_locked
                    && !stamp.offline
                    && stamp.effective_profile == SecurityProfile::PrivateCloud;
                let or_sub = ui
                    .openrouter_pkce_status
                    .as_ref()
                    .and_then(|n| n.current(stamp))
                    .unwrap_or("Exchanges single-use PKCE S256 callback directly into encrypted SecretStore.")
                    .to_owned();
                let mut or_rows = vec![
                    self.cloud_sw(
                        "openrouter-zdr-switch",
                        "Require ZDR endpoints (allow_fallbacks: false)",
                        "Disables plugins and fallbacks. Verify Safety Retention is off in your OpenRouter account.",
                        ui.openrouter_require_zdr,
                        |st, v| st.openrouter_require_zdr = v,
                        cx,
                    ),
                    row_sub(
                        "OAuth PKCE key handoff",
                        or_sub,
                        btn_pair(
                            btn(
                                "openrouter-start-pkce-btn",
                                "Start PKCE…",
                                Btn::Primary,
                                !or_can || ui.provider_health_busy.is_some(),
                                cx.listener(|this, _, _, cx| this.start_openrouter_pkce_action(cx)),
                            ),
                            btn(
                                "openrouter-check-pkce-btn",
                                "Exchange Callback",
                                Btn::Ghost,
                                !or_can || ui.provider_health_busy.is_some(),
                                cx.listener(|this, _, _, cx| {
                                    this.complete_openrouter_pkce_action(cx);
                                }),
                            ),
                        ),
                        cx,
                    ),
                ];
                if let Some(ref pkce) = ui.openrouter_pending_pkce {
                    let url_copy = pkce.auth_url.clone();
                    or_rows.push(selectable_row(
                        "openrouter-auth-url-row",
                        "OpenRouter PKCE URL (copy & open in browser)",
                        middle_truncate(&pkce.auth_url, 84),
                        true,
                        act_btn(
                            "openrouter-copy-auth-url",
                            "Copy Link",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                                let (_, live) = this.live_cloud_ctx(cx);
                                this.update_cloud_ui(cx, |st| {
                                    st.set_notice("Copied OpenRouter PKCE URL to clipboard.", live);
                                });
                            }),
                        ),
                        cx,
                    ));
                }
                ("openrouter-panel", or_rows)
            }
            K::Engy => (
                "engy-panel",
                vec![
                    self.cloud_sw(
                        "engy-zdr-switch",
                        "Require Certified ZDR (strict HTTP 503)",
                        "Sends provider.zdr=true and stops with HTTP 503 if unavailable. TOPLOC checks math, not hardware privacy.",
                        ui.engy_require_zdr,
                        |st, v| st.engy_require_zdr = v,
                        cx,
                    ),
                    self.cloud_ch(
                        "Region header (x-engy-region)",
                        "Pin worker region explicitly.",
                        ("engy-reg", &[("auto", "auto"), ("eu", "eu"), ("us", "us")], ui.engy_region),
                        |st, r| st.engy_region = r,
                        cx,
                    ),
                ],
            ),
            _ => unreachable!(),
        };
        grouped_rows(group_id, rows, cx).into_any_element()
    }

    fn render_near_panel(
        &self,
        schema: &CloudProviderSchema,
        def_opt: Option<&ProviderDefinition>,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess_locked = self.session.read(cx).locked;
        let tor_blocked = ui.near_via_tor && !stamp.tor_available;
        let verified = !tor_blocked && ui.near_proof_verified_stamp == Some(stamp);
        let busy = ui.provider_health_busy == Some(CloudProviderKey::Near);
        let base_url = def_opt
            .map(|d| d.base_url.clone())
            .unwrap_or_else(|| "https://cloud-api.near.ai/v1".into());
        let near_model = schema.models.first().map(|m| m.upstream_model_id.clone());
        let traces = preview_near_traces(self.break_ui_mode(cx));
        let trace = traces
            .get(ui.near_selected_trace_idx)
            .or_else(|| traces.first());
        let mut rows = vec![
            row_sub(
                "Hardware + Ed25519 Proof Inspector",
                "Fetches a live Stage 1 enclave attestation report from NEAR AI \
                 (full TDX + Ed25519 appraisal runs inside cloak-near).",
                btn_pair(
                    btn(
                        "near-verify-proof-btn",
                        pick(
                            busy,
                            "Verifying…",
                            pick(verified, "Re-fetch Report", "Fetch Enclave Report"),
                        ),
                        Btn::Primary,
                        sess_locked || tor_blocked || ui.provider_health_busy.is_some(),
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_provider_health_probe(
                                CloudProviderKey::Near,
                                base_url.clone(),
                                near_model.clone(),
                                cx,
                            );
                        }),
                    ),
                    act_btn(
                        "near-toggle-inspector-btn",
                        pick(
                            ui.near_proof_inspector_open,
                            "Hide Inspector",
                            "Inspect Proof…",
                        ),
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_cloud_ui(cx, |st| {
                                st.near_proof_inspector_open = !st.near_proof_inspector_open;
                            });
                        }),
                    ),
                ),
                cx,
            ),
            self.cloud_sw(
                "near-req-sig-switch",
                "Require Ed25519 wire-byte receipt signature",
                "Blocks replies if the model enclave omits or alters the Ed25519 receipt.",
                ui.near_require_signature,
                |st, v| st.near_require_signature = v,
                cx,
            ),
            self.cloud_tor_sw(
                "near-tor-switch",
                "Route NEAR AI over Tor",
                "Optional Tor circuit; stops cleanly if enabled while Tor is stopped.",
                ui.near_via_tor,
                |st, v| {
                    st.near_via_tor = v;
                    st.near_proof_verified_stamp = None;
                },
                cx,
            ),
        ];
        if ui.near_proof_inspector_open {
            rows.push(
                v_flex()
                    .id("near-proof-inspector-drawer")
                    .px_3()
                    .py_2p5()
                    .gap_1p5()
                    .when(traces.is_empty(), |el| {
                        el.child(quiet_value(
                            "No verified NEAR AI traces captured yet; TLS and wire receipts appear after your first turn.",
                            cx,
                        ))
                    })
                    .when(!traces.is_empty(), |el| {
                        el.child(row_wrap().children(traces.iter().enumerate().map(|(ix, tr)| {
                            choice_btn(
                                format!("near-trace-{ix}"),
                                format!("{} · {}", tr.id, end_truncate(&tr.model, 28)),
                                ix == ui.near_selected_trace_idx,
                                cx.listener(move |this, _, _, cx| {
                                    this.update_cloud_ui(cx, |st| st.near_selected_trace_idx = ix);
                                }),
                            )
                        })))
                        .when_some(trace, |inner, tr| {
                            inner
                                .child(div().text_xs().font_medium().child(format!(
                                    "{} · {} · {} ms · Intel TDX/GPU: {} · Ed25519: {}",
                                    tr.id,
                                    tr.stage_label,
                                    tr.latency_ms,
                                    pick(tr.tdx_verified, "Verified", "Unverified"),
                                    pick(tr.ed25519_verified, "Verified", "Pending"),
                                )))
                                .child(selectable_mono(
                                    format!("near-tls-sha-{}", tr.id),
                                    format!("gatewayTlsSha256: {}", tr.gateway_tls_sha256),
                                    cx,
                                ))
                                .child(selectable_mono(
                                    format!("near-wire-sha-{}", tr.id),
                                    format!("wireReceiptSha256: {}", tr.wire_receipt_sha256),
                                    cx,
                                ))
                        })
                    })
                    .into_any_element(),
            );
        }
        attested_shell(
            "NEAR AI",
            tor_blocked,
            verified,
            (
                "Two-Stage E2EE v4 · Stage 1 Attestation Report Received",
                "Two-Stage E2EE v4 · Stage 1 Proof Verification Pending",
                "Fetches a live Stage 1 enclave report; full TDX quote + Ed25519 receipt \
                 appraisal runs in cloak-near during live turns.",
            ),
            "near-10x-controls",
            rows,
            cx,
        )
    }

    fn render_venice_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = !matches!(
            self.break_ui_mode(cx),
            BreakUiMode::Normal | BreakUiMode::Empty
        );
        let live_venice = ui.venice_live.as_ref().filter(|v| v.stamp == stamp);
        let live_rows: Vec<(String, String, String)> = if preview {
            vec![
                (
                    "venice-uncensored".into(),
                    "Private ZDR".into(),
                    "60 RPM · 250,000 TPM".into(),
                ),
                (
                    "qwen3-235b".into(),
                    "Private ZDR".into(),
                    "40 RPM · 200,000 TPM".into(),
                ),
                (
                    "llama-3.3-70b".into(),
                    "TEE Declared".into(),
                    "60 RPM · 300,000 TPM".into(),
                ),
                (
                    "deepseek-r1-671b".into(),
                    "TEE Declared".into(),
                    "25 RPM · 120,000 TPM".into(),
                ),
            ]
        } else if let Some(live) = live_venice {
            live.rates
                .iter()
                .map(|r| {
                    let rate_txt = match (r.rpm, r.tpm) {
                        (Some(rpm), Some(tpm)) => {
                            format!("{rpm} RPM · {} TPM", format_thousands(tpm))
                        }
                        (Some(rpm), None) => format!("{rpm} RPM"),
                        (None, Some(tpm)) => format!("{} TPM", format_thousands(tpm)),
                        (None, None) => "Active".into(),
                    };
                    (r.model_id.clone(), r.tier.clone(), rate_txt)
                })
                .collect()
        } else {
            Vec::new()
        };
        let filtered: Vec<_> = live_rows
            .iter()
            .filter(|(_, tier, _)| {
                ui.venice_rate_tier_filter == "All" || tier == ui.venice_rate_tier_filter
            })
            .collect();
        let (wid_t, weak_t) = (self.window_id.clone(), cx.weak_entity());
        let mut rows = vec![
            self.cloud_ch(
                "Pay with",
                "Choose whether new Venice chats spend DIEM/USD key credits or Base USDC x402.",
                ("venice-pay", &[(true, "Venice Account (DIEM)"), (false, "Base USDC (x402)")], ui.venice_pays_with_key),
                |st, v| st.venice_pays_with_key = v,
                cx,
            ),
            self.cloud_sw(
                "venice-all-tiers-switch",
                "Show Anonymized (All Tiers) models",
                "Off by default. Non-private tiers allow upstream model companies to retain prompts.",
                ui.venice_all_tiers,
                |st, v| st.venice_all_tiers = v,
                cx,
            ),
            self.cloud_sw(
                "venice-token-tor-switch",
                "Route token rails (Venice / Surplus / Boundless) over Tor",
                "Off by default. Stops token rail traffic if enabled while Tor is stopped.",
                ui.token_tor,
                |st, v| st.token_tor = v,
                cx,
            ),
            row_sub(
                "Model Rate Limits & Top-Up",
                if filtered.is_empty() && !preview {
                    "Save a Venice API key and run Check Health & Balance to load live RPM/TPM limits.".into()
                } else {
                    format!(
                        "{} shown · filter by tier",
                        human_plural(filtered.len(), "model", "models")
                    )
                },
                btn_pair(
                    choice_strip(
                        "venice-tier",
                        &[("All", "All"), ("Private ZDR", "Private ZDR"), ("TEE Declared", "TEE Declared")],
                        ui.venice_rate_tier_filter,
                        move |t, _, cx| {
                            cx.default_global::<CloudSphereGlobal>().entry_mut(&wid_t).venice_rate_tier_filter = t;
                            let _ = weak_t.update(cx, |_, cx| cx.notify());
                        },
                    ),
                    act_btn(
                        "venice-topup-toggle",
                        pick(ui.venice_topup_open, "Hide Top-Up", "Top Up…"),
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_cloud_ui(cx, |st| st.venice_topup_open = !st.venice_topup_open);
                        }),
                    ),
                )
                .gap_1(),
                cx,
            ),
        ];
        rows.extend(
            filtered
                .into_iter()
                .map(|(m, tier, rate)| kv_sub(m.clone(), tier.clone(), rate.clone(), cx)),
        );
        if ui.venice_topup_open {
            rows.push(padded_quiet(
                "Top up Base USDC on-chain for x402 or stake VVV -> DIEM at venice.ai/token (requires Terms Gate).",
                cx,
            ));
        }
        let diem_val = if preview {
            "4.75 DIEM".into()
        } else {
            live_venice
                .and_then(|l| l.diem_balance.clone())
                .unwrap_or_else(|| "Not synced".into())
        };
        let usd_val = if preview {
            "$12.50".into()
        } else {
            live_venice
                .and_then(|l| l.usd_balance.clone())
                .unwrap_or_else(|| "Not synced".into())
        };
        let base_wallet_val = if preview {
            "$42.50".into()
        } else {
            ui.vault_snapshot
                .wallet_addresses
                .get(WalletKind::Venice.title())
                .map(|a| middle_truncate(a, 14))
                .unwrap_or_else(|| "No Base wallet".into())
        };
        col()
            .child(metrics_rows(
                [
                    (
                        "Venice DIEM Credits",
                        diem_val,
                        "Daily allowance · separate from wallet",
                    ),
                    (
                        "Venice USD Credits",
                        usd_val,
                        "Account credit bucket · connect API key",
                    ),
                    (
                        "Base USDC Wallet (x402)",
                        base_wallet_val,
                        "Self-custodial on-chain rail",
                    ),
                ],
                cx,
            ))
            .child(grouped_rows("venice-10x-panel", rows, cx))
    }

    fn render_pearl_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess_locked = self.session.read(cx).locked;
        let draft = pearl_draft_text(ui, cx);
        let differs = draft.trim() != ui.pearl_saved_custom_url.as_deref().unwrap_or("");
        let validation = (!draft.trim().is_empty()).then(|| validate_custom_base_url(&draft));
        let tor_blocked = ui.pearl_via_tor && !stamp.tor_available;
        let verified = !tor_blocked
            && ui.pearl_residency_verified_stamp == Some(stamp)
            && ui.pearl_residency_verified_host.is_some();

        let mut res_rows = vec![self.cloud_ch(
            "Residency pinning",
            "Enterprise EU pins strictly to inference-eu.pearlresearch.ai (never falls back to Global).",
            (
                "pearl-res",
                &[
                    (PearlResidency::Global, "Global"),
                    (PearlResidency::EnterpriseEu, "Enterprise EU"),
                    (PearlResidency::EnterpriseCustom, "Custom HTTPS"),
                ],
                ui.pearl_residency,
            ),
            |st, res| {
                st.pearl_residency = res;
                st.pearl_residency_verified_host = None;
                st.pearl_residency_verified_stamp = None;
                st.pearl_url_error = None;
                st.refresh_generation = st.refresh_generation.saturating_add(1);
            },
            cx,
        )];
        if ui.pearl_residency == PearlResidency::EnterpriseCustom {
            res_rows.push(
                self.render_pearl_custom_url_editor(ui, differs, validation, cx)
                    .into_any_element(),
            );
        }
        res_rows.extend([
            self.cloud_ch(
                "Store prompts honesty posture",
                ui.pearl_store_prompts.honesty_label(),
                (
                    "pearl-sp",
                    &[
                        (StorePromptsPosture::UnknownUserDeclared, "Unknown"),
                        (StorePromptsPosture::DeclaredOff, "Declared Off"),
                        (StorePromptsPosture::DeclaredOn, "Declared On"),
                    ],
                    ui.pearl_store_prompts,
                ),
                |st, p| st.pearl_store_prompts = p,
                cx,
            ),
            self.cloud_tor_sw(
                "pearl-tor-switch",
                "Route Pearl over Tor",
                "Optional Tor circuit; stops cleanly if enabled while Tor is stopped.",
                ui.pearl_via_tor,
                |st, v| {
                    st.pearl_via_tor = v;
                    st.pearl_residency_verified_host = None;
                    st.pearl_residency_verified_stamp = None;
                },
                cx,
            ),
            row_sub(
                "Residency check & $0 local egress preview",
                "Live HTTPS /models check against the pinned host, or preview Privacy Shield with 0 bytes sent.",
                btn_pair(
                    btn(
                        "pearl-verify-residency-btn",
                        pick(
                            ui.provider_health_busy == Some(CloudProviderKey::Pearl),
                            "Checking…",
                            "Verify Residency",
                        ),
                        Btn::Primary,
                        sess_locked || tor_blocked || ui.provider_health_busy.is_some(),
                        cx.listener(move |this, _, _, cx| {
                            let (snap, live) = this.live_cloud_ctx(cx);
                            let d = pearl_draft_text(&snap, cx);
                            if snap.pearl_residency == PearlResidency::EnterpriseCustom
                                && d.trim() != snap.pearl_saved_custom_url.as_deref().unwrap_or("")
                            {
                                return this.update_cloud_ui(cx, |st| {
                                    st.pearl_url_error = Some(
                                        "Save or discard your custom HTTPS URL draft before verifying."
                                            .into(),
                                    );
                                });
                            }
                            let endpoint = match snap.pearl_active_endpoint() {
                                Ok(u) => u,
                                Err(msg) => {
                                    return this.update_cloud_ui(cx, |st| {
                                        st.pearl_url_error = Some(msg);
                                    });
                                }
                            };
                            let _ = (stamp, live);
                            this.trigger_provider_health_probe(
                                CloudProviderKey::Pearl,
                                endpoint,
                                None,
                                cx,
                            );
                        }),
                    ),
                    act_btn(
                        "pearl-egress-preview-btn",
                        "$0 Local Egress Preview",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_cloud_ui(cx, |st| st.run_pearl_local_egress_preview());
                        }),
                    ),
                ),
                cx,
            ),
        ]);
        if let Some(prev) = ui.pearl_local_egress_preview.clone() {
            res_rows.push(
                div()
                    .id("pearl-local-egress-preview-box")
                    .px_3()
                    .py_2()
                    .child(selectable_text("pearl-egress-preview-text", prev, cx))
                    .into_any_element(),
            );
        }

        let mut rcpt_rows = vec![row_sub(
            format!(
                "Recent Pearl Receipts ({})",
                human_plural(ui.pearl_receipts.len(), "turn", "turns")
            ),
            "Presentation history only — clearing never resets Durable Daily Spend.",
            h_flex()
                .gap_1()
                .flex_wrap()
                .when(cloak_ui_kit::SHOW_BREAK_UI, |h| {
                    h.child(act_btn(
                        "pearl-record-sample-btn",
                        "Record Test Turn ($0.125)",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            let (_, live) = this.live_cloud_ctx(cx);
                            this.update_cloud_ui(cx, |st| {
                                st.record_pearl_test_turn(
                                    125_000,
                                    "meta-llama/Llama-3.3-70B-Instruct",
                                    live,
                                );
                            });
                        }),
                    ))
                })
                .child(btn(
                    "pearl-clear-receipts-btn",
                    "Clear History",
                    Btn::Ghost,
                    ui.pearl_receipts.is_empty(),
                    cx.listener(|this, _, _, cx| {
                        let (_, live) = this.live_cloud_ctx(cx);
                        this.update_cloud_ui(cx, |st| {
                            st.clear_pearl_receipts_preserving_durable_spend(live)
                        });
                    }),
                )),
            cx,
        )];
        if ui.pearl_receipts.is_empty() {
            rcpt_rows.push(padded_quiet("No Pearl turns recorded yet.", cx));
        } else {
            rcpt_rows.extend(ui.pearl_receipts.iter().take(6).map(|r| {
                selectable_row(
                    format!("pearl-rcpt-{}", r.id),
                    format!("{} · {}", r.residency.label(), r.timestamp_label),
                    format!("{} · {} · {}", r.id, r.model_id, r.status),
                    true,
                    quiet_value(format_usd_micros(r.cost_micro_usd), cx),
                    cx,
                )
            }));
        }

        v_flex()
            .gap_3()
            .when(tor_blocked, |el| el.child(tor_blocked_banner("Pearl", cx)))
            .child(metrics_rows(
                [
                    (
                        format!("Durable Daily Spend ({})", ui.pearl_durable_utc_day),
                        format_usd_micros(ui.pearl_durable_daily_spend_micro_usd),
                        format!(
                            "Cap: {} · persists if receipts cleared",
                            format_usd_micros(ui.pearl_daily_cap_micro_usd)
                        ),
                    ),
                    (
                        "Session Spend Cap".into(),
                        format_usd_micros(ui.pearl_session_spend_micro_usd),
                        format!(
                            "Cap: {} · HTTP 402 hard stop upstream",
                            format_usd_micros(ui.pearl_session_cap_micro_usd)
                        ),
                    ),
                    (
                        "Residency Verification".into(),
                        pick(verified, "Verified", "Unverified").into(),
                        ui.pearl_residency_verified_host
                            .clone()
                            .unwrap_or_else(|| ui.pearl_residency.label().into()),
                    ),
                ],
                cx,
            ))
            .child(grouped_rows("pearl-10x-residency-group", res_rows, cx))
            .child(grouped_rows("pearl-receipts-group", rcpt_rows, cx))
    }

    fn render_pearl_custom_url_editor(
        &self,
        ui: &CloudUiState,
        differs: bool,
        validation: Option<Result<String, cloak_core::pearl::PearlError>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("pearl-custom-url-editor")
            .px_3()
            .py_2p5()
            .gap_2()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(section_heading_xs(
                        "Enterprise Custom HTTPS URL (Draft-Before-Save)",
                    ))
                    .child(selectable_mono(
                        "pearl-saved-custom-url",
                        format!(
                            "Saved: {}",
                            ui.pearl_saved_custom_url
                                .as_deref()
                                .unwrap_or("None saved yet")
                        ),
                        cx,
                    )),
            )
            .when_some(ui.pearl_url_input.clone(), |el, inp| {
                el.child(Input::new(&inp).id("pearl-custom-url-input").w_full())
            })
            .child(
                row_wrap()
                    .child(act_btn(
                        "pearl-edit-url-btn",
                        pick(
                            ui.pearl_url_input.is_some(),
                            "Focus Editor",
                            "Edit Custom URL…",
                        ),
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            let (existing, initial) = {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                (
                                    st.pearl_url_input.clone(),
                                    st.pearl_custom_url_draft.clone(),
                                )
                            };
                            let input = existing.unwrap_or_else(|| {
                                let inp = cx.new(|cx| {
                                    let mut s = cloak_ui_kit::capped_input(
                                        window,
                                        cx,
                                        "https://pearl.corp.example/v1",
                                        2_048,
                                    );
                                    if !initial.is_empty() {
                                        s.set_value(initial, window, cx);
                                    }
                                    s
                                });
                                let win_id = this.window_id.clone();
                                let sub =
                                    cx.subscribe(&inp, move |_, state, ev: &InputEvent, cx| {
                                        if matches!(ev, InputEvent::Change) {
                                            let val = state.read(cx).value().to_string();
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .entry_mut(&win_id);
                                            st.pearl_custom_url_draft = val;
                                            st.pearl_url_error = None;
                                            cx.notify();
                                        }
                                    });
                                let g = cx.default_global::<CloudSphereGlobal>();
                                g.entry_mut(&this.window_id).pearl_url_input = Some(inp.clone());
                                g.add_subscription(&this.window_id, sub);
                                inp
                            });
                            let fh = input.focus_handle(cx);
                            window.focus(&fh, cx);
                            cx.notify();
                        }),
                    ))
                    .child(btn(
                        "pearl-save-url-btn",
                        "Save URL",
                        Btn::Primary,
                        !differs,
                        cx.listener(|this, _, window, cx| {
                            let (snap, live) = this.live_cloud_ctx(cx);
                            let d = pearl_draft_text(&snap, cx);
                            let norm = cx
                                .default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .save_pearl_custom_url(&d, live);
                            if let (Some(n), Some(inp)) = (norm, snap.pearl_url_input) {
                                inp.update(cx, |i, cx| i.set_value(n, window, cx));
                            }
                            cx.notify();
                        }),
                    ))
                    .child(btn(
                        "pearl-discard-url-btn",
                        "Discard Draft",
                        Btn::Ghost,
                        !differs,
                        cx.listener(|this, _, window, cx| {
                            let (saved, inp_opt) = {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                (st.discard_pearl_custom_url(), st.pearl_url_input.clone())
                            };
                            if let Some(inp) = inp_opt {
                                inp.update(cx, |i, cx| i.set_value(saved, window, cx));
                            }
                            cx.notify();
                        }),
                    )),
            )
            .when_some(ui.pearl_url_error.clone(), |el, err| {
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(rgb(NoticeTone::ErrorRed.border_hex(cx.theme().is_dark())))
                        .child(section_heading_xs("Custom URL rejected"))
                        .child(selectable_text("pearl-custom-url-error-text", err, cx)),
                )
            })
            .when(ui.pearl_url_error.is_none(), |el| {
                el.when_some(validation, |inner, res| {
                    inner.child(match res {
                        Ok(ok) => selectable_mono(
                            "pearl-draft-valid-url",
                            format!("Draft valid HTTPS endpoint: {ok}"),
                            cx,
                        ),
                        Err(e) => selectable_text(
                            "pearl-draft-reject-msg",
                            format!("Draft rejected before save: {e}"),
                            cx,
                        ),
                    })
                })
            })
    }

    fn render_malibu_panel(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = !matches!(
            self.break_ui_mode(cx),
            BreakUiMode::Normal | BreakUiMode::Empty
        );
        let pool_rows: Vec<(String, String)> = if preview {
            vec![
                (
                    "glm-5.3-flash-uncensored".into(),
                    "HF alias: zai-org/GLM-5.3-Flash-Uncensored · Preview 12/14 hosts · TTFT 148 ms · 84.2 tok/s".into(),
                ),
                (
                    "qwen3.8-27b-mlx".into(),
                    "HF alias: mlx-community/Qwen3.8-27B-4bit · Preview 8/9 hosts · TTFT 212 ms · 61.5 tok/s".into(),
                ),
            ]
        } else {
            schema
                .models
                .iter()
                .map(|m| {
                    (
                        m.upstream_model_id.clone(),
                        format!("{} · Live pool telemetry loads on connect", m.display_name),
                    )
                })
                .collect()
        };
        let route_note = ui
            .malibu_agent_route_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .unwrap_or(
                "Routes through Cloak Incognito (127.0.0.1:8742) with Privacy Shield active.",
            )
            .to_owned();
        let mut rows: Vec<AnyElement> = pool_rows
            .into_iter()
            .enumerate()
            .map(|(ix, (id, sub))| {
                let (sel, model_owned) = (ui.malibu_selected_model == id, id.clone());
                action_row(
                    id,
                    sub,
                    (
                        format!("malibu-use-{ix}"),
                        pick(sel, "Active", "Use Model"),
                        Btn::Ghost,
                        sel,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        let m = model_owned.clone();
                        this.update_cloud_ui(cx, |st| st.malibu_selected_model = m);
                    }),
                    cx,
                )
            })
            .collect();
        rows.extend([
            selectable_row(
                "malibu-agent-route-plan",
                "Route Coding Agents via Malibu",
                route_note,
                true,
                btn(
                    "malibu-route-agents-btn",
                    "Prepare Agent Route Plan",
                    Btn::Primary,
                    false,
                    cx.listener(|this, _, _, cx| {
                        let (_, live) = this.live_cloud_ctx(cx);
                        if live.offline || live.effective_profile != SecurityProfile::PrivateCloud {
                            return;
                        }
                        let port = this.host_readonly.read(cx).host.door_port;
                        this.update_cloud_ui(cx, |st| {
                            st.malibu_agent_route_note = Some(StampedNote {
                                text: format!(
                                    "Agent route ready: OPENAI_BASE_URL=http://127.0.0.1:{port}/v1 (model: {})",
                                    st.malibu_selected_model
                                ),
                                stamp: live,
                            });
                        });
                    }),
                ),
                cx,
            ),
            check_row(
                "Optional Cloak attribution headers",
                "Off by default. Sends HTTP-Referer and X-Title to api.malibu.tech.",
                ("malibu-attribution-check", "Send headers", ui.malibu_attribution, false),
                cx.listener(|this, checked, _, cx| {
                    let v = *checked;
                    this.update_cloud_ui(cx, |st| st.malibu_attribution = v);
                }),
                cx,
            ),
        ]);

        col()
            .child(banner(
                NoticeTone::Neutral,
                "Cloud Client (3-OS) vs MLX Host (macOS Apple Silicon)",
                "Weight hashes are verified, but compute integrity proofs and relay-blind \
                 encryption are currently unavailable. Serving hosts read plaintext prompts.",
                cx,
            ))
            .child(grouped_rows("malibu-10x-panel", rows, cx))
    }

    fn render_blackthorn_panel(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess_locked = self.session.read(cx).locked;
        let policy_sha = compute_blackthorn_policy_sha256(BLACKTHORN_LIVE_POLICY.as_bytes());
        let sha_matches = policy_sha == BLACKTHORN_EXPECTED_POLICY_SHA256;
        let tor_blocked = ui.blackthorn_via_tor && !stamp.tor_available;
        let verified =
            !tor_blocked && sha_matches && ui.blackthorn_policy_verified_stamp == Some(stamp);
        let mut rows = vec![
            row_sub(
                format!(
                    "Loopback bridge (127.0.0.1:{})",
                    ui.blackthorn_loopback_port
                ),
                "Checks pinned policy SHA-256 and probes the local loopback bridge (never binds 0.0.0.0).",
                btn_pair(
                    btn(
                        "blackthorn-verify-btn",
                        pick(
                            ui.provider_health_busy == Some(CloudProviderKey::Blackthorn),
                            "Checking…",
                            pick(verified, "Re-verify Policy", "Verify Policy & Bridge"),
                        ),
                        Btn::Primary,
                        sess_locked
                            || tor_blocked
                            || !sha_matches
                            || ui.provider_health_busy.is_some(),
                        cx.listener(|this, _, _, cx| {
                            this.trigger_provider_health_probe(
                                CloudProviderKey::Blackthorn,
                                String::new(),
                                None,
                                cx,
                            );
                        }),
                    ),
                    act_btn(
                        "blackthorn-toggle-details-btn",
                        pick(
                            ui.blackthorn_verify_details_open,
                            "Hide Proof",
                            "Proof Details…",
                        ),
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_cloud_ui(cx, |st| {
                                st.blackthorn_verify_details_open =
                                    !st.blackthorn_verify_details_open;
                            });
                        }),
                    ),
                ),
                cx,
            ),
            self.cloud_tor_sw(
                "blackthorn-tor-switch",
                "Route Blackthorn control plane over Tor",
                "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                ui.blackthorn_via_tor,
                |st, v| {
                    st.blackthorn_via_tor = v;
                    st.blackthorn_policy_verified_stamp = None;
                },
                cx,
            ),
            selectable_row(
                "blackthorn-policy-sha256",
                "Policy SHA-256 (bllm gateway policy v1)",
                policy_sha,
                true,
                quiet_value("3/3 MPC · 9 prog · 3 launch", cx),
                cx,
            ),
            kv_sub(
                "Sigstore Rekor Transparency Log (Pinned)",
                format!(
                    "Pinned log index #{} · rev 0ae6bfa (2026-12-12) · local SHA-256 check only",
                    format_thousands(ui.blackthorn_rekor_index.max(0) as u64)
                ),
                pick(verified, "Local pin matched", "Pending check"),
                cx,
            ),
        ];
        if ui.blackthorn_verify_details_open {
            rows.push(
                v_flex()
                    .id("blackthorn-mpc-roster")
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(section_heading_xs("Pinned 3-Party Ed25519 MPC Roster"))
                    .children(
                        BLACKTHORN_PINNED_MPC_PARTIES
                            .iter()
                            .enumerate()
                            .map(|(ix, pk)| {
                                selectable_mono(
                                    format!("blackthorn-mpc-party-{}", ix + 1),
                                    format!("Party {}: {pk}", ix + 1),
                                    cx,
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        attested_shell(
            "Blackthorn",
            tor_blocked,
            verified,
            (
                "Blackthorn Local Policy SHA-256 Matched & Bridge Reachable",
                "Blackthorn GPU-CC · Local Policy & Bridge Check Ready",
                "Checks pinned local policy SHA-256 and probes 127.0.0.1 loopback bridge \
                 (does not query Sigstore Rekor live). No CPU TEE in trust chain.",
            ),
            "blackthorn-10x-panel",
            rows,
            cx,
        )
    }
}
