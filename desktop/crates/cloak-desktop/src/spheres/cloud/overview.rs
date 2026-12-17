//! Cloud & Credits Overview (`wallets`) + Virtualized Activity (`activity`) views.

use super::break_ui::{build_cloud_activity_events, build_rail_balances, build_spend_series};
use super::schema::{
    CloudProviderSchema, CloudTab, is_cloud_tab_allowed, tag_accent_hex, tag_marker,
};
use super::state::{
    CloudPostureStamp, CloudSphereGlobal, CloudUiState, LiveBridgeQuoteView, StampedNote,
    VaultDiskReport, discover_live_tor_proxy_in,
};
use crate::workspace::WorkspaceWindow;
use chrono::{DateTime, Utc};
use cloak_core::TorSocksResolver;
use cloak_core::bridge::{
    ArcBridgeSnapshot, BridgeAsset, BridgeExecutionKind, CrossRailBridgePolicy,
    RelayBasePermitPayload, RelayBridgeQuote, is_valid_relay_request_id,
};
use cloak_core::cloud_usage::{
    ActivityRangeFilter, CloudUsageStatus, build_cloud_spend_analytics, format_cloud_activity_csv,
};
use cloak_core::credentials::{
    EncryptedCredentialStore, VaultExportSummary, VaultImportSummary, WalletSigningKey as SecretBuf,
};
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::provider_registry::{
    EvaluatedPrivacyTaxonomy, PrivacyTagMeta, provider_matches_tags,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::spend_guard::SpendPolicy;
use cloak_core::state::CURRENT_WALLET_TERMS_VERSION;
use cloak_core::storage::{SecretStore, read_bounded_regular_file_if_present, reject_symlink_path};
use cloak_core::vault::{VaultEnvelope, WalletKind, WalletRecoveryVault, is_valid_evm_address};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, banner, btn, btn_pair, check_row, choice_btn,
    choice_strip, empty_group, end_truncate, format_usd_micros, grouped_rows, header_bar,
    human_plural, list_or_notice, metrics_rows, middle_truncate, padded_notice, pick, quiet_value,
    row_sub, row_wrap, scroll_pane, section_heading_xs, section_sub, selectable_mono,
    settings_group, vlist_flex_frame, vlist_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, chart::BarChart, h_flex, input::Input, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const RELAY_QUOTE_ENDPOINT: &str = "https://api.relay.link/quote/v2";
const CIRCLE_IRIS_FEES_BASE: &str = "https://iris-api.circle.com/v2/burn/USDC/fees";
const BASE_USDC_ADDRESS: &str = "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913";
const TEMPO_USDCE_ADDRESS: &str = "0x20C000000000000000000000b9537d11c60E8b50";
const ZERO_ADDRESS: &str = "0x0000000000000000000000000000000000000000";
const QUOTE_SIM_ADDRESS: &str = "0x000000000000000000000000000000000000dEaD";
const MAX_BRIDGE_HTTP_BYTES: usize = 2 * 1024 * 1024;
const MAX_VAULT_FILE_BYTES: u64 = 4 * 1024 * 1024;
const PERMIT_MAX_FUTURE_VALID_AFTER_SECS: u64 = 300;
const PERMIT_MAX_LIFETIME_SECS: u64 = 86_400;

macro_rules! read_bridge_body_bounded {
    ($resp:expr, $limit:expr) => {{
        let mut _buf = Vec::new();
        let mut _err: Option<String> = None;
        if $resp.content_length().is_some_and(|n| n > ($limit as u64)) {
            _err = Some("Bridge response exceeded 2 MiB safety limit.".to_owned());
        } else {
            loop {
                match $resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if _buf.len().saturating_add(chunk.len()) > $limit {
                            _err = Some("Bridge response exceeded 2 MiB safety limit.".to_owned());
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

fn pinned_relay_currency(asset: BridgeAsset) -> &'static str {
    match asset {
        BridgeAsset::ArcUsdc | BridgeAsset::EthereumEth => ZERO_ADDRESS,
        BridgeAsset::BaseUsdc => BASE_USDC_ADDRESS,
        BridgeAsset::TempoUsdce => TEMPO_USDCE_ADDRESS,
    }
}

fn is_zero_evm_address(addr: &str) -> bool {
    addr.strip_prefix("0x")
        .or_else(|| addr.strip_prefix("0X"))
        .is_some_and(|h| h.len() == 40 && h.bytes().all(|b| b == b'0'))
}

fn is_valid_bytes32_hex(value: &str) -> bool {
    value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn json_u64(v: &Value, key: &str) -> Option<u64> {
    let f = v.get(key)?;
    f.as_u64()
        .or_else(|| f.as_str().and_then(|s| s.parse::<u64>().ok()))
}

fn ptr_str<'a>(v: &'a Value, path: &str, default: &'a str) -> &'a str {
    v.pointer(path).and_then(Value::as_str).unwrap_or(default)
}

fn ptr_usd_str(v: &Value, path: &str, label: &str) -> Result<(String, f64), String> {
    let raw = match v.pointer(path) {
        None | Some(Value::Null) => "0",
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err(format!("Relay quote {label} must be a USD string.")),
    };
    let parsed = raw
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or_else(|| format!("Relay quote {label} is not a finite non-negative amount."))?;
    Ok((raw.to_owned(), parsed))
}

fn parse_relay_quote_v2(
    payload: &Value,
    origin: BridgeAsset,
    dest: BridgeAsset,
    expected_user: &str,
    expected_amount: &str,
) -> Result<RelayBridgeQuote, String> {
    let steps = payload
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| "Relay quote response missing steps.".to_owned())?;
    let step = steps
        .first()
        .ok_or_else(|| "Relay quote returned zero steps.".to_owned())?;
    let request_id = step
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|id| is_valid_relay_request_id(id))
        .ok_or_else(|| "Relay quote missing valid requestId.".to_owned())?
        .to_owned();
    let data = step
        .pointer("/items/0/data")
        .ok_or_else(|| "Relay quote item missing execution data.".to_owned())?;

    let use_permit = origin == BridgeAsset::BaseUsdc;
    let (execution_kind, deposit_address, base_permit) = if use_permit {
        let sign = data
            .get("sign")
            .ok_or_else(|| "Relay Base permit quote missing EIP-712 sign payload.".to_owned())?;
        let ptype = sign
            .get("primaryType")
            .and_then(Value::as_str)
            .unwrap_or("");
        if ptype != "ReceiveWithAuthorization" {
            return Err(format!("Unexpected Relay permit primaryType '{ptype}'."));
        }
        let domain = sign
            .get("domain")
            .ok_or_else(|| "Relay permit missing EIP-712 domain.".to_owned())?;
        let verifying = domain
            .get("verifyingContract")
            .and_then(Value::as_str)
            .unwrap_or("");
        if domain.get("chainId").and_then(Value::as_u64) != Some(BridgeAsset::BaseUsdc.chain_id())
            || !verifying.eq_ignore_ascii_case(BASE_USDC_ADDRESS)
        {
            return Err("Relay permit domain does not match Base USDC (chain 8453).".into());
        }
        let msg = sign
            .get("value")
            .ok_or_else(|| "Relay permit missing EIP-712 value.".to_owned())?;
        let from = msg.get("from").and_then(Value::as_str).unwrap_or("");
        let to = msg.get("to").and_then(Value::as_str).unwrap_or("");
        let value_str = msg
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| "Relay permit missing value.".to_owned())?;
        let valid_after = json_u64(msg, "validAfter").unwrap_or(0);
        let valid_before = json_u64(msg, "validBefore")
            .ok_or_else(|| "Relay permit missing validBefore.".to_owned())?;
        let nonce = msg.get("nonce").and_then(Value::as_str).unwrap_or("");
        if !from.eq_ignore_ascii_case(expected_user) {
            return Err("Relay permit signer mismatch (from != origin wallet).".into());
        }
        if !is_valid_evm_address(to) || is_zero_evm_address(to) {
            return Err("Relay permit recipient address is invalid.".into());
        }
        if value_str != expected_amount {
            return Err(format!(
                "Relay permit value mismatch: requested {expected_amount}, got {value_str}."
            ));
        }
        if !is_valid_bytes32_hex(nonce) {
            return Err("Relay permit nonce is invalid.".into());
        }
        let api = ptr_str(data, "/post/body/api", "swap");
        if api != "swap" && api != "bridge" {
            return Err(format!("Unsupported Relay permit api '{api}'."));
        }
        let now_secs = Utc::now().timestamp().max(0) as u64;
        if valid_before <= valid_after {
            return Err("Relay permit validBefore must exceed validAfter.".into());
        }
        if valid_before <= now_secs {
            return Err("Relay permit has already expired (validBefore <= now).".into());
        }
        if valid_after > now_secs.saturating_add(PERMIT_MAX_FUTURE_VALID_AFTER_SECS) {
            return Err("Relay permit validAfter is too far in the future.".into());
        }
        if valid_before.saturating_sub(now_secs) > PERMIT_MAX_LIFETIME_SECS {
            return Err("Relay permit validBefore exceeds 24h safety bound.".into());
        }
        (
            BridgeExecutionKind::BaseEip3009Permit,
            None,
            Some(RelayBasePermitPayload {
                to: to.to_owned(),
                value: value_str.to_owned(),
                valid_after,
                valid_before,
                nonce: nonce.to_owned(),
                api: api.to_owned(),
            }),
        )
    } else {
        let dep = step
            .get("depositAddress")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| is_valid_evm_address(s) && !is_zero_evm_address(s))
            .ok_or_else(|| "Relay quote missing valid depositAddress.".to_owned())?;
        (
            BridgeExecutionKind::DepositAddress,
            Some(dep.to_owned()),
            None,
        )
    };

    let (amount_in_usd, _) = ptr_usd_str(payload, "/details/currencyIn/amountUsd", "input USD")?;
    let (amount_out_usd, _) = ptr_usd_str(payload, "/details/currencyOut/amountUsd", "output USD")?;
    let (relayer_fee_usd, relayer_fee_val) =
        ptr_usd_str(payload, "/fees/relayer/amountUsd", "relayer fee USD")?;
    let (gas_fee_usd, gas_fee_val) = ptr_usd_str(payload, "/fees/gas/amountUsd", "gas fee USD")?;
    if !(relayer_fee_val + gas_fee_val).is_finite() {
        return Err("Relay quote total fee USD overflows finite bounds.".to_owned());
    }
    Ok(RelayBridgeQuote {
        request_id,
        origin_chain_id: origin.chain_id(),
        destination_chain_id: dest.chain_id(),
        execution_kind,
        deposit_address,
        base_permit,
        amount_in_atomic: expected_amount.to_owned(),
        amount_in_formatted: ptr_str(payload, "/details/currencyIn/amountFormatted", "").to_owned(),
        amount_in_symbol: ptr_str(
            payload,
            "/details/currencyIn/currency/symbol",
            origin.symbol(),
        )
        .to_owned(),
        amount_in_usd,
        amount_out_formatted: ptr_str(payload, "/details/currencyOut/amountFormatted", "")
            .to_owned(),
        amount_out_symbol: ptr_str(
            payload,
            "/details/currencyOut/currency/symbol",
            dest.symbol(),
        )
        .to_owned(),
        amount_out_usd,
        relayer_fee_usd,
        gas_fee_usd,
        time_estimate_seconds: payload
            .pointer("/details/timeEstimate")
            .and_then(Value::as_u64)
            .unwrap_or(5),
    })
}

fn wallet_address_for_bridge_asset(
    store: &EncryptedCredentialStore,
    asset: BridgeAsset,
) -> Option<String> {
    let kinds: &[WalletKind] = match asset {
        BridgeAsset::ArcUsdc => &[WalletKind::Arc],
        BridgeAsset::BaseUsdc => &[
            WalletKind::Venice,
            WalletKind::Surplus,
            WalletKind::OpenGradient,
        ],
        BridgeAsset::TempoUsdce => &[WalletKind::Tempo],
        BridgeAsset::EthereumEth => &[WalletKind::Imd, WalletKind::Arkhai],
    };
    kinds
        .iter()
        .find_map(|&k| store.wallet_address_for_kind(k))
        .filter(|a| is_valid_evm_address(a) && !is_zero_evm_address(a))
        .map(str::to_owned)
}

fn lookup_bridge_addresses_readonly(
    data_dir: &Path,
    origin: BridgeAsset,
    dest: BridgeAsset,
) -> (String, String, bool) {
    let cred_path = data_dir.join("credentials.enc");
    if read_bounded_regular_file_if_present(&cred_path, MAX_VAULT_FILE_BYTES, "credentials.enc")
        .ok()
        .flatten()
        .is_some()
        && let Ok(store) = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
    {
        let u = wallet_address_for_bridge_asset(&store, origin);
        let r = wallet_address_for_bridge_asset(&store, dest);
        let both = u.is_some() && r.is_some();
        return (
            u.unwrap_or_else(|| QUOTE_SIM_ADDRESS.into()),
            r.unwrap_or_else(|| QUOTE_SIM_ADDRESS.into()),
            both,
        );
    }
    (QUOTE_SIM_ADDRESS.into(), QUOTE_SIM_ADDRESS.into(), false)
}

fn parse_circle_iris_fast_fee_bps(iris_val: &Value) -> Option<u64> {
    let entry = if let Some(arr) = iris_val.as_array() {
        arr.iter()
            .find(|v| v.get("finalityThreshold").and_then(Value::as_u64) == Some(1000))
            .or_else(|| arr.first())?
    } else {
        iris_val
    };
    let raw = entry.get("minimumFee").or_else(|| entry.get("feeBps"))?;
    raw.as_u64().or_else(|| {
        raw.as_f64()
            .filter(|f| f.is_finite() && *f >= 0.0 && *f <= (u64::MAX as f64))
            .map(|f| f.round() as u64)
    })
}

async fn fetch_live_bridge_quote(
    data_dir: PathBuf,
    origin: BridgeAsset,
    dest: BridgeAsset,
    amount_preset: &'static str,
    via_tor: bool,
    tor_proxy: Option<String>,
    stamp: CloudPostureStamp,
) -> Result<LiveBridgeQuoteView, String> {
    if stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud {
        return Err(
            "Cross-rail bridge quotes require Private cloud with Offline Session off.".into(),
        );
    }
    if origin == dest {
        return Err("Choose two different networks to bridge between.".into());
    }
    let amount_atomic = origin
        .parse_atomic_amount(amount_preset)
        .ok_or_else(|| format!("Invalid bridge amount '{amount_preset}'."))?;
    let (user_addr, recipient_addr, wallet_ready) =
        lookup_bridge_addresses_readonly(&data_dir, origin, dest);
    let use_permit = origin == BridgeAsset::BaseUsdc;
    let body = json!({
        "user": user_addr,
        "recipient": recipient_addr,
        "refundTo": user_addr,
        "originChainId": origin.chain_id(),
        "destinationChainId": dest.chain_id(),
        "originCurrency": pinned_relay_currency(origin),
        "destinationCurrency": pinned_relay_currency(dest),
        "amount": amount_atomic,
        "tradeType": "EXACT_INPUT",
        "usePermit": use_permit,
        "useDepositAddress": !use_permit,
    });

    let tor = TorSocksResolver::new(tor_proxy);
    let client = tor.build_http_client(
        via_tor,
        Duration::from_secs(12),
        Some("Regents-Cloak-Desktop/1.0"),
        "Start Tor before requesting cross-rail quotes over Tor (clearnet fallback blocked).",
        |e| e,
        |e| redact_diagnostic_text(&e),
    )?;
    let mut resp = client
        .post(RELAY_QUOTE_ENDPOINT)
        .header("Accept", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            format!(
                "Relay.link unreachable: {}",
                redact_diagnostic_text(&e.to_string())
            )
        })?;
    let status = resp.status().as_u16();
    let bytes = read_bridge_body_bounded!(resp, MAX_BRIDGE_HTTP_BYTES)?;
    let payload: Value = serde_json::from_slice(&bytes)
        .map_err(|_| format!("Relay.link returned unreadable response (HTTP {status})."))?;
    if !(200..300).contains(&status) {
        let msg = payload
            .get("message")
            .and_then(Value::as_str)
            .map(redact_diagnostic_text)
            .unwrap_or_else(|| format!("Relay.link quote failed with HTTP {status}."));
        return Err(format!(
            "Relay.link HTTP {status}: {}",
            end_truncate(&msg, 140)
        ));
    }
    let quote = parse_relay_quote_v2(&payload, origin, dest, &user_addr, &amount_atomic)?;
    let policy_violation = CrossRailBridgePolicy::validate(
        SecurityProfile::PrivateCloud,
        &SpendPolicy::default(),
        origin,
        dest,
        &recipient_addr,
        &quote,
    )
    .err()
    .map(|e| e.to_string());

    let mut circle_cctp_fee_bps = None;
    let cctp_domain = |asset: BridgeAsset| match asset {
        BridgeAsset::ArcUsdc => Some(26u32),
        BridgeAsset::BaseUsdc => Some(6u32),
        _ => None,
    };
    if let (Some(src), Some(dst)) = (cctp_domain(origin), cctp_domain(dest)) {
        let iris_url = format!("{CIRCLE_IRIS_FEES_BASE}/{src}/{dst}");
        if let Ok(mut iris_resp) = client
            .get(&iris_url)
            .header("Accept", "application/json")
            .send()
            .await
            && iris_resp.status().as_u16() == 200
            && let Ok(iris_bytes) = read_bridge_body_bounded!(iris_resp, 256 * 1024)
            && let Ok(iris_val) = serde_json::from_slice::<Value>(&iris_bytes)
        {
            circle_cctp_fee_bps = parse_circle_iris_fast_fee_bps(&iris_val);
        }
    }

    Ok(LiveBridgeQuoteView {
        quote,
        circle_cctp_fee_bps,
        policy_violation,
        wallet_ready,
        via_tor,
        stamp,
    })
}

/// Side-effect-free read of `<data_dir>/wallet/arc-bridge-journal.json` (never quarantines/mutates).
fn inspect_arc_bridge_journal_readonly(data_dir: &Path) -> (usize, Option<String>) {
    let path = data_dir.join("wallet").join("arc-bridge-journal.json");
    match read_bounded_regular_file_if_present(&path, 2 * 1024 * 1024, "arc-bridge-journal.json") {
        Ok(None) => (0, None),
        Ok(Some(bytes)) => match serde_json::from_slice::<ArcBridgeSnapshot>(&bytes) {
            Ok(snap) => (snap.pending_cctp_burns.len(), None),
            Err(_) => (
                0,
                Some("arc-bridge-journal.json is unreadable or corrupt on disk.".into()),
            ),
        },
        Err(e) => (
            0,
            Some(format!(
                "arc-bridge-journal.json skipped: {}",
                redact_diagnostic_text(&e.to_string())
            )),
        ),
    }
}

fn std_base64_val(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Validates canonical standard base64 alphabet, padding, zero trailing bits (RFC 4648 §3.5),
/// and exact decoded byte length so structural checks match `base64::engine::general_purpose::STANDARD`.
fn validate_std_base64_len(raw: &str, exact: Option<usize>, min_len: usize) -> bool {
    let b = raw.as_bytes();
    if b.is_empty() || !b.len().is_multiple_of(4) {
        return false;
    }
    let pad = if b.ends_with(b"==") {
        2
    } else if b.ends_with(b"=") {
        1
    } else {
        0
    };
    let body = &b[..b.len() - pad];
    if body.iter().any(|&c| std_base64_val(c).is_none()) {
        return false;
    }
    if let Some(&last) = body.last()
        && let Some(val) = std_base64_val(last)
        && ((pad == 1 && (val & 0x03) != 0) || (pad == 2 && (val & 0x0F) != 0))
    {
        return false;
    }
    let decoded_len = (b.len() / 4) * 3 - pad;
    if let Some(req) = exact {
        decoded_len == req
    } else {
        decoded_len >= min_len
    }
}

fn inspect_cloakvault_file_structural(path: &Path) -> Result<(u32, u32), String> {
    let bytes = read_bounded_regular_file_if_present(
        path,
        WalletRecoveryVault::MAX_VAULT_BYTES as u64,
        "cloakvault",
    )
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
    .ok_or_else(|| "file disappeared during scan".to_owned())?;
    let env: VaultEnvelope =
        serde_json::from_slice(&bytes).map_err(|_| "invalid JSON envelope".to_owned())?;
    if env.format != WalletRecoveryVault::FORMAT_NAME {
        return Err(format!("unexpected format '{}'", env.format));
    }
    if env.version != WalletRecoveryVault::CURRENT_VERSION {
        return Err(format!("unsupported version {}", env.version));
    }
    if env.kdf != WalletRecoveryVault::KDF_NAME {
        return Err(format!("unsupported KDF '{}'", env.kdf));
    }
    if !(WalletRecoveryVault::MIN_ROUNDS..=WalletRecoveryVault::MAX_ROUNDS).contains(&env.rounds) {
        return Err(format!("KDF rounds {} out of range", env.rounds));
    }
    if !validate_std_base64_len(&env.salt_base64, Some(32), 32) {
        return Err("corrupt saltBase64 (expected 32 bytes)".into());
    }
    if !validate_std_base64_len(&env.ciphertext_base64, None, 28) {
        return Err("corrupt ciphertextBase64 (truncated nonce/tag)".into());
    }
    Ok((env.version, env.rounds))
}

/// Strictly side-effect-free, symlink-safe disk inspection of `credentials.enc` and all
/// `*.cloakvault` envelopes inside `<data_dir>`, `backups/`, and `wallet/`.
fn inspect_vault_and_backups_readonly(data_dir: &Path) -> VaultDiskReport {
    let mut valid_envelopes = 0usize;
    let mut corrupt_envelopes = 0usize;
    let mut symlink_refused = 0usize;
    let mut corrupt_details = Vec::new();

    for dir in [
        data_dir.to_path_buf(),
        data_dir.join("backups"),
        data_dir.join("wallet"),
    ] {
        let Ok(dmeta) = std::fs::symlink_metadata(&dir) else {
            continue;
        };
        if dmeta.file_type().is_symlink() {
            symlink_refused += 1;
            corrupt_details.push(format!("{}: symlink directory refused", dir.display()));
            continue;
        }
        if !dmeta.file_type().is_dir() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten().take(256) {
            let path = entry.path();
            let is_vault = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("cloakvault"));
            if !is_vault {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("archive.cloakvault")
                .to_owned();
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    symlink_refused += 1;
                    corrupt_details.push(format!("{name}: symlink refused"));
                }
                Ok(meta) if !meta.file_type().is_file() => {
                    corrupt_envelopes += 1;
                    corrupt_details.push(format!("{name}: non-regular file"));
                }
                Ok(_) => match inspect_cloakvault_file_structural(&path) {
                    Ok(_) => valid_envelopes += 1,
                    Err(reason) => {
                        corrupt_envelopes += 1;
                        corrupt_details.push(format!("{name}: {reason}"));
                    }
                },
                Err(err) => {
                    corrupt_envelopes += 1;
                    corrupt_details.push(format!(
                        "{name}: {}",
                        redact_diagnostic_text(&err.to_string())
                    ));
                }
            }
        }
    }

    let cred_path = data_dir.join("credentials.enc");
    let (keystore_status, keystore_corrupt, local_wallet_count, configured_key_count) =
        match std::fs::symlink_metadata(&cred_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                "No credentials.enc on disk yet (create a wallet or save an API key first)".into(),
                false,
                0,
                0,
            ),
            Err(e) => {
                let msg = format!(
                    "Keystore unreadable: {}",
                    redact_diagnostic_text(&e.to_string())
                );
                corrupt_details.push(format!("credentials.enc: {msg}"));
                (msg, true, 0, 0)
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
                symlink_refused += 1;
                corrupt_details.push("credentials.enc: symlink or non-regular file refused".into());
                (
                    "Refused: credentials.enc is a symlink or non-regular file".into(),
                    true,
                    0,
                    0,
                )
            }
            Ok(_) => match read_bounded_regular_file_if_present(
                &cred_path,
                MAX_VAULT_FILE_BYTES,
                "credentials.enc",
            ) {
                Ok(None) => (
                    "No credentials.enc on disk yet (create a wallet or save an API key first)"
                        .into(),
                    false,
                    0,
                    0,
                ),
                Err(e) => {
                    let msg = format!(
                        "Keystore rejected: {}",
                        redact_diagnostic_text(&e.to_string())
                    );
                    corrupt_details.push(format!("credentials.enc: {msg}"));
                    (msg, true, 0, 0)
                }
                Ok(Some(_)) => {
                    match EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir)) {
                        Ok(store) => (
                            format!("Readable ({})", store.secret_backing_status().label),
                            false,
                            store.list_wallets().len(),
                            store.configured_provider_ids().len(),
                        ),
                        Err(e) => {
                            let msg = format!(
                                "Keystore locked or corrupt: {}",
                                redact_diagnostic_text(&e.to_string())
                            );
                            corrupt_details.push(format!("credentials.enc: {msg}"));
                            (msg, true, 0, 0)
                        }
                    }
                }
            },
        };

    VaultDiskReport {
        scanned_dir: data_dir.display().to_string(),
        valid_envelopes,
        corrupt_envelopes,
        symlink_refused,
        keystore_status,
        keystore_corrupt,
        local_wallet_count,
        configured_key_count,
        corrupt_details,
    }
}

fn export_cloakvault_to_path(
    data_dir: &Path,
    dest: &Path,
    passphrase: &str,
) -> Result<VaultExportSummary, String> {
    reject_symlink_path(dest).map_err(|e| redact_diagnostic_text(&e.to_string()))?;
    let cred_path = data_dir.join("credentials.enc");
    reject_symlink_path(&cred_path).map_err(|e| redact_diagnostic_text(&e.to_string()))?;
    cloak_core::storage::with_file_lock(&cred_path, || {
        Ok::<Result<VaultExportSummary, String>, std::io::Error>((|| {
            let _ = read_bounded_regular_file_if_present(
                &cred_path,
                MAX_VAULT_FILE_BYTES,
                "credentials.enc",
            )
            .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            let store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
                .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            store
                .export_cloakvault(passphrase, dest)
                .map_err(|e| redact_diagnostic_text(&e.to_string()))
        })())
    })
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
}

fn verify_cloakvault_file(source: &Path, passphrase: &str) -> Result<String, String> {
    let bytes = read_bounded_regular_file_if_present(
        source,
        WalletRecoveryVault::MAX_VAULT_BYTES as u64,
        "cloakvault",
    )
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
    .ok_or_else(|| "Selected .cloakvault file was not found.".to_owned())?;
    let payload = WalletRecoveryVault::open(&bytes, passphrase)
        .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
    let wallets: Vec<String> = payload
        .entries
        .iter()
        .map(|e| format!("{} ({})", e.kind.title(), middle_truncate(&e.address, 14)))
        .collect();
    Ok(format!(
        "Decrypted & verified {} (exported {}): {}",
        human_plural(payload.entries.len(), "wallet", "wallets"),
        payload.exported_at.format("%Y-%m-%d %H:%M UTC"),
        end_truncate(&wallets.join(", "), 140)
    ))
}

fn import_cloakvault_from_path(
    data_dir: &Path,
    source: &Path,
    passphrase: &str,
) -> Result<VaultImportSummary, String> {
    let _ = read_bounded_regular_file_if_present(
        source,
        WalletRecoveryVault::MAX_VAULT_BYTES as u64,
        "cloakvault",
    )
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
    .ok_or_else(|| "Selected .cloakvault file was not found.".to_owned())?;
    let cred_path = data_dir.join("credentials.enc");
    reject_symlink_path(&cred_path).map_err(|e| redact_diagnostic_text(&e.to_string()))?;
    cloak_core::storage::with_file_lock(&cred_path, || {
        Ok::<Result<VaultImportSummary, String>, std::io::Error>((|| {
            let _ = read_bounded_regular_file_if_present(
                &cred_path,
                MAX_VAULT_FILE_BYTES,
                "credentials.enc",
            )
            .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            let mut store = EncryptedCredentialStore::open(&cred_path, SecretStore::new(data_dir))
                .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
            store
                .import_cloakvault(source, passphrase)
                .map_err(|e| redact_diagnostic_text(&e.to_string()))
        })())
    })
    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
}

pub(super) fn render_privacy_tag_chip(meta: &PrivacyTagMeta, dark: bool) -> Div {
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .border_1()
        .border_color(rgb(tag_accent_hex(meta, dark)))
        .text_xs()
        .child(format!("{} {}", tag_marker(meta.id), meta.label))
}

impl WorkspaceWindow {
    fn trigger_bridge_journal_scan(&self, cx: &mut Context<Self>) {
        if !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        let data_dir = self.service.data_dir();
        let gen_id = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.bridge_journal_loaded = true;
            st.bridge_journal_gen = st.bridge_journal_gen.saturating_add(1);
            st.bridge_journal_gen
        };
        cx.spawn(async move |weak, cx| {
            let (burns, note) = cx
                .background_executor()
                .spawn(async move { inspect_arc_bridge_journal_readonly(&data_dir) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if !this.service.snapshot().is_ok_and(|s| !s.locked) {
                    return;
                }
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.bridge_journal_gen != gen_id {
                    return;
                }
                st.bridge_pending_burns_count = burns;
                st.bridge_journal_note = note;
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_live_bridge_quote(&self, cx: &mut Context<Self>) {
        self.ensure_cloud_session_observer(cx);
        let sess = self.session.read(cx).clone();
        if sess.locked
            || sess.offline_session_enforced
            || sess.security_profile != SecurityProfile::PrivateCloud
        {
            return;
        }
        let (origin, dest, amount_preset, via_tor, live, op_gen, abort_slot) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            if !st.terms_accepted || st.bridge_origin == st.bridge_dest {
                return;
            }
            let live = st.live_stamp(
                sess.policy_epoch,
                sess.service_generation,
                sess.security_profile,
                false,
                sess.tor_available,
            );
            st.bridge_quote_abort.abort_now();
            st.bridge_quote_gen = st.bridge_quote_gen.saturating_add(1);
            st.bridge_quote_busy = true;
            st.bridge_live_quote = None;
            st.bridge_status_note = Some(StampedNote {
                text: format!(
                    "Fetching live Relay.link quote ({} {} -> {})…",
                    st.bridge_amount_preset,
                    st.bridge_origin.short_label(),
                    st.bridge_dest.short_label(),
                ),
                stamp: live,
            });
            (
                st.bridge_origin,
                st.bridge_dest,
                st.bridge_amount_preset,
                st.token_tor,
                live,
                st.bridge_quote_gen,
                st.bridge_quote_abort.clone(),
            )
        };
        cx.notify();

        let data_dir = self.service.data_dir();
        let tor_proxy = discover_live_tor_proxy_in(&data_dir, live.tor_available);
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let res = fetch_live_bridge_quote(
                data_dir,
                origin,
                dest,
                amount_preset,
                via_tor,
                tor_proxy,
                live,
            )
            .await;
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let s = this.session.read(cx).clone();
                let eff = if s.offline_session_enforced {
                    SecurityProfile::LocalOnly
                } else {
                    s.security_profile
                };
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.bridge_quote_gen != op_gen {
                    return;
                }
                st.bridge_quote_abort.disarm();
                st.bridge_quote_busy = false;
                let now_live = st.live_stamp(
                    s.policy_epoch,
                    s.service_generation,
                    eff,
                    s.offline_session_enforced,
                    s.tor_available,
                );
                if s.locked
                    || now_live != live
                    || !st.terms_accepted
                    || st.bridge_origin != origin
                    || st.bridge_dest != dest
                    || st.bridge_amount_preset != amount_preset
                {
                    return cx.notify();
                }
                match res {
                    Ok(view) => {
                        let summary = if let Some(ref viol) = view.policy_violation {
                            format!("Bridge quote blocked by policy: {viol}")
                        } else {
                            format!(
                                "Live quote: {} {} -> {} {} (~${} · total fee ${:.2} · ~{}s).",
                                view.quote.amount_in_formatted,
                                view.quote.amount_in_symbol,
                                view.quote.amount_out_formatted,
                                view.quote.amount_out_symbol,
                                view.quote.amount_out_usd,
                                view.quote.total_fee_usd(),
                                view.quote.time_estimate_seconds,
                            )
                        };
                        st.bridge_live_quote = Some(view);
                        st.bridge_status_note = Some(StampedNote {
                            text: summary,
                            stamp: now_live,
                        });
                    }
                    Err(err) => {
                        st.bridge_live_quote = None;
                        st.bridge_status_note = Some(StampedNote {
                            text: format!("Bridge quote unavailable: {err}"),
                            stamp: now_live,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_vault_disk_inspect(&self, cx: &mut Context<Self>) {
        self.ensure_cloud_session_observer(cx);
        if self.session.read(cx).locked {
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note =
                    Some("Unlock Cloak before inspecting the encrypted keystore.".into());
            });
        }
        self.trigger_bridge_journal_scan(cx);
        let data_dir = self.service.data_dir();
        let op_gen = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            st.vault_op_gen = st.vault_op_gen.saturating_add(1);
            st.vault_busy = true;
            st.vault_status_note =
                Some("Scanning disk for .cloakvault archives and keystore…".into());
            st.vault_op_gen
        };
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let report = cx
                .background_executor()
                .spawn(async move { inspect_vault_and_backups_readonly(&data_dir) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.vault_op_gen != op_gen {
                    return;
                }
                st.vault_busy = false;
                if locked {
                    return cx.notify();
                }
                st.vault_status_note = Some(format!(
                    "Disk inspect: {} valid, {} corrupt, {} symlink refused · Keystore: {} ({}, {}).",
                    report.valid_envelopes,
                    report.corrupt_envelopes,
                    report.symlink_refused,
                    report.keystore_status,
                    human_plural(report.local_wallet_count, "wallet", "wallets"),
                    human_plural(report.configured_key_count, "API key", "API keys"),
                ));
                st.vault_disk_report = Some(report);
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_vault_passphrase_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (p1, p2) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .read_for(&self.window_id);
            (st.vault_passphrase_input, st.vault_confirm_input)
        };
        if let Some(i) = p1 {
            i.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        if let Some(i) = p2 {
            i.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    fn trigger_vault_export_picker(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            self.clear_vault_passphrase_inputs(window, cx);
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note =
                    Some("Unlock Cloak before exporting a .cloakvault backup.".into());
            });
        }
        let (terms_ok, pass, confirm) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .read_for(&self.window_id);
            let p1 = SecretBuf::new(
                st.vault_passphrase_input
                    .as_ref()
                    .map(|i| i.read(cx).value().to_string())
                    .unwrap_or_default(),
            );
            let p2 = SecretBuf::new(
                st.vault_confirm_input
                    .as_ref()
                    .map(|i| i.read(cx).value().to_string())
                    .unwrap_or_default(),
            );
            (st.terms_accepted, p1, p2)
        };
        if !terms_ok {
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note =
                    Some("Accept the Self-Custodial Terms Gate before exporting.".into());
            });
        }
        if pass.trim().chars().count() < WalletRecoveryVault::MINIMUM_PASSPHRASE_LENGTH {
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note = Some(format!(
                    "Use a recovery passphrase of at least {} characters.",
                    WalletRecoveryVault::MINIMUM_PASSPHRASE_LENGTH
                ));
            });
        }
        if pass != confirm {
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note =
                    Some("Recovery passphrase and confirmation do not match.".into());
            });
        }
        self.clear_vault_passphrase_inputs(window, cx);
        let default_dir = self.service.data_dir().join("backups");
        let suggested = format!("cloak-recovery-{}.cloakvault", Utc::now().format("%Y%m%d"));
        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        let pass_slot = std::sync::Arc::new(std::sync::Mutex::new(Some(pass)));
        let op_gen = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            if let Some(prev) = st.pending_vault_passphrase.take()
                && let Ok(mut g) = prev.lock()
            {
                *g = None;
            }
            st.pending_vault_passphrase = Some(std::sync::Arc::clone(&pass_slot));
            st.vault_op_gen = st.vault_op_gen.saturating_add(1);
            st.vault_busy = true;
            st.vault_status_note =
                Some("Choose a destination for your encrypted .cloakvault archive…".into());
            st.vault_op_gen
        };
        cx.notify();

        let data_dir = self.service.data_dir();
        let svc_check = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            let take_pass = |slot: &std::sync::Arc<std::sync::Mutex<Option<SecretBuf>>>| {
                slot.lock().ok().and_then(|mut g| g.take())
            };
            let Some(dest_path) = picked else {
                let _ = take_pass(&pass_slot);
                let _ = weak.update(cx, |this, cx| {
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .entry_mut(&this.window_id);
                    if st.vault_op_gen == op_gen {
                        st.pending_vault_passphrase = None;
                        st.vault_busy = false;
                        st.vault_status_note = Some("Export cancelled.".into());
                        cx.notify();
                    }
                });
                return;
            };
            let allowed = weak
                .update(cx, |this, cx| {
                    let in_break = this.is_any_break_ui_active(cx);
                    let unlocked = !this.session.read(cx).locked
                        && svc_check.snapshot().is_ok_and(|s| !s.locked);
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .entry_mut(&this.window_id);
                    if st.vault_op_gen != op_gen || !st.terms_accepted || in_break || !unlocked {
                        if st.vault_op_gen == op_gen {
                            st.pending_vault_passphrase = None;
                            st.vault_busy = false;
                            st.vault_status_note =
                                Some("Export cancelled because session or state changed.".into());
                            cx.notify();
                        }
                        return false;
                    }
                    st.pending_vault_passphrase = None;
                    true
                })
                .unwrap_or(false);
            let Some(pass) = (if allowed {
                take_pass(&pass_slot)
            } else {
                let _ = take_pass(&pass_slot);
                None
            }) else {
                return;
            };
            let res = cx
                .background_executor()
                .spawn(async move {
                    if !svc_check.snapshot().is_ok_and(|s| !s.locked) {
                        return Err("Export cancelled because Cloak was locked.".into());
                    }
                    let sum = export_cloakvault_to_path(&data_dir, &dest_path, pass.as_str())?;
                    let rep = inspect_vault_and_backups_readonly(&data_dir);
                    Ok::<(VaultExportSummary, VaultDiskReport), String>((sum, rep))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.vault_op_gen != op_gen {
                    return;
                }
                st.vault_busy = false;
                if locked {
                    return cx.notify();
                }
                st.vault_status_note = Some(match res {
                    Ok((sum, rep)) => {
                        st.vault_disk_report = Some(rep);
                        format!(
                            "{} (sha256:{}… · 0600 atomic write).",
                            sum.summary, sum.sha256_prefix
                        )
                    }
                    Err(err) => format!("Export failed: {err}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_vault_open_picker(
        &self,
        import_into_store: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            self.clear_vault_passphrase_inputs(window, cx);
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note = Some(
                    "Unlock Cloak before verifying or importing a .cloakvault archive.".into(),
                );
            });
        }
        let (terms_ok, pass) = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .read_for(&self.window_id);
            let p1 = SecretBuf::new(
                st.vault_passphrase_input
                    .as_ref()
                    .map(|i| i.read(cx).value().to_string())
                    .unwrap_or_default(),
            );
            (st.terms_accepted, p1)
        };
        if import_into_store && !terms_ok {
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note =
                    Some("Accept the Self-Custodial Terms Gate before importing wallets.".into());
            });
        }
        if pass.trim().is_empty() {
            return self.update_cloud_ui(cx, |st| {
                st.vault_status_note = Some(
                    "Enter the archive passphrase before selecting a .cloakvault file.".into(),
                );
            });
        }
        self.clear_vault_passphrase_inputs(window, cx);
        let prompt = pick(
            import_into_store,
            "Select .cloakvault archive to import",
            "Select .cloakvault archive to decrypt & verify",
        );
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        let pass_slot = std::sync::Arc::new(std::sync::Mutex::new(Some(pass)));
        let op_gen = {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            if let Some(prev) = st.pending_vault_passphrase.take()
                && let Ok(mut g) = prev.lock()
            {
                *g = None;
            }
            st.pending_vault_passphrase = Some(std::sync::Arc::clone(&pass_slot));
            st.vault_op_gen = st.vault_op_gen.saturating_add(1);
            st.vault_busy = true;
            st.vault_status_note = Some(format!("{prompt}…"));
            st.vault_op_gen
        };
        cx.notify();

        let data_dir = self.service.data_dir();
        let svc_check = self.service.clone();
        let reload_tx = import_into_store.then(|| {
            // Detached off-Tokio listener (matches `cloud/detail.rs::spawn_deferred_credential_reload`)
            // so `door_gateway_reload_credentials` still runs if the window entity drops after
            // `credentials.enc` is updated, and `DesktopService` is never dropped inside Tokio.
            let (tx, rx) = smol::channel::bounded::<()>(1);
            let svc = self.service.clone();
            cx.background_executor()
                .spawn(async move {
                    if rx.recv().await.is_ok() {
                        svc.door_gateway_reload_credentials();
                    }
                })
                .detach();
            tx
        });
        cx.spawn(async move |weak, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            let take_pass = |slot: &std::sync::Arc<std::sync::Mutex<Option<SecretBuf>>>| {
                slot.lock().ok().and_then(|mut g| g.take())
            };
            let Some(src_path) = picked.and_then(|mut v| v.pop()) else {
                let _ = take_pass(&pass_slot);
                let _ = weak.update(cx, |this, cx| {
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .entry_mut(&this.window_id);
                    if st.vault_op_gen == op_gen {
                        st.pending_vault_passphrase = None;
                        st.vault_busy = false;
                        st.vault_status_note = Some("Archive selection cancelled.".into());
                        cx.notify();
                    }
                });
                return;
            };
            let allowed = weak
                .update(cx, |this, cx| {
                    let in_break = this.is_any_break_ui_active(cx);
                    let unlocked = !this.session.read(cx).locked
                        && svc_check.snapshot().is_ok_and(|s| !s.locked);
                    let st = cx
                        .default_global::<CloudSphereGlobal>()
                        .entry_mut(&this.window_id);
                    let terms_ok = !import_into_store || st.terms_accepted;
                    if st.vault_op_gen != op_gen || !terms_ok || in_break || !unlocked {
                        if st.vault_op_gen == op_gen {
                            st.pending_vault_passphrase = None;
                            st.vault_busy = false;
                            st.vault_status_note = Some(
                                "Operation cancelled because session or state changed.".into(),
                            );
                            cx.notify();
                        }
                        return false;
                    }
                    st.pending_vault_passphrase = None;
                    true
                })
                .unwrap_or(false);
            let Some(pass) = (if allowed {
                take_pass(&pass_slot)
            } else {
                let _ = take_pass(&pass_slot);
                None
            }) else {
                return;
            };
            let res: Result<(String, Option<VaultDiskReport>), String> = cx
                .background_executor()
                .spawn(async move {
                    if !svc_check.snapshot().is_ok_and(|s| !s.locked) {
                        return Err("Operation cancelled because Cloak was locked.".into());
                    }
                    if import_into_store {
                        let sum = import_cloakvault_from_path(&data_dir, &src_path, pass.as_str())?;
                        if sum.imported_count > 0
                            && let Some(tx) = reload_tx
                        {
                            let _ = tx.try_send(());
                        }
                        let rep = inspect_vault_and_backups_readonly(&data_dir);
                        Ok((
                            format!(
                                "Imported {} ({} duplicate(s) skipped) into encrypted SecretStore.",
                                human_plural(sum.imported_count, "wallet", "wallets"),
                                sum.skipped_duplicates
                            ),
                            Some(rep),
                        ))
                    } else {
                        Ok((verify_cloakvault_file(&src_path, pass.as_str())?, None))
                    }
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let locked = this.session.read(cx).locked;
                let st = cx
                    .default_global::<CloudSphereGlobal>()
                    .entry_mut(&this.window_id);
                if st.vault_op_gen != op_gen {
                    return;
                }
                st.vault_busy = false;
                if locked {
                    return cx.notify();
                }
                let ok_import = import_into_store && res.is_ok();
                st.vault_status_note = Some(match res {
                    Ok((msg, rep_opt)) => {
                        if let Some(rep) = rep_opt {
                            st.vault_disk_report = Some(rep);
                        }
                        msg
                    }
                    Err(err) => format!(
                        "{} failed: {err}",
                        pick(import_into_store, "Import", "Verification")
                    ),
                });
                cx.notify();
                if ok_import {
                    this.trigger_cloud_vault_scan(true, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn render_cloud_overview(
        &self,
        ui: &CloudUiState,
        schemas: &[CloudProviderSchema],
        taxonomy: &EvaluatedPrivacyTaxonomy,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.ensure_cloud_session_observer(cx);
        if !ui.bridge_journal_loaded {
            self.trigger_bridge_journal_scan(cx);
        }
        let now = Utc::now();
        let break_mode = self.break_ui_mode(cx);
        let rails = build_rail_balances(break_mode);
        let events = build_cloud_activity_events(break_mode);
        let analytics = build_cloud_spend_analytics(&events, ui.analytics_range, None, now);
        let chart_points = build_spend_series(&events, ui.analytics_range, now);
        let dark = cx.theme().is_dark();

        let selected_vec: Vec<_> = ui.selected_tags.iter().copied().collect();
        let allowed = |s: &&CloudProviderSchema| {
            is_cloud_tab_allowed(
                CloudTab::Provider(s.key),
                stamp.effective_profile,
                stamp.offline,
            )
        };
        let allowed_count = schemas.iter().filter(allowed).count();
        let filtered: Vec<&CloudProviderSchema> = schemas
            .iter()
            .filter(|s| allowed(s) && provider_matches_tags(&s.modes, &selected_vec))
            .collect();
        let (wid_range, weak_range) = (self.window_id.clone(), cx.weak_entity());
        let range_controls = btn_pair(
            choice_strip(
                "range",
                &[
                    (ActivityRangeFilter::Today, "Today"),
                    (ActivityRangeFilter::SevenDays, "7d"),
                    (ActivityRangeFilter::ThirtyDays, "30d"),
                    (ActivityRangeFilter::All, "All"),
                ],
                ui.analytics_range,
                move |rng, _, cx| {
                    cx.default_global::<CloudSphereGlobal>()
                        .entry_mut(&wid_range)
                        .analytics_range = rng;
                    let _ = weak_range.update(cx, |_, cx| cx.notify());
                },
            ),
            act_btn(
                "cloud-export-csv-preview",
                "Export CSV",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.update_cloud_ui(cx, |st| {
                        st.csv_export_preview_open = !st.csv_export_preview_open;
                    });
                }),
            ),
        )
        .gap_1()
        .into_any_element();

        let clear_tags = (!ui.selected_tags.is_empty()).then(|| {
            act_btn(
                "cloud-clear-tag-filters",
                "Clear filters",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.update_cloud_ui(cx, |st| st.selected_tags.clear())
                }),
            )
            .into_any_element()
        });
        let prov_title = format!(
            "Cloud Providers ({})",
            if ui.selected_tags.is_empty() {
                human_plural(filtered.len(), "provider", "providers")
            } else {
                format!("{} of {allowed_count}", filtered.len())
            }
        );

        scroll_pane("cloud-overview-scroll")
            .gap_4()
            .child(section_sub(
                "Unified Balance Summary",
                "Self-custodial wallet rails stay strictly separate from provider account credits.",
                cx,
            ))
            .child(list_or_notice(
                rails.is_empty(),
                pick(
                    break_mode == BreakUiMode::Normal,
                    "Pending live wallet & credit sync",
                    "No funded cloud rails",
                ),
                pick(
                    break_mode == BreakUiMode::Normal,
                    "No live cloud wallet balances synced yet. Connect a self-custodial rail or API key to inspect balances.",
                    "Configure an API key or fund a self-custodial rail below.",
                ),
                cx,
                |cx| {
                    metrics_rows(
                        rails.iter().map(|r| {
                            let scope = pick(r.separate_from_wallet, "Account Credit", "Wallet Rail");
                            (
                                format!("{} · {} ({scope})", r.rail_name, r.asset_label),
                                r.amount_display.clone(),
                                end_truncate(&r.note, 56),
                            )
                        }),
                        cx,
                    )
                },
            ))
            .child(header_bar(
                "Spend Analytics",
                Some(
                    format!(
                        "{} · Wallet {} · Account {} · DIEM {}",
                        human_plural(analytics.total_turns, "turn", "turns"),
                        format_usd_micros(analytics.wallet_stablecoins_micro_usd),
                        format_usd_micros(analytics.account_credits_micro_usd),
                        format_usd_micros(analytics.diem_credits_micro_usd),
                    )
                    .into(),
                ),
                Some(range_controls),
                cx,
            ))
            .child(
                settings_group("cloud-spend-chart-group", cx)
                    .p_3()
                    .gap_2()
                    .when(analytics.unresolved_turns > 0, |el| {
                        el.child(banner(
                            NoticeTone::SecurityOrange,
                            format!(
                                "{} with unresolved cost",
                                human_plural(analytics.unresolved_turns, "turn", "turns")
                            ),
                            "Interrupted or unpriced turns stay unresolved and never fake $0.",
                            cx,
                        ))
                    })
                    .when(analytics.total_turns == 0, |el| {
                        el.child(quiet_value("No cloud spend recorded in this range yet.", cx))
                    })
                    .when(analytics.total_turns > 0, |el| {
                        el.child(
                            div().w_full().min_w_0().h(px(150.)).child(
                                BarChart::new(chart_points)
                                    .id("cloud-30d-spend-bar-chart")
                                    .accessibility_label("Cloud inference spend in USD")
                                    .band(|p| p.label.clone())
                                    .value(|p| p.usd_f64)
                                    .tooltip_value(|p, v| {
                                        format!("${v:.2} ({})", human_plural(p.turns, "turn", "turns"))
                                            .into()
                                    })
                                    .tick_margin(2)
                                    .appear(false),
                            ),
                        )
                    })
                    .when(ui.csv_export_preview_open, |el| {
                        let sample = format_cloud_activity_csv(
                            &analytics.recent_events.iter().take(4).cloned().collect::<Vec<_>>(),
                        );
                        el.child(
                            quiet_value(
                                format!(
                                    "15-column formula-safe CSV preview (zero prompts/keys):\n{}",
                                    end_truncate(&sample, 420)
                                ),
                                cx,
                            )
                            .p_2()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border),
                        )
                    }),
            )
            .child(header_bar(
                prov_title,
                Some("Filter by verified privacy property (colorblind-safe Okabe-Ito tags).".into()),
                clear_tags,
                cx,
            ))
            .child(
                row_wrap()
                    .id("cloud-privacy-taxonomy-bar")
                    .w_full()
                    .min_w_0()
                    .children(taxonomy.tags.iter().map(|meta| {
                        let (tag, active) = (meta.id, ui.selected_tags.contains(&meta.id));
                        div()
                            .id(format!("taxonomy-tag-{tag:?}"))
                            .cursor_pointer()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(if active {
                                Hsla::from(rgb(tag_accent_hex(meta, dark)))
                            } else {
                                cx.theme().border
                            })
                            .bg(if active { cx.theme().primary } else { cx.theme().secondary })
                            .text_xs()
                            .font_medium()
                            .text_color(if active {
                                cx.theme().primary_foreground
                            } else {
                                cx.theme().foreground
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_cloud_ui(cx, |st| {
                                    if !st.selected_tags.remove(&tag) {
                                        st.selected_tags.insert(tag);
                                    }
                                });
                            }))
                            .child(format!("{} {}", tag_marker(tag), meta.label))
                    })),
            )
            .child(self.render_provider_gallery(&filtered, taxonomy, dark, cx))
            .child(section_sub(
                "Cross-Rail Bridge · Arc / Circle Gateway / CCTP",
                "Move funds between Base USDC, Arc USDC, Tempo USDC.e, and Ethereum ETH.",
                cx,
            ))
            .child(self.render_cross_rail_bridge_card(ui, stamp, cx))
            .child(section_sub(
                "Terms Gate & .cloakvault Recovery",
                "Portable PBKDF2-HMAC-SHA512 (600k) + ChaCha20-Poly1305 encrypted wallet backup.",
                cx,
            ))
            .child(self.render_terms_and_vault_card(ui, cx))
    }

    fn bridge_asset_bar(
        &self,
        prefix: &'static str,
        assets: impl Iterator<Item = BridgeAsset>,
        active: BridgeAsset,
        apply: fn(&mut CloudUiState, BridgeAsset),
        cx: &mut Context<Self>,
    ) -> Div {
        row_wrap().gap_1().children(assets.map(|asset| {
            choice_btn(
                format!("{prefix}-{}", asset.id()),
                asset.short_label(),
                active == asset,
                cx.listener(move |this, _, _, cx| this.update_cloud_ui(cx, |st| apply(st, asset))),
            )
        }))
    }

    fn render_cross_rail_bridge_card(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess_locked = self.session.read(cx).locked;
        let allowed = !sess_locked
            && ui.terms_accepted
            && stamp.effective_profile == SecurityProfile::PrivateCloud
            && !stamp.offline
            && !(ui.token_tor && !stamp.tor_available);
        let circle =
            CrossRailBridgePolicy::circle_alternative_note(ui.bridge_origin, ui.bridge_dest);
        let privacy = CrossRailBridgePolicy::privacy_notice(ui.bridge_origin, ui.bridge_dest);
        let note = ui
            .bridge_status_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .map(str::to_owned);
        let live_quote = ui
            .bridge_live_quote
            .as_ref()
            .filter(|q| q.stamp == stamp)
            .cloned();
        let burn_sub = match &ui.bridge_journal_note {
            Some(err) => format!("{err} · Max fee cap $25"),
            None => format!(
                "Pending CCTP burns: {} · Circle Gateway & Relay.link · Max fee cap $25",
                ui.bridge_pending_burns_count
            ),
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if stamp.effective_profile == SecurityProfile::AnonCloud {
            rows.push(padded_notice(
                NoticeTone::SecurityOrange,
                "Cross-rail bridging paused under Anonymous cloud",
                Some(
                    "Switch to Private cloud in Settings to fetch Relay.link / Circle Gateway quotes."
                        .into(),
                ),
                cx,
            ));
        } else if ui.token_tor && !stamp.tor_available {
            rows.push(padded_notice(
                NoticeTone::SecurityOrange,
                "Token Tor routing is enabled, but Tor is stopped",
                Some(
                    "Bridge quote requests stop cleanly instead of falling back to clearnet."
                        .into(),
                ),
                cx,
            ));
        }
        rows.extend([
            row_sub(
                "Origin rail",
                ui.bridge_origin.gas_summary(),
                self.bridge_asset_bar(
                    "bridge-orig",
                    BridgeAsset::ALL.into_iter(),
                    ui.bridge_origin,
                    |st, asset| {
                        st.bridge_origin = asset;
                        st.bridge_amount_preset = asset.presets()[0];
                        if st.bridge_dest == asset {
                            st.bridge_dest = BridgeAsset::ALL
                                .into_iter()
                                .find(|a| *a != asset)
                                .unwrap_or(BridgeAsset::ArcUsdc);
                        }
                        st.bridge_quote_abort.abort_now();
                        st.bridge_quote_gen = st.bridge_quote_gen.saturating_add(1);
                        st.bridge_quote_busy = false;
                        st.bridge_live_quote = None;
                        st.bridge_status_note = None;
                    },
                    cx,
                ),
                cx,
            ),
            row_sub(
                "Destination rail",
                circle.unwrap_or_else(|| {
                    "Self-custodial Relay.link quote with hard $25 fee cap.".into()
                }),
                self.bridge_asset_bar(
                    "bridge-dest",
                    BridgeAsset::ALL
                        .into_iter()
                        .filter(|a| *a != ui.bridge_origin),
                    ui.bridge_dest,
                    |st, asset| {
                        st.bridge_dest = asset;
                        st.bridge_quote_abort.abort_now();
                        st.bridge_quote_gen = st.bridge_quote_gen.saturating_add(1);
                        st.bridge_quote_busy = false;
                        st.bridge_live_quote = None;
                        st.bridge_status_note = None;
                    },
                    cx,
                ),
                cx,
            ),
            row_sub(
                "Amount preset & CCTP / Circle Gateway lifecycle",
                burn_sub,
                row_wrap()
                    .children(ui.bridge_origin.presets().iter().copied().map(|amt| {
                        choice_btn(
                            format!("bridge-amt-{amt}"),
                            amt,
                            ui.bridge_amount_preset == amt,
                            cx.listener(move |this, _, _, cx| {
                                this.update_cloud_ui(cx, |st| {
                                    st.bridge_amount_preset = amt;
                                    st.bridge_quote_abort.abort_now();
                                    st.bridge_quote_gen = st.bridge_quote_gen.saturating_add(1);
                                    st.bridge_quote_busy = false;
                                    st.bridge_live_quote = None;
                                    st.bridge_status_note = None;
                                });
                            }),
                        )
                    }))
                    .child(btn(
                        "cloud-bridge-preview-quote",
                        pick(ui.bridge_quote_busy, "Fetching…", "Preview Live Quote"),
                        Btn::Primary,
                        !allowed || ui.bridge_quote_busy,
                        cx.listener(|this, _, _, cx| this.trigger_live_bridge_quote(cx)),
                    ))
                    .when(ui.bridge_quote_busy, |row| {
                        row.child(act_btn(
                            "cloud-bridge-cancel-quote",
                            "Cancel",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.update_cloud_ui(cx, |st| {
                                    st.bridge_quote_abort.abort_now();
                                    st.bridge_quote_gen = st.bridge_quote_gen.saturating_add(1);
                                    st.bridge_quote_busy = false;
                                    st.bridge_status_note = None;
                                });
                            }),
                        ))
                    }),
                cx,
            ),
        ]);
        if let Some(lq) = live_quote {
            let route_detail = match (&lq.quote.base_permit, &lq.quote.deposit_address) {
                (Some(permit), _) => {
                    let exp = DateTime::<Utc>::from_timestamp(permit.valid_before as i64, 0)
                        .map(|dt| dt.format("%H:%M:%S UTC").to_string())
                        .unwrap_or_else(|| permit.valid_before.to_string());
                    format!(
                        "Gasless Base EIP-3009 permit ({}) · expires {exp} · spender {}",
                        permit.api,
                        middle_truncate(&permit.to, 18)
                    )
                }
                (_, Some(dep)) => {
                    format!("Deposit address route · to {}", middle_truncate(dep, 20))
                }
                _ => "Relay.link execution route".into(),
            };
            let cctp_note = lq
                .circle_cctp_fee_bps
                .map(|bps| format!(" · Circle IRIS CCTP min fee: {bps} bps"))
                .unwrap_or_default();
            rows.push(
                v_flex()
                    .id("cloud-bridge-live-quote-box")
                    .px_3()
                    .py_2p5()
                    .gap_1()
                    .when_some(lq.policy_violation.clone(), |el, viol| {
                        el.child(banner(
                            NoticeTone::ErrorRed,
                            "Blocked by Cross-Rail Bridge Policy",
                            viol,
                            cx,
                        ))
                    })
                    .when(!lq.wallet_ready, |el| {
                        el.child(banner(
                            NoticeTone::SecurityOrange,
                            "Read-only fee estimate (local wallet not created yet)",
                            "Create self-custodial wallets for both chains before signing a bridge transfer.",
                            cx,
                        ))
                    })
                    .child(section_heading_xs(format!(
                        "{} {} -> {} {} (~${})",
                        lq.quote.amount_in_formatted,
                        lq.quote.amount_in_symbol,
                        lq.quote.amount_out_formatted,
                        lq.quote.amount_out_symbol,
                        lq.quote.amount_out_usd,
                    )))
                    .child(quiet_value(
                        format!(
                            "Relayer ${} · Gas ${} · Total ${:.2} · ETA ~{}s · {}{cctp_note}",
                            lq.quote.relayer_fee_usd,
                            lq.quote.gas_fee_usd,
                            lq.quote.total_fee_usd(),
                            lq.quote.time_estimate_seconds,
                            pick(lq.via_tor, "Tor circuit", "Direct HTTPS"),
                        ),
                        cx,
                    ))
                    .child(selectable_mono(
                        "cloud-bridge-quote-route",
                        format!(
                            "{route_detail} · requestId {}",
                            middle_truncate(&lq.quote.request_id, 24)
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        rows.push(
            v_flex()
                .px_3()
                .py_2()
                .gap_1()
                .child(quiet_value(privacy, cx))
                .when_some(note, |el, n| el.child(div().text_xs().child(n)))
                .into_any_element(),
        );
        grouped_rows("cloud-cross-rail-bridge-group", rows, cx)
    }

    fn render_terms_and_vault_card(
        &self,
        ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sess_locked = self.session.read(cx).locked;
        let mut rows: Vec<AnyElement> = vec![
            check_row(
                format!("Self-Custodial Terms Gate (v{CURRENT_WALLET_TERMS_VERSION})"),
                "Required before funding wallets, opening Tempo channels, or bridging.",
                (
                    "cloud-terms-accept-checkbox",
                    pick(ui.terms_accepted, "Accepted", "Accept terms"),
                    ui.terms_accepted,
                    false,
                ),
                cx.listener(|this, checked, _, cx| {
                    let v = *checked;
                    this.update_cloud_ui(cx, |st| {
                        st.terms_accepted = v;
                        if !v {
                            st.bridge_quote_abort.abort_now();
                            st.bridge_quote_gen = st.bridge_quote_gen.saturating_add(1);
                            st.bridge_quote_busy = false;
                            st.bridge_live_quote = None;
                            st.bridge_status_note = None;
                        }
                    });
                }),
                cx,
            ),
            row_sub(
                ".cloakvault Encrypted Backup & Recovery",
                "Inspect disk archives, verify/decrypt backups, or export/import 0600 encrypted archives.",
                act_btn(
                    "cloud-vault-toggle",
                    pick(ui.vault_panel_open, "Hide Recovery", "Manage .cloakvault…"),
                    Btn::Ghost,
                    cx.listener(|this, _, window, cx| {
                        let closing = cx
                            .default_global::<CloudSphereGlobal>()
                            .read_for(&this.window_id)
                            .vault_panel_open;
                        if closing {
                            this.clear_vault_passphrase_inputs(window, cx);
                        }
                        this.update_cloud_ui(cx, |st| st.vault_panel_open = !st.vault_panel_open);
                    }),
                ),
                cx,
            ),
        ];
        if ui.vault_panel_open {
            let has_pass_inputs = ui.vault_passphrase_input.is_some();
            rows.push(
                v_flex()
                    .px_3()
                    .py_2p5()
                    .gap_2()
                    .child(quiet_value(
                        "Format: regents-cloak-wallet-vault v1 · PBKDF2-HMAC-SHA512 (600,000 iters) + ChaCha20-Poly1305 + versioned AAD.",
                        cx,
                    ))
                    .when(!sess_locked, |el| {
                        el.when_some(ui.vault_passphrase_input.clone(), |inner, inp| {
                            inner.child(
                                Input::new(&inp)
                                    .id("cloud-vault-passphrase-input")
                                    .mask_toggle()
                                    .w_full(),
                            )
                        })
                        .when_some(ui.vault_confirm_input.clone(), |inner, inp| {
                            inner.child(
                                Input::new(&inp)
                                    .id("cloud-vault-confirm-input")
                                    .mask_toggle()
                                    .w_full(),
                            )
                        })
                    })
                    .child(
                        row_wrap()
                            .gap_1()
                            .child(btn(
                                "cloud-vault-inspect-btn",
                                pick(ui.vault_busy, "Scanning…", "Inspect Disk & Keystore"),
                                Btn::Ghost,
                                sess_locked || ui.vault_busy,
                                cx.listener(|this, _, _, cx| this.trigger_vault_disk_inspect(cx)),
                            ))
                            .child(btn(
                                "cloud-vault-passphrase-btn",
                                pick(has_pass_inputs, "Focus Passphrase", "Enter Passphrase…"),
                                Btn::Ghost,
                                sess_locked || ui.vault_busy,
                                cx.listener(|this, _, window, cx| {
                                    if this.session.read(cx).locked {
                                        return;
                                    }
                                    let existing = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .read_for(&this.window_id)
                                        .vault_passphrase_input;
                                    let p1 = existing.unwrap_or_else(|| {
                                        let a = cx.new(|cx| {
                                            cloak_ui_kit::capped_input(
                                                window,
                                                cx,
                                                "Recovery passphrase (12+ characters)…",
                                                256,
                                            )
                                            .masked(true)
                                        });
                                        let b = cx.new(|cx| {
                                            cloak_ui_kit::capped_input(
                                                window,
                                                cx,
                                                "Confirm recovery passphrase (for export)…",
                                                256,
                                            )
                                            .masked(true)
                                        });
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        st.vault_passphrase_input = Some(a.clone());
                                        st.vault_confirm_input = Some(b);
                                        a
                                    });
                                    let fh = p1.focus_handle(cx);
                                    window.focus(&fh, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(btn(
                                "cloud-vault-export-btn",
                                "Export .cloakvault…",
                                Btn::Primary,
                                sess_locked || !ui.terms_accepted || ui.vault_busy,
                                cx.listener(|this, _, window, cx| {
                                    this.trigger_vault_export_picker(window, cx);
                                }),
                            ))
                            .child(btn(
                                "cloud-vault-verify-btn",
                                "Verify .cloakvault…",
                                Btn::Ghost,
                                sess_locked || ui.vault_busy,
                                cx.listener(|this, _, window, cx| {
                                    this.trigger_vault_open_picker(false, window, cx);
                                }),
                            ))
                            .child(btn(
                                "cloud-vault-import-btn",
                                "Import .cloakvault…",
                                Btn::Ghost,
                                sess_locked || !ui.terms_accepted || ui.vault_busy,
                                cx.listener(|this, _, window, cx| {
                                    this.trigger_vault_open_picker(true, window, cx);
                                }),
                            )),
                    )
                    .when_some(ui.vault_disk_report.clone(), |el, rep| {
                        let tone = if rep.keystore_corrupt
                            || rep.corrupt_envelopes > 0
                            || rep.symlink_refused > 0
                        {
                            NoticeTone::ErrorRed
                        } else {
                            NoticeTone::LiveGreen
                        };
                        let detail = if rep.corrupt_details.is_empty() {
                            format!(
                                "Scanned {} · Keystore: {} · {} · {}.",
                                middle_truncate(&rep.scanned_dir, 46),
                                rep.keystore_status,
                                human_plural(rep.local_wallet_count, "wallet", "wallets"),
                                human_plural(rep.configured_key_count, "API key", "API keys"),
                            )
                        } else {
                            format!(
                                "Keystore: {} · Issues: {}",
                                rep.keystore_status,
                                end_truncate(&rep.corrupt_details.join("; "), 180)
                            )
                        };
                        el.child(banner(
                            tone,
                            format!(
                                "Disk Inspect: {} valid · {} corrupt · {} symlink refused",
                                rep.valid_envelopes, rep.corrupt_envelopes, rep.symlink_refused
                            ),
                            detail,
                            cx,
                        ))
                    })
                    .when_some(ui.vault_status_note.clone(), |el, note| {
                        el.child(div().text_xs().child(note))
                    })
                    .into_any_element(),
            );
        }
        grouped_rows("cloud-terms-vault-group", rows, cx)
    }

    fn render_provider_gallery(
        &self,
        providers: &[&CloudProviderSchema],
        taxonomy: &EvaluatedPrivacyTaxonomy,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if providers.is_empty() {
            return empty_group(
                "cloud-provider-gallery-empty",
                "No cloud providers match the active privacy filter combination. Clear filters to see all available providers.",
                cx,
            );
        }
        let rows = providers.iter().map(|schema| {
            let key = schema.key;
            let mode = schema
                .modes
                .iter()
                .find(|m| m.runnable)
                .or(schema.modes.first());
            let chips = mode.into_iter().flat_map(|m| {
                m.enforced_tags.iter().filter_map(|tag| {
                    taxonomy
                        .tags
                        .iter()
                        .find(|meta| meta.id == *tag)
                        .map(|meta| render_privacy_tag_chip(meta, dark))
                })
            });
            row_sub(
                schema.display_name.clone(),
                end_truncate(schema.subtitle, 108),
                row_wrap().children(chips).child(act_btn(
                    format!("open-provider-{}", key.id()),
                    "Configure ›",
                    Btn::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.update_cloud_ui(cx, |st| st.active_tab = CloudTab::Provider(key));
                    }),
                )),
                cx,
            )
        });
        grouped_rows("cloud-provider-gallery", rows, cx)
    }

    pub(super) fn render_cloud_activity_tab(
        &self,
        _ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let evs = Rc::new(build_cloud_activity_events(self.break_ui_mode(cx)));
        let count = evs.len();
        v_flex()
            .id("cloud-activity-surface")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .child(header_bar(
                format!(
                    "Cloud Activity Ledger ({})",
                    human_plural(count, "event", "events")
                ),
                Some(
                    "Virtualized metadata-only ledger (zero prompt text or API keys stored)."
                        .into(),
                ),
                Some(quiet_value("Virtualized · 0 pagination footers", cx).into_any_element()),
                cx,
            ))
            .child(list_or_notice(
                count == 0,
                "No cloud activity recorded",
                "Live cloud inference turns and settlement receipts appear here automatically.",
                cx,
                |cx| {
                    vlist_flex_frame(
                        "cloud-activity-virtual-frame",
                        240.0,
                        uniform_list(
                            "cloud-activity-uniform-list",
                            count,
                            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| {
                                        let ev = &evs[ix];
                                        let cost = ev
                                            .compute_value_micro_usd
                                            .map(format_usd_micros)
                                            .unwrap_or_else(|| "Cost unknown".into());
                                        let st_lbl = match ev.status {
                                            CloudUsageStatus::Settled => "Settled",
                                            CloudUsageStatus::Estimated => "Estimated",
                                            CloudUsageStatus::Unresolved => "Pending",
                                            CloudUsageStatus::Released => "Released",
                                            CloudUsageStatus::Failed => "Stopped",
                                        };
                                        vlist_row(
                                            ("cloud-act-row", ix),
                                            48.0,
                                            cx.theme().border,
                                            format!(
                                                "{} · {}",
                                                ev.rail_label,
                                                middle_truncate(&ev.model, 36)
                                            ),
                                            Some(
                                                format!(
                                                    "{} · {}",
                                                    end_truncate(&ev.app_name, 34),
                                                    ev.timestamp.format("%b %d · %H:%M UTC")
                                                )
                                                .into(),
                                            ),
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .child(quiet_value(st_lbl, cx))
                                                .child(section_heading_xs(cost)),
                                            cx,
                                        )
                                        .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .size_full(),
                        cx,
                    )
                },
            ))
    }
}
