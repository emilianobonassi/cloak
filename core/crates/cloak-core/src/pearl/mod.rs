//! Pearl Inference Platform integration core (OpenAI-compatible cloud inference & safe agent rail).
//! Scope: `GET /models`, `POST /chat/completions`, `POST /completions`, prepaid USD credits (HTTP 402),
//! Global / Enterprise EU / validated Enterprise Custom HTTPS. Excludes L1 blockchain, `$PRL`, mining.

pub mod catalog;
pub mod mcp;
pub mod schema_tools;

use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use url::{Host, Url};
use uuid::Uuid;

use crate::cloud_usage::NormalizedTokenUsage;
use crate::credentials::EncryptedCredentialStore;
use crate::diagnostics::redact_diagnostic_text;
use crate::security_profile::{DoorRoute, SecurityProfile};
use crate::state::sha256;
use crate::storage::{self, SecretStore};

pub use catalog::{
    PearlCapability, PearlCatalogSnapshot, PearlModelRecord, parse_models_response,
    resolve_model_strict, validate_pearl_request_capabilities,
};
pub use mcp::{
    PEARL_MCP_READ_TOOLS, PEARL_MCP_TOOLS, PearlMcpDispatchContext, dispatch_pearl_mcp_tool,
    pearl_mcp_tool_definitions,
};
pub use schema_tools::{
    MAX_SCHEMA_DEPTH, MAX_SCHEMA_PATTERN_LEN, MAX_TOOL_ARGS_BYTES, MAX_VISION_DATA_URI_BYTES,
    SchemaValidationError, SchemaValidationResult, ToolApprovalDecision, ToolCallGateResult,
    ToolRiskTier, canonicalize_and_gate_tool_call, validate_json_against_schema,
    validate_vision_image_data_uri,
};

pub const PEARL_GLOBAL_BASE_URL: &str = "https://inference.pearlresearch.ai/v1";
pub const PEARL_EU_BASE_URL: &str = "https://inference-eu.pearlresearch.ai/v1";
pub const PEARL_DASHBOARD_URL: &str = "https://platform.pearlresearch.ai";
pub const PEARL_API_KEY_PREFIX: &str = "sk-prl-infapi-";
pub const PEARL_CATALOG_TTL_SECS: u64 = 300;
pub const PEARL_MAX_CUSTOM_URL_LEN: usize = 2048;
pub const PEARL_MAX_RECEIPTS: usize = 1000;
pub const PEARL_MAX_CONCURRENCY_CAP: u8 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PearlResidency {
    #[default]
    Global,
    EnterpriseEu,
    EnterpriseCustom,
}

impl PearlResidency {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::EnterpriseEu => "enterpriseEu",
            Self::EnterpriseCustom => "enterpriseCustom",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Global (US/Global)",
            Self::EnterpriseEu => "Enterprise EU",
            Self::EnterpriseCustom => "Enterprise Custom HTTPS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StorePromptsPosture {
    #[default]
    UnknownUserDeclared,
    DeclaredOff,
    DeclaredOn,
}

impl StorePromptsPosture {
    pub const fn honesty_label(self) -> &'static str {
        match self {
            Self::UnknownUserDeclared => "Store prompts: Unknown / user declared",
            Self::DeclaredOff => "Store prompts: User declared Off (verify in Pearl dashboard)",
            Self::DeclaredOn => "Store prompts: User declared On (verify in Pearl dashboard)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PearlConnectionProfile {
    #[serde(default)]
    pub residency: PearlResidency,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_base_url: Option<String>,
    #[serde(default)]
    pub store_prompts: StorePromptsPosture,
    #[serde(default)]
    pub via_tor: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_model_id: Option<String>,
    #[serde(default = "default_concurrency")]
    pub max_concurrency: u8,
    #[serde(default = "default_daily_cap")]
    pub daily_spend_cap_micro_usd: u64,
    #[serde(default = "default_per_req_cap")]
    pub per_request_cap_micro_usd: u64,
}

fn default_concurrency() -> u8 { 4 }
fn default_daily_cap() -> u64 { 25_000_000 }
fn default_per_req_cap() -> u64 { 2_000_000 }

impl Default for PearlConnectionProfile {
    fn default() -> Self {
        Self {
            residency: PearlResidency::Global,
            custom_base_url: None,
            store_prompts: StorePromptsPosture::UnknownUserDeclared,
            via_tor: false,
            selected_model_id: None,
            max_concurrency: default_concurrency(),
            daily_spend_cap_micro_usd: default_daily_cap(),
            per_request_cap_micro_usd: default_per_req_cap(),
        }
    }
}

impl PearlConnectionProfile {
    pub fn resolved_base_url(&self) -> Result<String, PearlError> {
        match self.residency {
            PearlResidency::Global => Ok(PEARL_GLOBAL_BASE_URL.to_string()),
            PearlResidency::EnterpriseEu => Ok(PEARL_EU_BASE_URL.to_string()),
            PearlResidency::EnterpriseCustom => {
                let raw = self.custom_base_url.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    .ok_or_else(|| PearlError::ResidencyBlocked("Enterprise Custom residency requires an explicit HTTPS base URL.".into()))?;
                validate_custom_base_url(raw)
            }
        }
    }

    pub fn effective_concurrency(&self) -> u8 {
        self.max_concurrency.clamp(1, PEARL_MAX_CONCURRENCY_CAP)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PearlError {
    #[error("Pearl is disabled under the current Security Profile: {0}")]
    ProfileBlocked(String),
    #[error("Pearl API key is not configured.")]
    NotConfigured,
    #[error("Pearl residency policy rejected endpoint: {0}")]
    ResidencyBlocked(String),
    #[error("Pearl redirected upstream request (refused fail-closed).")]
    RedirectRefused,
    #[error("Pearl rejected credentials (HTTP 401): {0}")]
    Unauthorized(String),
    #[error("Insufficient Pearl prepaid credits (HTTP 402). Top up at {PEARL_DASHBOARD_URL}: {0}")]
    CreditExhausted(String),
    #[error("Model '{0}' is not in the live Pearl catalog (HTTP 404). Refresh models and pick an available model explicitly.")]
    ModelNotFound(String),
    #[error("Pearl rejected request (HTTP 400): {0}")]
    BadRequest(String),
    #[error("Pearl rate-limited request (HTTP 429): {message}")]
    RateLimited { retry_after_secs: Option<u64>, message: String },
    #[error("Pearl upstream server error (HTTP {status}): {message}")]
    UpstreamTransient { status: u16, message: String },
    #[error("Pearl spend cap exceeded: {0}")]
    SpendCapExceeded(String),
    #[error("Pearl Tor routing required but Tor SOCKS proxy is unavailable.")]
    TorRequired,
    #[error("Pearl JSON Schema validation failed: {0}")]
    SchemaInvalid(String),
    #[error("Unsupported Pearl model capability or parameter: {0}")]
    UnsupportedControl(String),
    #[error("Strict Offline Session is active: {0}")]
    NetworkGateBlocked(String),
    #[error("Pearl network error: {0}")]
    Network(String),
    #[error("Pearl storage error: {0}")]
    Storage(String),
}

impl PearlError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ProfileBlocked(_) => "pearl_profile_blocked",
            Self::NotConfigured => "pearl_not_configured",
            Self::ResidencyBlocked(_) => "pearl_residency_mismatch",
            Self::RedirectRefused => "pearl_redirect_refused",
            Self::Unauthorized(_) => "pearl_unauthorized",
            Self::CreditExhausted(_) => "pearl_credit_exhausted",
            Self::ModelNotFound(_) => "pearl_model_not_found",
            Self::BadRequest(_) => "pearl_bad_request",
            Self::RateLimited { .. } => "pearl_rate_limited",
            Self::UpstreamTransient { .. } => "pearl_upstream_error",
            Self::SpendCapExceeded(_) => "pearl_spend_cap_exceeded",
            Self::TorRequired => "pearl_tor_required",
            Self::SchemaInvalid(_) => "pearl_schema_invalid",
            Self::UnsupportedControl(_) => "pearl_unsupported_control",
            Self::NetworkGateBlocked(_) => "network_gate_blocked",
            Self::Network(_) => "pearl_network_error",
            Self::Storage(_) => "pearl_storage_error",
        }
    }

    pub const fn http_status(&self) -> u16 {
        match self {
            Self::ProfileBlocked(_) | Self::ResidencyBlocked(_) | Self::NetworkGateBlocked(_) => 403,
            Self::NotConfigured | Self::Unauthorized(_) => 401,
            Self::CreditExhausted(_) | Self::SpendCapExceeded(_) => 402,
            Self::ModelNotFound(_) => 404,
            Self::BadRequest(_) | Self::SchemaInvalid(_) => 400,
            Self::UnsupportedControl(_) => 422,
            Self::RateLimited { .. } => 429,
            Self::RedirectRefused => 502,
            Self::TorRequired | Self::Network(_) => 503,
            Self::UpstreamTransient { status, .. } => *status,
            Self::Storage(_) => 500,
        }
    }

    /// True strictly when the request definitely stopped before upstream billing could accrue.
    pub const fn is_definite_pre_charge(&self) -> bool {
        !matches!(self, Self::UpstreamTransient { .. } | Self::Network(_) | Self::Storage(_))
    }

    /// Bounded retry matrix: max 2 retries, ONLY before first emitted token, ONLY on 429/5xx/network.
    pub fn retry_delay_ms(&self, attempt: u8, emitted_any_token: bool) -> Option<u64> {
        if emitted_any_token || attempt >= 2 {
            return None;
        }
        match self {
            Self::RateLimited { retry_after_secs, .. } => {
                Some(retry_after_secs.unwrap_or(if attempt == 0 { 1 } else { 3 }).clamp(1, 30).saturating_mul(1_000))
            }
            Self::UpstreamTransient { status, .. } if *status >= 500 => Some(if attempt == 0 { 400 } else { 1_200 }),
            Self::Network(_) => Some(if attempt == 0 { 350 } else { 1_000 }),
            _ => None,
        }
    }
}

fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
}

fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || ip.is_multicast()
        || ip.to_ipv4_mapped().is_some_and(is_disallowed_ipv4)
        || ip.to_ipv4().is_some_and(is_disallowed_ipv4)
}

fn block_url(msg: impl Into<String>) -> PearlError {
    PearlError::ResidencyBlocked(msg.into())
}

pub fn validate_custom_base_url(raw: &str) -> Result<String, PearlError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.len() > PEARL_MAX_CUSTOM_URL_LEN {
        return Err(block_url("Custom Pearl URL must be between 1 and 2048 characters."));
    }
    if trimmed.contains("..") || trimmed.to_ascii_lowercase().contains("%2e%2e") {
        return Err(block_url("Custom Pearl URL cannot contain path traversal segments."));
    }
    let parsed = Url::parse(trimmed).map_err(|_| block_url("Custom Pearl URL is not a valid URL."))?;
    if parsed.scheme() != "https" {
        return Err(block_url("Custom Pearl endpoint must use HTTPS."));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(block_url("Custom Pearl URL cannot contain embedded credentials."));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(block_url("Custom Pearl base URL cannot contain query strings or fragments."));
    }
    match parsed.host() {
        Some(Host::Ipv4(v4)) if is_disallowed_ipv4(v4) => {
            return Err(block_url("Custom Pearl URL cannot target private, loopback, CGNAT, or reserved IPv4 addresses."));
        }
        Some(Host::Ipv6(v6)) if is_disallowed_ipv6(v6) => {
            return Err(block_url("Custom Pearl URL cannot target private, loopback, link-local, or IPv4-mapped local IPv6 addresses."));
        }
        Some(Host::Domain(dom)) => {
            let norm = dom.trim_end_matches('.').to_ascii_lowercase();
            if norm.is_empty()
                || norm.contains('%')
                || norm == "localhost"
                || norm.ends_with(".localhost")
                || norm.ends_with(".local")
                || norm.ends_with(".internal")
            {
                return Err(block_url("Custom Pearl URL cannot target localhost or local-network hostnames."));
            }
        }
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => {}
        None => return Err(block_url("Custom Pearl URL must have a hostname.")),
    }
    Ok(trimmed.to_string())
}

pub fn enforce_pearl_profile(profile: SecurityProfile) -> Result<(), PearlError> {
    match profile.route_refusal(DoorRoute::Pearl) {
        Some(refusal) => Err(PearlError::ProfileBlocked(refusal)),
        None => Ok(()),
    }
}

pub fn validate_pearl_endpoint_for_residency(profile: &PearlConnectionProfile, url: &str) -> Result<String, PearlError> {
    let expected = profile.resolved_base_url()?;
    let parsed = Url::parse(url).map_err(|_| block_url("Invalid target URL."))?;
    let exp = Url::parse(&expected).map_err(|_| block_url("Invalid configured base URL."))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(block_url("Pearl endpoint URL cannot contain embedded credentials."));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(block_url("Pearl endpoint URL cannot contain query strings or fragments."));
    }
    if parsed.scheme() != "https"
        || parsed.host() != exp.host()
        || parsed.port_or_known_default() != exp.port_or_known_default()
    {
        return Err(block_url(format!(
            "Target host '{}' does not match active {} residency ('{}').",
            parsed.host_str().unwrap_or("<none>"),
            profile.residency.label(),
            exp.host_str().unwrap_or("<none>")
        )));
    }
    let path = parsed.path();
    if path.contains("..") || url.to_ascii_lowercase().contains("%2e%2e") {
        return Err(block_url("Path traversal rejected."));
    }
    let base = exp.path().trim_end_matches('/');
    let ok = path == format!("{base}/models")
        || path == format!("{base}/chat/completions")
        || path == format!("{base}/completions");
    if !ok {
        return Err(block_url(format!(
            "Path '{path}' is outside Pearl's {base}/{{models,chat/completions,completions}} allowlist."
        )));
    }
    Ok(parsed.to_string())
}

/// Strips prior assistant reasoning traces, enforces inline-only base64 vision data URIs,
/// and canonically sorts tool definitions to preserve Pearl prompt-cache prefix stability.
pub fn sanitize_pearl_chat_body(body: &mut Value) -> Result<(), PearlError> {
    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for msg in messages.iter_mut() {
            if let Some(obj) = msg.as_object_mut() {
                for key in ["reasoning", "reasoning_content", "reasoning_text"] {
                    obj.remove(key);
                }
                if let Some(parts) = obj.get("content").and_then(Value::as_array) {
                    for part in parts {
                        if let Some(url) = part.pointer("/image_url/url").and_then(Value::as_str) {
                            validate_vision_image_data_uri(url)?;
                        }
                    }
                }
            }
        }
    }
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        fn tool_name(v: &Value) -> &str {
            v.pointer("/function/name").and_then(Value::as_str).unwrap_or("")
        }
        tools.sort_by(|a, b| tool_name(a).cmp(tool_name(b)));
    }
    Ok(())
}

/// Deterministic cache-friendly prefix builder: preserves system prompt first, sorts tools, strips reasoning.
pub fn build_cache_stable_chat_request(
    model_id: &str,
    system_prompt: Option<&str>,
    history_messages: &[Value],
    tools: &[Value],
    stream: bool,
) -> Value {
    let mut messages = Vec::new();
    if let Some(sys) = system_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        messages.push(json!({"role": "system", "content": sys}));
    }
    messages.extend(history_messages.iter().filter(|m| m.is_object()).cloned());
    let mut body = json!({ "model": model_id, "messages": messages, "stream": stream });
    if stream {
        body["stream_options"] = json!({"include_usage": true});
    }
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.to_vec());
    }
    let _ = sanitize_pearl_chat_body(&mut body);
    body
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PearlUsageReceipt {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub residency: PearlResidency,
    pub endpoint_host: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_prompt_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_micro_usd: Option<u64>,
    pub status: String,
    #[serde(default)]
    pub partial_stream: bool,
    #[serde(default)]
    pub client_stopped: bool,
    #[serde(default)]
    pub store_prompts_posture: StorePromptsPosture,
    pub redacted_summary: String,
}

#[derive(Debug, Default)]
pub struct PearlReceiptInput<'a> {
    pub endpoint_host: &'a str,
    pub model_id: &'a str,
    pub upstream_request_id: Option<&'a str>,
    pub usage: Option<&'a NormalizedTokenUsage>,
    pub estimated_micro_usd: Option<u64>,
    pub status: &'a str,
    pub partial_stream: bool,
    pub client_stopped: bool,
    pub raw_summary: &'a str,
}

impl PearlUsageReceipt {
    pub fn new_redacted(profile: &PearlConnectionProfile, input: PearlReceiptInput<'_>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            residency: profile.residency,
            endpoint_host: input.endpoint_host.into(),
            model_id: input.model_id.into(),
            upstream_request_id: input.upstream_request_id.map(redact_diagnostic_text),
            prompt_tokens: input.usage.and_then(|u| u.prompt_tokens),
            completion_tokens: input.usage.and_then(|u| u.completion_tokens),
            cached_prompt_tokens: input.usage.and_then(|u| u.cached_prompt_tokens),
            reasoning_tokens: input.usage.and_then(|u| u.reasoning_tokens),
            estimated_micro_usd: input.estimated_micro_usd,
            status: input.status.into(),
            partial_stream: input.partial_stream,
            client_stopped: input.client_stopped,
            store_prompts_posture: profile.store_prompts,
            redacted_summary: redact_diagnostic_text(input.raw_summary),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PearlSpendCapDecision {
    Allowed {
        #[serde(rename = "remainingDailyMicroUsd")]
        remaining_daily_micro_usd: u64,
    },
    NearCap {
        #[serde(rename = "remainingDailyMicroUsd")]
        remaining_daily_micro_usd: u64,
        #[serde(rename = "usedPercent")]
        used_percent: u8,
    },
    Blocked { reason: String },
}

pub fn check_pearl_spend_cap(
    profile: &PearlConnectionProfile,
    spent_today_micro_usd: u64,
    estimated_turn_micro_usd: u64,
) -> PearlSpendCapDecision {
    let usd = |u: u64| u as f64 / 1_000_000.0;
    if profile.per_request_cap_micro_usd > 0 && estimated_turn_micro_usd > profile.per_request_cap_micro_usd {
        return PearlSpendCapDecision::Blocked {
            reason: format!(
                "Estimated request cost (${:.4}) exceeds Pearl per-request cap (${:.4}).",
                usd(estimated_turn_micro_usd),
                usd(profile.per_request_cap_micro_usd)
            ),
        };
    }
    if profile.daily_spend_cap_micro_usd > 0 {
        let projected = spent_today_micro_usd.saturating_add(estimated_turn_micro_usd);
        if projected > profile.daily_spend_cap_micro_usd {
            return PearlSpendCapDecision::Blocked {
                reason: format!(
                    "Projected Pearl daily spend (${:.4}) exceeds daily cap (${:.4}).",
                    usd(projected),
                    usd(profile.daily_spend_cap_micro_usd)
                ),
            };
        }
        let remaining_daily_micro_usd = profile.daily_spend_cap_micro_usd.saturating_sub(projected);
        let used_percent = ((projected.saturating_mul(100)) / profile.daily_spend_cap_micro_usd).min(100) as u8;
        return if used_percent >= 80 {
            PearlSpendCapDecision::NearCap { remaining_daily_micro_usd, used_percent }
        } else {
            PearlSpendCapDecision::Allowed { remaining_daily_micro_usd }
        };
    }
    PearlSpendCapDecision::Allowed { remaining_daily_micro_usd: u64::MAX }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PearlPersistedState {
    #[serde(default)]
    pub profile: PearlConnectionProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_catalog: Option<PearlCatalogSnapshot>,
    #[serde(default)]
    pub recent_receipts: Vec<PearlUsageReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantined_corrupt_path: Option<String>,
}

pub fn pearl_state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("pearl_state.json")
}

pub fn load_pearl_state(data_dir: &Path) -> PearlPersistedState {
    let path = pearl_state_path(data_dir);
    let Ok(bytes) = fs::read(&path) else {
        return PearlPersistedState::default();
    };
    serde_json::from_slice::<PearlPersistedState>(&bytes).unwrap_or_else(|_| {
        let quarantine = data_dir.join(format!("pearl_state.corrupt-{}.json", Utc::now().timestamp()));
        let _ = storage::write_owner_only_atomically(&quarantine, &bytes);
        let _ = fs::remove_file(&path);
        PearlPersistedState {
            quarantined_corrupt_path: Some(quarantine.display().to_string()),
            ..PearlPersistedState::default()
        }
    })
}

pub fn save_pearl_state(data_dir: &Path, state: &PearlPersistedState) -> Result<(), PearlError> {
    storage::make_owner_only_dir(data_dir).map_err(|e| PearlError::Storage(e.to_string()))?;
    let mut trimmed = state.clone();
    trimmed.recent_receipts.truncate(PEARL_MAX_RECEIPTS);
    let bytes = serde_json::to_vec_pretty(&trimmed).map_err(|e| PearlError::Storage(e.to_string()))?;
    storage::write_owner_only_atomically(&pearl_state_path(data_dir), &bytes)
        .map_err(|e| PearlError::Storage(e.to_string()))
}

/// Checks whether a real Pearl API key is present in `<data_dir>/credentials.enc`.
pub fn has_stored_pearl_api_key(data_dir: &Path) -> bool {
    let path = data_dir.join("credentials.enc");
    path.exists()
        && EncryptedCredentialStore::open(path, SecretStore::new(data_dir))
            .is_ok_and(|store| store.provider_api_key("pearl").is_some())
}

pub fn map_http_status_error(
    status: u16,
    body: &[u8],
    retry_after_secs: Option<u64>,
    requested_model: Option<&str>,
) -> PearlError {
    let raw_msg = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message").or_else(|| v.get("message")).and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| format!("HTTP {status}"));
    let msg = redact_diagnostic_text(&raw_msg);
    match status {
        300..=399 => PearlError::RedirectRefused,
        401 | 403 => PearlError::Unauthorized(msg),
        402 => PearlError::CreditExhausted(msg),
        404 => PearlError::ModelNotFound(requested_model.unwrap_or("unknown").to_string()),
        400 | 422 => PearlError::BadRequest(msg),
        429 => PearlError::RateLimited { retry_after_secs, message: msg },
        500..=599 => PearlError::UpstreamTransient { status, message: msg },
        _ => PearlError::BadRequest(msg),
    }
}

pub fn key_fingerprint_prefix(api_key: &str) -> String {
    hex::encode(&sha256(api_key.trim().as_bytes())[..6])
}
