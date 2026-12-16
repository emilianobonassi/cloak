//! Antseed local P2P buyer (`http://127.0.0.1:8377/v1`) OpenAI-compatible adapter.
//!
//! Honest disclosures & security boundaries:
//! - Traffic is dispatched ONLY to the local loopback Antseed buyer (`127.0.0.1:8377`), never
//!   redirected, and never routed through Tor SOCKS to loopback.
//! - The Antseed buyer forwards requests over P2P to remote serving peers who read prompt
//!   plaintext (`PlaintextAccess::GatewayAndServingHost`, `VerificationStatus::None`).
//! - Strictly gated to `SecurityProfile::PrivateCloud` (blocked under `LocalOnly` and `AnonCloud`)
//!   with zero silent auto-failover to or from other cloud providers.

use axum::http::StatusCode;
use reqwest::Url;
use serde_json::Value;

use crate::{error::DoorFailure, openai_compat::OpenAiCompatHooks};

pub const ANTSEED_BUYER_API_BASE: &str = "http://127.0.0.1:8377/v1";

#[derive(Debug, Clone, Default)]
pub struct AntseedHooks;

impl OpenAiCompatHooks for AntseedHooks {
    fn provider_id(&self) -> &'static str {
        "antseed"
    }

    fn base_url(&self) -> String {
        ANTSEED_BUYER_API_BASE.into()
    }

    fn validate_url(&self, url: &str) -> Result<(), DoorFailure> {
        let parsed = Url::parse(url).map_err(|_| {
            DoorFailure::new(
                StatusCode::FORBIDDEN,
                "disallowed_provider_origin",
                "Antseed buyer URL is invalid.",
            )
        })?;
        let is_loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
        let port_ok = parsed.port() == Some(8377);
        let scheme_ok = parsed.scheme() == "http";
        let creds_clean = parsed.username().is_empty() && parsed.password().is_none();
        let path_ok = matches!(parsed.path(), "/v1/models" | "/v1/chat/completions");
        if !(scheme_ok && is_loopback && port_ok && creds_clean && path_ok) {
            return Err(DoorFailure::new(
                StatusCode::FORBIDDEN,
                "disallowed_provider_origin",
                "Antseed DoorRoute is pinned strictly to loopback http://127.0.0.1:8377/v1.",
            ));
        }
        Ok(())
    }

    fn prepare_chat_body(&self, body: &mut Value) -> Result<(), DoorFailure> {
        let Some(obj) = body.as_object_mut() else {
            return Err(DoorFailure::unreadable_request(
                "Antseed request body must be a JSON object.",
            ));
        };
        if let Some(model) = obj.get("model").and_then(Value::as_str)
            && model.trim().is_empty()
        {
            return Err(DoorFailure::new(
                StatusCode::BAD_REQUEST,
                "antseed_model_required",
                "Specify a model offered by your running Antseed buyer.",
            ));
        }
        Ok(())
    }

    fn map_http_error(&self, status: u16, body: &[u8]) -> DoorFailure {
        let detail = serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .or_else(|| v.get("message"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(200).collect());
        let suffix = if detail.trim().is_empty() {
            String::new()
        } else {
            format!(" ({detail})")
        };
        match status {
            402 => DoorFailure::new(
                StatusCode::PAYMENT_REQUIRED,
                "antseed_deposit_exhausted",
                format!(
                    "Antseed Base USDC buyer deposit is empty or too low. Top up your buyer deposit in Work → Antseed → Use.{suffix}"
                ),
            ),
            404 => DoorFailure::new(
                StatusCode::NOT_FOUND,
                "antseed_model_not_found",
                format!("No connected Antseed peer currently serves the requested model.{suffix}"),
            ),
            502 | 503 => DoorFailure::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "antseed_buyer_unavailable",
                format!(
                    "Antseed local buyer (127.0.0.1:8377) is unavailable. Start the buyer in Work → Antseed → Use.{suffix}"
                ),
            ),
            _ => DoorFailure::new(
                StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
                "antseed_upstream_error",
                format!("Antseed buyer returned HTTP {status}.{suffix}"),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_strictly_to_loopback_8377() {
        let hooks = AntseedHooks;
        assert!(
            hooks
                .validate_url("http://127.0.0.1:8377/v1/models")
                .is_ok()
        );
        assert!(
            hooks
                .validate_url("http://127.0.0.1:8377/v1/chat/completions")
                .is_ok()
        );
        for bad in [
            "https://api.antseed.ai/v1/chat/completions",
            "http://127.0.0.1:8378/v1/chat/completions",
            "http://127.0.0.1:8377/v1/admin",
            "http://user@127.0.0.1:8377/v1/models",
            "https://127.0.0.1:8377/v1/models",
        ] {
            assert!(hooks.validate_url(bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn maps_402_and_503_honestly() {
        let hooks = AntseedHooks;
        let e402 = hooks.map_http_error(402, br#"{"error":{"message":"low deposit"}}"#);
        assert_eq!(e402.code, "antseed_deposit_exhausted");
        let e503 = hooks.map_http_error(503, b"");
        assert_eq!(e503.code, "antseed_buyer_unavailable");
    }
}
