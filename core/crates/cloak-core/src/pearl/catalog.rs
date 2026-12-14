//! Dynamic `GET /models` catalog parsing and strict model selection (zero hardcoded models).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{PEARL_CATALOG_TTL_SECS, PearlError, PearlResidency};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PearlCapability {
    Chat,
    Completions,
    Vision,
    Tools,
    Reasoning,
    StructuredJson,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PearlModelRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_usd_per_mtok: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_usd_per_mtok: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub capabilities: Vec<PearlCapability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_parameters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
}

impl PearlModelRecord {
    pub fn supports_vision(&self) -> bool {
        self.capabilities.contains(&PearlCapability::Vision)
    }

    pub fn supports_parameter(&self, param: &str) -> bool {
        let want = param.trim().to_ascii_lowercase();
        if self.supported_parameters.contains(&want) {
            return true;
        }
        matches!(want.as_str(), "reasoning" | "reasoning_effort")
            && (self.capabilities.contains(&PearlCapability::Reasoning)
                || self.supported_parameters.iter().any(|p| p == "reasoning" || p == "reasoning_effort"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PearlCatalogSnapshot {
    pub residency: PearlResidency,
    pub endpoint_origin: String,
    pub key_fingerprint_prefix: String,
    pub fetched_at: DateTime<Utc>,
    pub models: Vec<PearlModelRecord>,
}

impl PearlCatalogSnapshot {
    pub fn is_fresh_for(&self, residency: PearlResidency, origin: &str, key_fp_prefix: &str, now: DateTime<Utc>) -> bool {
        self.residency == residency
            && self.endpoint_origin == origin
            && self.key_fingerprint_prefix == key_fp_prefix
            && (0..=(PEARL_CATALOG_TTL_SECS as i64)).contains(&now.signed_duration_since(self.fetched_at).num_seconds())
    }
}

fn finite_nonneg(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    let n = val.as_f64().or_else(|| val.as_str()?.trim().parse::<f64>().ok())?;
    (n.is_finite() && n >= 0.0).then_some(n)
}

fn infer_capabilities(entry: &Value) -> Vec<PearlCapability> {
    let flag = |p: &str| entry.pointer(p).and_then(Value::as_bool).unwrap_or(false);
    let has_str = |p: &str, needle: &str| {
        entry.pointer(p).and_then(Value::as_array)
            .is_some_and(|a| a.iter().filter_map(Value::as_str).any(|s| s.eq_ignore_ascii_case(needle)))
    };
    let rules: [(PearlCapability, bool); 5] = [
        (PearlCapability::Completions, flag("/capabilities/completions") || flag("/supports_completions") || has_str("/endpoints", "/v1/completions")),
        (PearlCapability::Vision, flag("/capabilities/vision") || flag("/supports_vision") || has_str("/modalities", "image") || has_str("/input_modalities", "image")),
        (PearlCapability::Tools, flag("/capabilities/tools") || flag("/supports_tools") || flag("/capabilities/function_calling") || has_str("/supported_parameters", "tools")),
        (PearlCapability::Reasoning, flag("/capabilities/reasoning") || flag("/supports_reasoning") || has_str("/supported_parameters", "reasoning") || has_str("/supported_parameters", "reasoning_effort")),
        (PearlCapability::StructuredJson, flag("/capabilities/structured_outputs") || flag("/supports_response_schema") || has_str("/supported_parameters", "response_format")),
    ];
    let mut caps = vec![PearlCapability::Chat];
    caps.extend(rules.into_iter().filter_map(|(cap, on)| on.then_some(cap)));
    caps.sort();
    caps.dedup();
    caps
}

pub fn parse_models_response(
    bytes: &[u8],
    residency: PearlResidency,
    endpoint_origin: String,
    key_fingerprint_prefix: String,
    now: DateTime<Utc>,
) -> Result<PearlCatalogSnapshot, PearlError> {
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|_| PearlError::BadRequest("Pearl /models response was not valid JSON.".into()))?;
    let items = root.get("data").and_then(Value::as_array)
        .or_else(|| root.as_array())
        .ok_or_else(|| PearlError::BadRequest("Pearl /models response missing 'data' array.".into()))?;
    let mut models = Vec::with_capacity(items.len());
    for entry in items {
        let Some(id) = entry.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 256) else {
            continue;
        };
        let p = entry.get("pricing");
        let input_usd_per_mtok = p.and_then(|p| finite_nonneg(p.get("input_per_million").or_else(|| p.get("input"))).or_else(|| finite_nonneg(p.get("prompt")).map(|v| v * 1_000_000.0)));
        let output_usd_per_mtok = p.and_then(|p| finite_nonneg(p.get("output_per_million").or_else(|| p.get("output"))).or_else(|| finite_nonneg(p.get("completion")).map(|v| v * 1_000_000.0)));
        let cached_input_usd_per_mtok = p.and_then(|p| finite_nonneg(p.get("cached_input_per_million").or_else(|| p.get("input_cache_read"))));
        let context_window = entry.get("context_length").or_else(|| entry.get("context_window")).or_else(|| entry.get("max_context_length")).and_then(Value::as_u64);
        let max_output_tokens = entry
            .get("max_output_tokens")
            .or_else(|| entry.get("max_completion_tokens"))
            .or_else(|| entry.pointer("/top_provider/max_completion_tokens"))
            .and_then(Value::as_u64);
        let quantization = entry
            .get("quantization")
            .or_else(|| entry.get("quant"))
            .or_else(|| entry.pointer("/architecture/quantization"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 64)
            .map(str::to_string);
        let mut supported_parameters: Vec<String> = entry
            .get("supported_parameters")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty() && s.len() <= 64)
                    .take(64)
                    .collect()
            })
            .unwrap_or_default();
        supported_parameters.sort();
        supported_parameters.dedup();
        models.push(PearlModelRecord {
            id: id.to_string(),
            owned_by: entry.get("owned_by").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            context_window,
            max_output_tokens,
            quantization,
            input_usd_per_mtok,
            output_usd_per_mtok,
            cached_input_usd_per_mtok,
            capabilities: infer_capabilities(entry),
            supported_parameters,
            created: entry.get("created").and_then(Value::as_i64),
        });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    Ok(PearlCatalogSnapshot { residency, endpoint_origin, key_fingerprint_prefix, fetched_at: now, models })
}

/// Strict catalog lookup: NEVER falls back to `models.first()`.
pub fn resolve_model_strict<'a>(snapshot: &'a PearlCatalogSnapshot, requested: &str) -> Result<&'a PearlModelRecord, PearlError> {
    let want = requested.trim();
    if want.is_empty() {
        return Err(PearlError::ModelNotFound("<empty>".into()));
    }
    snapshot.models.iter().find(|m| m.id == want).ok_or_else(|| PearlError::ModelNotFound(want.to_string()))
}

/// Rejects vision payloads or Pearl-specific sampling controls when the selected model's
/// live `GET /models` metadata does not advertise support (HTTP 422 `pearl_unsupported_control`).
pub fn validate_pearl_request_capabilities(model: &PearlModelRecord, body: &Value) -> Result<(), PearlError> {
    let has_image = body
        .get("messages")
        .and_then(Value::as_array)
        .is_some_and(|msgs| {
            msgs.iter().any(|m| {
                m.get("content").and_then(Value::as_array).is_some_and(|parts| {
                    parts.iter().any(|p| p.get("image_url").is_some() || p.get("type").and_then(Value::as_str) == Some("image_url"))
                })
            })
        });
    if has_image && !model.supports_vision() {
        return Err(PearlError::UnsupportedControl(format!(
            "Model '{}' does not advertise vision support in Pearl's live GET /models catalog.",
            model.id
        )));
    }
    for param in ["top_k", "min_p", "reasoning", "reasoning_effort"] {
        if body.get(param).is_some_and(|v| !v.is_null()) && !model.supports_parameter(param) {
            return Err(PearlError::UnsupportedControl(format!(
                "Model '{}' does not advertise '{param}' support in Pearl's live GET /models catalog.",
                model.id
            )));
        }
    }
    Ok(())
}
