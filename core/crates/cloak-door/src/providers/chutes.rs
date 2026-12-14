//! Chutes SN64 (`https://llm.chutes.ai/v1`) provider adapter.
//!
//! Strictly enforces ordinary HTTPS labeling via [`ChutesStandardHttpsHooks`] — NEVER claims
//! client-side E2EE even when a TEE-labeled model is selected ([`CHUTES_STANDARD_HTTPS_WARNING`]).
//! Attested E2EE requests fail closed with HTTP `501 NOT_IMPLEMENTED` in `providers/mod.rs`
//! until the live Chutes E2EE wire protocol is wired and audited.

use crate::openai_compat::OpenAiCompatHooks;

pub const CHUTES_API_BASE: &str = "https://llm.chutes.ai/v1";
pub const CHUTES_STANDARD_HTTPS_WARNING: &str =
    "Standard HTTPS — selecting a TEE model here does NOT enable client-side encryption.";
pub const CHUTES_WINDOWS_UNSUPPORTED_NOTE: &str =
    "Chutes Attested E2EE is available on macOS and Linux; Windows is currently unsupported.";

#[derive(Debug, Clone, Default)]
pub struct ChutesStandardHttpsHooks;

impl OpenAiCompatHooks for ChutesStandardHttpsHooks {
    fn provider_id(&self) -> &'static str {
        "chutes"
    }

    fn base_url(&self) -> String {
        CHUTES_API_BASE.into()
    }
}
