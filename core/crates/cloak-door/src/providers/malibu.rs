//! Malibu (`https://api.malibu.tech/v1`) Apple Silicon provider pool adapter.
//!
//! Honest disclosures:
//! - Serving hosts see request plaintext; relay-blind encryption is currently unavailable.
//! - Weight hashes are verified (`hash_verification: "all_verified"`), NOT cryptographic compute
//!   integrity proofs or hardware TEE attestation (`VerificationStatus::None`).
//! - Enforces Malibu's `n = 1` completion constraint and supports optional disclosed attribution
//!   headers strictly under `SecurityProfile::PrivateCloud` (off by default).

use std::collections::BTreeMap;

use axum::http::StatusCode;
use cloak_core::SecurityProfile;
use serde_json::{Value, json};

use crate::{error::DoorFailure, openai_compat::OpenAiCompatHooks};

pub const MALIBU_API_BASE: &str = "https://api.malibu.tech/v1";
pub const MALIBU_DEFAULT_MODEL: &str = "glm-5.3-flash-uncensored";

#[derive(Debug, Clone)]
pub struct MalibuHooks {
    pub attribution_opt_in: bool,
    pub security_profile: SecurityProfile,
    pub conversation_id: Option<String>,
}

impl Default for MalibuHooks {
    fn default() -> Self {
        Self {
            attribution_opt_in: false,
            security_profile: SecurityProfile::LocalOnly,
            conversation_id: None,
        }
    }
}

fn sanitize_header_token(raw: &str, max_len: usize) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_graphic() && !matches!(c, '\r' | '\n'))
        .take(max_len)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

impl OpenAiCompatHooks for MalibuHooks {
    fn provider_id(&self) -> &'static str {
        "malibu"
    }

    fn base_url(&self) -> String {
        MALIBU_API_BASE.into()
    }

    fn extra_headers(&self) -> BTreeMap<String, String> {
        let mut headers = BTreeMap::new();
        if self.attribution_opt_in && self.security_profile == SecurityProfile::PrivateCloud {
            headers.insert("http-referer".into(), "https://regents.app".into());
            headers.insert("x-title".into(), "Regents Cloak".into());
            headers.insert("x-cloak-referral".into(), "regents-cloak".into());
        }
        if let Some(conv) = self
            .conversation_id
            .as_deref()
            .and_then(|s| sanitize_header_token(s, 128))
        {
            headers.insert("x-macprovider-conversation".into(), conv);
        }
        headers
    }

    fn prepare_chat_body(&self, body: &mut Value) -> Result<(), DoorFailure> {
        let Some(obj) = body.as_object_mut() else {
            return Err(DoorFailure::unreadable_request(
                "Malibu request body must be a JSON object.",
            ));
        };
        let needs_default_model = obj
            .get("model")
            .and_then(Value::as_str)
            .is_none_or(|m| m.trim().is_empty() || m.trim() == "cloak-local");
        if needs_default_model {
            obj.insert("model".into(), json!(MALIBU_DEFAULT_MODEL));
        }
        match obj.get("n") {
            None | Some(Value::Null) => {
                obj.insert("n".into(), json!(1));
            }
            Some(v) if v.as_u64() == Some(1) => {}
            Some(_) => {
                return Err(DoorFailure::new(
                    StatusCode::BAD_REQUEST,
                    "malibu_unsupported_n",
                    "Malibu only supports n = 1 per completion request.",
                ));
            }
        }
        Ok(())
    }

    fn normalize_models(&self, raw: Vec<u8>) -> Result<Vec<u8>, DoorFailure> {
        let parsed: Value = serde_json::from_slice(&raw).map_err(|_| {
            DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "invalid_upstream_response",
                "Malibu returned an unreadable /v1/models catalog.",
            )
        })?;
        if !parsed.is_object() {
            return Err(DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "invalid_upstream_response",
                "Malibu /v1/models response must be a JSON object.",
            ));
        }
        Ok(raw)
    }

    fn map_http_error(&self, status: u16, body: &[u8]) -> DoorFailure {
        let body_lower = String::from_utf8_lossy(body).to_ascii_lowercase();
        match status {
            401 | 403 => DoorFailure::new(
                StatusCode::UNAUTHORIZED,
                "malibu_unauthorized",
                "Malibu rejected your API key (mp_...). Replace it in Cloud AI → Malibu.",
            ),
            404 => DoorFailure::new(
                StatusCode::NOT_FOUND,
                "model_not_found",
                "Malibu has no ready Apple Silicon providers for this model right now.",
            ),
            429 => {
                let is_quota = body_lower.contains("quota_exhausted");
                DoorFailure::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    if is_quota {
                        "malibu_quota_exhausted"
                    } else {
                        "rate_limited"
                    },
                    if is_quota {
                        "Malibu daily free quota (1M tokens/day on GLM 5.3 Flash Uncensored) is exhausted. Wait for reset or switch providers."
                    } else {
                        "Malibu rate limit reached. Wait a moment before retrying."
                    },
                )
            }
            503 => DoorFailure::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "malibu_no_ready_host",
                "No Malibu Apple Silicon hosts have a free slot right now. Retry shortly or switch providers.",
            ),
            _ => DoorFailure::new(
                StatusCode::BAD_GATEWAY,
                "malibu_upstream_error",
                "Malibu could not complete the request right now. Try again shortly.",
            )
            .with_detail(format!("Malibu returned HTTP {status}")),
        }
    }
}
