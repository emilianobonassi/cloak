//! Phase 4B: Live Arkhai Simple Compute Market (SCM) Registry orderbook client over direct HTTPS
//! (`PrivateCloud` only; Tor transport planned next). Holds fetched offers strictly in a bounded
//! 60-second in-memory TTL cache (zero disk churn) and feeds real-time per-GPU pricing into
//! `route_compute_intent`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::arkhai::evm::{require_direct_https_posture, validate_https_endpoint};
use crate::arkhai::{ArkhaiError, ArkhaiGpu, checked_escrow_total_cents};
use crate::privacy_shield::PrivacyShield;
use crate::security_profile::SecurityProfile;
use crate::taskmarket::scan_brief_for_prompt_injection;

pub const DEFAULT_ARKHAI_REGISTRY_URL: &str = "https://registry.arkhai.io";

const DESCRIPTOR_PATH: &str = "/.well-known/arkhai/registry-descriptor.json";
const MAX_HTTP_BODY_BYTES: usize = 256 * 1024;
const MAX_CACHE_ENTRIES: usize = 8;
const CACHE_TTL_SECS: i64 = 60;
const MAX_RETURNED_LISTINGS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRegistryDescriptor {
    pub registry_url: String,
    pub name: Option<String>,
    pub domains: Vec<String>,
    pub admission: Option<String>,
    pub verified_descriptor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveOrderbookListing {
    pub listing_id: String,
    pub reference: String,
    pub storefront_url: Option<String>,
    pub gpu: ArkhaiGpu,
    pub gpu_count: u32,
    pub hourly_vm_cents: u64,
    pub fees_cents: u64,
    pub max_hours: u32,
    pub settlement_chains: Vec<u64>,
    pub alkahest_supported: bool,
    pub canonical_quote_line: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveOrderbookSnapshot {
    pub registry_url: String,
    pub fetched_at_utc: String,
    pub from_cache: bool,
    pub descriptor: Option<LiveRegistryDescriptor>,
    pub listings: Vec<LiveOrderbookListing>,
    pub dropped_injection_count: usize,
    pub scrubbed_secret_count: usize,
    pub live_per_gpu_hourly_cents: HashMap<String, u64>,
}

#[derive(Clone)]
struct CachedOrderbook {
    fetched_at: DateTime<Utc>,
    snapshot: LiveOrderbookSnapshot,
}

fn orderbook_cache() -> &'static Mutex<HashMap<(String, u32), CachedOrderbook>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, u32), CachedOrderbook>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns the lowest non-expired cached live per-GPU hourly rate (in USD cents) and source host.
pub fn best_live_per_gpu_hourly_cents(gpu: ArkhaiGpu, now: DateTime<Utc>) -> Option<(u64, String)> {
    let guard = orderbook_cache().lock().ok()?;
    let key = gpu.as_str();
    let mut best: Option<(u64, String)> = None;
    for entry in guard.values() {
        if now.signed_duration_since(entry.fetched_at).num_seconds() > CACHE_TTL_SECS {
            continue;
        }
        if let Some(&cents) = entry.snapshot.live_per_gpu_hourly_cents.get(key)
            && cents > 0
            && best.as_ref().is_none_or(|(b, _)| cents < *b)
        {
            let host = url::Url::parse(&entry.snapshot.registry_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| "SCM registry".into());
            best = Some((cents, host));
        }
    }
    best
}

pub fn clear_live_orderbook_cache() {
    if let Ok(mut g) = orderbook_cache().lock() {
        g.clear();
    }
}

async fn bounded_get_json(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, String)],
    label: &str,
) -> Result<Value, ArkhaiError> {
    let mut req = client.get(url).timeout(Duration::from_secs(12));
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    let mut resp = req
        .send()
        .await
        .map_err(|e| ArkhaiError::coded("transport_error", format!("{label} failed: {e}")))?;
    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let detail = if resp.status().is_redirection() || code == 404 {
            format!("{label} returned HTTP {code} (not serving open listings at this URL yet)")
        } else {
            format!("{label} HTTP {}", resp.status())
        };
        return Err(ArkhaiError::coded("transport_error", detail));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| ArkhaiError::coded("transport_error", format!("{label} read failed: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > MAX_HTTP_BODY_BYTES {
            return Err(ArkhaiError::coded("transport_error", format!("{label} exceeded 256 KiB cap")));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|e| ArkhaiError::coded("transport_error", format!("{label} invalid JSON: {e}")))
}

fn sanitize_label(raw: &str, fallback: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '|'))
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() || trimmed.contains('@') || trimmed.contains("http") {
        return fallback.into();
    }
    let out: String = trimmed.chars().take(48).collect();
    if out.trim().is_empty() { fallback.into() } else { out.trim().into() }
}

fn parse_usd_value(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Some(u.saturating_mul(100))
            } else {
                n.as_f64()
                    .filter(|f| f.is_finite() && *f >= 0.0 && *f <= 1_000_000.0)
                    .map(|f| (f * 100.0).round() as u64)
            }
        }
        Value::String(s) => {
            let t = s.trim().trim_start_matches('$').replace(',', "");
            let f: f64 = t.parse().ok()?;
            (f.is_finite() && (0.0..=1_000_000.0).contains(&f)).then(|| (f * 100.0).round() as u64)
        }
        _ => None,
    }
}

fn find_cents(obj: &serde_json::Map<String, Value>, cents_keys: &[&str], usd_keys: &[&str]) -> Option<u64> {
    for k in cents_keys {
        if let Some(v) = obj.get(*k).and_then(Value::as_u64) {
            return Some(v);
        }
    }
    for k in usd_keys {
        if let Some(v) = obj.get(*k).and_then(parse_usd_value) {
            return Some(v);
        }
    }
    None
}

fn detect_gpu_and_count(item: &serde_json::Map<String, Value>) -> Option<(ArkhaiGpu, u32)> {
    let res = item.get("listing_resource").or_else(|| item.get("resource")).and_then(Value::as_object);
    let gpu_raw = res
        .and_then(|r| {
            ["gpu", "gpu_model", "gpuModel", "accelerator", "model"]
                .iter()
                .find_map(|k| r.get(*k).and_then(Value::as_str))
        })
        .or_else(|| ["gpu", "gpu_model", "gpuModel"].iter().find_map(|k| item.get(*k).and_then(Value::as_str)));
    let gpu = gpu_raw.and_then(|s| {
        let up = s.to_ascii_uppercase();
        ["B200", "H200", "H100", "A100"]
            .into_iter()
            .find(|k| up.contains(k))
            .and_then(ArkhaiGpu::parse_case_insensitive)
    })?;
    let count = res
        .and_then(|r| ["gpu_count", "gpuCount", "count"].iter().find_map(|k| r.get(*k).and_then(Value::as_u64)))
        .or_else(|| ["gpu_count", "gpuCount", "count"].iter().find_map(|k| item.get(*k).and_then(Value::as_u64)))
        .unwrap_or(1)
        .clamp(1, 999) as u32;
    Some((gpu, count))
}

fn extract_settlement_info(item: &serde_json::Map<String, Value>) -> (Vec<u64>, bool) {
    let mut chains = Vec::new();
    let mut alkahest = false;
    for key in ["settlement_options", "settlementOptions", "accepted_escrows", "acceptedEscrows"] {
        let Some(arr) = item.get(key).and_then(Value::as_array) else { continue };
        for entry in arr {
            let text = entry.to_string().to_ascii_lowercase();
            if text.contains("alkahest") {
                alkahest = true;
            }
            if let Some(cid) = entry.get("chain_id").or_else(|| entry.get("chainId")).and_then(Value::as_u64)
                && !chains.contains(&cid)
            {
                chains.push(cid);
            }
            if let Some(net) = entry.get("network").or_else(|| entry.get("chain")).and_then(Value::as_str) {
                let mapped = match net.to_ascii_lowercase().as_str() {
                    "base_sepolia" | "base-sepolia" => Some(84532),
                    "ethereum" | "ethereum_mainnet" | "mainnet" => Some(1),
                    "base" | "base_mainnet" => Some(8453),
                    _ => None,
                };
                if let Some(cid) = mapped && !chains.contains(&cid) {
                    chains.push(cid);
                }
            }
        }
    }
    (chains, alkahest)
}

/// Fetches open listings (and optional registry descriptor) from an SCM registry over direct HTTPS.
#[allow(clippy::too_many_arguments)]
pub async fn fetch_live_listings(
    registry_url: &str,
    read_api_key: Option<&str>,
    default_hours: u32,
    force_refresh: bool,
    security_profile: SecurityProfile,
    offline_session_enforced: bool,
    now: DateTime<Utc>,
    allow_loopback_http: bool,
) -> Result<LiveOrderbookSnapshot, ArkhaiError> {
    require_direct_https_posture(security_profile, offline_session_enforced)?;
    let parsed = validate_https_endpoint(registry_url, allow_loopback_http)?;
    let base = parsed.as_str().trim_end_matches('/').to_string();
    let hours = default_hours.clamp(1, 9_999);

    let has_auth_key = read_api_key.map(str::trim).is_some_and(|k| !k.is_empty());
    let cache_key = (base.clone(), hours);

    if !force_refresh && !has_auth_key && let Ok(guard) = orderbook_cache().lock() && let Some(hit) = guard.get(&cache_key) {
        if now.signed_duration_since(hit.fetched_at).num_seconds() <= CACHE_TTL_SECS {
            let mut snap = hit.snapshot.clone();
            snap.from_cache = true;
            return Ok(snap);
        }
    }

    let client = crate::arkhai::evm::build_pinned_https_client(&parsed, allow_loopback_http, 12).await?;

    // 1. Best-effort public registry descriptor read (`/.well-known/arkhai/registry-descriptor.json`).
    let desc_url = format!("{base}{DESCRIPTOR_PATH}");
    let desc_headers = [
        ("Market-Operation", "registry.descriptor.read".to_string()),
        ("Market-Request-ID", Uuid::new_v4().to_string()),
    ];
    let descriptor = bounded_get_json(&client, &desc_url, &desc_headers, "SCM descriptor")
        .await
        .ok()
        .and_then(|v| {
            let obj = v.as_object()?;
            let name = obj
                .get("name")
                .or_else(|| obj.get("registry_name"))
                .and_then(Value::as_str)
                .map(|s| sanitize_label(s, "SCM Registry"));
            let domains = obj
                .get("domains")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(|s| sanitize_label(s, "compute")).take(8).collect())
                .unwrap_or_default();
            let admission = obj
                .get("admission")
                .and_then(|a| a.as_str().or_else(|| a.get("mode").and_then(Value::as_str)))
                .map(|s| sanitize_label(s, "public"));
            Some(LiveRegistryDescriptor {
                registry_url: base.clone(),
                name,
                domains,
                admission,
                verified_descriptor: true,
            })
        });

    // 2. Query open listings (`GET /listings?status=open&limit=50`).
    let listings_url = format!("{base}/listings?status=open&limit=50");
    let mut headers = vec![
        ("Market-Operation", "listing.list".to_string()),
        ("Market-Request-ID", Uuid::new_v4().to_string()),
    ];
    if let Some(key) = read_api_key.map(str::trim).filter(|s| !s.is_empty()) {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let body = bounded_get_json(&client, &listings_url, &headers, "SCM listings").await?;
    let raw_items: Vec<&Value> = match &body {
        Value::Array(a) => a.iter().collect(),
        Value::Object(m) => m
            .get("items")
            .or_else(|| m.get("listings"))
            .or_else(|| m.get("quotes"))
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let def_exp = (now + ChronoDuration::hours(2)).format("%Y-%m-%dT%H:%MZ").to_string();
    let mut listings = Vec::new();
    let mut dropped_injection_count = 0usize;
    let mut scrubbed_secret_count = 0usize;
    let mut live_per_gpu_hourly_cents: HashMap<String, u64> = HashMap::new();

    for (idx, val) in raw_items.into_iter().enumerate() {
        if listings.len() >= MAX_RETURNED_LISTINGS {
            break;
        }
        let Some(obj) = val.as_object() else { continue };
        let serialized = val.to_string();
        if scan_brief_for_prompt_injection(&serialized).flagged {
            dropped_injection_count += 1;
            continue;
        }
        let (_, scrubbed) = PrivacyShield::scrub_secrets(&serialized);
        scrubbed_secret_count = scrubbed_secret_count.saturating_add(scrubbed);
        if scrubbed > 0 {
            continue; // Refuse to display listings containing leaked credentials/secrets
        }
        let Some((gpu, gpu_count)) = detect_gpu_and_count(obj) else { continue };
        let pricing = obj.get("pricing").and_then(Value::as_object);
        let rate_cents = pricing
            .and_then(|p| find_cents(p, &["hourlyVmCents", "hourly_vm_cents", "hourly_cents"], &["hourly_usd", "hourlyUsd", "rate_usd", "vmPerHour"]))
            .or_else(|| find_cents(obj, &["hourlyVmCents", "hourly_vm_cents", "hourly_cents"], &["hourly_usd", "hourlyUsd", "rate_usd", "vmPerHour"]))
            .filter(|&c| c > 0);
        let Some(hourly_vm_cents) = rate_cents else { continue };
        let fees_cents = pricing
            .and_then(|p| find_cents(p, &["feesCents", "fees_cents"], &["fees_usd", "feesUsd", "totalFees"]))
            .or_else(|| find_cents(obj, &["feesCents", "fees_cents"], &["fees_usd", "feesUsd", "totalFees"]))
            .unwrap_or(0);
        if checked_escrow_total_cents(hourly_vm_cents, u64::from(hours), fees_cents).is_err() {
            continue;
        }
        let listing_id = obj
            .get("listing_id")
            .or_else(|| obj.get("listingId"))
            .or_else(|| obj.get("id"))
            .and_then(Value::as_str)
            .map(|s| sanitize_label(s, &format!("scm-{}", idx + 1)))
            .unwrap_or_else(|| format!("scm-{}", idx + 1));
        let reference = obj
            .get("reference")
            .or_else(|| obj.get("seller"))
            .or_else(|| obj.get("publisher_id"))
            .and_then(Value::as_str)
            .map(|s| sanitize_label(s, &listing_id))
            .unwrap_or_else(|| listing_id.clone());
        let storefront_url = obj
            .get("storefront_url")
            .or_else(|| obj.get("storefrontUrl"))
            .and_then(Value::as_str)
            .and_then(|s| validate_https_endpoint(s, allow_loopback_http).ok().map(|u| u.to_string()));
        let max_hours = obj
            .get("max_duration_seconds")
            .or_else(|| obj.get("maxDurationSeconds"))
            .and_then(Value::as_u64)
            .map(|s| (s / 3600).clamp(1, 9_999) as u32)
            .unwrap_or(168);
        let (settlement_chains, alkahest_supported) = extract_settlement_info(obj);
        let mut warnings = Vec::new();
        if !alkahest_supported {
            warnings.push("Alkahest escrow option not explicitly advertised in listing metadata.".into());
        }
        let canonical_quote_line = format!(
            "{} | {} | {} | {} | USD | {}.{:02} | {}.{:02} | {}",
            reference,
            gpu.as_str(),
            gpu_count,
            hours.min(max_hours),
            hourly_vm_cents / 100,
            hourly_vm_cents % 100,
            fees_cents / 100,
            fees_cents % 100,
            def_exp
        );
        let per_gpu_cents = (hourly_vm_cents / u64::from(gpu_count.max(1))).max(1);
        live_per_gpu_hourly_cents
            .entry(gpu.as_str().into())
            .and_modify(|cur| *cur = (*cur).min(per_gpu_cents))
            .or_insert(per_gpu_cents);
        listings.push(LiveOrderbookListing {
            listing_id,
            reference,
            storefront_url,
            gpu,
            gpu_count,
            hourly_vm_cents,
            fees_cents,
            max_hours,
            settlement_chains,
            alkahest_supported,
            canonical_quote_line,
            warnings,
        });
    }
    listings.sort_by_key(|l| l.hourly_vm_cents);

    let snapshot = LiveOrderbookSnapshot {
        registry_url: base.clone(),
        fetched_at_utc: now.to_rfc3339(),
        from_cache: false,
        descriptor,
        listings,
        dropped_injection_count,
        scrubbed_secret_count,
        live_per_gpu_hourly_cents,
    };

    if !has_auth_key && let Ok(mut guard) = orderbook_cache().lock() {
        if guard.len() >= MAX_CACHE_ENTRIES
            && !guard.contains_key(&cache_key)
            && let Some(oldest) = guard.iter().min_by_key(|(_, e)| e.fetched_at).map(|(k, _)| k.clone())
        {
            guard.remove(&oldest);
        }
        guard.insert(cache_key, CachedOrderbook { fetched_at: now, snapshot: snapshot.clone() });
    }
    Ok(snapshot)
}

/// Deadlock-free blocking wrapper used by sync MCP dispatch (`cloak_arkhai_fetch_live_listings`).
#[allow(clippy::too_many_arguments)]
pub fn fetch_live_listings_blocking(
    registry_url: &str,
    read_api_key: Option<&str>,
    default_hours: u32,
    force_refresh: bool,
    security_profile: SecurityProfile,
    offline_session_enforced: bool,
    now: DateTime<Utc>,
    allow_loopback_http: bool,
) -> Result<LiveOrderbookSnapshot, ArkhaiError> {
    let url = registry_url.to_string();
    let key = read_api_key.map(str::to_string);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ArkhaiError::coded("transport_error", format!("runtime init failed: {e}")))?;
        rt.block_on(fetch_live_listings(
            &url,
            key.as_deref(),
            default_hours,
            force_refresh,
            security_profile,
            offline_session_enforced,
            now,
            allow_loopback_http,
        ))
    })
    .join()
    .map_err(|_| ArkhaiError::coded("transport_error", "live registry worker panicked"))?
}
