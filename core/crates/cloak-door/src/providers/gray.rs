//! MegaETH Gray.ai (`https://api.gray.ai/v1`) OpenAI-compatible gateway adapter.
//!
//! Honest disclosures:
//! - Requests pass through Gray's zero-retention Intel TDX confidential VM gateway, which strips
//!   account identity and source IP before forwarding to upstream model hosts.
//! - Serving model hosts still receive prompt plaintext under their own terms (confidential GPU
//!   enclaves are not live yet). Keep `trusted_hosts: true` to pin TLS-verified official vendors
//!   and verified AWS Bedrock endpoints, and keep Cloak Privacy Shield enabled.
//! - Response header `x-receipt-id` is captured as `EvidenceStatus::ProofReceivedUnverified` until
//!   independently verified locally with `gray-lane-verify` v1.17.0.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use cloak_core::{
    EvidenceStatus, GRAY_API_BASE, GRAY_DEFAULT_MODEL, GRAY_LANE_VERIFY_VERSION,
    GrayRoutingHeaderConfig, GrayRoutingMode, is_valid_gray_ref_hex,
};
use serde_json::{Value, json};

use crate::{error::DoorFailure, openai_compat::OpenAiCompatHooks};

const MAX_GRAY_CVM_BODY_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct GrayHooks {
    pub routing_mode: GrayRoutingMode,
    pub trusted_hosts: bool,
    pub exclude_relay_changes: bool,
    pub pin_ref: Option<String>,
}

impl Default for GrayHooks {
    fn default() -> Self {
        Self {
            routing_mode: GrayRoutingMode::Standard,
            trusted_hosts: true,
            exclude_relay_changes: false,
            pin_ref: None,
        }
    }
}

impl GrayHooks {
    pub fn routing_config(&self) -> GrayRoutingHeaderConfig {
        let only_refs = self
            .pin_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| is_valid_gray_ref_hex(s))
            .map(|s| vec![s.to_ascii_lowercase()])
            .unwrap_or_default();
        GrayRoutingHeaderConfig {
            mode: self.routing_mode,
            trusted_hosts: self.trusted_hosts,
            exclude_relay_changes: self.exclude_relay_changes,
            allow_fallbacks: only_refs.is_empty(),
            session_affinity: true,
            only_refs,
            max_input_microusd_per_million: None,
            max_output_microusd_per_million: None,
        }
    }
}

fn sanitize_receipt_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || trimmed.chars().any(char::is_control)
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "false" | "none" | "null" | "0"
        )
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Extracts Gray's `x-receipt-id` header as `EvidenceStatus::ProofReceivedUnverified`
/// (independent verification uses `gray-lane-verify` within 30 days).
pub fn extract_gray_receipt_evidence(headers: &BTreeMap<String, String>) -> EvidenceStatus {
    let receipt = headers.iter().find_map(|(k, v)| {
        k.eq_ignore_ascii_case("x-receipt-id")
            .then(|| sanitize_receipt_id(v))
            .flatten()
    });
    match receipt {
        Some(id) => EvidenceStatus::ProofReceivedUnverified {
            kind: "gray_tdx_receipt".into(),
            note: format!(
                concat!(
                    "Gray TEE receipt {id} received (unverified by Cloak; ",
                    "verify within 30 days with gray-lane-verify v{ver})."
                ),
                id = id,
                ver = GRAY_LANE_VERIFY_VERSION,
            ),
        },
        None => EvidenceStatus::None,
    }
}

fn extract_gray_error_code(body: &[u8]) -> Option<String> {
    let val: Value = serde_json::from_slice(body).ok()?;
    val.pointer("/error/code")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

impl OpenAiCompatHooks for GrayHooks {
    fn provider_id(&self) -> &'static str {
        "gray"
    }

    fn base_url(&self) -> String {
        GRAY_API_BASE.into()
    }

    fn extra_headers(&self) -> BTreeMap<String, String> {
        let mut headers = BTreeMap::new();
        headers.insert("x-gray-client".into(), "other-agent".into());
        if let Ok(json_hdr) = self.routing_config().build_header_json() {
            headers.insert("x-gray-routing".into(), json_hdr);
        }
        headers
    }

    fn prepare_chat_body(&self, body: &mut Value) -> Result<(), DoorFailure> {
        let Some(obj) = body.as_object_mut() else {
            return Err(DoorFailure::unreadable_request(
                "Gray request body must be a JSON object.",
            ));
        };
        let needs_default = obj
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(|m| m.is_empty() || m == "cloak-local");
        if needs_default {
            obj.insert("model".into(), json!(GRAY_DEFAULT_MODEL));
        }
        if obj.get("stream").and_then(Value::as_bool) == Some(true) {
            let opts = obj
                .entry("stream_options")
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Some(m) = opts.as_object_mut() {
                m.insert("include_usage".into(), json!(true));
            }
        }
        if let Ok(encoded) = serde_json::to_vec(obj)
            && encoded.len() > MAX_GRAY_CVM_BODY_BYTES
        {
            return Err(DoorFailure::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_body_limit",
                "Gray confidential VM rejects request bodies over 32 MiB (16 MiB when translated).",
            ));
        }
        Ok(())
    }

    fn normalize_models(&self, body: Vec<u8>) -> Result<Vec<u8>, DoorFailure> {
        let val: Value = serde_json::from_slice(&body).map_err(|_| {
            DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "invalid_upstream_response",
                "Gray /v1/models returned unreadable JSON.",
            )
        })?;
        if val.get("data").and_then(Value::as_array).is_none() {
            return Err(DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "invalid_upstream_response",
                "Gray /v1/models response omitted the expected data[] array.",
            ));
        }
        Ok(body)
    }

    fn map_http_error(&self, status: u16, body: &[u8]) -> DoorFailure {
        let upstream_code = extract_gray_error_code(body);
        match (status, upstream_code.as_deref()) {
            (400, Some("routing_unknown_provider")) => DoorFailure::new(
                StatusCode::BAD_REQUEST,
                "routing_unknown_provider",
                "Unknown 64-hex Gray provider_ref or supplier_ref (refused without falling back to open market).",
            ),
            (400, Some("routing_filter_excluded_all")) => DoorFailure::new(
                StatusCode::BAD_REQUEST,
                "routing_filter_excluded_all",
                "No live Gray provider matched your x-gray-routing constraints (e.g. Trusted hosts only or pinned ref).",
            ),
            (400, Some("unsupported_capability")) => DoorFailure::new(
                StatusCode::BAD_REQUEST,
                "unsupported_capability",
                "No eligible Gray route proved the requested capability (tools, vision, structured output, or reasoning).",
            ),
            (401, _) => DoorFailure::new(
                StatusCode::UNAUTHORIZED,
                "gray_unauthorized",
                "Gray rejected your API key (gray_key_...). Replace it in Cloud AI → MegaETH Gray.ai.",
            ),
            (402, Some("insufficient_allocated_budget")) => DoorFailure::new(
                StatusCode::PAYMENT_REQUIRED,
                "gray_insufficient_balance",
                concat!(
                    "Gray pre-request hold exceeded your available balance ",
                    "(avoid running multiple parallel turns on a small welcome credit, ",
                    "or add gCREDIT at gray.ai/app/credits/add)."
                ),
            ),
            (402, _) => DoorFailure::new(
                StatusCode::PAYMENT_REQUIRED,
                "gray_insufficient_balance",
                concat!(
                    "Gray workspace balance is insufficient or in debt. ",
                    "Add gCREDIT via MegaETH USDm, Base USDC, or card at gray.ai/app/credits/add."
                ),
            ),
            (403, _) => DoorFailure::new(
                StatusCode::FORBIDDEN,
                "gray_forbidden",
                "Gray key or workspace is restricted for this model. Check allowed models in gray.ai/app/keys.",
            ),
            (404, _) => DoorFailure::new(
                StatusCode::NOT_FOUND,
                "model_not_found",
                "Model not found on Gray. Use full <vendor>/<model> ID (e.g. deepseek/deepseek-v4.1-flash).",
            ),
            (413, _) => DoorFailure::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_body_limit",
                "Request exceeded Gray's confidential VM body limit (32 MiB, or 16 MiB when translated).",
            ),
            (429, Some("key_spend_limit")) => DoorFailure::new(
                StatusCode::TOO_MANY_REQUESTS,
                "gray_key_spend_limit",
                "Gray API key spend cap reached. Check limit_remaining via GET /v1/key or gray.ai/app/keys.",
            ),
            (429, _) => DoorFailure::new(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "Gray rate limit reached. Honor Retry-After before retrying.",
            ),
            (502, Some("upstream_usage_exceeds_limit")) => DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "upstream_usage_exceeds_limit",
                "Upstream provider exceeded the request output cap and was refused uncharged by Gray.",
            ),
            (503, _) => DoorFailure::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "gray_upstream_unavailable",
                "No ready Gray provider could serve this turn right now (nothing charged; hold released).",
            ),
            _ => DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "gray_upstream_error",
                "MegaETH Gray.ai could not complete the request (failed turns are never charged).",
            )
            .with_detail(format!("Gray returned HTTP {status}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gray_hooks_inject_routing_header_stream_usage_and_receipt_evidence() {
        let hooks = GrayHooks {
            routing_mode: GrayRoutingMode::Interactive,
            trusted_hosts: true,
            exclude_relay_changes: true,
            pin_ref: None,
        };
        let hdrs = hooks.extra_headers();
        let routing: Value = serde_json::from_str(&hdrs["x-gray-routing"]).unwrap();
        assert_eq!(routing["mode"], "interactive");
        assert_eq!(routing["trusted_hosts"], true);
        assert_eq!(routing["relay_changes"], "exclude");

        let mut body = json!({"model": "cloak-local", "stream": true, "messages": []});
        hooks.prepare_chat_body(&mut body).unwrap();
        assert_eq!(body["model"], GRAY_DEFAULT_MODEL);
        assert_eq!(body["stream_options"]["include_usage"], true);

        let err = hooks.map_http_error(
            400,
            br#"{"error":{"code":"routing_filter_excluded_all","message":"none"}}"#,
        );
        assert_eq!(err.code, "routing_filter_excluded_all");
        let bal = hooks.map_http_error(
            402,
            br#"{"error":{"code":"insufficient_allocated_budget"}}"#,
        );
        assert_eq!(bal.code, "gray_insufficient_balance");

        let ev = extract_gray_receipt_evidence(&BTreeMap::from([(
            "X-Receipt-Id".into(),
            "rcpt_9f0c1234".into(),
        )]));
        assert!(matches!(
            ev,
            EvidenceStatus::ProofReceivedUnverified { ref kind, ref note }
                if kind == "gray_tdx_receipt" && note.contains("rcpt_9f0c1234")
        ));
    }
}
