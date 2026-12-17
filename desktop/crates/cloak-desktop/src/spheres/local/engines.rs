//! Local Inference Engine Parity (Gap #30):
//! 1. Live numeric-loopback (`127.0.0.1` / `[::1]`) server auto-discovery with bounded HTTP/1.1
//!    probes, Ollama `/api/show`, LM Studio `/api/v0/models`, and `llama-server` `/props`
//!    metadata enrichment, Darkbloom Local (`~/.darkbloom/local.json`), and atomic symlink-checked
//!    endpoint approval persistence (`<data_dir>/local-engines.json`).
//! 2. Apple Silicon (`macos && aarch64`) managed `mlx-serve` / `oMLX` binary detection and
//!    `127.0.0.1`-bound Start / Stop / Health lifecycle (honest platform notice elsewhere).
//! 3. Unsloth / MLX LoRA Fine-Tuning Studio: read-only toolchain & hardware-fit probe, bounded
//!    JSONL dataset inspection, inline-validated hyperparameter form, reproducible config/recipe
//!    export, and live training runner wired to `<data_dir>/lora-jobs.json`.
//!
//! Note: `cloak-door` is not a direct dependency of `cloak-desktop`, so the loopback discovery
//! parsers below mirror `cloak_door::local_server`'s exact contract while reusing
//! `cloak_core::local_models_studio::is_strict_loopback_endpoint` directly.

use crate::spheres::local::content_tools::{
    bordered_alert_card, read_input_trimmed, reject_windows_reparse_points,
};
use crate::spheres::local::registry::{direct_downloads_allowed, render_empty_state};
use crate::spheres::local::state::{StudioToolTab, local_ui_entity};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use cloak_core::app_platform::read_bounded_json;
use cloak_core::local_ai_power::{
    AppleSiliconLoraPlan, estimate_apple_silicon_lora_plan, render_mlx_lora_config_yaml,
};
use cloak_core::local_ai_wave2::{
    LoraJobStore, LoraMetricsPoint, LoraTrainingJob, LoraTrainingJobSpec, build_mlx_lora_argv,
    lora_job_config_path, parse_mlx_lora_metric_line,
};
use cloak_core::local_models_studio::{
    ArtifactFormat, ArtifactProvenance, is_apple_silicon_host, is_strict_loopback_endpoint,
};
use cloak_core::models::{detect_gpu_backend, detect_system_memory_gib};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::sidecar_integrity::{
    locate_bundled_manifest, resolve_sidecar_path, verify_sidecar_against_manifest,
    verify_sidecar_before_spawn,
};
use cloak_core::storage::{
    ProcessJobObject, make_owner_only_dir, open_regular_file_no_follow,
    read_bounded_regular_file_if_present, reject_symlink_path, spawn_managed_child, user_home_dir,
    with_file_lock, write_owner_only_atomically,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_row, btn, card_box, col, end_truncate,
    format_bytes, grouped_rows, human_plural, input_bar, inset_text_box, kv_sub, middle_truncate,
    pick, quiet_value, row_sub, row_wrap, section_heading_xs, section_sub, selectable_mono,
    status_pill, wrap_bar,
};
use gpui_kit::component::{
    ActiveTheme as _,
    input::{Input, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const GIB: u64 = 1_073_741_824;
const GENERIC_SERVER: &str = "Local server";
const ENGINES_CONFIG_FILE: &str = "local-engines.json";
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_LORA_JOBS_BYTES: u64 = 512 * 1024;
const MAX_CUSTOM_ENDPOINTS: usize = 8;
const MAX_DARKBLOOM_JSON_BYTES: u64 = 16 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEALTH_BODY_BYTES: usize = 64 * 1024;
const MAX_MODELS_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_META_BODY_BYTES: usize = 512 * 1024;
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_millis(180);
const PROBE_IO_TIMEOUT: Duration = Duration::from_millis(900);
const SERVER_PROBE_BUDGET: Duration = Duration::from_secs(2);
const PROBE_READ_SLICE: Duration = Duration::from_millis(120);
const AUTO_SCAN_MIN_INTERVAL: Duration = Duration::from_secs(10);
const MAX_DATASET_INSPECT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DATASET_PEEK_BYTES: u64 = 1024 * 1024;
const MAX_DATASET_PREVIEW_LINES: usize = 3;
const MAX_DATASET_SCAN_LINES: usize = 50_000;
const MAX_PROBE_STDOUT_BYTES: u64 = 8 * 1024;
const TOOLCHAIN_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const TOOLCHAIN_PROBE_TOTAL_BUDGET: Duration = Duration::from_secs(6);
const MAX_PYTHON_PROBE_CANDIDATES: usize = 8;
const MAX_LOG_TAIL_LINES: usize = 60;
const MAX_LOG_LINE_BYTES: usize = 2048;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const MLX_START_TIMEOUT: Duration = Duration::from_secs(90);
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const MLX_POLL_INTERVAL: Duration = Duration::from_millis(350);
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const MLX_HEALTH_INTERVAL: Duration = Duration::from_secs(5);

// ============================================================================
// 1. Data-Driven Well-Known Local Server Registry & Loopback Validation
// ============================================================================

/// Single-line descriptor for a well-known local OpenAI-compatible inference server.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WellKnownServerSpec {
    pub kind: &'static str,
    pub port: u16,
    pub note: &'static str,
}

/// Add future local OpenAI-compatible servers (e.g. Mach Studio) as one line here.
/// Matches `LocalServerDiscovery.swift` & `cloak_door::local_server::discover_loopback_servers`.
pub(crate) const WELL_KNOWN_LOCAL_SERVERS: &[WellKnownServerSpec] = &[
    WellKnownServerSpec {
        kind: "Ollama",
        port: 11434,
        note: "Ollama OpenAI + /api/show",
    },
    WellKnownServerSpec {
        kind: "LM Studio",
        port: 1234,
        note: "LM Studio OpenAI + /api/v0/models",
    },
    WellKnownServerSpec {
        kind: "mlx-serve",
        port: 11234,
        note: "mlx-serve OpenAI + /health",
    },
    WellKnownServerSpec {
        kind: "Splash",
        port: 8000,
        note: "Splash / vLLM / oMLX",
    },
    WellKnownServerSpec {
        kind: GENERIC_SERVER,
        port: 8080,
        note: "llama-server / TensorFold / Basalt",
    },
    WellKnownServerSpec {
        kind: "Jan",
        port: 1337,
        note: "Jan local API",
    },
    WellKnownServerSpec {
        kind: "SGLang",
        port: 30000,
        note: "SGLang local API",
    },
];

/// Provenance of a discovered model's capability/context evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum EvidenceSource {
    Unknown,
    NameInferred,
    ProviderDeclared,
}

impl EvidenceSource {
    fn label(self) -> &'static str {
        match self {
            Self::ProviderDeclared => "provider-declared",
            Self::NameInferred => "name-inferred",
            Self::Unknown => "unverified",
        }
    }
}

/// Endpoint-specific capability and context observation (mirrors `cloak_door::local_server`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TargetEvidence {
    pub exact_model_id: String,
    #[serde(default)]
    pub revision_or_artifact_id: Option<String>,
    #[serde(default)]
    pub advertised_capabilities: Vec<String>,
    #[serde(default)]
    pub serving_context_limit: Option<u32>,
    pub observed_at_unix: u64,
    pub source: EvidenceSource,
}

/// Discovered local loopback inference server snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiscoveredLocalServer {
    pub kind: String,
    pub base_url: String,
    pub models: Vec<String>,
    #[serde(default)]
    pub model_capabilities: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub capability_badges: Vec<String>,
    #[serde(default)]
    pub best_evidence: Option<EvidenceSource>,
    #[serde(default)]
    pub max_context_limit: Option<u32>,
    pub locality_note: String,
    #[serde(default)]
    pub health_status: Option<String>,
    #[serde(default)]
    pub server_version: Option<String>,
    #[serde(default)]
    pub caveat_badges: Vec<String>,
}

/// Persisted user-approved external loopback server preferences (`<data_dir>/local-engines.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalEnginesConfig {
    #[serde(default)]
    pub custom_endpoints: Vec<String>,
    #[serde(default)]
    pub approved_server_url: Option<String>,
    #[serde(default)]
    pub approved_server_kind: Option<String>,
    #[serde(default)]
    pub routing_enabled: bool,
}

/// Parses a plain HTTP loopback URL (`127.0.0.1`, `localhost`, or `[::1]`) with an explicit port
/// and no credentials, query, fragment, or subpath into `(SocketAddr, canonical_numeric_url)`.
/// Never performs DNS lookups; cross-checks against `cloak_core::is_strict_loopback_endpoint`.
fn parse_numeric_loopback(raw_url: &str) -> Option<(SocketAddr, String)> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || matches!(b, b'@' | b'?' | b'#' | b'\\'))
    {
        return None;
    }
    let (scheme, rest) = trimmed.split_at_checked(7)?;
    if !scheme.eq_ignore_ascii_case("http://") {
        return None;
    }
    let authority = match rest.split_once('/') {
        Some((auth, "")) => auth,
        Some(_) => return None,
        None => rest,
    };
    if authority.is_empty() {
        return None;
    }
    let (ip, port_str): (IpAddr, &str) = if let Some(v6_rest) = authority.strip_prefix('[') {
        let (host, after) = v6_rest.split_once(']')?;
        let ip: Ipv6Addr = host.parse().ok()?;
        if ip != Ipv6Addr::LOCALHOST {
            return None;
        }
        let port_s = after.strip_prefix(':')?;
        (IpAddr::V6(ip), port_s)
    } else {
        let (host, port_s) = authority.split_once(':')?;
        if host.eq_ignore_ascii_case("localhost") {
            (IpAddr::V4(Ipv4Addr::LOCALHOST), port_s)
        } else {
            let ip: Ipv4Addr = host.parse().ok()?;
            if ip != Ipv4Addr::LOCALHOST {
                return None;
            }
            (IpAddr::V4(ip), port_s)
        }
    };
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port_str.parse().ok()?;
    if port == 0 {
        return None;
    }
    let canonical = match ip {
        IpAddr::V4(v4) => format!("http://{v4}:{port}"),
        IpAddr::V6(v6) => format!("http://[{v6}]:{port}"),
    };
    if !is_strict_loopback_endpoint(&canonical) {
        return None;
    }
    Some((SocketAddr::new(ip, port), canonical))
}

fn canonicalize_loopback_to_numeric(raw_url: &str) -> Option<String> {
    parse_numeric_loopback(raw_url).map(|(_, canon)| canon)
}

fn external_loopback_locality_note(kind: &str) -> String {
    if kind.eq_ignore_ascii_case("LM Studio") {
        "External loopback API — execution location is not verified by Cloak \
         (LM Link or remote MCP tools may forward requests off-device)."
            .into()
    } else {
        "External loopback API — execution location is not verified by Cloak \
         (remote plugins or proxies configured in this server may leave this device)."
            .into()
    }
}

fn parse_semver_triple(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+', ' ']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn normalize_cap_token(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "image" | "images" | "vision" | "supportsvision" | "supports_vision" | "multimodal" => {
            "vision".into()
        }
        "audio" | "supportsaudio" | "supports_audio" => "audio".into(),
        "tool"
        | "tools"
        | "tool_use"
        | "function_calling"
        | "supportsfunctioncalling"
        | "supports_function_calling"
        | "supports_tools" => "tools".into(),
        "structured_output"
        | "json_schema"
        | "response_schema"
        | "supportsresponseschema"
        | "supports_response_schema" => "structured_output".into(),
        "embedding" | "embeddings" => "embeddings".into(),
        "decision" | "decisions" | "systemone" => "decision".into(),
        other => other.to_string(),
    }
}

fn classify_discovered_model_capabilities(model_id: &str) -> Vec<String> {
    let low = model_id.to_ascii_lowercase();
    let is_decision = [
        "decision",
        "systemone",
        "jev",
        "nemotron-3.5-decision",
        "nemotronfordecision",
    ]
    .iter()
    .any(|k| low.contains(k));
    let mut caps: Vec<String> = [
        (
            ["embed", "bge-", "nomic", "e5-"]
                .iter()
                .any(|k| low.contains(k)),
            "embeddings",
        ),
        (is_decision, "decision"),
        (low.contains("rerank"), "rerank"),
        (
            ["vl", "vision", "inkling"].iter().any(|k| low.contains(k)),
            "vision",
        ),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, c)| c.into())
    .collect();
    if caps.is_empty() || caps == ["vision"] {
        caps.push("chat".into());
    }
    caps
}

fn parse_target_evidence_from_models_list(root: &Value, now_unix: u64) -> Vec<TargetEvidence> {
    let Some(items) = root.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len().min(256));
    for item in items.iter().take(256) {
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let mut declared = BTreeSet::new();
        let mut has_declared = false;
        let spec = item.get("model_spec").unwrap_or(item);
        let cap_obj = spec
            .get("capabilities")
            .or_else(|| item.get("capabilities"));
        if let Some(arr) = cap_obj.and_then(Value::as_array) {
            has_declared = true;
            for v in arr.iter().filter_map(Value::as_str) {
                declared.insert(normalize_cap_token(v));
            }
        } else if let Some(map) = cap_obj.and_then(Value::as_object) {
            has_declared = true;
            for (k, v) in map {
                if v.as_bool() == Some(true) {
                    declared.insert(normalize_cap_token(k));
                }
            }
        }
        for key in ["modalities", "input_modalities"] {
            if let Some(arr) = item
                .get(key)
                .or_else(|| spec.get(key))
                .and_then(Value::as_array)
            {
                has_declared = true;
                for v in arr.iter().filter_map(Value::as_str) {
                    declared.insert(normalize_cap_token(v));
                }
            }
        }
        for (flag, cap) in [
            ("supports_vision", "vision"),
            ("supportsVision", "vision"),
            ("vision", "vision"),
            ("supports_audio", "audio"),
            ("supportsAudio", "audio"),
            ("supports_tools", "tools"),
            ("supports_function_calling", "tools"),
            ("supportsFunctionCalling", "tools"),
            ("supports_structured_output", "structured_output"),
            ("supportsResponseSchema", "structured_output"),
            ("supports_response_schema", "structured_output"),
        ] {
            if let Some(b) = item
                .get(flag)
                .or_else(|| spec.get(flag))
                .and_then(Value::as_bool)
            {
                has_declared = true;
                if b {
                    declared.insert(cap.into());
                }
            }
        }
        if let Some(arches) = item
            .get("architectures")
            .or_else(|| spec.get("architectures"))
            .and_then(Value::as_array)
        {
            for arch in arches.iter().filter_map(Value::as_str) {
                let low = arch.to_ascii_lowercase();
                if low.contains("nemotronfordecision") || low.contains("decision") {
                    has_declared = true;
                    declared.insert("decision".into());
                }
            }
        }
        let serving_context_limit = [
            "serving_context_limit",
            "context_length",
            "max_model_len",
            "max_context_length",
            "availableContextTokens",
            "n_ctx",
        ]
        .into_iter()
        .find_map(|k| item.get(k).or_else(|| spec.get(k)).and_then(Value::as_u64))
        .filter(|&n| n > 0)
        .map(|n| n.min(u32::MAX as u64) as u32);
        let revision_or_artifact_id = ["digest", "sha256", "revision", "artifact_id"]
            .into_iter()
            .find_map(|k| item.get(k).and_then(Value::as_str))
            .map(str::to_string);
        let (advertised_capabilities, source) = if has_declared {
            if declared.is_empty() {
                for cap in classify_discovered_model_capabilities(id) {
                    declared.insert(cap);
                }
            }
            (
                declared.into_iter().collect(),
                EvidenceSource::ProviderDeclared,
            )
        } else {
            let inferred = classify_discovered_model_capabilities(id);
            let src = if inferred.is_empty() {
                EvidenceSource::Unknown
            } else {
                EvidenceSource::NameInferred
            };
            (inferred, src)
        };
        out.push(TargetEvidence {
            exact_model_id: id.to_string(),
            revision_or_artifact_id,
            advertised_capabilities,
            serving_context_limit,
            observed_at_unix: now_unix,
            source,
        });
    }
    out
}

fn apply_lm_studio_v0_metadata(evidence: &mut [TargetEvidence], root: &Value) {
    let Some(items) = root.get("data").and_then(Value::as_array) else {
        return;
    };
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(ev) = evidence.iter_mut().find(|t| t.exact_model_id == id) else {
            continue;
        };
        let mut caps = BTreeSet::new();
        let mut declared = false;
        if let Some(ty) = item.get("type").and_then(Value::as_str) {
            declared = true;
            match ty.to_ascii_lowercase().as_str() {
                "vlm" => {
                    caps.insert("chat".into());
                    caps.insert("vision".into());
                }
                "embeddings" => {
                    caps.insert("embeddings".into());
                }
                _ => {
                    caps.insert("chat".into());
                }
            }
        }
        if let Some(arr) = item.get("capabilities").and_then(Value::as_array) {
            declared = true;
            for c in arr.iter().filter_map(Value::as_str) {
                caps.insert(normalize_cap_token(c));
            }
        }
        if let Some(ctx) = item
            .get("loaded_context_length")
            .or_else(|| item.get("max_context_length"))
            .and_then(Value::as_u64)
            .filter(|&n| n > 0)
        {
            declared = true;
            ev.serving_context_limit = Some(ctx.min(u32::MAX as u64) as u32);
        }
        if ev.revision_or_artifact_id.is_none() {
            ev.revision_or_artifact_id = item
                .get("quantization")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if declared {
            if caps.is_empty() {
                caps.insert("chat".into());
            }
            ev.advertised_capabilities = caps.into_iter().collect();
            ev.source = ev.source.max(EvidenceSource::ProviderDeclared);
        }
    }
}

fn apply_ollama_show_metadata(ev: &mut TargetEvidence, root: &Value) {
    let mut caps = BTreeSet::new();
    let mut declared = false;
    if let Some(arr) = root.get("capabilities").and_then(Value::as_array) {
        declared = true;
        for c in arr.iter().filter_map(Value::as_str) {
            let norm = normalize_cap_token(c);
            caps.insert(if norm == "completion" {
                "chat".into()
            } else {
                norm
            });
        }
    }
    if root.get("projector_info").is_some_and(Value::is_object) {
        declared = true;
        caps.insert("vision".into());
        caps.insert("chat".into());
    }
    let param_ctx = root
        .get("parameters")
        .and_then(Value::as_str)
        .and_then(|p| {
            p.lines().find_map(|line| {
                let mut parts = line.split_whitespace();
                (parts.next() == Some("num_ctx")).then(|| parts.next()?.parse::<u64>().ok())?
            })
        });
    let info_ctx = root
        .get("model_info")
        .and_then(Value::as_object)
        .and_then(|map| {
            map.iter()
                .find_map(|(k, v)| k.ends_with(".context_length").then(|| v.as_u64()).flatten())
        });
    if let Some(ctx) = param_ctx.or(info_ctx).filter(|&n| n > 0) {
        declared = true;
        ev.serving_context_limit = Some(ctx.min(u32::MAX as u64) as u32);
    }
    if ev.revision_or_artifact_id.is_none() {
        ev.revision_or_artifact_id = root
            .get("details")
            .and_then(|d| d.get("quantization_level"))
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    if declared {
        if caps.is_empty() {
            caps.insert("chat".into());
        }
        ev.advertised_capabilities = caps.into_iter().collect();
        ev.source = ev.source.max(EvidenceSource::ProviderDeclared);
    }
}

fn apply_llama_server_props_metadata(evidence: &mut [TargetEvidence], root: &Value) {
    let n_ctx = root
        .get("default_generation_settings")
        .and_then(|s| s.get("n_ctx"))
        .or_else(|| root.get("n_ctx"))
        .and_then(Value::as_u64)
        .filter(|&n| n > 0);
    let mods = root.get("modalities").and_then(Value::as_object);
    let tmpl = root.get("chat_template_caps").and_then(Value::as_object);
    if n_ctx.is_none() && mods.is_none() && tmpl.is_none() {
        return;
    }
    for ev in evidence.iter_mut() {
        let mut caps = BTreeSet::from(["chat".into()]);
        if let Some(m) = mods {
            if m.get("vision").and_then(Value::as_bool) == Some(true) {
                caps.insert("vision".into());
            }
            if m.get("audio").and_then(Value::as_bool) == Some(true) {
                caps.insert("audio".into());
            }
        }
        if let Some(t) = tmpl {
            if t.get("supports_tools").and_then(Value::as_bool) == Some(true) {
                caps.insert("tools".into());
            }
            if t.get("supports_structured_output").and_then(Value::as_bool) == Some(true) {
                caps.insert("structured_output".into());
            }
        }
        if let Some(ctx) = n_ctx {
            ev.serving_context_limit = Some(ctx.min(u32::MAX as u64) as u32);
        }
        if ev.revision_or_artifact_id.is_none() {
            ev.revision_or_artifact_id = root
                .get("model_path")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        ev.advertised_capabilities = caps.into_iter().collect();
        ev.source = ev.source.max(EvidenceSource::ProviderDeclared);
    }
}

// ============================================================================
// 2. Bounded, Cancellable, Zero-Redirect Loopback HTTP/1.1 Probe
// ============================================================================

struct LoopbackHttpResponse {
    status: u16,
    server_header: Option<String>,
    mlx_version_header: Option<String>,
    body: Vec<u8>,
}

fn decode_chunked_body(raw: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    loop {
        let rel_end = raw.get(pos..)?.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(raw.get(pos..pos + rel_end)?).ok()?;
        let hex_part = size_line.split(';').next()?.trim();
        let chunk_len = usize::from_str_radix(hex_part, 16).ok()?;
        pos += rel_end + 2;
        if chunk_len == 0 {
            let tail = raw.get(pos..)?;
            if tail.starts_with(b"\r\n") || tail.windows(4).any(|w| w == b"\r\n\r\n") {
                return Some(out);
            }
            return None;
        }
        if out.len().saturating_add(chunk_len) > max_bytes {
            return None;
        }
        let chunk = raw.get(pos..pos.checked_add(chunk_len)?)?;
        out.extend_from_slice(chunk);
        pos += chunk_len;
        if raw.get(pos..pos + 2) != Some(b"\r\n") {
            return None;
        }
        pos += 2;
    }
}

struct ParsedHttpHeaders {
    header_end: usize,
    status: u16,
    chunked: bool,
    content_length: Option<usize>,
    server_header: Option<String>,
    mlx_version_header: Option<String>,
}

fn loopback_http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    max_body_bytes: usize,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Option<LoopbackHttpResponse> {
    let now = Instant::now();
    if !addr.ip().is_loopback()
        || !path.starts_with('/')
        || path.bytes().any(|b| matches!(b, b'\r' | b'\n' | b' ' | 0))
        || cancel.load(Ordering::Acquire)
        || now >= deadline
    {
        return None;
    }
    let remaining = deadline.saturating_duration_since(now);
    let mut stream =
        TcpStream::connect_timeout(&addr, PROBE_CONNECT_TIMEOUT.min(remaining)).ok()?;
    let _ = stream.set_read_timeout(Some(PROBE_READ_SLICE.min(remaining)));
    let _ = stream.set_write_timeout(Some(PROBE_IO_TIMEOUT.min(remaining)));
    let host_hdr = match addr.ip() {
        IpAddr::V4(v4) => format!("{v4}:{}", addr.port()),
        IpAddr::V6(v6) => format!("[{v6}]:{}", addr.port()),
    };
    let payload = body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_hdr}\r\nAccept: application/json\r\n\
         Connection: close\r\n"
    );
    if !payload.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    if !payload.is_empty() {
        stream.write_all(payload).ok()?;
    }
    let max_total = max_body_bytes.saturating_add(MAX_HTTP_HEADER_BYTES);
    let deadline = deadline.min(Instant::now() + PROBE_IO_TIMEOUT);
    let mut raw = Vec::new();
    let mut hdr_info: Option<ParsedHttpHeaders> = None;
    let mut buf = [0u8; 4096];
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            return None;
        }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if raw.len().saturating_add(n) > max_total {
                    return None;
                }
                raw.extend_from_slice(&buf[..n]);
                if hdr_info.is_none()
                    && let Some(he) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    if he > MAX_HTTP_HEADER_BYTES {
                        return None;
                    }
                    let hdr_txt = String::from_utf8_lossy(&raw[..he]);
                    let mut lines = hdr_txt.lines();
                    let status_line = lines.next()?;
                    let mut sp = status_line.split_whitespace();
                    if !sp.next()?.starts_with("HTTP/1.") {
                        return None;
                    }
                    let status: u16 = sp.next()?.parse().ok()?;
                    if (300..400).contains(&status) {
                        return None;
                    }
                    let (mut chunked, mut cl, mut srv_h, mut mlx_h) = (false, None, None, None);
                    for line in lines {
                        let Some((k, v)) = line.split_once(':') else {
                            continue;
                        };
                        let val = v.trim();
                        if k.eq_ignore_ascii_case("transfer-encoding")
                            && val.to_ascii_lowercase().contains("chunked")
                        {
                            chunked = true;
                        } else if k.eq_ignore_ascii_case("content-length") {
                            let parsed: usize = val.parse().ok()?;
                            if parsed > max_body_bytes || cl.is_some_and(|prev| prev != parsed) {
                                return None;
                            }
                            cl = Some(parsed);
                        } else if k.eq_ignore_ascii_case("server") {
                            srv_h = Some(val.to_string());
                        } else if k.eq_ignore_ascii_case("x-mlx-serve-version") {
                            mlx_h = Some(val.to_string());
                        }
                    }
                    if chunked && cl.is_some() {
                        return None;
                    }
                    hdr_info = Some(ParsedHttpHeaders {
                        header_end: he,
                        status,
                        chunked,
                        content_length: cl,
                        server_header: srv_h,
                        mlx_version_header: mlx_h,
                    });
                } else if hdr_info.is_none() && raw.len() >= MAX_HTTP_HEADER_BYTES {
                    return None;
                }
                if let Some(h) = &hdr_info {
                    let body_len = raw.len().saturating_sub(h.header_end + 4);
                    if !h.chunked && h.content_length.is_some_and(|need| body_len >= need) {
                        break;
                    }
                    if h.chunked
                        && raw.ends_with(b"\r\n\r\n")
                        && decode_chunked_body(&raw[h.header_end + 4..], max_body_bytes).is_some()
                    {
                        break;
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return None,
        }
    }
    let h = hdr_info?;
    let slice = raw.get(h.header_end + 4..)?;
    let decoded = if h.chunked {
        decode_chunked_body(slice, max_body_bytes)?
    } else if let Some(need) = h.content_length {
        slice.get(..need)?.to_vec()
    } else if slice.len() > max_body_bytes {
        return None;
    } else {
        slice.to_vec()
    };
    Some(LoopbackHttpResponse {
        status: h.status,
        server_header: h.server_header,
        mlx_version_header: h.mlx_version_header,
        body: decoded,
    })
}

fn fetch_loopback_json(
    addr: SocketAddr,
    path: &str,
    max_bytes: usize,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Option<Value> {
    let resp = loopback_http_request(addr, "GET", path, None, max_bytes, cancel, deadline)?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    serde_json::from_slice(&resp.body).ok()
}

#[derive(Debug, Default)]
struct HealthProbeInfo {
    status: Option<String>,
    version: Option<String>,
    body_json: Option<Value>,
}

fn probe_server_health(
    addr: SocketAddr,
    cancel: &AtomicBool,
    deadline: Instant,
) -> HealthProbeInfo {
    let Some(resp) = loopback_http_request(
        addr,
        "GET",
        "/health",
        None,
        MAX_HEALTH_BODY_BYTES,
        cancel,
        deadline,
    ) else {
        return HealthProbeInfo::default();
    };
    let header_ver = resp.mlx_version_header.or(resp.server_header);
    let body_json = serde_json::from_slice::<Value>(&resp.body).ok();
    let text_low = String::from_utf8_lossy(&resp.body).to_ascii_lowercase();
    let status = if resp.status == 200 {
        Some("ready".into())
    } else if resp.status == 503 && text_low.contains("loading") {
        Some("loading".into())
    } else if resp.status == 503 && text_low.contains("warming") {
        Some("warming".into())
    } else if resp.status == 503 {
        Some("unavailable".into())
    } else {
        None
    };
    let version = body_json
        .as_ref()
        .and_then(|v| {
            v.get("version")
                .or_else(|| v.get("server_version"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| {
            header_ver
                .as_deref()
                .and_then(|h| h.split('/').nth(1))
                .map(str::to_string)
        });
    HealthProbeInfo {
        status,
        version,
        body_json,
    }
}

fn classify_server_tag(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "tensorfold" => Some("TensorFold"),
        "mlx-serve" | "mlx_serve" => Some("mlx-serve"),
        "omlx" => Some("oMLX"),
        "mlx-exl3" | "mlx_exl3" | "exl3" => Some("mlx-exl3"),
        "vllm" => Some("vLLM"),
        "sglang" => Some("SGLang"),
        _ => None,
    }
}

fn identify_from_health(health: &HealthProbeInfo) -> Option<&'static str> {
    let json = health.body_json.as_ref()?;
    let tag = json
        .get("server")
        .or_else(|| json.get("engine"))
        .and_then(Value::as_str)?;
    classify_server_tag(tag)
}

fn is_cuda_basalt(props: &Value) -> bool {
    props["basalt"]["capabilities"].is_array()
        && props["model_alias"].is_string()
        && props["is_sleeping"].is_boolean()
}

fn identify_server(
    addr: SocketAddr,
    hint: &'static str,
    models: &Value,
    cancel: &AtomicBool,
    deadline: Instant,
) -> (&'static str, Option<Value>) {
    let Some(rows) = models["data"].as_array().filter(|r| !r.is_empty()) else {
        return (hint, None);
    };
    let owner = rows[0]["owned_by"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if rows.iter().any(|row| {
        !row["owned_by"]
            .as_str()
            .unwrap_or_default()
            .eq_ignore_ascii_case(&owner)
    }) {
        return (hint, None);
    }
    match owner.as_str() {
        "basalt" => {
            let props = fetch_loopback_json(addr, "/props", MAX_META_BODY_BYTES, cancel, deadline);
            if props.as_ref().is_some_and(is_cuda_basalt) {
                return ("Basalt CUDA", props);
            }
            if let Some(ready) = fetch_loopback_json(
                addr,
                "/health/ready",
                MAX_HEALTH_BODY_BYTES,
                cancel,
                deadline,
            ) && ready["status"] == "ready"
                && ready["waiting"].is_array()
            {
                return ("Basalt Mac", None);
            }
            ("Basalt", None)
        }
        "llamacpp" | "llama.cpp" | "llama-server" => (
            "llama-server",
            fetch_loopback_json(addr, "/props", MAX_META_BODY_BYTES, cancel, deadline),
        ),
        other => (classify_server_tag(other).unwrap_or(hint), None),
    }
}

fn qualify_server_caveats(
    kind: &str,
    root: &Value,
    health: &HealthProbeInfo,
) -> (Option<String>, Vec<String>) {
    let mut caveats = vec!["External · Unverified".to_string()];
    let mut version = health.version.clone().or_else(|| {
        root.get("server_version")
            .or_else(|| root.get("version"))
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    if version.is_none()
        && let Some(rows) = root.get("data").and_then(Value::as_array)
    {
        version = rows
            .iter()
            .find_map(|r| r.get("server_version").and_then(Value::as_str))
            .map(str::to_string);
    }
    match kind {
        "mlx-serve" => {
            if matches!(health.status.as_deref(), Some("warming" | "loading")) {
                caveats.push("Warming model (HTTP 503) — wait for /health 200".into());
            }
            if let Some(ver) = version.as_deref()
                && let Some(triple) = parse_semver_triple(ver)
                && triple < (26, 12, 4)
            {
                caveats.push(format!(
                    "Upgrade mlx-serve {ver} to v26.12.4+ (fixes #1752 >32K KV prefix bug)"
                ));
            }
            let hj = health.body_json.as_ref();
            let has_int8_experts = hj
                .and_then(|v| v.get("int8_experts"))
                .and_then(Value::as_bool)
                == Some(true)
                || root
                    .get("data")
                    .and_then(Value::as_array)
                    .is_some_and(|rows| {
                        rows.iter()
                            .any(|r| r.get("int8_experts").and_then(Value::as_bool) == Some(true))
                    });
            if has_int8_experts {
                caveats.push("Lossy INT8+Experts mode active".into());
            }
            if hj.and_then(|v| v.get("recall")).and_then(Value::as_bool) == Some(true) {
                caveats.push("Disk recall persistence enabled".into());
            }
            if hj
                .and_then(|v| v.get("strict_model_ids"))
                .and_then(Value::as_bool)
                == Some(false)
            {
                caveats.push("Non-strict model IDs (may substitute default model)".into());
            }
        }
        "oMLX" => {
            let hj = health.body_json.as_ref();
            let disk_cache = hj
                .and_then(|v| {
                    v.get("disk_cache")
                        .or_else(|| v.pointer("/prefix_cache/disk_cache"))
                })
                .and_then(Value::as_bool)
                .or_else(|| root.get("disk_cache").and_then(Value::as_bool))
                .or_else(|| {
                    hj.and_then(|v| {
                        v.get("kv_cache_mode")
                            .or_else(|| v.pointer("/prefix_cache/mode"))
                    })
                    .and_then(Value::as_str)
                    .and_then(|m| {
                        match m.trim().to_ascii_lowercase().as_str() {
                            "ram_only" | "ram" | "memory" | "none" => Some(false),
                            "disk" | "hybrid" | "ssd" => Some(true),
                            _ => None,
                        }
                    })
                });
            match disk_cache {
                Some(false) => caveats.push("RAM-Only KV".into()),
                Some(true) => caveats.push(
                    "Disk KV spill enabled — disable disk prefix cache for private prompts".into(),
                ),
                None => caveats.push("Prefix cache posture unverified".into()),
            }
        }
        "mlx-exl3" => {
            caveats.push("Preview · EXL3 Greedy Verifier (not exact distribution)".into());
            caveats.push("Text-Only (no tools or response_format)".into());
        }
        _ => {}
    }
    (version, caveats)
}

fn read_darkbloom_local_base_url() -> Option<(SocketAddr, String)> {
    let path = user_home_dir()?.join(".darkbloom").join("local.json");
    if reject_windows_reparse_points(&path, "").is_err() {
        return None;
    }
    let raw = read_bounded_json::<Value>(&path, MAX_DARKBLOOM_JSON_BYTES)
        .ok()
        .flatten()?;
    let host = raw.get("host").and_then(Value::as_str)?.trim();
    if host.is_empty() {
        return None;
    }
    let with_scheme = if host
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || host
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        host.to_string()
    } else {
        format!("http://{host}")
    };
    let trimmed = with_scheme.trim_end_matches('/');
    let stripped = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    parse_numeric_loopback(stripped)
}

fn probe_single_server(
    hint: &'static str,
    addr: SocketAddr,
    base: String,
    cancel: &AtomicBool,
) -> Option<DiscoveredLocalServer> {
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    let deadline = Instant::now() + SERVER_PROBE_BUDGET;
    let models_resp = loopback_http_request(
        addr,
        "GET",
        "/v1/models",
        None,
        MAX_MODELS_BODY_BYTES,
        cancel,
        deadline,
    );
    let models_json = models_resp
        .as_ref()
        .filter(|r| (200..300).contains(&r.status))
        .and_then(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .filter(|v| v.get("data").is_some_and(Value::is_array));

    let (mut kind, props, root) = if let Some(root) = models_json {
        let (k, p) = identify_server(addr, hint, &root, cancel, deadline);
        (k, p, root)
    } else if models_resp.is_some()
        && (matches!(hint, "mlx-serve" | GENERIC_SERVER)
            || (hint == "Splash" && models_resp.as_ref().is_some_and(|r| r.status == 503)))
    {
        let health = probe_server_health(addr, cancel, deadline);
        let tagged = identify_from_health(&health);
        if tagged.is_some()
            || (hint == "mlx-serve"
                && matches!(health.status.as_deref(), Some("warming" | "loading")))
        {
            let k = tagged.unwrap_or(hint);
            let empty = json!({ "data": [] });
            let (ver, caveats) = qualify_server_caveats(k, &empty, &health);
            return Some(DiscoveredLocalServer {
                kind: k.to_string(),
                base_url: base,
                models: Vec::new(),
                model_capabilities: BTreeMap::new(),
                capability_badges: Vec::new(),
                best_evidence: None,
                max_context_limit: None,
                locality_note: external_loopback_locality_note(k),
                health_status: health.status,
                server_version: ver,
                caveat_badges: caveats,
            });
        }
        return None;
    } else {
        return None;
    };

    let health = if kind == GENERIC_SERVER || matches!(kind, "mlx-serve" | "oMLX" | "mlx-exl3") {
        probe_server_health(addr, cancel, deadline)
    } else {
        HealthProbeInfo {
            status: Some("ready".into()),
            ..HealthProbeInfo::default()
        }
    };
    if kind == GENERIC_SERVER
        && let Some(from_health) = identify_from_health(&health)
    {
        kind = from_health;
    }
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut evidence = parse_target_evidence_from_models_list(&root, now_unix);
    match kind {
        "LM Studio" => {
            if let Some(v) = fetch_loopback_json(
                addr,
                "/api/v0/models",
                MAX_META_BODY_BYTES,
                cancel,
                deadline,
            ) {
                apply_lm_studio_v0_metadata(&mut evidence, &v);
            }
        }
        "llama-server" | "Basalt CUDA" => {
            if let Some(props) = props {
                apply_llama_server_props_metadata(&mut evidence, &props);
            }
        }
        "Ollama" => {
            for ev in evidence.iter_mut().take(12) {
                if cancel.load(Ordering::Acquire) {
                    return None;
                }
                if Instant::now() >= deadline {
                    break;
                }
                let Ok(req_body) = serde_json::to_vec(&json!({ "name": ev.exact_model_id })) else {
                    continue;
                };
                if let Some(r) = loopback_http_request(
                    addr,
                    "POST",
                    "/api/show",
                    Some(&req_body),
                    MAX_META_BODY_BYTES,
                    cancel,
                    deadline,
                ) && (200..300).contains(&r.status)
                    && let Ok(v) = serde_json::from_slice::<Value>(&r.body)
                {
                    apply_ollama_show_metadata(ev, &v);
                }
            }
        }
        "mlx-exl3" => {
            for ev in &mut evidence {
                ev.advertised_capabilities = vec!["chat".into()];
                ev.source = ev.source.max(EvidenceSource::ProviderDeclared);
            }
        }
        _ => {}
    }
    let (server_version, caveat_badges) = qualify_server_caveats(kind, &root, &health);
    let mut cap_set = BTreeSet::new();
    let mut best_evidence: Option<EvidenceSource> = None;
    let mut max_context_limit: Option<u32> = None;
    for ev in &evidence {
        for c in &ev.advertised_capabilities {
            cap_set.insert(c.clone());
        }
        best_evidence = Some(best_evidence.map_or(ev.source, |b| b.max(ev.source)));
        if let Some(ctx) = ev.serving_context_limit {
            max_context_limit = Some(max_context_limit.map_or(ctx, |m| m.max(ctx)));
        }
    }
    let models = evidence.iter().map(|t| t.exact_model_id.clone()).collect();
    let model_capabilities = evidence
        .into_iter()
        .map(|t| (t.exact_model_id, t.advertised_capabilities))
        .collect();
    Some(DiscoveredLocalServer {
        kind: kind.to_string(),
        base_url: base,
        models,
        model_capabilities,
        capability_badges: cap_set.into_iter().collect(),
        best_evidence,
        max_context_limit,
        locality_note: external_loopback_locality_note(kind),
        health_status: health.status.or_else(|| Some("ready".into())),
        server_version,
        caveat_badges,
    })
}

fn discover_local_servers_blocking(
    custom_endpoints: &[String],
    include_darkbloom: bool,
    cancel: &AtomicBool,
) -> (Vec<DiscoveredLocalServer>, usize) {
    let mut targets: Vec<(&'static str, SocketAddr, String)> = Vec::new();
    let mut seen = BTreeSet::new();
    for spec in WELL_KNOWN_LOCAL_SERVERS {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, spec.port));
        let url = format!("http://127.0.0.1:{}", spec.port);
        if seen.insert(url.clone()) {
            targets.push((spec.kind, addr, url));
        }
    }
    if include_darkbloom
        && let Some((addr, url)) = read_darkbloom_local_base_url()
        && seen.insert(url.clone())
    {
        targets.push(("Darkbloom Local", addr, url));
    }
    for raw in custom_endpoints.iter().take(MAX_CUSTOM_ENDPOINTS) {
        if let Some((addr, url)) = parse_numeric_loopback(raw)
            && seen.insert(url.clone())
        {
            targets.push((GENERIC_SERVER, addr, url));
        }
    }
    let probed_count = targets.len();
    let found = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for (idx, (hint, addr, url)) in targets.into_iter().enumerate() {
            let found_ref = &found;
            scope.spawn(move || {
                if let Some(srv) = probe_single_server(hint, addr, url, cancel)
                    && let Ok(mut g) = found_ref.lock()
                {
                    g.push((idx, srv));
                }
            });
        }
    });
    let mut rows = found.into_inner().unwrap_or_default();
    rows.sort_by_key(|(idx, _)| *idx);
    (rows.into_iter().map(|(_, s)| s).collect(), probed_count)
}

// ============================================================================
// 3. Atomic, Symlink-Checked `<data_dir>/local-engines.json` Persistence
// ============================================================================

fn engines_config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ENGINES_CONFIG_FILE)
}

fn sanitize_engines_config(mut cfg: LocalEnginesConfig) -> LocalEnginesConfig {
    let mut seen = BTreeSet::new();
    cfg.custom_endpoints = cfg
        .custom_endpoints
        .into_iter()
        .filter_map(|u| canonicalize_loopback_to_numeric(&u))
        .filter(|u| seen.insert(u.clone()))
        .take(MAX_CUSTOM_ENDPOINTS)
        .collect();
    cfg.approved_server_url = cfg
        .approved_server_url
        .as_deref()
        .and_then(canonicalize_loopback_to_numeric);
    if cfg.approved_server_url.is_none() {
        cfg.approved_server_kind = None;
        cfg.routing_enabled = false;
    }
    cfg
}

fn load_engines_config_readonly(data_dir: &Path) -> Result<LocalEnginesConfig, String> {
    let path = engines_config_path(data_dir);
    reject_symlink_path(&path).map_err(|_| "Refused symlink local-engines.json.".to_string())?;
    reject_windows_reparse_points(&path, "Refused reparse point local-engines.json.")?;
    let loaded = read_bounded_json::<LocalEnginesConfig>(&path, MAX_CONFIG_BYTES)
        .map_err(|e| format!("Could not read local-engines.json (kept intact): {e}"))?;
    Ok(sanitize_engines_config(loaded.unwrap_or_default()))
}

fn save_engines_config_atomic(data_dir: &Path, cfg: &LocalEnginesConfig) -> Result<(), String> {
    let clean = sanitize_engines_config(cfg.clone());
    reject_symlink_path(data_dir).map_err(|_| "Refused symlink data directory.".to_string())?;
    reject_windows_reparse_points(data_dir, "Refused reparse point data directory.")?;
    let path = engines_config_path(data_dir);
    reject_symlink_path(&path).map_err(|_| "Refused symlink local-engines.json.".to_string())?;
    reject_windows_reparse_points(&path, "Refused reparse point local-engines.json.")?;
    make_owner_only_dir(data_dir).map_err(|e| format!("Could not prepare data directory: {e}"))?;
    let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
    write_owner_only_atomically(&path, &bytes)
        .map_err(|e| format!("Could not save local-engines.json: {e}"))
}

fn with_io_lock<T>(path: &Path, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    with_file_lock::<T, std::io::Error>(path, || f().map_err(std::io::Error::other))
        .map_err(|e| e.to_string())
}

fn mutate_engines_config_locked(
    data_dir: &Path,
    mutate: impl FnOnce(&mut LocalEnginesConfig) -> Result<String, String>,
) -> Result<(LocalEnginesConfig, String), String> {
    reject_symlink_path(data_dir).map_err(|_| "Refused symlink data directory.".to_string())?;
    reject_windows_reparse_points(data_dir, "Refused reparse point data directory.")?;
    let path = engines_config_path(data_dir);
    reject_symlink_path(&path).map_err(|_| "Refused symlink local-engines.json.".to_string())?;
    reject_windows_reparse_points(&path, "Refused reparse point local-engines.json.")?;
    with_io_lock(&path, || {
        let mut cfg = load_engines_config_readonly(data_dir)?;
        let note = mutate(&mut cfg)?;
        let clean = sanitize_engines_config(cfg);
        save_engines_config_atomic(data_dir, &clean)?;
        Ok((clean, note))
    })
}

// ============================================================================
// 4. Child-Process Lifetime Handles (Zero-Block Drop Teardown)
// ============================================================================

pub(crate) struct ActiveScanHandle {
    cancel: Arc<AtomicBool>,
}

impl Drop for ActiveScanHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn terminate_child_async(child_slot: &Arc<Mutex<Option<Child>>>, cleanup_dir: Option<PathBuf>) {
    let child = child_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = std::thread::Builder::new()
            .name("cloak-child-reap".into())
            .spawn(move || {
                let _ = c.wait();
                if let Some(dir) = cleanup_dir
                    && reject_symlink_path(&dir).is_ok()
                {
                    let _ = fs::remove_dir_all(&dir);
                }
            });
    } else if let Some(dir) = cleanup_dir
        && reject_symlink_path(&dir).is_ok()
    {
        let _ = std::thread::Builder::new()
            .name("cloak-tmp-reap".into())
            .spawn(move || {
                let _ = fs::remove_dir_all(&dir);
            });
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) struct ManagedMlxHandle {
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    _job: Option<ProcessJobObject>,
    tmp_dir: Option<PathBuf>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl Drop for ManagedMlxHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        terminate_child_async(&self.child, self.tmp_dir.take());
    }
}

pub(crate) struct ActiveLoraRunHandle {
    cancel: Arc<AtomicBool>,
    suppress_disk_persist: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    _job: Option<ProcessJobObject>,
}

impl Drop for ActiveLoraRunHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        terminate_child_async(&self.child, None);
    }
}

// ============================================================================
// 5. Apple Silicon `mlx-serve` / `oMLX` Managed Runtime
// ============================================================================

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) enum ManagedMlxKind {
    #[default]
    MlxServe,
    Omlx,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl ManagedMlxKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::MlxServe => "mlx-serve",
            Self::Omlx => "oMLX",
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DetectedMlxBinary {
    pub kind: ManagedMlxKind,
    pub path: PathBuf,
    pub source_label: String,
    pub pin_verified: bool,
    pub pin_error: Option<String>,
    pub expected_bin_sha256: Option<String>,
    pub expected_metallib: Option<(PathBuf, String)>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MlxDetectionReport {
    pub binaries: Vec<DetectedMlxBinary>,
    pub skipped_symlinks: Vec<String>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum ManagedMlxPhase {
    #[default]
    Stopped,
    Starting {
        kind: ManagedMlxKind,
        port: u16,
        model_label: String,
        stage: String,
    },
    Running {
        kind: ManagedMlxKind,
        port: u16,
        base_url: String,
        pid: u32,
        model_label: String,
        served_model_id: String,
        health: String,
        last_checked: String,
    },
    Failed(String),
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod mlx_arm64 {
    use super::*;
    use crate::runtime_packs::is_safe_rel_path;
    use cloak_core::state::constant_time_eq;
    use cloak_core::trust_bundle::sha256_file_hex;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;

    const HOMEBREW_CELLAR: &str = "/opt/homebrew/Cellar";

    #[derive(Debug, Deserialize)]
    struct MiniManifest {
        #[serde(default)]
        pins: Vec<MiniPin>,
    }

    #[derive(Debug, Deserialize)]
    struct MiniPin {
        part: String,
        path: String,
        sha256: String,
    }

    fn is_valid_sha256(raw: &str) -> bool {
        let t = raw.trim();
        t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn is_non_symlink_executable(path: &Path) -> Result<bool, bool> {
        // Ok(true) = valid regular executable (not world-writable); Ok(false) = absent/non-exec;
        // Err(true) = symlink skipped.
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Ok(false);
        };
        if meta.file_type().is_symlink() || reject_symlink_path(path).is_err() {
            return Err(true);
        }
        let mode = meta.permissions().mode();
        Ok(meta.file_type().is_file() && (mode & 0o111) != 0 && (mode & 0o002) == 0)
    }

    /// Resolves a Homebrew `/opt/homebrew/bin/<name>` shim strictly inside `/opt/homebrew/Cellar/`.
    fn resolve_homebrew_executable(path: &Path) -> Result<Option<(PathBuf, bool)>, bool> {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Ok(None);
        };
        if !meta.file_type().is_symlink() {
            return match is_non_symlink_executable(path) {
                Ok(true) => Ok(Some((path.to_path_buf(), false))),
                Ok(false) => Ok(None),
                Err(e) => Err(e),
            };
        }
        let Ok(cellar_root) = fs::canonicalize(HOMEBREW_CELLAR) else {
            return Err(true);
        };
        let Ok(resolved) = fs::canonicalize(path) else {
            return Err(true);
        };
        if !resolved.starts_with(&cellar_root) || resolved == cellar_root {
            return Err(true);
        }
        match is_non_symlink_executable(&resolved) {
            Ok(true) => Ok(Some((resolved, true))),
            Ok(false) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn verify_pin(path: &Path, expected_hex: &str, label: &str) -> Result<(), String> {
        reject_symlink_path(path).map_err(|_| format!("{label} must not traverse symlinks."))?;
        let meta =
            fs::symlink_metadata(path).map_err(|_| format!("{label} is missing or unreadable."))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(format!("{label} must be a regular non-symlink file."));
        }
        let actual =
            sha256_file_hex(path).map_err(|_| format!("Could not compute SHA-256 for {label}."))?;
        let exp = expected_hex.trim().to_ascii_lowercase();
        let act = actual.trim().to_ascii_lowercase();
        if !constant_time_eq(act.as_bytes(), exp.as_bytes()) {
            return Err(format!(
                "{label} SHA-256 mismatch against bundled manifest."
            ));
        }
        Ok(())
    }

    struct MlxPinCheck {
        verified: bool,
        error: Option<String>,
        expected_bin_sha256: Option<String>,
        expected_metallib: Option<(PathBuf, String)>,
    }

    fn verify_pinned_mlx_pair(
        bin_path: &Path,
        bp: &MiniPin,
        lib_pin: Option<&MiniPin>,
        pack_root: &Path,
    ) -> MlxPinCheck {
        let fail =
            |msg: String, bin_sha: Option<String>, lib: Option<(PathBuf, String)>| MlxPinCheck {
                verified: false,
                error: Some(msg),
                expected_bin_sha256: bin_sha,
                expected_metallib: lib,
            };
        if !is_valid_sha256(&bp.sha256) {
            return fail(
                "Bundled manifest mlx_serve_bin pin has an invalid SHA-256.".into(),
                None,
                None,
            );
        }
        let bin_sha = bp.sha256.trim().to_ascii_lowercase();
        if let Err(e) = verify_pin(bin_path, &bin_sha, "mlx-serve") {
            return fail(e, Some(bin_sha), None);
        }
        let Some(lp) = lib_pin else {
            return fail(
                "Bundled manifest is missing a valid mlx_serve_metallib pin.".into(),
                Some(bin_sha),
                None,
            );
        };
        if !is_valid_sha256(&lp.sha256) {
            return fail(
                "Bundled manifest mlx_serve_metallib pin has an invalid SHA-256.".into(),
                Some(bin_sha),
                None,
            );
        }
        let lib_sha = lp.sha256.trim().to_ascii_lowercase();
        let lib_path = pack_root.join(&lp.path);
        match verify_pin(&lib_path, &lib_sha, "mlx.metallib") {
            Ok(()) => MlxPinCheck {
                verified: true,
                error: None,
                expected_bin_sha256: Some(bin_sha),
                expected_metallib: Some((lib_path, lib_sha)),
            },
            Err(e) => fail(e, Some(bin_sha), Some((lib_path, lib_sha))),
        }
    }

    pub(super) fn detect_mlx_binaries_readonly(data_dir: &Path) -> MlxDetectionReport {
        let mp = locate_bundled_manifest(std::env::current_exe().ok().as_deref());
        detect_mlx_binaries_with_manifest(data_dir, mp.as_deref())
    }

    pub(super) fn detect_mlx_binaries_with_manifest(
        data_dir: &Path,
        manifest_path: Option<&Path>,
    ) -> MlxDetectionReport {
        let mut report = MlxDetectionReport::default();
        let mut seen_kinds = BTreeSet::new();
        let mut manifest_blocks_unpinned_pack = false;

        // 1. Check bundled manifest-pinned `mlx_serve_bin` + `mlx_serve_metallib`.
        if let Some(mp) = manifest_path {
            let bundle_dir = mp.parent();
            let parsed = if reject_symlink_path(mp).is_err() {
                Err("Bundled manifest.json is a symlink and was refused.".to_string())
            } else {
                match read_bounded_json::<MiniManifest>(mp, MAX_MANIFEST_BYTES) {
                    Ok(Some(doc)) => Ok(doc),
                    Ok(None) | Err(_) => Err(
                        "Bundled manifest.json could not be parsed; refusing unverified mlx-serve."
                            .to_string(),
                    ),
                }
            };
            match parsed {
                Err(err) => {
                    manifest_blocks_unpinned_pack = true;
                    seen_kinds.insert(ManagedMlxKind::MlxServe);
                    let fallback = data_dir.join("runtime-packs/mlx_serve/mlx-serve");
                    let found = bundle_dir
                        .map(|d| d.join("mlx_serve/mlx-serve"))
                        .filter(|p| p.exists())
                        .unwrap_or(fallback);
                    report.binaries.push(DetectedMlxBinary {
                        kind: ManagedMlxKind::MlxServe,
                        path: found,
                        source_label: "Cloak runtime pack".into(),
                        pin_verified: false,
                        pin_error: Some(err),
                        expected_bin_sha256: None,
                        expected_metallib: None,
                    });
                }
                Ok(doc) => {
                    let bin_pin = doc
                        .pins
                        .iter()
                        .find(|p| p.part == "mlx_serve_bin" && is_safe_rel_path(&p.path));
                    let lib_pin = doc
                        .pins
                        .iter()
                        .find(|p| p.part == "mlx_serve_metallib" && is_safe_rel_path(&p.path));
                    if let Some(bp) = bin_pin {
                        manifest_blocks_unpinned_pack = true;
                        let installed_root = data_dir.join("runtime-packs");
                        let roots: Vec<(PathBuf, &str)> = bundle_dir
                            .map(|d| (d.to_path_buf(), "Bundled Cloak runtime"))
                            .into_iter()
                            .chain(std::iter::once((installed_root, "Cloak runtime pack")))
                            .collect();
                        for (root, base_lbl) in roots {
                            let candidate = root.join(&bp.path);
                            match is_non_symlink_executable(&candidate) {
                                Ok(true) => {
                                    let chk =
                                        verify_pinned_mlx_pair(&candidate, bp, lib_pin, &root);
                                    seen_kinds.insert(ManagedMlxKind::MlxServe);
                                    report.binaries.push(DetectedMlxBinary {
                                        kind: ManagedMlxKind::MlxServe,
                                        path: candidate,
                                        source_label: if chk.verified {
                                            format!("{base_lbl} (SHA-256 verified)")
                                        } else {
                                            base_lbl.into()
                                        },
                                        pin_verified: chk.verified,
                                        pin_error: chk.error,
                                        expected_bin_sha256: chk.expected_bin_sha256,
                                        expected_metallib: chk.expected_metallib,
                                    });
                                    break;
                                }
                                Err(true) => {
                                    report
                                        .skipped_symlinks
                                        .push(candidate.display().to_string());
                                    seen_kinds.insert(ManagedMlxKind::MlxServe);
                                    report.binaries.push(DetectedMlxBinary {
                                        kind: ManagedMlxKind::MlxServe,
                                        path: candidate.clone(),
                                        source_label: base_lbl.into(),
                                        pin_verified: false,
                                        pin_error: Some(
                                            "Pinned mlx-serve binary is a symlink and was refused."
                                                .into(),
                                        ),
                                        expected_bin_sha256: None,
                                        expected_metallib: None,
                                    });
                                    break;
                                }
                                Ok(false) | Err(false) => {}
                            }
                        }
                    }
                }
            }
        }

        let home = user_home_dir();
        let mut candidates: Vec<(ManagedMlxKind, PathBuf, &'static str, bool)> = Vec::new();
        if !manifest_blocks_unpinned_pack {
            candidates.push((
                ManagedMlxKind::MlxServe,
                data_dir.join("runtime-packs/mlx_serve/mlx-serve"),
                "Cloak runtime pack (unpinned)",
                false,
            ));
            candidates.push((
                ManagedMlxKind::MlxServe,
                data_dir.join("runtimes/mlx-serve"),
                "Cloak runtimes dir",
                false,
            ));
        }
        candidates.extend([
            (
                ManagedMlxKind::MlxServe,
                PathBuf::from("/opt/homebrew/bin/mlx-serve"),
                "Homebrew",
                true,
            ),
            (
                ManagedMlxKind::MlxServe,
                PathBuf::from("/usr/local/bin/mlx-serve"),
                "System (/usr/local/bin)",
                false,
            ),
            (
                ManagedMlxKind::Omlx,
                data_dir.join("runtime-packs/omlx/omlx"),
                "Cloak runtime pack (unpinned)",
                false,
            ),
            (
                ManagedMlxKind::Omlx,
                data_dir.join("runtimes/omlx"),
                "Cloak runtimes dir",
                false,
            ),
            (
                ManagedMlxKind::Omlx,
                PathBuf::from("/opt/homebrew/bin/omlx"),
                "Homebrew",
                true,
            ),
            (
                ManagedMlxKind::Omlx,
                PathBuf::from("/usr/local/bin/omlx"),
                "System (/usr/local/bin)",
                false,
            ),
        ]);
        if let Some(h) = home.as_ref() {
            candidates.push((
                ManagedMlxKind::MlxServe,
                h.join(".local/bin/mlx-serve"),
                "~/.local/bin",
                false,
            ));
            candidates.push((
                ManagedMlxKind::MlxServe,
                h.join(".cargo/bin/mlx-serve"),
                "~/.cargo/bin",
                false,
            ));
            candidates.push((
                ManagedMlxKind::Omlx,
                h.join(".local/bin/omlx"),
                "~/.local/bin",
                false,
            ));
        }
        for (kind, path, src, allow_homebrew_cellar) in candidates {
            if seen_kinds.contains(&kind) {
                continue;
            }
            if allow_homebrew_cellar {
                match resolve_homebrew_executable(&path) {
                    Ok(Some((resolved, via_cellar))) => {
                        seen_kinds.insert(kind);
                        report.binaries.push(DetectedMlxBinary {
                            kind,
                            path: resolved,
                            source_label: if via_cellar {
                                "Homebrew (Cellar)".into()
                            } else {
                                src.into()
                            },
                            pin_verified: false,
                            pin_error: None,
                            expected_bin_sha256: None,
                            expected_metallib: None,
                        });
                    }
                    Err(true) => report.skipped_symlinks.push(path.display().to_string()),
                    Ok(None) | Err(false) => {}
                }
                continue;
            }
            match is_non_symlink_executable(&path) {
                Ok(true) => {
                    seen_kinds.insert(kind);
                    report.binaries.push(DetectedMlxBinary {
                        kind,
                        path,
                        source_label: src.into(),
                        pin_verified: false,
                        pin_error: None,
                        expected_bin_sha256: None,
                        expected_metallib: None,
                    });
                }
                Err(true) => report.skipped_symlinks.push(path.display().to_string()),
                Ok(false) | Err(false) => {}
            }
        }
        report
    }

    fn canonical_safe_seatbelt_path(path: &Path) -> Result<String, String> {
        let resolved = fs::canonicalize(path)
            .map_err(|e| format!("Could not resolve path {}: {e}", path.display()))?;
        let s = resolved
            .to_str()
            .ok_or_else(|| "Path contains invalid UTF-8.".to_string())?;
        let unsafe_char = s
            .bytes()
            .any(|b| b < 0x20 || matches!(b, b'"' | b'\\' | b'(' | b')'));
        if !s.starts_with('/') || s.starts_with('-') || unsafe_char {
            return Err(format!("Refusing unsafe path: {s}"));
        }
        Ok(s.to_owned())
    }

    fn build_seatbelt_policy(
        pack_dir: &str,
        model_dir: &str,
        tmp_dir: &str,
        home_dir: &str,
        data_dir: &str,
        port: u16,
    ) -> String {
        let mut blocked = vec![
            format!("{home_dir}/Library/Application Support/Regents Cloak"),
            format!("{home_dir}/.ssh"),
            format!("{home_dir}/Library/Keychains"),
            format!("{home_dir}/.aws"),
            format!("{home_dir}/.gnupg"),
            format!("{home_dir}/.kube"),
            format!("{home_dir}/.netrc"),
        ];
        if !blocked.iter().any(|b| b == data_dir) {
            blocked.push(data_dir.to_owned());
        }
        let mut p = format!(
            "(version 1)(allow default)(deny network*)\
             (allow network-bind (local tcp \"localhost:{port}\"))\
             (allow network-inbound (local tcp \"localhost:{port}\"))\
             (allow network-outbound (remote tcp \"localhost:{port}\"))\
             (deny file-write*)\
             (allow file-write* (literal \"/dev/null\") (subpath \"{tmp_dir}\"))"
        );
        for sensitive in blocked {
            p.push_str(&format!("(deny file-read* (subpath \"{sensitive}\"))"));
        }
        p.push_str(&format!(
            "(allow file-read* (subpath \"{pack_dir}\") (subpath \"{model_dir}\") \
             (subpath \"{tmp_dir}\"))"
        ));
        p
    }

    pub(super) fn spawn_managed_mlx(
        bin: &DetectedMlxBinary,
        model_path: &Path,
        data_dir: &Path,
    ) -> Result<(Child, u16, PathBuf), String> {
        if let Some(err) = &bin.pin_error {
            return Err(format!("Refusing to launch {}: {err}", bin.kind.label()));
        }
        let sandbox_exec = Path::new("/usr/bin/sandbox-exec");
        if reject_symlink_path(sandbox_exec).is_err() || !sandbox_exec.is_file() {
            return Err(
                "/usr/bin/sandbox-exec is required to launch managed runtimes with Seatbelt \
                 confinement."
                    .into(),
            );
        }
        match is_non_symlink_executable(&bin.path) {
            Ok(true) => {}
            _ => {
                return Err(format!(
                    "{} binary is missing, not executable, world-writable, or a symlink.",
                    bin.kind.label()
                ));
            }
        }
        // Re-verify pinned SHA-256 digests immediately before launch to close TOCTOU swaps.
        if let Some(ref exp_bin) = bin.expected_bin_sha256 {
            verify_pin(&bin.path, exp_bin, bin.kind.label())
                .map_err(|e| format!("Refusing to launch {}: {e}", bin.kind.label()))?;
        }
        if let Some((ref lib_path, ref exp_lib)) = bin.expected_metallib {
            verify_pin(lib_path, exp_lib, "mlx.metallib")
                .map_err(|e| format!("Refusing to launch {}: {e}", bin.kind.label()))?;
        }
        if bin.pin_verified
            && (bin.expected_bin_sha256.is_none() || bin.expected_metallib.is_none())
        {
            return Err(format!(
                "Refusing to launch {}: missing pinned digest metadata.",
                bin.kind.label()
            ));
        }
        reject_symlink_path(model_path)
            .map_err(|_| "Refusing symlink MLX model folder.".to_string())?;
        if !model_path.is_dir() {
            return Err("Select an existing local MLX model directory before starting.".into());
        }
        reject_symlink_path(data_dir)
            .map_err(|_| "Refusing symlink Cloak data directory.".to_string())?;
        let packs_root = data_dir.join("runtime-packs");
        reject_symlink_path(&packs_root)
            .map_err(|_| "Refusing symlink runtime-packs directory.".to_string())?;
        let pack_subdir = match bin.kind {
            ManagedMlxKind::MlxServe => "mlx_serve",
            ManagedMlxKind::Omlx => "omlx",
        };
        let run_root = packs_root.join(pack_subdir);
        reject_symlink_path(&run_root)
            .map_err(|_| format!("Refusing symlink runtime-packs/{pack_subdir} directory."))?;
        let tag = &uuid::Uuid::new_v4().to_string()[..8];
        let tmp_dir = run_root.join(format!(".run-{tag}"));
        make_owner_only_dir(&tmp_dir)
            .map_err(|e| format!("Could not create isolated runtime temp dir: {e}"))?;

        let cleanup_on_err = |msg: String, dir: &Path| -> String {
            let _ = fs::remove_dir_all(dir);
            msg
        };
        let port = match TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
        {
            Ok(p) if p > 0 => p,
            _ => {
                return Err(cleanup_on_err(
                    "Could not reserve an ephemeral 127.0.0.1 loopback port.".into(),
                    &tmp_dir,
                ));
            }
        };
        let bin_canon = match canonical_safe_seatbelt_path(&bin.path) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_on_err(e, &tmp_dir)),
        };
        let pack_parent = bin.path.parent().unwrap_or(data_dir);
        let pack_canon = match canonical_safe_seatbelt_path(pack_parent) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_on_err(e, &tmp_dir)),
        };
        let model_canon = match canonical_safe_seatbelt_path(model_path) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_on_err(e, &tmp_dir)),
        };
        let tmp_canon = match canonical_safe_seatbelt_path(&tmp_dir) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_on_err(e, &tmp_dir)),
        };
        let data_canon = match canonical_safe_seatbelt_path(data_dir) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_on_err(e, &tmp_dir)),
        };
        let Some(home_dir) = user_home_dir() else {
            return Err(cleanup_on_err(
                "Could not resolve user home directory for Seatbelt confinement.".into(),
                &tmp_dir,
            ));
        };
        let home_canon = match canonical_safe_seatbelt_path(&home_dir) {
            Ok(s) => s,
            Err(e) => return Err(cleanup_on_err(e, &tmp_dir)),
        };
        let ram_gib = detect_system_memory_gib().unwrap_or(16);
        let ceiling_gib = ((ram_gib as f64) * 0.75).round().clamp(4.0, 4096.0) as u32;
        let runtime_args: Vec<String> = match bin.kind {
            ManagedMlxKind::MlxServe => vec![
                "--serve".into(),
                "--model".into(),
                model_canon.clone(),
                "--host".into(),
                "127.0.0.1".into(),
                "--port".into(),
                port.to_string(),
                "--strict-model-ids".into(),
                "--gpu-ceiling-gib".into(),
                ceiling_gib.to_string(),
                "--max-resident-models".into(),
                "1".into(),
                "--log-file".into(),
                "off".into(),
                "--shutdown-persist-secs".into(),
                "0".into(),
            ],
            ManagedMlxKind::Omlx => vec![
                "serve".into(),
                "--model-dir".into(),
                model_canon.clone(),
                "--host".into(),
                "127.0.0.1".into(),
                "--port".into(),
                port.to_string(),
            ],
        };
        let policy = build_seatbelt_policy(
            &pack_canon,
            &model_canon,
            &tmp_canon,
            &home_canon,
            &data_canon,
            port,
        );
        let mut cmd = Command::new(sandbox_exec);
        cmd.arg("-p")
            .arg(policy)
            .arg(&bin_canon)
            .args(&runtime_args);
        cmd.env_clear()
            .env("HOME", &tmp_canon)
            .env("TMPDIR", &tmp_canon)
            .env("PATH", "/usr/bin:/bin")
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("NO_PROXY", "127.0.0.1,::1")
            .env("no_proxy", "127.0.0.1,::1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = spawn_managed_child(cmd).map_err(|e| {
            cleanup_on_err(
                format!("Failed to spawn {}: {e}", bin.kind.label()),
                &tmp_dir,
            )
        })?;
        Ok((child, port, tmp_dir))
    }

    pub(super) fn discover_served_model_id(
        port: u16,
        fallback: &str,
        cancel: &AtomicBool,
    ) -> String {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let deadline = Instant::now() + PROBE_IO_TIMEOUT;
        let Some(root) =
            fetch_loopback_json(addr, "/v1/models", MAX_HEALTH_BODY_BYTES, cancel, deadline)
        else {
            return fallback.to_string();
        };
        root.get("data")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter().find_map(|r| {
                    r.get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
            })
            .unwrap_or_else(|| fallback.to_string())
    }
}

// ============================================================================
// 6. Unsloth / MLX LoRA Studio — Toolchain Probe, Dataset Preview, Validation
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LoraRunnerKind {
    Sidecar,
    Unsloth,
    MlxLm,
}

impl LoraRunnerKind {
    fn label(self) -> &'static str {
        match self {
            Self::Sidecar => "cloak-lora-runner",
            Self::Unsloth => "Unsloth",
            Self::MlxLm => "mlx_lm.lora",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LoraToolchainReport {
    pub probed: bool,
    pub python_path: Option<PathBuf>,
    pub python_version: Option<String>,
    pub sidecar_path: Option<PathBuf>,
    pub has_unsloth: bool,
    pub has_trl: bool,
    pub has_datasets: bool,
    pub has_torch: bool,
    pub has_mlx_lm: bool,
    pub gpu_backend: String,
    pub ram_gib: u32,
    pub active_runner: Option<LoraRunnerKind>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoraDatasetPreview {
    pub selected_path: PathBuf,
    pub inspected_file: PathBuf,
    pub is_directory: bool,
    pub has_valid_split: bool,
    pub schema_label: &'static str,
    pub row_count: usize,
    pub row_count_capped: bool,
    pub invalid_lines: usize,
    pub file_bytes: u64,
    pub excerpt_lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LoraFormValues {
    pub rank: u32,
    pub alpha: u32,
    pub epochs: u32,
    pub learning_rate: f64,
    pub computed_iters: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedLoraForm {
    pub base_model: String,
    pub is_local_model: bool,
    pub dataset_path: PathBuf,
    pub output_dir_rel_or_abs: String,
    pub values: LoraFormValues,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LoraRunView {
    pub running: bool,
    pub job_id: Option<String>,
    pub runner_label: Option<&'static str>,
    pub output_dir: Option<String>,
    pub total_iters: u32,
    pub latest_metric: Option<LoraMetricsPoint>,
    pub log_tail: VecDeque<String>,
    pub status_line: Option<String>,
}

fn is_secret_filename(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l == ".env"
        || l.starts_with(".env.")
        || l == ".envrc"
        || l.ends_with(".pem")
        || l.ends_with(".key")
}

fn reject_secret_path(label: &str, path: &Path) -> Result<(), String> {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_secret_filename)
    {
        return Err(format!(
            "{label} cannot point to a secret file (.env, .envrc, .pem, .key)."
        ));
    }
    Ok(())
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = user_home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

fn looks_like_local_path(raw: &str) -> bool {
    let t = raw.trim();
    if t.starts_with('/') || t.starts_with("~/") || t.starts_with("\\\\") {
        return true;
    }
    let b = t.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

fn is_local_model_dir(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !looks_like_local_path(trimmed) {
        return false;
    }
    let path = expand_tilde(trimmed);
    reject_symlink_path(&path).is_ok()
        && fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

fn is_usable_python_exe(path: &Path) -> bool {
    let Ok(resolved) = fs::canonicalize(path) else {
        return false;
    };
    let Ok(meta) = fs::metadata(&resolved) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        meta.is_file() && mode & 0o111 != 0 && mode & 0o002 == 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn locate_python_interpreters(data_dir: &Path) -> Vec<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["python.exe", "python3.exe"]
    } else {
        &["python3", "python"]
    };
    let mut raw_candidates = Vec::new();
    let venv_bin = if cfg!(windows) { "Scripts" } else { "bin" };
    for n in names {
        raw_candidates.push(
            data_dir
                .join("runtime-packs/unsloth")
                .join(venv_bin)
                .join(n),
        );
        raw_candidates.push(data_dir.join("runtime-packs/mlx").join(venv_bin).join(n));
        raw_candidates.push(data_dir.join("venv").join(venv_bin).join(n));
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var).take(48) {
            for n in names {
                raw_candidates.push(dir.join(n));
            }
        }
    }
    // Deduplicate by raw path (not `canonicalize`) so distinct venv symlinks keep their
    // own `pyvenv.cfg` site-packages.
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for p in raw_candidates {
        if !seen.insert(p.clone()) {
            continue;
        }
        #[cfg(target_os = "macos")]
        if p == Path::new("/usr/bin/python3")
            && !Path::new("/Library/Developer/CommandLineTools").exists()
            && !Path::new("/Applications/Xcode.app").exists()
        {
            continue;
        }
        if is_usable_python_exe(&p) {
            out.push(p);
            if out.len() >= MAX_PYTHON_PROBE_CANDIDATES {
                break;
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
struct PythonProbeResult {
    path: PathBuf,
    version: Option<String>,
    has_unsloth: bool,
    has_trl: bool,
    has_datasets: bool,
    has_torch: bool,
    has_mlx_lm: bool,
}

impl PythonProbeResult {
    fn unsloth_ready(&self) -> bool {
        self.has_unsloth && self.has_trl && self.has_datasets && self.has_torch
    }

    fn rank(&self) -> u8 {
        if self.unsloth_ready() {
            4
        } else if is_apple_silicon_host() && self.has_mlx_lm {
            3
        } else if self.has_unsloth {
            2
        } else {
            1
        }
    }
}

fn probe_single_python(
    py: &Path,
    cancel: &AtomicBool,
    overall_deadline: Instant,
) -> Option<PythonProbeResult> {
    if cancel.load(Ordering::Acquire) || Instant::now() >= overall_deadline {
        return None;
    }
    let script = "import importlib.util as u,json,sys;\
                  sys.path=[p for p in sys.path if p not in ('','.')];\
                  f=lambda m:u.find_spec(m) is not None;\
                  print(json.dumps({'v':sys.version.split()[0],'u':f('unsloth'),\
                  't':f('trl'),'d':f('datasets'),'tc':f('torch'),'m':f('mlx_lm')}))";
    let mut cmd = Command::new(py);
    cmd.arg("-c")
        .arg(script)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONSAFEPATH", "1")
        .env("HF_HUB_OFFLINE", "1")
        .env("TRANSFORMERS_OFFLINE", "1")
        .env("HF_DATASETS_OFFLINE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = spawn_managed_child(cmd).ok()?;
    let _job = ProcessJobObject::attach_pid(child.id()).ok();
    let stdout = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
    let reader = stdout.map(|out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(MAX_PROBE_STDOUT_BYTES).read_to_end(&mut buf);
            let _ = tx.send(buf);
        })
    });
    let deadline = overall_deadline.min(Instant::now() + TOOLCHAIN_PROBE_TIMEOUT);
    let mut exited_ok = false;
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        if let Ok(Some(st)) = child.try_wait() {
            exited_ok = st.success();
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    if let Some(h) = reader {
        let _ = h.join();
    }
    if !exited_ok {
        return None;
    }
    let bytes = rx.try_recv().ok()?;
    let v = serde_json::from_slice::<Value>(&bytes).ok()?;
    Some(PythonProbeResult {
        path: py.to_path_buf(),
        version: v.get("v").and_then(Value::as_str).map(str::to_string),
        has_unsloth: v.get("u").and_then(Value::as_bool) == Some(true),
        has_trl: v.get("t").and_then(Value::as_bool) == Some(true),
        has_datasets: v.get("d").and_then(Value::as_bool) == Some(true),
        has_torch: v.get("tc").and_then(Value::as_bool) == Some(true),
        has_mlx_lm: v.get("m").and_then(Value::as_bool) == Some(true),
    })
}

fn verify_lora_sidecar(bin: &Path) -> Result<(), String> {
    reject_symlink_path(bin)
        .map_err(|_| "Refusing symlink cloak-lora-runner sidecar.".to_string())?;
    reject_windows_reparse_points(bin, "Refusing reparse point cloak-lora-runner sidecar.")?;
    if let Some(mp) = locate_bundled_manifest(std::env::current_exe().ok().as_deref()) {
        verify_sidecar_against_manifest(bin, &mp)
            .map_err(|e| format!("cloak-lora-runner integrity check failed: {e}"))?;
        verify_sidecar_before_spawn(bin)
            .map_err(|e| format!("cloak-lora-runner signature check failed: {e}"))?;
        return Ok(());
    }
    #[cfg(not(debug_assertions))]
    {
        return Err(
            "Bundled manifest.json is missing; refusing unverified cloak-lora-runner.".into(),
        );
    }
    #[cfg(debug_assertions)]
    Ok(())
}

fn probe_lora_toolchain_blocking(data_dir: &Path, cancel: &AtomicBool) -> LoraToolchainReport {
    let ram_gib = detect_system_memory_gib()
        .unwrap_or(16)
        .min(u32::MAX as u64) as u32;
    let backend = detect_gpu_backend();
    let gpu_label = backend.label().to_owned();
    let mut rep = LoraToolchainReport {
        probed: true,
        gpu_backend: gpu_label.clone(),
        ram_gib,
        ..LoraToolchainReport::default()
    };
    let sidecar_name = if cfg!(windows) {
        "cloak-lora-runner.exe"
    } else {
        "cloak-lora-runner"
    };
    rep.sidecar_path = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            resolve_sidecar_path(
                Some(&exe),
                None,
                None,
                None,
                &[sidecar_name],
                &[".", "../Helpers", "binaries", "../lib/regents-cloak"],
                &[],
                false,
                !cfg!(debug_assertions),
            )
        })
        .filter(|bin| verify_lora_sidecar(bin).is_ok());
    if cancel.load(Ordering::Acquire) {
        return rep;
    }
    let overall_deadline = Instant::now() + TOOLCHAIN_PROBE_TOTAL_BUDGET;
    let mut best: Option<PythonProbeResult> = None;
    for py in locate_python_interpreters(data_dir) {
        if cancel.load(Ordering::Acquire) || Instant::now() >= overall_deadline {
            break;
        }
        if let Some(res) = probe_single_python(&py, cancel, overall_deadline) {
            let is_better = best.as_ref().is_none_or(|b| res.rank() > b.rank());
            if is_better {
                let done = res.unsloth_ready();
                best = Some(res);
                if done {
                    break;
                }
            }
        }
    }
    if let Some(b) = best {
        rep.python_path = Some(b.path);
        rep.python_version = b.version;
        rep.has_unsloth = b.has_unsloth;
        rep.has_trl = b.has_trl;
        rep.has_datasets = b.has_datasets;
        rep.has_torch = b.has_torch;
        rep.has_mlx_lm = b.has_mlx_lm;
    }
    let unsloth_ready = rep.has_unsloth && rep.has_trl && rep.has_datasets && rep.has_torch;
    rep.active_runner = if rep.sidecar_path.is_some() {
        Some(LoraRunnerKind::Sidecar)
    } else if unsloth_ready {
        Some(LoraRunnerKind::Unsloth)
    } else if is_apple_silicon_host() && rep.has_mlx_lm {
        Some(LoraRunnerKind::MlxLm)
    } else {
        None
    };
    rep.summary = match rep.active_runner {
        Some(r) => format!(
            "Ready via {} · Python {} · {gpu_label} · {ram_gib} GB RAM",
            r.label(),
            rep.python_version.as_deref().unwrap_or("sidecar")
        ),
        None if rep.has_unsloth => "Unsloth detected, but torch/trl/datasets are incomplete. \
             Install full Unsloth toolchain to run local fine-tuning."
            .into(),
        None if rep.python_path.is_some() => {
            if is_apple_silicon_host() {
                "Install Unsloth toolchain to run local fine-tuning \
                 (or install `mlx-lm` in Python for Apple Silicon MLX LoRA)."
                    .into()
            } else {
                "Install Unsloth toolchain to run local fine-tuning \
                 (`unsloth`, `torch`, `trl`, `datasets`)."
                    .into()
            }
        }
        None => {
            "Install Unsloth toolchain to run local fine-tuning (no Python 3 runtime found).".into()
        }
    };
    rep
}

fn classify_jsonl_record(val: &Value) -> &'static str {
    if val.get("messages").is_some_and(Value::is_array) {
        "ChatML JSONL"
    } else if val.get("conversations").is_some_and(Value::is_array) {
        "ShareGPT JSONL"
    } else if val.get("prompt").is_some()
        && val.get("chosen").is_some()
        && val.get("rejected").is_some()
    {
        "DPO JSONL"
    } else if val.get("prompt").is_some() && val.get("reference_answer").is_some() {
        "GRPO JSONL"
    } else if (val.get("prompt").is_some() || val.get("instruction").is_some())
        && (val.get("completion").is_some() || val.get("output").is_some())
    {
        "Prompt/Completion JSONL"
    } else {
        "Custom JSONL"
    }
}

fn resolve_safe_dataset_file(raw_path: &Path) -> Result<(PathBuf, bool, bool), String> {
    reject_secret_path("Dataset path", raw_path)?;
    reject_symlink_path(raw_path).map_err(|_| "Refused symlink dataset path.".to_string())?;
    reject_windows_reparse_points(raw_path, "Refused reparse point dataset path.")?;
    let meta = fs::symlink_metadata(raw_path)
        .map_err(|_| "Dataset path does not exist or cannot be inspected.".to_string())?;
    if meta.is_dir() {
        let train = raw_path.join("train.jsonl");
        let valid = raw_path.join("valid.jsonl");
        reject_symlink_path(&train).map_err(|_| "Refused symlink train.jsonl.".to_string())?;
        reject_windows_reparse_points(&train, "Refused reparse point train.jsonl.")?;
        if fs::symlink_metadata(&valid).is_ok_and(|m| m.file_type().is_symlink())
            || reject_symlink_path(&valid).is_err()
        {
            return Err("Refusing symlink `valid.jsonl` inside dataset folder.".into());
        }
        reject_windows_reparse_points(&valid, "Refused reparse point valid.jsonl.")?;
        let has_v = fs::symlink_metadata(&valid).is_ok_and(|m| m.file_type().is_file());
        Ok((train, true, has_v))
    } else {
        let has_v = raw_path
            .parent()
            .map(|p| p.join("valid.jsonl"))
            .is_some_and(|v| {
                reject_symlink_path(&v).is_ok()
                    && reject_windows_reparse_points(&v, "").is_ok()
                    && fs::symlink_metadata(&v).is_ok_and(|m| m.file_type().is_file())
            });
        Ok((raw_path.to_path_buf(), false, has_v))
    }
}

fn inspect_lora_dataset_blocking(raw_path: &Path) -> Result<LoraDatasetPreview, String> {
    let (inspected_file, is_directory, has_valid_split) = resolve_safe_dataset_file(raw_path)?;
    let Some((file, fmeta)) = open_regular_file_no_follow(&inspected_file, "dataset JSONL")
        .map_err(|e| format!("Could not open dataset: {e}"))?
    else {
        return Err(if is_directory {
            "Dataset folder must contain a non-symlink `train.jsonl` file.".into()
        } else {
            "Selected dataset file was not found.".into()
        });
    };
    let file_bytes = fmeta.len();
    let hit_byte_cap = file_bytes > MAX_DATASET_INSPECT_BYTES;
    let mut reader = BufReader::new(file.take(MAX_DATASET_INSPECT_BYTES));
    let mut row_count = 0usize;
    let mut invalid_lines = 0usize;
    let mut row_count_capped = hit_byte_cap;
    let mut schema_label = "Empty JSONL";
    let mut excerpt_lines = Vec::new();
    let mut bytes_read = 0u64;
    let mut raw_line = Vec::new();
    loop {
        raw_line.clear();
        let n = match reader.read_until(b'\n', &mut raw_line) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => {
                invalid_lines += 1;
                break;
            }
        };
        bytes_read = bytes_read.saturating_add(n as u64);
        // Ignore the final truncated partial record when reading stops at the byte cap.
        if hit_byte_cap
            && bytes_read >= MAX_DATASET_INSPECT_BYTES
            && raw_line.last() != Some(&b'\n')
        {
            row_count_capped = true;
            break;
        }
        let Ok(line) = std::str::from_utf8(&raw_line) else {
            invalid_lines += 1;
            continue;
        };
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if row_count + invalid_lines >= MAX_DATASET_SCAN_LINES {
            row_count_capped = true;
            break;
        }
        match serde_json::from_str::<Value>(t) {
            Ok(v) if v.is_object() => {
                if row_count == 0 {
                    schema_label = classify_jsonl_record(&v);
                }
                if excerpt_lines.len() < MAX_DATASET_PREVIEW_LINES {
                    excerpt_lines.push(end_truncate(t, 200));
                }
                row_count += 1;
            }
            _ => invalid_lines += 1,
        }
    }
    Ok(LoraDatasetPreview {
        selected_path: raw_path.to_path_buf(),
        inspected_file,
        is_directory,
        has_valid_split,
        schema_label,
        row_count,
        row_count_capped,
        invalid_lines,
        file_bytes,
        excerpt_lines,
    })
}

fn peek_dataset_schema_blocking(raw_path: &Path) -> Result<&'static str, String> {
    let (inspected_file, is_directory, _) = resolve_safe_dataset_file(raw_path)?;
    let Some((file, _)) = open_regular_file_no_follow(&inspected_file, "dataset JSONL")
        .map_err(|e| format!("Could not open dataset: {e}"))?
    else {
        return Err(if is_directory {
            "Dataset folder must contain a non-symlink `train.jsonl` file.".into()
        } else {
            "Selected dataset file was not found.".into()
        });
    };
    let mut reader = BufReader::new(file.take(MAX_DATASET_PEEK_BYTES));
    let mut raw_line = Vec::new();
    for _ in 0..1000 {
        raw_line.clear();
        match reader.read_until(b'\n', &mut raw_line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Ok(line) = std::str::from_utf8(&raw_line)
                    && let Ok(v) = serde_json::from_str::<Value>(line.trim())
                    && v.is_object()
                {
                    return Ok(classify_jsonl_record(&v));
                }
            }
        }
    }
    Ok("Empty JSONL")
}

fn schema_incompatibility_reason(runner: LoraRunnerKind, schema: &str) -> Option<&'static str> {
    match runner {
        LoraRunnerKind::MlxLm
            if matches!(schema, "ShareGPT JSONL" | "DPO JSONL" | "GRPO JSONL") =>
        {
            Some(
                "mlx_lm.lora SFT expects ChatML JSONL (`messages`) or prompt/completion rows. \
                 Re-export as ChatML JSONL in Local → Recipes, or install Unsloth.",
            )
        }
        LoraRunnerKind::Unsloth if matches!(schema, "DPO JSONL" | "GRPO JSONL") => Some(
            "Cloak's Unsloth runner uses SFTTrainer (ChatML, ShareGPT, or prompt/completion). \
             DPO and GRPO require a preference or RL trainer.",
        ),
        _ => None,
    }
}

fn validate_path_token(label: &str, raw: &str) -> Result<String, String> {
    let t = raw.trim();
    let p = Path::new(t);
    if t.is_empty() {
        return Err(format!("{label} is required."));
    }
    if t.starts_with('-') || t.contains(['\0', '\n', '\r']) {
        return Err(format!(
            "{label} cannot start with '-' or contain control chars."
        ));
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("{label} cannot contain '..' traversal segments."));
    }
    reject_secret_path(label, p)?;
    Ok(t.to_string())
}

fn parse_lora_form_values(
    rank_s: &str,
    alpha_s: &str,
    epochs_s: &str,
    lr_s: &str,
    dataset_rows: Option<usize>,
    errors: &mut Vec<String>,
) -> LoraFormValues {
    let rank = match rank_s.trim().parse::<u32>() {
        Ok(r) if (4..=128).contains(&r) => r,
        _ => {
            errors.push("Rank (r) must be an integer between 4 and 128.".into());
            16
        }
    };
    let alpha = match alpha_s.trim().parse::<u32>() {
        Ok(a) if (1..=512).contains(&a) => a,
        _ => {
            errors.push("Alpha must be an integer between 1 and 512.".into());
            32
        }
    };
    let epochs = match epochs_s.trim().parse::<u32>() {
        Ok(e) if (1..=20).contains(&e) => e,
        _ => {
            errors.push("Epochs must be an integer between 1 and 20.".into());
            3
        }
    };
    let lr = match lr_s.trim().parse::<f64>() {
        Ok(v) if v.is_finite() && (1e-6..=1e-2).contains(&v) => v,
        _ => {
            errors.push("Learning rate must be a finite value between 1e-6 and 1e-2.".into());
            2e-4
        }
    };
    let computed_iters = dataset_rows
        .filter(|&n| n > 0)
        .map(|n| n.saturating_mul(epochs as usize).clamp(20, 10_000) as u32)
        .unwrap_or_else(|| epochs.saturating_mul(100).clamp(20, 10_000));
    LoraFormValues {
        rank,
        alpha,
        epochs,
        learning_rate: lr,
        computed_iters,
    }
}

struct LoraFormInputs<'a> {
    base_raw: &'a str,
    dataset_raw: &'a str,
    out_raw: &'a str,
    rank_s: &'a str,
    alpha_s: &'a str,
    epochs_s: &'a str,
    lr_s: &'a str,
    dataset_rows: Option<usize>,
}

fn validate_lora_form(
    input: &LoraFormInputs<'_>,
) -> (LoraFormValues, Result<ValidatedLoraForm, Vec<String>>) {
    let mut errors = Vec::new();
    let values = parse_lora_form_values(
        input.rank_s,
        input.alpha_s,
        input.epochs_s,
        input.lr_s,
        input.dataset_rows,
        &mut errors,
    );
    let base = match validate_path_token("Base model", input.base_raw) {
        Ok(s) => s,
        Err(e) => {
            errors.push(e);
            String::new()
        }
    };
    let dataset = match validate_path_token("Dataset path", input.dataset_raw) {
        Ok(s) => expand_tilde(&s),
        Err(e) => {
            errors.push(e);
            PathBuf::new()
        }
    };
    let out_dir = match validate_path_token("Output directory", input.out_raw) {
        Ok(s) => s,
        Err(e) => {
            errors.push(e);
            String::new()
        }
    };
    if !errors.is_empty() {
        return (values, Err(errors));
    }
    let is_local = looks_like_local_path(&base);
    let resolved_base = if is_local {
        expand_tilde(&base).to_string_lossy().into_owned()
    } else {
        base
    };
    (
        values,
        Ok(ValidatedLoraForm {
            base_model: resolved_base,
            is_local_model: is_local,
            dataset_path: dataset,
            output_dir_rel_or_abs: out_dir,
            values,
        }),
    )
}

fn load_lora_jobs_readonly(data_dir: &Path) -> Result<Vec<LoraTrainingJob>, String> {
    let path = data_dir.join("lora-jobs.json");
    reject_symlink_path(&path).map_err(|_| "Refused symlink lora-jobs.json.".to_string())?;
    reject_windows_reparse_points(&path, "Refused reparse point lora-jobs.json.")?;
    let loaded = read_bounded_json::<Vec<LoraTrainingJob>>(&path, MAX_LORA_JOBS_BYTES)
        .map_err(|e| format!("Could not read lora-jobs.json (kept intact): {e}"))?;
    Ok(loaded.unwrap_or_default())
}

fn canonical_data_root(data_dir: &Path) -> PathBuf {
    fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf())
}

fn stage_jsonl_split_for_mlx(
    source_file: &Path,
    adapter_out_dir: &Path,
) -> Result<PathBuf, String> {
    let Some(bytes) =
        read_bounded_regular_file_if_present(source_file, MAX_DATASET_INSPECT_BYTES, "dataset")
            .map_err(|e| format!("Could not read dataset JSONL: {e}"))?
    else {
        return Err("Dataset JSONL file was not found.".into());
    };
    let text =
        String::from_utf8(bytes).map_err(|_| "Dataset JSONL must be valid UTF-8.".to_string())?;
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Err("Dataset JSONL contains no rows.".into());
    }
    let staged = adapter_out_dir.join("dataset");
    reject_symlink_path(&staged).map_err(|_| "Refused symlink dataset staging dir.".to_string())?;
    reject_windows_reparse_points(&staged, "Refused reparse point dataset staging dir.")?;
    make_owner_only_dir(&staged)
        .map_err(|e| format!("Could not create dataset staging dir: {e}"))?;
    let train_out = staged.join("train.jsonl");
    let valid_out = staged.join("valid.jsonl");
    reject_symlink_path(&train_out)
        .map_err(|_| "Refused symlink staged train.jsonl.".to_string())?;
    reject_symlink_path(&valid_out)
        .map_err(|_| "Refused symlink staged valid.jsonl.".to_string())?;
    reject_windows_reparse_points(&train_out, "Refused reparse point staged train.jsonl.")?;
    reject_windows_reparse_points(&valid_out, "Refused reparse point staged valid.jsonl.")?;
    let (train_rows, valid_rows) = if lines.len() >= 2 {
        let val_n = (lines.len() / 10).max(1);
        (&lines[..lines.len() - val_n], &lines[lines.len() - val_n..])
    } else {
        (&lines[..], &lines[..])
    };
    let join_nl = |s: &[&str]| format!("{}\n", s.join("\n"));
    write_owner_only_atomically(&train_out, join_nl(train_rows).as_bytes())
        .map_err(|e| format!("Could not stage train.jsonl: {e}"))?;
    write_owner_only_atomically(&valid_out, join_nl(valid_rows).as_bytes())
        .map_err(|e| format!("Could not stage valid.jsonl: {e}"))?;
    Ok(staged)
}

fn prepare_lora_dataset_dir_for_mlx(
    dataset_path: &Path,
    adapter_out_dir: &Path,
) -> Result<PathBuf, String> {
    let (train_file, is_dir, has_valid) = resolve_safe_dataset_file(dataset_path)?;
    if is_dir {
        if !fs::symlink_metadata(&train_file).is_ok_and(|m| m.file_type().is_file()) {
            return Err("Dataset folder must contain a non-symlink `train.jsonl`.".into());
        }
        if has_valid {
            return Ok(dataset_path.to_path_buf());
        }
        // `mlx_lm.lora` requires `valid.jsonl`; stage a split without mutating the source folder.
        return stage_jsonl_split_for_mlx(&train_file, adapter_out_dir);
    }
    stage_jsonl_split_for_mlx(&train_file, adapter_out_dir)
}

fn save_lora_job_config(
    data_dir: &Path,
    form: &ValidatedLoraForm,
    schema_label: &str,
    runner_label: &str,
    stage_mlx_dataset: bool,
) -> Result<(LoraTrainingJob, PathBuf, PathBuf), String> {
    reject_symlink_path(data_dir).map_err(|_| "Refused symlink data directory.".to_string())?;
    reject_windows_reparse_points(data_dir, "Refused reparse point data directory.")?;
    reject_secret_path("Dataset path", &form.dataset_path)?;
    if fs::symlink_metadata(&form.dataset_path).is_ok_and(|m| m.file_type().is_symlink())
        || reject_symlink_path(&form.dataset_path).is_err()
    {
        return Err("Refused symlink dataset path.".to_string());
    }
    reject_windows_reparse_points(&form.dataset_path, "Refused reparse point dataset path.")?;
    if fs::symlink_metadata(&form.dataset_path).is_ok_and(|m| m.file_type().is_dir()) {
        let train = form.dataset_path.join("train.jsonl");
        let valid = form.dataset_path.join("valid.jsonl");
        reject_symlink_path(&train).map_err(|_| "Refused symlink train.jsonl.".to_string())?;
        reject_windows_reparse_points(&train, "Refused reparse point train.jsonl.")?;
        reject_symlink_path(&valid).map_err(|_| "Refused symlink valid.jsonl.".to_string())?;
        reject_windows_reparse_points(&valid, "Refused reparse point valid.jsonl.")?;
    }
    make_owner_only_dir(data_dir).map_err(|e| format!("Could not prepare data directory: {e}"))?;
    let canon_root = canonical_data_root(data_dir);
    let jobs_path = canon_root.join("lora-jobs.json");
    reject_symlink_path(&jobs_path).map_err(|_| "Refused symlink lora-jobs.json.".to_string())?;
    reject_windows_reparse_points(&jobs_path, "Refused reparse point lora-jobs.json.")?;
    let dataset_dir_str = if form.dataset_path.is_dir() {
        form.dataset_path.to_string_lossy().into_owned()
    } else {
        form.dataset_path
            .parent()
            .unwrap_or(&form.dataset_path)
            .to_string_lossy()
            .into_owned()
    };
    let spec = LoraTrainingJobSpec {
        model_repo_or_path: form.base_model.clone(),
        dataset_dir: dataset_dir_str,
        adapter_out_dir: form.output_dir_rel_or_abs.clone(),
        iters: form.values.computed_iters,
        lora_rank: form.values.rank,
        batch_size: 1,
        learning_rate: form.values.learning_rate,
        max_seq_length: 2048,
        resume_adapter_file: None,
        early_stop_patience: 3,
    };
    with_io_lock(&jobs_path, || {
        reject_symlink_path(&jobs_path)
            .map_err(|_| "Refused symlink lora-jobs.json.".to_string())?;
        let store = LoraJobStore::new(&canon_root);
        let mut job = store.propose_job(spec)?;
        let out_dir = PathBuf::from(&job.spec.adapter_out_dir);
        let cfg_path = lora_job_config_path(&job.spec);
        reject_symlink_path(&cfg_path)
            .map_err(|_| "Refused symlink lora_config.yaml.".to_string())?;
        let cfg_yaml = if form.values.alpha == form.values.rank.saturating_mul(2) {
            render_mlx_lora_config_yaml(form.values.rank, None)
        } else {
            format!(
                "lora_parameters:\n  rank: {}\n  scale: {}.0\n  dropout: 0.0\n",
                form.values.rank, form.values.alpha
            )
        };
        write_owner_only_atomically(&cfg_path, cfg_yaml.as_bytes())
            .map_err(|e| format!("Could not write lora_config.yaml: {e}"))?;
        if stage_mlx_dataset {
            let staged = prepare_lora_dataset_dir_for_mlx(&form.dataset_path, &out_dir)?;
            let staged_str = staged.to_string_lossy().into_owned();
            if staged_str != job.spec.dataset_dir {
                job.spec.dataset_dir = staged_str;
                job.argv = build_mlx_lora_argv(&job.spec);
                let mut all = store.load()?;
                if let Some(entry) = all.iter_mut().find(|j| j.job_id == job.job_id) {
                    *entry = job.clone();
                }
                store.save(&all)?;
            }
        }
        let recipe_path = out_dir.join("unsloth_recipe.json");
        reject_symlink_path(&recipe_path)
            .map_err(|_| "Refused symlink unsloth_recipe.json.".to_string())?;
        let recipe = json!({
            "schemaVersion": 1,
            "jobId": job.job_id,
            "createdAt": job.created_at,
            "runner": runner_label,
            "baseModel": form.base_model,
            "datasetPath": form.dataset_path.to_string_lossy(),
            "datasetDir": job.spec.dataset_dir,
            "datasetSchema": schema_label,
            "adapterOutDir": job.spec.adapter_out_dir,
            "loraRank": form.values.rank,
            "loraAlpha": form.values.alpha,
            "epochs": form.values.epochs,
            "iters": form.values.computed_iters,
            "learningRate": form.values.learning_rate,
            "batchSize": job.spec.batch_size,
            "maxSeqLength": job.spec.max_seq_length,
            "mlxConfigYaml": cfg_path.to_string_lossy(),
            "mlxArgv": job.argv,
        });
        let recipe_bytes = serde_json::to_vec_pretty(&recipe).map_err(|e| e.to_string())?;
        write_owner_only_atomically(&recipe_path, &recipe_bytes)
            .map_err(|e| format!("Could not write unsloth_recipe.json: {e}"))?;
        if runner_label == LoraRunnerKind::Unsloth.label() {
            let script_path = out_dir.join("train_unsloth.py");
            reject_symlink_path(&script_path)
                .map_err(|_| "Refused symlink train_unsloth.py.".to_string())?;
            write_owner_only_atomically(&script_path, UNSLOTH_RUNNER_SCRIPT.as_bytes())
                .map_err(|e| format!("Could not write train_unsloth.py: {e}"))?;
        }
        Ok((job, recipe_path, out_dir))
    })
}

fn update_lora_job_status(
    data_dir: &Path,
    job_id: &str,
    status: &str,
    latest_metric: Option<&LoraMetricsPoint>,
    only_if_running: bool,
) {
    if reject_symlink_path(data_dir).is_err() {
        return;
    }
    let canon = canonical_data_root(data_dir);
    let jobs_path = canon.join("lora-jobs.json");
    if reject_symlink_path(&jobs_path).is_err()
        || reject_windows_reparse_points(&jobs_path, "").is_err()
    {
        return;
    }
    let _ = with_io_lock(&jobs_path, || {
        let store = LoraJobStore::new(&canon);
        let mut jobs = store.load()?;
        let Some(entry) = jobs.iter_mut().find(|j| j.job_id == job_id) else {
            return Ok(());
        };
        if only_if_running && entry.status != "running" {
            return Ok(());
        }
        entry.status = status.to_string();
        entry.updated_at = chrono::Utc::now().to_rfc3339();
        if let Some(pt) = latest_metric {
            entry.metrics.push(pt.clone());
            if entry.metrics.len() > 200 {
                let drain = entry.metrics.len() - 200;
                entry.metrics.drain(..drain);
            }
        }
        store.save(&jobs)
    });
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn format_reproducible_lora_cli(
    data_dir: &Path,
    form: &ValidatedLoraForm,
    runner: Option<LoraRunnerKind>,
    schema: Option<&str>,
) -> String {
    let raw_out = Path::new(&form.output_dir_rel_or_abs);
    let out_dir = if raw_out.is_relative() {
        data_dir.join(raw_out)
    } else {
        raw_out.to_path_buf()
    };
    let out_str = out_dir.to_string_lossy().into_owned();
    let recipe_str = out_dir
        .join("unsloth_recipe.json")
        .to_string_lossy()
        .into_owned();
    match runner {
        Some(LoraRunnerKind::Sidecar) => {
            format!("cloak-lora-runner --config {}", shell_quote(&recipe_str))
        }
        Some(LoraRunnerKind::Unsloth) => {
            if matches!(schema, Some("DPO JSONL" | "GRPO JSONL")) {
                return format!(
                    "# {} requires TRL DPOTrainer/GRPOTrainer (saved recipe: {}).",
                    schema.unwrap_or("Dataset"),
                    shell_quote(&recipe_str)
                );
            }
            let script_str = out_dir
                .join("train_unsloth.py")
                .to_string_lossy()
                .into_owned();
            format!(
                "python3 -u {} --config {}",
                shell_quote(&script_str),
                shell_quote(&recipe_str)
            )
        }
        Some(LoraRunnerKind::MlxLm) | None => {
            if matches!(schema, Some("ShareGPT JSONL" | "DPO JSONL" | "GRPO JSONL")) {
                return format!(
                    "# {} is not trained directly by mlx_lm.lora SFT; use Unsloth/TRL with {}.",
                    schema.unwrap_or("Dataset"),
                    shell_quote(&recipe_str)
                );
            }
            let data_arg = if form
                .dataset_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
            {
                out_dir.join("dataset").to_string_lossy().into_owned()
            } else {
                form.dataset_path.to_string_lossy().into_owned()
            };
            let spec = LoraTrainingJobSpec {
                model_repo_or_path: form.base_model.clone(),
                dataset_dir: data_arg,
                adapter_out_dir: out_str,
                iters: form.values.computed_iters,
                lora_rank: form.values.rank,
                batch_size: 1,
                learning_rate: form.values.learning_rate,
                max_seq_length: 2048,
                resume_adapter_file: None,
                early_stop_patience: 3,
            };
            let args: Vec<String> = build_mlx_lora_argv(&spec)
                .into_iter()
                .map(|a| shell_quote(&a))
                .collect();
            format!("python3 {}", args.join(" "))
        }
    }
}

const UNSLOTH_RUNNER_SCRIPT: &str = r#"import argparse, inspect, json, pathlib, sys
def _to_messages(row):
    if "messages" in row and isinstance(row["messages"], list):
        return row
    if "conversations" in row and isinstance(row["conversations"], list):
        role_map = {"human": "user", "gpt": "assistant", "system": "system"}
        return {"messages": [
            {"role": role_map.get(m.get("from", "user"), m.get("from", "user")),
             "content": str(m.get("value", ""))}
            for m in row["conversations"] if isinstance(m, dict)
        ]}
    prompt = row.get("prompt") if "prompt" in row else row.get("instruction")
    answer = row.get("completion") if "completion" in row else row.get("output")
    if prompt is not None and answer is not None:
        return {"messages": [
            {"role": "user", "content": str(prompt)},
            {"role": "assistant", "content": str(answer)},
        ]}
    return row
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--config", required=True)
    args = ap.parse_args()
    cfg = json.loads(pathlib.Path(args.config).read_text(encoding="utf-8"))
    from unsloth import FastLanguageModel
    from datasets import load_dataset
    from transformers import TrainerCallback
    from trl import SFTConfig, SFTTrainer
    dp = pathlib.Path(cfg["datasetPath"])
    data_file = str(dp / "train.jsonl") if dp.is_dir() else str(dp)
    ds = load_dataset("json", data_files=data_file, split="train")
    cols = set(ds.column_names)
    if {"chosen", "rejected"}.issubset(cols) or "reference_answer" in cols:
        sys.stderr.write("DPO/GRPO datasets require a preference or RL trainer.\n")
        sys.exit(2)
    if "messages" not in cols and (
        "conversations" in cols
        or (("prompt" in cols or "instruction" in cols)
            and ("completion" in cols or "output" in cols))
    ):
        ds = ds.map(_to_messages, remove_columns=list(cols))
    model, tok = FastLanguageModel.from_pretrained(
        model_name=cfg["baseModel"],
        max_seq_length=int(cfg["maxSeqLength"]),
        load_in_4bit=True,
    )
    model = FastLanguageModel.get_peft_model(
        model,
        r=int(cfg["loraRank"]),
        lora_alpha=int(cfg["loraAlpha"]),
        lora_dropout=0,
        target_modules=["q_proj","k_proj","v_proj","o_proj","gate_proj","up_proj","down_proj"],
        use_gradient_checkpointing="unsloth",
    )
    class _ProgressCb(TrainerCallback):
        def on_log(self, _args, state, _control, logs=None, **_kw):
            if logs and "loss" in logs:
                print(f"Iter {state.global_step}: Train loss {float(logs['loss']):.4f}", flush=True)
    kw = dict(
        model=model,
        train_dataset=ds,
        callbacks=[_ProgressCb()],
        args=SFTConfig(
            output_dir=cfg["adapterOutDir"],
            num_train_epochs=int(cfg["epochs"]),
            learning_rate=float(cfg["learningRate"]),
            per_device_train_batch_size=int(cfg["batchSize"]),
            logging_steps=1,
            report_to="none",
        ),
    )
    if "processing_class" in inspect.signature(SFTTrainer.__init__).parameters:
        kw["processing_class"] = tok
    else:
        kw["tokenizer"] = tok
    SFTTrainer(**kw).train()
    model.save_pretrained(cfg["adapterOutDir"])
    tok.save_pretrained(cfg["adapterOutDir"])
    print("CLOAK_UNSLOTH_DONE", flush=True)
if __name__ == "__main__":
    main()
"#;

enum LoraRunEvent {
    Line(String),
    Metric(LoraMetricsPoint),
    Exited { code: Option<i32>, cancelled: bool },
}

// ============================================================================
// 7. Per-Window State Embedded in `LocalUiState`
// ============================================================================

#[derive(Default)]
pub(crate) struct LocalEnginesInputs {
    pub custom_endpoint: Option<Entity<InputState>>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_model_path: Option<Entity<InputState>>,
    pub lora_base_model: Option<Entity<InputState>>,
    pub lora_dataset_path: Option<Entity<InputState>>,
    pub lora_output_dir: Option<Entity<InputState>>,
    pub lora_rank: Option<Entity<InputState>>,
    pub lora_alpha: Option<Entity<InputState>>,
    pub lora_epochs: Option<Entity<InputState>>,
    pub lora_lr: Option<Entity<InputState>>,
}

impl LocalEnginesInputs {
    pub(crate) fn init(window: &mut Window, cx: &mut App) -> Self {
        let mk =
            |ph: &'static str, init: &'static str, max_len: usize, w: &mut Window, cx: &mut App| {
                let val = init.to_owned();
                cx.new(|cx| {
                    let mut st = cloak_ui_kit::capped_input(w, cx, ph, max_len);
                    if !val.is_empty() {
                        st.set_value(val, w, cx);
                    }
                    st
                })
            };
        Self {
            custom_endpoint: Some(mk(
                "Custom loopback URL (e.g. http://127.0.0.1:8800 for oMLX)",
                "",
                512,
                window,
                cx,
            )),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_model_path: Some(mk(
                "Absolute path to local MLX snapshot folder (or choose below)...",
                "",
                4_096,
                window,
                cx,
            )),
            lora_base_model: Some(mk(
                "Local model folder or Hugging Face repo ID (e.g. mlx-community/Qwen3-4B-4bit)",
                "",
                4_096,
                window,
                cx,
            )),
            lora_dataset_path: Some(mk(
                "Path to scrubbed .jsonl file or folder containing train.jsonl...",
                "",
                4_096,
                window,
                cx,
            )),
            lora_output_dir: Some(mk(
                "Adapter output folder inside Cloak data dir (e.g. adapters/my-lora)",
                "adapters/lora-run-1",
                4_096,
                window,
                cx,
            )),
            lora_rank: Some(mk("4–128", "16", 32, window, cx)),
            lora_alpha: Some(mk("1–512", "32", 32, window, cx)),
            lora_epochs: Some(mk("1–20", "3", 32, window, cx)),
            lora_lr: Some(mk("1e-6–1e-2", "2e-4", 32, window, cx)),
        }
    }
}

pub(crate) struct LocalEnginesState {
    pub inputs: LocalEnginesInputs,
    pub last_service_generation: u64,
    pub _workspace_sphere_sub: Option<Subscription>,

    // Monotonic generation tokens (Invariant #2)
    pub scan_gen: u64,
    pub config_gen: u64,
    pub lora_probe_gen: u64,
    pub lora_dataset_gen: u64,
    pub lora_jobs_gen: u64,
    pub lora_run_gen: u64,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_probe_gen: u64,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_runtime_gen: u64,

    // Discovery & endpoint approval
    pub scanning_servers: bool,
    pub active_scan: Option<ActiveScanHandle>,
    pub discovered_servers: Vec<DiscoveredLocalServer>,
    pub last_scan_label: Option<String>,
    pub last_scan_at: Option<Instant>,
    pub config_loaded: bool,
    pub config: LocalEnginesConfig,
    pub config_error: Option<String>,
    pub config_notice: Option<String>,

    // Apple Silicon managed MLX runtime
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_probed: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_probing: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_detection: MlxDetectionReport,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_selected_kind: ManagedMlxKind,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_phase: ManagedMlxPhase,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_handle: Option<ManagedMlxHandle>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub mlx_error: Option<String>,

    // Unsloth / MLX LoRA Studio
    pub lora_probing: bool,
    pub lora_probe_handle: Option<ActiveScanHandle>,
    pub lora_toolchain: LoraToolchainReport,
    pub lora_dataset_loading: bool,
    pub lora_dataset_preview: Option<LoraDatasetPreview>,
    pub lora_dataset_error: Option<String>,
    pub lora_jobs_loaded: bool,
    pub lora_jobs: Vec<LoraTrainingJob>,
    pub lora_jobs_error: Option<String>,
    pub lora_action_notice: Option<String>,
    pub lora_action_error: Option<String>,
    pub lora_run_handle: Option<ActiveLoraRunHandle>,
    pub lora_run: LoraRunView,
    pub lora_run_uses_remote_ref: bool,
}

impl Default for LocalEnginesState {
    fn default() -> Self {
        Self {
            inputs: LocalEnginesInputs::default(),
            last_service_generation: 0,
            _workspace_sphere_sub: None,
            scan_gen: 1,
            config_gen: 1,
            lora_probe_gen: 1,
            lora_dataset_gen: 1,
            lora_jobs_gen: 1,
            lora_run_gen: 1,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_probe_gen: 1,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_runtime_gen: 1,
            scanning_servers: false,
            active_scan: None,
            discovered_servers: Vec::new(),
            last_scan_label: None,
            last_scan_at: None,
            config_loaded: false,
            config: LocalEnginesConfig::default(),
            config_error: None,
            config_notice: None,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_probed: false,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_probing: false,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_detection: MlxDetectionReport::default(),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_selected_kind: ManagedMlxKind::MlxServe,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_phase: ManagedMlxPhase::Stopped,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_handle: None,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            mlx_error: None,
            lora_probing: false,
            lora_probe_handle: None,
            lora_toolchain: LoraToolchainReport::default(),
            lora_dataset_loading: false,
            lora_dataset_preview: None,
            lora_dataset_error: None,
            lora_jobs_loaded: false,
            lora_jobs: Vec::new(),
            lora_jobs_error: None,
            lora_action_notice: None,
            lora_action_error: None,
            lora_run_handle: None,
            lora_run: LoraRunView::default(),
            lora_run_uses_remote_ref: false,
        }
    }
}

impl LocalEnginesState {
    pub(crate) fn cancel_server_scan(&mut self) {
        self.scan_gen = self.scan_gen.saturating_add(1);
        self.active_scan = None;
        self.scanning_servers = false;
    }

    pub(crate) fn has_active_online_lora(&self) -> bool {
        self.lora_run_uses_remote_ref && (self.lora_run.running || self.lora_run_handle.is_some())
    }

    pub(crate) fn matching_dataset_preview(
        &self,
        dataset_raw: &str,
    ) -> Option<&LoraDatasetPreview> {
        let trimmed = dataset_raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let target = expand_tilde(trimmed);
        self.lora_dataset_preview
            .as_ref()
            .filter(|p| p.selected_path == target)
    }

    pub(crate) fn cancel_online_lora(&mut self) {
        if self.has_active_online_lora() {
            self.stop_lora_run("Stopped LoRA run because privacy mode disallowed remote pulls.");
        }
    }

    fn stop_lora_run(&mut self, reason: &str) {
        self.lora_run_gen = self.lora_run_gen.saturating_add(1);
        self.lora_run_handle = None;
        self.lora_run_uses_remote_ref = false;
        if self.lora_run.running {
            self.lora_run.running = false;
            self.lora_run.status_line = Some(reason.to_string());
        }
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(crate) fn stop_managed_mlx(&mut self) {
        self.mlx_runtime_gen = self.mlx_runtime_gen.saturating_add(1);
        self.mlx_handle = None;
        self.mlx_phase = ManagedMlxPhase::Stopped;
    }

    pub(crate) fn on_enter_break_ui(&mut self) {
        if let Some(h) = self.lora_run_handle.as_ref() {
            h.suppress_disk_persist.store(true, Ordering::Release);
        }
        self.cancel_all(false);
    }

    pub(crate) fn cancel_all(&mut self, locked: bool) {
        self.cancel_server_scan();
        self.config_gen = self.config_gen.saturating_add(1);
        self.lora_probe_gen = self.lora_probe_gen.saturating_add(1);
        self.lora_probe_handle = None;
        self.lora_probing = false;
        self.lora_dataset_gen = self.lora_dataset_gen.saturating_add(1);
        self.lora_dataset_loading = false;
        self.lora_jobs_gen = self.lora_jobs_gen.saturating_add(1);
        let msg = if locked {
            "Stopped on session lock / system sleep."
        } else {
            "Stopped."
        };
        self.stop_lora_run(msg);
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            self.mlx_probe_gen = self.mlx_probe_gen.saturating_add(1);
            self.mlx_probing = false;
            self.stop_managed_mlx();
        }
    }
}

// ============================================================================
// 8. BreakUI Deterministic Preview Data (Zero Disk / Port / Subprocess I/O)
// ============================================================================

fn break_ui_servers(mode: BreakUiMode) -> Vec<DiscoveredLocalServer> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![DiscoveredLocalServer {
            kind: "Ollama".into(),
            base_url: "http://127.0.0.1:11434".into(),
            models: vec!["qwen3:8b".into()],
            model_capabilities: BTreeMap::from([(
                "qwen3:8b".into(),
                vec!["chat".into(), "tools".into()],
            )]),
            capability_badges: vec!["chat".into(), "tools".into()],
            best_evidence: Some(EvidenceSource::ProviderDeclared),
            max_context_limit: Some(32_768),
            locality_note: external_loopback_locality_note("Ollama"),
            health_status: Some("ready".into()),
            server_version: None,
            caveat_badges: vec!["External · Unverified".into()],
        }],
        BreakUiMode::WorstCase => vec![
            DiscoveredLocalServer {
                kind: "LM Studio".into(),
                base_url: "http://127.0.0.1:1234".into(),
                models: vec![
                    "organization-with-very-long-name/qwen3-vl-235b-a22b-ud-q3-k-xl-preview".into(),
                    "nomic-embed-text-v1.5".into(),
                ],
                model_capabilities: BTreeMap::new(),
                capability_badges: vec![
                    "chat".into(),
                    "embeddings".into(),
                    "structured_output".into(),
                    "tools".into(),
                    "vision".into(),
                ],
                best_evidence: Some(EvidenceSource::ProviderDeclared),
                max_context_limit: Some(131_072),
                locality_note: external_loopback_locality_note("LM Studio"),
                health_status: Some("ready".into()),
                server_version: Some("0.3.99".into()),
                caveat_badges: vec!["External · Unverified".into()],
            },
            DiscoveredLocalServer {
                kind: "mlx-serve".into(),
                base_url: "http://127.0.0.1:11234".into(),
                models: Vec::new(),
                model_capabilities: BTreeMap::new(),
                capability_badges: Vec::new(),
                best_evidence: None,
                max_context_limit: None,
                locality_note: external_loopback_locality_note("mlx-serve"),
                health_status: Some("warming".into()),
                server_version: Some("v26.11.0".into()),
                caveat_badges: vec![
                    "External · Unverified".into(),
                    "Warming model (HTTP 503)".into(),
                    "Upgrade v26.11.0 to v26.12.4+".into(),
                ],
            },
        ],
        BreakUiMode::Huge => (0..12)
            .map(|i| DiscoveredLocalServer {
                kind: if i % 2 == 0 { "Ollama" } else { "oMLX" }.into(),
                base_url: format!("http://127.0.0.1:{}", 18_000 + i),
                models: (0..4).map(|m| format!("preview-model-{i}-{m}")).collect(),
                model_capabilities: BTreeMap::new(),
                capability_badges: vec!["chat".into(), "tools".into()],
                best_evidence: Some(EvidenceSource::ProviderDeclared),
                max_context_limit: Some(65_536),
                locality_note: external_loopback_locality_note("Ollama"),
                health_status: Some("ready".into()),
                server_version: None,
                caveat_badges: vec!["External · Unverified".into()],
            })
            .collect(),
    }
}

// ============================================================================
// 9. WorkspaceWindow Lifecycle, Triggers & Renderers
// ============================================================================

impl WorkspaceWindow {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn is_local_servers_visible(&self, cx: &App) -> bool {
        self.active_sphere == CloakSphere::Local
            && cx
                .try_global::<crate::spheres::local::state::LocalWorkspaceGlobal>()
                .and_then(|g| g.windows.get(&self.window_id))
                .is_some_and(|e| {
                    let s = e.read(cx);
                    s.active_page == crate::spheres::local::registry::LocalPage::Models
                        && s.studio_tab == StudioToolTab::LocalServers
                })
    }

    pub(crate) fn select_models_studio_tab(&mut self, tab: StudioToolTab, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        let prev = local_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
            let prev = s.studio_tab;
            s.studio_tab = tab;
            if prev == StudioToolTab::LocalServers && tab != StudioToolTab::LocalServers {
                s.engines.cancel_server_scan();
            }
            cx.notify();
            prev
        });
        if prev != tab {
            match tab {
                StudioToolTab::LocalServers => self.maybe_auto_refresh_local_engines(cx),
                StudioToolTab::LoraSpeculative => self.maybe_probe_lora_studio(cx),
                _ => {}
            }
        }
        cx.notify();
    }

    pub(crate) fn maybe_auto_refresh_local_engines(&self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        if sess.locked {
            return;
        }
        if self.is_any_break_ui_active(cx) {
            return;
        }
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let need_cfg = !ui.engines.config_loaded;
        let scan_due = !ui.engines.scanning_servers
            && ui
                .engines
                .last_scan_at
                .is_none_or(|t| t.elapsed() >= AUTO_SCAN_MIN_INTERVAL);
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let need_mlx = !ui.engines.mlx_probed && !ui.engines.mlx_probing;

        if need_cfg {
            self.load_engines_config_async(cx);
        }
        if !self.service.is_fixture_mode() {
            if scan_due {
                self.trigger_loopback_server_scan(false, cx);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if need_mlx {
                self.trigger_mlx_detection(cx);
            }
        }
    }

    fn load_engines_config_async(&self, cx: &mut Context<Self>) {
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.engines.config_gen,
            |s| s.engines.config_error = None,
            |data_dir| load_engines_config_readonly(&data_dir),
            |s, res, _| {
                s.engines.config_loaded = true;
                match res {
                    Ok(cfg) => s.engines.config = cfg,
                    Err(err) => s.engines.config_error = Some(err),
                }
            },
            cx,
        );
    }

    fn mutate_engines_config_async(
        &self,
        mutate: impl FnOnce(&mut LocalEnginesConfig) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return;
        }
        if self.is_any_break_ui_active(cx) {
            return;
        }
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.engines.config_gen,
            |s| {
                s.engines.config_error = None;
                s.engines.config_notice = None;
            },
            move |data_dir| mutate_engines_config_locked(&data_dir, mutate),
            |s, res, _| {
                s.engines.config_loaded = true;
                match res {
                    Ok((cfg, note)) => {
                        s.engines.config = cfg;
                        s.engines.config_notice = Some(note);
                    }
                    Err(err) => s.engines.config_error = Some(err),
                }
            },
            cx,
        );
    }

    pub(crate) fn trigger_loopback_server_scan(&self, manual: bool, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        let sess = self.session.read(cx).clone();
        let ent = local_ui_entity(&self.window_id, cx);
        if sess.locked || self.is_any_break_ui_active(cx) {
            return;
        }
        if self.service.is_fixture_mode() {
            if manual {
                ent.update(cx, |s, cx| {
                    s.engines.last_scan_label =
                        Some("Live port scanning is disabled in offline fixture mode.".into());
                    cx.notify();
                });
                cx.notify();
            }
            return;
        }
        if !manual
            && ent
                .read(cx)
                .engines
                .last_scan_at
                .is_some_and(|t| t.elapsed() < AUTO_SCAN_MIN_INTERVAL)
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (captured_gen, custom_endpoints, cfg_loaded) = ent.update(cx, |s, cx| {
            s.engines.scan_gen = s.engines.scan_gen.saturating_add(1);
            s.engines.active_scan = Some(ActiveScanHandle {
                cancel: Arc::clone(&cancel),
            });
            s.engines.scanning_servers = true;
            s.engines.last_scan_at = Some(Instant::now());
            cx.notify();
            (
                s.engines.scan_gen,
                s.engines.config.custom_endpoints.clone(),
                s.engines.config_loaded,
            )
        });
        let data_dir = self.service.data_dir();
        let expected_svc_gen = sess.service_generation;
        let weak_ent = ent.downgrade();
        let cancel_bg = Arc::clone(&cancel);
        cx.spawn(async move |weak_self, cx| {
            let (results, probed_n) = cx
                .background_executor()
                .spawn(async move {
                    let eps = if cfg_loaded {
                        custom_endpoints
                    } else {
                        load_engines_config_readonly(&data_dir)
                            .map(|c| c.custom_endpoints)
                            .unwrap_or(custom_endpoints)
                    };
                    discover_local_servers_blocking(&eps, true, &cancel_bg)
                })
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let ts = chrono::Utc::now().format("%H:%M:%S UTC").to_string();
            let _ = weak_self.update(cx, |this, cx| {
                let live = this.session.read(cx);
                if live.locked
                    || live.service_generation != expected_svc_gen
                    || this.is_any_break_ui_active(cx)
                {
                    return;
                }
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.engines.scan_gen != captured_gen {
                        return;
                    }
                    s.engines.scanning_servers = false;
                    s.engines.active_scan = None;
                    let n_found = results.len();
                    s.engines.discovered_servers = results;
                    s.engines.last_scan_label = Some(format!(
                        "Checked {} loopback endpoints at {ts} ({n_found} responding).",
                        probed_n
                    ));
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn trigger_mlx_detection(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked || self.service.is_fixture_mode() {
            return;
        }
        if self.is_any_break_ui_active(cx) {
            return;
        }
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.engines.mlx_probe_gen,
            |s| {
                s.engines.mlx_probing = true;
                s.engines.mlx_error = None;
            },
            |data_dir| mlx_arm64::detect_mlx_binaries_readonly(&data_dir),
            |s, rep, _| {
                s.engines.mlx_probed = true;
                s.engines.mlx_probing = false;
                if !rep
                    .binaries
                    .iter()
                    .any(|b| b.kind == s.engines.mlx_selected_kind)
                    && let Some(first) = rep.binaries.first()
                {
                    s.engines.mlx_selected_kind = first.kind;
                }
                s.engines.mlx_detection = rep;
            },
            cx,
        );
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn pick_mlx_model_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        if sess.locked {
            return;
        }
        let expected_svc_gen = sess.service_generation;
        let ent = local_ui_entity(&self.window_id, cx);
        let break_mode = self.break_ui_mode(cx);
        let (captured_gen, inp) = {
            let ui = ent.read(cx);
            (
                ui.engines.mlx_runtime_gen,
                ui.engines.inputs.mlx_model_path.clone(),
            )
        };
        if break_mode != BreakUiMode::Normal {
            return;
        }
        let weak_ent = ent.downgrade();
        let win_h = window.window_handle();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Local MLX Model Folder".into()),
        });
        cx.spawn(async move |weak, cx| {
            let Some(path) = rx
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten()
                .and_then(|mut v| v.pop())
            else {
                return;
            };
            let still_valid = weak
                .read_with(cx, |this, cx| {
                    let live = this.session.read(cx);
                    !live.locked
                        && live.service_generation == expected_svc_gen
                        && !this.is_any_break_ui_active(cx)
                })
                .unwrap_or(false)
                && weak_ent
                    .read_with(cx, |s, _| {
                        s.engines.mlx_runtime_gen == captured_gen
                            && !matches!(
                                s.engines.mlx_phase,
                                ManagedMlxPhase::Starting { .. } | ManagedMlxPhase::Running { .. }
                            )
                    })
                    .unwrap_or(false);
            if !still_valid {
                return;
            }
            let display = path.to_string_lossy().into_owned();
            let _ = win_h.update(cx, |_, w, cx| {
                if let Some(slot) = inp.as_ref() {
                    slot.update(cx, |st, cx| st.set_value(display, w, cx));
                }
            });
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn start_managed_mlx_runtime(&self, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        let sess = self.session.read(cx).clone();
        let ent = local_ui_entity(&self.window_id, cx);
        if sess.locked || self.service.is_fixture_mode() {
            return;
        }
        let (break_mode, kind, bin_opt, model_raw) = {
            let s = ent.read(cx);
            let k = s.engines.mlx_selected_kind;
            let b = s
                .engines
                .mlx_detection
                .binaries
                .iter()
                .find(|x| x.kind == k)
                .cloned();
            let m = read_input_trimmed(&s.engines.inputs.mlx_model_path, cx);
            (self.break_ui_mode(cx), k, b, m)
        };
        if break_mode != BreakUiMode::Normal {
            return;
        }
        let Some(bin) = bin_opt else {
            ent.update(cx, |s, cx| {
                s.engines.mlx_error = Some(format!(
                    "{} binary is not installed. Detect runtimes after installing.",
                    kind.label()
                ));
                cx.notify();
            });
            return;
        };
        if model_raw.is_empty() {
            ent.update(cx, |s, cx| {
                s.engines.mlx_error =
                    Some("Choose a local MLX model folder before starting.".into());
                cx.notify();
            });
            return;
        }
        let model_path = expand_tilde(&model_raw);
        let model_label = model_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&model_raw)
            .to_owned();
        let data_dir = self.service.data_dir();
        let cancel = Arc::new(AtomicBool::new(false));
        let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let captured_gen = ent.update(cx, |s, cx| {
            s.engines.stop_managed_mlx();
            s.engines.mlx_runtime_gen = s.engines.mlx_runtime_gen.saturating_add(1);
            s.engines.mlx_error = None;
            s.engines.mlx_phase = ManagedMlxPhase::Starting {
                kind,
                port: 0,
                model_label: model_label.clone(),
                stage: "Launching…".into(),
            };
            s.engines.mlx_handle = Some(ManagedMlxHandle {
                cancel: Arc::clone(&cancel),
                child: Arc::clone(&child_slot),
                _job: None,
                tmp_dir: None,
            });
            cx.notify();
            s.engines.mlx_runtime_gen
        });
        let expected_svc_gen = sess.service_generation;
        let weak_ent = ent.downgrade();
        let cancel_spawn = Arc::clone(&cancel);
        cx.spawn(async move |weak_self, cx| {
            let spawn_res = cx
                .background_executor()
                .spawn(async move {
                    if cancel_spawn.load(Ordering::Acquire) {
                        return Err("Cancelled before launch.".into());
                    }
                    mlx_arm64::spawn_managed_mlx(&bin, &model_path, &data_dir)
                })
                .await;
            let (child, port, tmp_dir) = match spawn_res {
                Ok(triple) => triple,
                Err(err) => {
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.engines.mlx_runtime_gen == captured_gen {
                            s.engines.mlx_handle = None;
                            s.engines.mlx_phase = ManagedMlxPhase::Failed(err.clone());
                            s.engines.mlx_error = Some(err);
                            cx.notify();
                        }
                    });
                    let _ = weak_self.update(cx, |_, cx| cx.notify());
                    return;
                }
            };
            let pid = child.id();
            let job = ProcessJobObject::attach_pid(pid).ok();
            *child_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
            let installed = weak_self
                .read_with(cx, |this, cx| {
                    let live = this.session.read(cx);
                    !live.locked
                        && live.service_generation == expected_svc_gen
                        && !this.is_any_break_ui_active(cx)
                })
                .unwrap_or(false)
                && !cancel.load(Ordering::Acquire)
                && weak_ent
                    .update(cx, |s, cx| {
                        if s.engines.mlx_runtime_gen != captured_gen {
                            return false;
                        }
                        if let Some(h) = s.engines.mlx_handle.as_mut() {
                            h._job = job;
                            h.tmp_dir = Some(tmp_dir.clone());
                        } else {
                            return false;
                        }
                        s.engines.mlx_phase = ManagedMlxPhase::Starting {
                            kind,
                            port,
                            model_label: model_label.clone(),
                            stage: format!("Waiting for 127.0.0.1:{port}/health…"),
                        };
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
            if !installed {
                terminate_child_async(&child_slot, Some(tmp_dir));
                return;
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());

            // Wait for /health 200 ready (or process exit / cancellation / timeout).
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            let base_url = format!("http://127.0.0.1:{port}");
            let deadline = Instant::now() + MLX_START_TIMEOUT;
            let poll_child = move |cs: Arc<std::sync::Mutex<Option<std::process::Child>>>,
                                   cn: Arc<AtomicBool>,
                                   check_health: bool| {
                let mut guard = cs.lock().unwrap_or_else(|e| e.into_inner());
                let exited = guard
                    .as_mut()
                    .and_then(|c| c.try_wait().ok().flatten())
                    .map(|st| st.to_string());
                if exited.is_some() {
                    *guard = None;
                }
                drop(guard);
                let health = if exited.is_none() && check_health {
                    Some(probe_server_health(
                        addr,
                        &cn,
                        Instant::now() + PROBE_IO_TIMEOUT,
                    ))
                } else {
                    None
                };
                (exited, health)
            };
            let fail_mlx = |msg: String, cx: &mut AsyncApp| {
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.engines.mlx_runtime_gen == captured_gen {
                        s.engines.mlx_handle = None;
                        s.engines.mlx_phase = ManagedMlxPhase::Failed(msg.clone());
                        s.engines.mlx_error = Some(msg);
                        cx.notify();
                    }
                });
                let _ = weak_self.update(cx, |_, cx| cx.notify());
            };
            let mut ready = false;
            while Instant::now() < deadline {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let cs = Arc::clone(&child_slot);
                let cn = Arc::clone(&cancel);
                let (exited, health) = cx
                    .background_executor()
                    .spawn(async move { poll_child(cs, cn, true) })
                    .await;
                let health = health.unwrap_or_default();
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                if let Some(code) = exited {
                    fail_mlx(
                        format!("{} exited before becoming ready ({code}).", kind.label()),
                        cx,
                    );
                    return;
                }
                match health.status.as_deref() {
                    Some("ready") => {
                        let ml = model_label.clone();
                        let cn = Arc::clone(&cancel);
                        let served = cx
                            .background_executor()
                            .spawn(
                                async move { mlx_arm64::discover_served_model_id(port, &ml, &cn) },
                            )
                            .await;
                        let ts = chrono::Utc::now().format("%H:%M:%S UTC").to_string();
                        let _ = weak_ent.update(cx, |s, cx| {
                            if s.engines.mlx_runtime_gen == captured_gen {
                                s.engines.mlx_phase = ManagedMlxPhase::Running {
                                    kind,
                                    port,
                                    base_url: base_url.clone(),
                                    pid,
                                    model_label: model_label.clone(),
                                    served_model_id: served,
                                    health: "ready".into(),
                                    last_checked: ts,
                                };
                                cx.notify();
                            }
                        });
                        let _ = weak_self.update(cx, |_, cx| cx.notify());
                        ready = true;
                        break;
                    }
                    Some("loading") | Some("warming") => {
                        let stage = if health.status.as_deref() == Some("loading") {
                            "Loading weights (HTTP 503)…".into()
                        } else {
                            "Warming KV cache (HTTP 503)…".into()
                        };
                        let _ = weak_ent.update(cx, |s, cx| {
                            if s.engines.mlx_runtime_gen == captured_gen {
                                s.engines.mlx_phase = ManagedMlxPhase::Starting {
                                    kind,
                                    port,
                                    model_label: model_label.clone(),
                                    stage,
                                };
                                cx.notify();
                            }
                        });
                    }
                    _ => {}
                }
                cx.background_executor().timer(MLX_POLL_INTERVAL).await;
            }
            if !ready {
                let msg = format!("Timed out waiting for {} /health 200 ready.", kind.label());
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.engines.mlx_runtime_gen == captured_gen {
                        s.engines.mlx_handle = None;
                        s.engines.mlx_phase = ManagedMlxPhase::Failed(msg.clone());
                        s.engines.mlx_error = Some(msg);
                        cx.notify();
                    }
                });
                let _ = weak_self.update(cx, |_, cx| cx.notify());
                return;
            }

            // Visibility-aware health heartbeat while running.
            loop {
                cx.background_executor().timer(MLX_HEALTH_INTERVAL).await;
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let keep = weak_ent
                    .read_with(cx, |s, _| {
                        s.engines.mlx_runtime_gen == captured_gen && s.engines.mlx_handle.is_some()
                    })
                    .unwrap_or(false);
                if !keep {
                    return;
                }
                let visible = weak_self
                    .read_with(cx, |this, cx| this.is_local_servers_visible(cx))
                    .unwrap_or(false);
                let cs = Arc::clone(&child_slot);
                let cn = Arc::clone(&cancel);
                let (exited, health) = cx
                    .background_executor()
                    .spawn(async move { poll_child(cs, cn, visible) })
                    .await;
                if let Some(code) = exited {
                    fail_mlx(
                        format!("{} exited unexpectedly ({code}).", kind.label()),
                        cx,
                    );
                    return;
                }
                if let Some(h) = health {
                    let ts = chrono::Utc::now().format("%H:%M:%S UTC").to_string();
                    let st_lbl = h.status.unwrap_or_else(|| "unresponsive".into());
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.engines.mlx_runtime_gen == captured_gen
                            && let ManagedMlxPhase::Running {
                                health,
                                last_checked,
                                ..
                            } = &mut s.engines.mlx_phase
                        {
                            *health = st_lbl;
                            *last_checked = ts;
                            cx.notify();
                        }
                    });
                    let _ = weak_self.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn check_managed_mlx_health_now(&self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        if sess.locked || self.service.is_fixture_mode() {
            return;
        }
        let expected_svc_gen = sess.service_generation;
        if self.is_any_break_ui_active(cx) {
            return;
        }
        let ent = local_ui_entity(&self.window_id, cx);
        let (captured_gen, port, cancel) = {
            let s = ent.read(cx);
            let Some(handle) = s.engines.mlx_handle.as_ref() else {
                return;
            };
            match &s.engines.mlx_phase {
                ManagedMlxPhase::Running { port, .. } => {
                    (s.engines.mlx_runtime_gen, *port, Arc::clone(&handle.cancel))
                }
                _ => return,
            }
        };
        let weak_ent = ent.downgrade();
        let cancel_bg = Arc::clone(&cancel);
        cx.spawn(async move |weak_self, cx| {
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            let h = cx
                .background_executor()
                .spawn(async move {
                    probe_server_health(addr, &cancel_bg, Instant::now() + PROBE_IO_TIMEOUT)
                })
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let ts = chrono::Utc::now().format("%H:%M:%S UTC").to_string();
            let _ = weak_self.update(cx, |this, cx| {
                let live = this.session.read(cx);
                if live.locked
                    || live.service_generation != expected_svc_gen
                    || this.is_any_break_ui_active(cx)
                {
                    return;
                }
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.engines.mlx_runtime_gen == captured_gen
                        && let ManagedMlxPhase::Running {
                            health,
                            last_checked,
                            ..
                        } = &mut s.engines.mlx_phase
                    {
                        *health = h.status.unwrap_or_else(|| "unresponsive".into());
                        *last_checked = ts;
                        cx.notify();
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    // ---- LoRA Studio triggers ----

    pub(crate) fn maybe_probe_lora_studio(&self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        if sess.locked {
            return;
        }
        if self.is_any_break_ui_active(cx) {
            return;
        }
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let need_jobs = !ui.engines.lora_jobs_loaded;
        let need_probe = !ui.engines.lora_toolchain.probed && !ui.engines.lora_probing;
        if need_jobs {
            self.load_lora_jobs_async(cx);
        }
        if need_probe && !self.service.is_fixture_mode() {
            self.trigger_lora_toolchain_probe(cx);
        }
    }

    fn load_lora_jobs_async(&self, cx: &mut Context<Self>) {
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.engines.lora_jobs_gen,
            |s| s.engines.lora_jobs_error = None,
            |data_dir| load_lora_jobs_readonly(&data_dir),
            |s, res, _| {
                s.engines.lora_jobs_loaded = true;
                match res {
                    Ok(jobs) => s.engines.lora_jobs = jobs,
                    Err(err) => s.engines.lora_jobs_error = Some(err),
                }
            },
            cx,
        );
    }

    fn trigger_lora_toolchain_probe(&self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let ent = local_ui_entity(&self.window_id, cx);
        if sess.locked || self.is_any_break_ui_active(cx) {
            return;
        }
        if self.service.is_fixture_mode() {
            ent.update(cx, |s, cx| {
                s.engines.lora_action_notice =
                    Some("Host Python/Unsloth probing is disabled in offline fixture mode.".into());
                cx.notify();
            });
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let captured_gen = ent.update(cx, |s, cx| {
            s.engines.lora_probe_gen = s.engines.lora_probe_gen.saturating_add(1);
            s.engines.lora_probe_handle = Some(ActiveScanHandle {
                cancel: Arc::clone(&cancel),
            });
            s.engines.lora_probing = true;
            cx.notify();
            s.engines.lora_probe_gen
        });
        let data_dir = self.service.data_dir();
        let expected_svc_gen = sess.service_generation;
        let weak_ent = ent.downgrade();
        let cancel_bg = Arc::clone(&cancel);
        cx.spawn(async move |weak_self, cx| {
            let rep = cx
                .background_executor()
                .spawn(async move { probe_lora_toolchain_blocking(&data_dir, &cancel_bg) })
                .await;
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let _ = weak_self.update(cx, |this, cx| {
                let live = this.session.read(cx);
                if live.locked
                    || live.service_generation != expected_svc_gen
                    || this.is_any_break_ui_active(cx)
                {
                    return;
                }
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.engines.lora_probe_gen != captured_gen {
                        return;
                    }
                    s.engines.lora_probing = false;
                    s.engines.lora_probe_handle = None;
                    s.engines.lora_toolchain = rep;
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_lora_dataset(&self, directories: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        if sess.locked {
            return;
        }
        let expected_svc_gen = sess.service_generation;
        let ent = local_ui_entity(&self.window_id, cx);
        let break_mode = self.break_ui_mode(cx);
        let (captured_gen, inp) = {
            let ui = ent.read(cx);
            (
                ui.engines.lora_run_gen,
                ui.engines.inputs.lora_dataset_path.clone(),
            )
        };
        if break_mode != BreakUiMode::Normal {
            return;
        }
        let weak_ent = ent.downgrade();
        let win_h = window.window_handle();
        let title = pick(
            directories,
            "Choose Dataset Folder (train.jsonl)",
            "Choose Scrubbed JSONL Dataset File",
        );
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.spawn(async move |weak, cx| {
            let Some(path) = rx
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten()
                .and_then(|mut v| v.pop())
            else {
                return;
            };
            let still_valid = weak
                .read_with(cx, |this, cx| {
                    let live = this.session.read(cx);
                    !live.locked
                        && live.service_generation == expected_svc_gen
                        && !this.is_any_break_ui_active(cx)
                })
                .unwrap_or(false)
                && weak_ent
                    .read_with(cx, |s, _| {
                        s.engines.lora_run_gen == captured_gen && !s.engines.lora_run.running
                    })
                    .unwrap_or(false);
            if !still_valid {
                return;
            }
            let display = path.to_string_lossy().into_owned();
            let _ = win_h.update(cx, |_, w, cx| {
                if let Some(slot) = inp.as_ref() {
                    slot.update(cx, |st, cx| st.set_value(display, w, cx));
                }
            });
            let _ = weak.update(cx, |this, cx| {
                this.inspect_lora_dataset_path(path, cx);
            });
        })
        .detach();
    }

    fn inspect_lora_dataset_path(&self, path: PathBuf, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        if self.is_any_break_ui_active(cx) {
            return;
        }
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.engines.lora_dataset_gen,
            |s| {
                s.engines.lora_dataset_loading = true;
                s.engines.lora_dataset_error = None;
            },
            move |_| inspect_lora_dataset_blocking(&path),
            |s, res, _| {
                s.engines.lora_dataset_loading = false;
                match res {
                    Ok(prev) => s.engines.lora_dataset_preview = Some(prev),
                    Err(err) => {
                        s.engines.lora_dataset_preview = None;
                        s.engines.lora_dataset_error = Some(err);
                    }
                }
            },
            cx,
        );
    }

    fn read_validated_lora_form(
        &self,
        cx: &mut App,
    ) -> (LoraFormValues, Result<ValidatedLoraForm, Vec<String>>) {
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let base_raw = read_input_trimmed(&ui.engines.inputs.lora_base_model, cx);
        let dataset_raw = read_input_trimmed(&ui.engines.inputs.lora_dataset_path, cx);
        let out_raw = read_input_trimmed(&ui.engines.inputs.lora_output_dir, cx);
        let rank_s = read_input_trimmed(&ui.engines.inputs.lora_rank, cx);
        let alpha_s = read_input_trimmed(&ui.engines.inputs.lora_alpha, cx);
        let epochs_s = read_input_trimmed(&ui.engines.inputs.lora_epochs, cx);
        let lr_s = read_input_trimmed(&ui.engines.inputs.lora_lr, cx);
        let rows = ui
            .engines
            .matching_dataset_preview(&dataset_raw)
            .map(|p| p.row_count);
        validate_lora_form(&LoraFormInputs {
            base_raw: &base_raw,
            dataset_raw: &dataset_raw,
            out_raw: &out_raw,
            rank_s: &rank_s,
            alpha_s: &alpha_s,
            epochs_s: &epochs_s,
            lr_s: &lr_s,
            dataset_rows: rows,
        })
    }

    fn save_lora_config_only(&self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        if self.is_any_break_ui_active(cx) {
            return;
        }
        let (_, validated) = self.read_validated_lora_form(cx);
        let form = match validated {
            Ok(f) => f,
            Err(errs) => {
                self.update_local_ui(cx, |s| {
                    s.engines.lora_action_error = Some(errs.join(" "));
                });
                return;
            }
        };
        let (schema, runner) = {
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            let ds_raw = read_input_trimmed(&ui.engines.inputs.lora_dataset_path, cx);
            (
                ui.engines
                    .matching_dataset_preview(&ds_raw)
                    .map_or("Uninspected JSONL", |p| p.schema_label)
                    .to_string(),
                ui.engines
                    .lora_toolchain
                    .active_runner
                    .map_or("config-only", LoraRunnerKind::label)
                    .to_string(),
            )
        };
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.engines.lora_jobs_gen,
            |s| {
                s.engines.lora_action_error = None;
                s.engines.lora_action_notice = None;
            },
            move |data_dir| {
                let (_, recipe_path, _) =
                    save_lora_job_config(&data_dir, &form, &schema, &runner, false)?;
                let jobs = load_lora_jobs_readonly(&data_dir)?;
                Ok::<(PathBuf, Vec<LoraTrainingJob>), String>((recipe_path, jobs))
            },
            |s, res, _| match res {
                Ok((recipe_path, jobs)) => {
                    s.engines.lora_jobs = jobs;
                    s.engines.lora_jobs_loaded = true;
                    s.engines.lora_action_notice = Some(format!(
                        "Saved reproducible config & job record (not started): {}",
                        recipe_path.display()
                    ));
                }
                Err(err) => s.engines.lora_action_error = Some(err),
            },
            cx,
        );
    }

    fn start_lora_training_run(&self, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        let sess = self.session.read(cx).clone();
        if sess.locked || self.service.is_fixture_mode() {
            return;
        }
        let ent = local_ui_entity(&self.window_id, cx);
        let break_mode = self.break_ui_mode(cx);
        let (toolchain, schema, already_running) = {
            let s = ent.read(cx);
            let ds_raw = read_input_trimmed(&s.engines.inputs.lora_dataset_path, cx);
            (
                s.engines.lora_toolchain.clone(),
                s.engines
                    .matching_dataset_preview(&ds_raw)
                    .map(|p| p.schema_label),
                s.engines.lora_run.running,
            )
        };
        if break_mode != BreakUiMode::Normal || already_running {
            return;
        }
        let Some(runner) = toolchain.active_runner else {
            ent.update(cx, |s, cx| {
                s.engines.lora_action_error =
                    Some("Install Unsloth toolchain to run local fine-tuning.".into());
                cx.notify();
            });
            return;
        };
        let (_, validated) = self.read_validated_lora_form(cx);
        let form = match validated {
            Ok(f) => f,
            Err(errs) => {
                ent.update(cx, |s, cx| {
                    s.engines.lora_action_error = Some(errs.join(" "));
                    cx.notify();
                });
                return;
            }
        };
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        if !form.is_local_model && !online_ok {
            ent.update(cx, |s, cx| {
                s.engines.lora_action_error = Some(
                    "Downloading a Hugging Face base model requires Private cloud \
                     (with Offline Session off). Select a local non-symlink model folder."
                        .into(),
                );
                cx.notify();
            });
            return;
        }
        if let Some(sc) = schema
            && let Some(reason) = schema_incompatibility_reason(runner, sc)
        {
            ent.update(cx, |s, cx| {
                s.engines.lora_action_error = Some(reason.into());
                cx.notify();
            });
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let suppress_persist = Arc::new(AtomicBool::new(false));
        let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let total_iters = form.values.computed_iters;
        let uses_remote = !form.is_local_model;
        let captured_gen = ent.update(cx, |s, cx| {
            s.engines.lora_run_gen = s.engines.lora_run_gen.saturating_add(1);
            s.engines.lora_action_error = None;
            s.engines.lora_action_notice = None;
            s.engines.lora_run_uses_remote_ref = uses_remote;
            s.engines.lora_run = LoraRunView {
                running: true,
                job_id: None,
                runner_label: Some(runner.label()),
                output_dir: Some(form.output_dir_rel_or_abs.clone()),
                total_iters,
                latest_metric: None,
                log_tail: VecDeque::new(),
                status_line: Some(format!("Starting {}…", runner.label())),
            };
            s.engines.lora_run_handle = Some(ActiveLoraRunHandle {
                cancel: Arc::clone(&cancel),
                suppress_disk_persist: Arc::clone(&suppress_persist),
                child: Arc::clone(&child_slot),
                _job: None,
            });
            cx.notify();
            s.engines.lora_run_gen
        });
        let data_dir = self.service.data_dir();
        let data_dir_done = data_dir.clone();
        let expected_svc_gen = sess.service_generation;
        let offline_env = !online_ok || form.is_local_model;
        let cancel_prep = Arc::clone(&cancel);
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let prep = cx
                .background_executor()
                .spawn(async move {
                    if cancel_prep.load(Ordering::Acquire) {
                        return Err("Cancelled before launch.".into());
                    }
                    if form.is_local_model && !is_local_model_dir(&form.base_model) {
                        return Err(
                            "Local base model path must be an existing non-symlink directory."
                                .into(),
                        );
                    }
                    let detected_schema = peek_dataset_schema_blocking(&form.dataset_path)?;
                    if let Some(reason) = schema_incompatibility_reason(runner, detected_schema) {
                        return Err(reason.into());
                    }
                    let mut cmd_bin_and_args: Option<Command> = None;
                    if runner == LoraRunnerKind::Sidecar {
                        let bin = toolchain
                            .sidecar_path
                            .clone()
                            .ok_or_else(|| "cloak-lora-runner missing.".to_string())?;
                        verify_lora_sidecar(&bin)?;
                        cmd_bin_and_args = Some(Command::new(bin));
                    }
                    if cancel_prep.load(Ordering::Acquire) {
                        return Err("Cancelled before launch.".into());
                    }
                    let (job, recipe_path, out_dir) = save_lora_job_config(
                        &data_dir,
                        &form,
                        detected_schema,
                        runner.label(),
                        runner == LoraRunnerKind::MlxLm,
                    )?;
                    let mut cmd = match runner {
                        LoraRunnerKind::Sidecar => {
                            let mut c = cmd_bin_and_args
                                .ok_or_else(|| "cloak-lora-runner missing.".to_string())?;
                            c.arg("--config").arg(&recipe_path);
                            c
                        }
                        LoraRunnerKind::MlxLm => {
                            let py = toolchain
                                .python_path
                                .ok_or_else(|| "Python 3 interpreter missing.".to_string())?;
                            let mut c = Command::new(py);
                            c.arg("-u").args(&job.argv);
                            c
                        }
                        LoraRunnerKind::Unsloth => {
                            let py = toolchain
                                .python_path
                                .ok_or_else(|| "Python 3 interpreter missing.".to_string())?;
                            let script_path = out_dir.join("train_unsloth.py");
                            let mut c = Command::new(py);
                            c.arg("-u")
                                .arg(&script_path)
                                .arg("--config")
                                .arg(&recipe_path);
                            c
                        }
                    };
                    cmd.env("PYTHONUNBUFFERED", "1")
                        .env("PYTHONDONTWRITEBYTECODE", "1")
                        .env("PYTHONSAFEPATH", "1")
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped());
                    if offline_env {
                        cmd.env("HF_HUB_OFFLINE", "1")
                            .env("TRANSFORMERS_OFFLINE", "1")
                            .env("HF_DATASETS_OFFLINE", "1")
                            .env("HF_HUB_DISABLE_TELEMETRY", "1")
                            .env("WANDB_MODE", "disabled")
                            .env("DO_NOT_TRACK", "1")
                            .env("TOKENIZERS_PARALLELISM", "false")
                            .env("NO_PROXY", "127.0.0.1,::1")
                            .env("no_proxy", "127.0.0.1,::1")
                            .env_remove("HTTP_PROXY")
                            .env_remove("HTTPS_PROXY")
                            .env_remove("ALL_PROXY")
                            .env_remove("http_proxy")
                            .env_remove("https_proxy")
                            .env_remove("all_proxy");
                    }
                    if cancel_prep.load(Ordering::Acquire) {
                        return Err("Cancelled before launch.".into());
                    }
                    let child = spawn_managed_child(cmd)
                        .map_err(|e| format!("Could not launch {}: {e}", runner.label()))?;
                    update_lora_job_status(&data_dir, &job.job_id, "running", None, false);
                    Ok::<(LoraTrainingJob, Child), String>((job, child))
                })
                .await;
            let (job, mut child) = match prep {
                Ok(pair) => pair,
                Err(err) => {
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.engines.lora_run_gen == captured_gen {
                            s.engines.lora_run_handle = None;
                            s.engines.lora_run.running = false;
                            s.engines.lora_run.status_line = Some("Failed to start.".into());
                            s.engines.lora_action_error = Some(err);
                            cx.notify();
                        }
                    });
                    let _ = weak_self.update(cx, |_, cx| cx.notify());
                    return;
                }
            };
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let job_obj = ProcessJobObject::attach_pid(child.id()).ok();
            let job_id = job.job_id.clone();
            let out_dir_str = job.spec.adapter_out_dir.clone();
            *child_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
            let accepted = weak_self
                .read_with(cx, |this, cx| {
                    let live = this.session.read(cx);
                    !live.locked
                        && live.service_generation == expected_svc_gen
                        && !this.is_any_break_ui_active(cx)
                })
                .unwrap_or(false)
                && !cancel.load(Ordering::Acquire)
                && weak_ent
                    .update(cx, |s, cx| {
                        if s.engines.lora_run_gen != captured_gen {
                            return false;
                        }
                        if let Some(h) = s.engines.lora_run_handle.as_mut() {
                            h._job = job_obj;
                        } else {
                            return false;
                        }
                        s.engines.lora_run.job_id = Some(job_id.clone());
                        s.engines.lora_run.output_dir = Some(out_dir_str.clone());
                        s.engines.lora_run.status_line =
                            Some(format!("Running {} → {out_dir_str}", runner.label()));
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
            if !accepted {
                terminate_child_async(&child_slot, None);
                if !suppress_persist.load(Ordering::Acquire) {
                    let dd = data_dir_done.clone();
                    let jid = job_id.clone();
                    let _ =
                        cx.background_executor()
                            .spawn(async move {
                                update_lora_job_status(&dd, &jid, "cancelled", None, true)
                            })
                            .await;
                }
                return;
            }
            let _ = weak_self.update(cx, |this, cx| this.load_lora_jobs_async(cx));

            let (tx, rx) = smol::channel::bounded::<LoraRunEvent>(256);
            let last_metric_shared: Arc<Mutex<Option<LoraMetricsPoint>>> =
                Arc::new(Mutex::new(None));
            let spawn_pipe = |stream: Box<dyn Read + Send>,
                              tx_p: smol::channel::Sender<LoraRunEvent>,
                              cancel_p: Arc<AtomicBool>,
                              metric_p: Arc<Mutex<Option<LoraMetricsPoint>>>,
                              prefix: &'static str| {
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream);
                    let mut step1_ms: Option<u64> = None;
                    let mut raw = Vec::new();
                    loop {
                        if cancel_p.load(Ordering::Acquire) {
                            break;
                        }
                        raw.clear();
                        match reader
                            .by_ref()
                            .take(MAX_LOG_LINE_BYTES as u64)
                            .read_until(b'\n', &mut raw)
                        {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let line = String::from_utf8_lossy(&raw).trim_end().to_string();
                                if line.is_empty() {
                                    continue;
                                }
                                let now_ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .map_or(0, |d| d.as_millis() as u64);
                                if let Some(pt) =
                                    parse_mlx_lora_metric_line(&line, total_iters, step1_ms, now_ms)
                                {
                                    if pt.iter == 1 && step1_ms.is_none() {
                                        step1_ms = Some(now_ms);
                                    }
                                    *metric_p.lock().unwrap_or_else(|e| e.into_inner()) =
                                        Some(pt.clone());
                                    let _ = tx_p.try_send(LoraRunEvent::Metric(pt));
                                }
                                let display = if prefix.is_empty() {
                                    line
                                } else {
                                    format!("{prefix}{line}")
                                };
                                let _ = tx_p.try_send(LoraRunEvent::Line(display));
                            }
                        }
                    }
                });
            };
            if let Some(out) = stdout {
                spawn_pipe(
                    Box::new(out),
                    tx.clone(),
                    Arc::clone(&cancel),
                    Arc::clone(&last_metric_shared),
                    "",
                );
            }
            if let Some(err) = stderr {
                spawn_pipe(
                    Box::new(err),
                    tx.clone(),
                    Arc::clone(&cancel),
                    Arc::clone(&last_metric_shared),
                    "[err] ",
                );
            }
            let cs_wait = Arc::clone(&child_slot);
            let cancel_wait = Arc::clone(&cancel);
            let suppress_wait = Arc::clone(&suppress_persist);
            let metric_wait = Arc::clone(&last_metric_shared);
            let dd_wait = data_dir_done.clone();
            let jid_wait = job_id.clone();
            let tx_wait = tx.clone();
            std::thread::spawn(move || {
                let persist_terminal = |final_status: &str| {
                    if !suppress_wait.load(Ordering::Acquire) {
                        let lm = metric_wait
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        update_lora_job_status(
                            &dd_wait,
                            &jid_wait,
                            final_status,
                            lm.as_ref(),
                            true,
                        );
                    }
                };
                loop {
                    if cancel_wait.load(Ordering::Acquire) {
                        terminate_child_async(&cs_wait, None);
                        persist_terminal("cancelled");
                        let _ = tx_wait.send_blocking(LoraRunEvent::Exited {
                            code: None,
                            cancelled: true,
                        });
                        break;
                    }
                    let mut guard = cs_wait.lock().unwrap_or_else(|e| e.into_inner());
                    let done = guard.as_mut().and_then(|c| c.try_wait().ok().flatten());
                    let missing = guard.is_none();
                    if done.is_some() {
                        *guard = None;
                    }
                    drop(guard);
                    if let Some(st) = done {
                        let cancelled = cancel_wait.load(Ordering::Acquire);
                        let code = st.code();
                        let final_status = if cancelled {
                            "cancelled"
                        } else if code == Some(0) {
                            "completed"
                        } else {
                            "failed"
                        };
                        persist_terminal(final_status);
                        let _ = tx_wait.send_blocking(LoraRunEvent::Exited { code, cancelled });
                        break;
                    }
                    if missing {
                        persist_terminal("cancelled");
                        let _ = tx_wait.send_blocking(LoraRunEvent::Exited {
                            code: None,
                            cancelled: true,
                        });
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            });
            drop(tx);

            loop {
                let mut batch_lines = Vec::new();
                let mut batch_metric = None;
                let mut exited = None;
                let mut closed = false;
                for _ in 0..64 {
                    match rx.try_recv() {
                        Ok(LoraRunEvent::Line(line)) => batch_lines.push(line),
                        Ok(LoraRunEvent::Metric(pt)) => batch_metric = Some(pt),
                        Ok(LoraRunEvent::Exited { code, cancelled }) => {
                            exited = Some((code, cancelled));
                            break;
                        }
                        Err(smol::channel::TryRecvError::Closed) => {
                            closed = true;
                            break;
                        }
                        Err(smol::channel::TryRecvError::Empty) => break,
                    }
                }
                if !batch_lines.is_empty() || batch_metric.is_some() {
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.engines.lora_run_gen == captured_gen {
                            for line in batch_lines {
                                s.engines.lora_run.log_tail.push_back(line);
                            }
                            while s.engines.lora_run.log_tail.len() > MAX_LOG_TAIL_LINES {
                                s.engines.lora_run.log_tail.pop_front();
                            }
                            if let Some(pt) = batch_metric {
                                s.engines.lora_run.latest_metric = Some(pt);
                            }
                            cx.notify();
                        }
                    });
                }
                if let Some((code, cancelled)) = exited {
                    let final_status = if cancelled {
                        "cancelled"
                    } else if code == Some(0) {
                        "completed"
                    } else {
                        "failed"
                    };
                    let summary = match final_status {
                        "completed" => format!("Training completed → {out_dir_str}"),
                        "cancelled" => "Training cancelled.".into(),
                        _ => format!(
                            "Training exited with code {}.",
                            code.map_or_else(|| "unknown".into(), |c| c.to_string())
                        ),
                    };
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.engines.lora_run_gen == captured_gen {
                            s.engines.lora_run_handle = None;
                            s.engines.lora_run_uses_remote_ref = false;
                            s.engines.lora_run.running = false;
                            s.engines.lora_run.status_line = Some(summary);
                            cx.notify();
                        }
                    });
                    let _ = weak_self.update(cx, |this, cx| {
                        if !this.session.read(cx).locked
                            && !suppress_persist.load(Ordering::Acquire)
                        {
                            this.load_lora_jobs_async(cx);
                        }
                        cx.notify();
                    });
                    break;
                }
                let still_current = weak_ent
                    .read_with(cx, |s, _| {
                        s.engines.lora_run_gen == captured_gen && s.engines.lora_run.running
                    })
                    .unwrap_or(false);
                if closed {
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.engines.lora_run_gen == captured_gen && s.engines.lora_run.running {
                            s.engines.lora_run_handle = None;
                            s.engines.lora_run_uses_remote_ref = false;
                            s.engines.lora_run.running = false;
                            s.engines.lora_run.status_line = Some("Training stream closed.".into());
                            cx.notify();
                        }
                    });
                    break;
                }
                if !still_current {
                    break;
                }
                let _ = weak_self.update(cx, |_, cx| cx.notify());
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }

    fn stop_lora_training_run(&self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        let active_id = ent.update(cx, |s, cx| {
            let id = s.engines.lora_run.job_id.clone();
            s.engines.stop_lora_run("Training stopped by user.");
            cx.notify();
            id
        });
        if let Some(jid) = active_id
            && !self.session.read(cx).locked
            && !self.is_any_break_ui_active(cx)
        {
            self.bump_and_spawn_local_bg(
                true,
                |s| &mut s.engines.lora_jobs_gen,
                |_| {},
                move |data_dir| {
                    update_lora_job_status(&data_dir, &jid, "cancelled", None, true);
                    load_lora_jobs_readonly(&data_dir)
                },
                |s, res, _| {
                    if let Ok(jobs) = res {
                        s.engines.lora_jobs = jobs;
                    }
                },
                cx,
            );
        }
        cx.notify();
    }

    // ========================================================================
    // 10. UI Rendering: Local Inference Servers & Managed MLX Runtime
    // ========================================================================

    pub(crate) fn render_local_engines_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let sess = self.session.read(cx).clone();
        let fixture = self.service.is_fixture_mode();
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let break_mode = self.break_ui_mode(cx);
        let scanning = break_mode == BreakUiMode::Normal && ui.engines.scanning_servers;
        let servers = if break_mode == BreakUiMode::Normal {
            ui.engines.discovered_servers.clone()
        } else {
            break_ui_servers(break_mode)
        };
        let last_scan = if break_mode == BreakUiMode::Normal {
            ui.engines.last_scan_label.clone()
        } else {
            Some(format!(
                "Preview mode ({}) — live ports not probed.",
                break_mode.label()
            ))
        };
        let (cfg, cfg_err, cfg_notice) = if break_mode == BreakUiMode::Normal {
            (
                ui.engines.config.clone(),
                ui.engines.config_error.clone(),
                ui.engines.config_notice.clone(),
            )
        } else {
            (LocalEnginesConfig::default(), None, None)
        };
        let custom_inp = ui.engines.inputs.custom_endpoint.clone();
        let profile_note = if sess.offline_session_enforced
            || sess.security_profile == SecurityProfile::LocalOnly
        {
            "Numeric loopback only (127.0.0.1 / [::1]) — safe offline."
        } else {
            "Numeric loopback only (127.0.0.1 / [::1]) — zero external egress."
        };
        let ports_hint = WELL_KNOWN_LOCAL_SERVERS
            .iter()
            .map(|s| format!("{} :{} ({})", s.kind, s.port, s.note))
            .collect::<Vec<_>>()
            .join(" · ");

        let mut server_rows: Vec<AnyElement> = vec![action_row(
            "Local Inference Servers",
            format!(
                "{profile_note} {ports_hint}. {}",
                last_scan
                    .as_deref()
                    .unwrap_or("Click Refresh Servers to probe listening loopback APIs.")
            ),
            (
                "local-servers-scan-btn",
                pick(scanning, "Scanning…", "Refresh Servers"),
                Btn::Primary,
                scanning || sess.locked || break_mode != BreakUiMode::Normal,
            ),
            cx.listener(|this, _, _, cx| this.trigger_loopback_server_scan(true, cx)),
            cx,
        )];

        if let Some(err) = cfg_err {
            server_rows.push(bordered_alert_card(
                Some("local-engines-cfg-err"),
                NoticeTone::ErrorRed,
                "Engine Config Issue",
                "local-engines-cfg-err-text",
                err,
                None,
                cx,
            ));
        }
        if let Some(note) = cfg_notice {
            server_rows.push(bordered_alert_card(
                Some("local-engines-cfg-notice"),
                NoticeTone::Neutral,
                "Engine Config",
                "local-engines-cfg-notice-text",
                note,
                None,
                cx,
            ));
        }
        if fixture && break_mode == BreakUiMode::Normal {
            server_rows.push(
                quiet_value(
                    "Offline fixture mode active — live host port probing is skipped.",
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(approved) = cfg.approved_server_url.as_deref() {
            let routing_on = cfg.routing_enabled;
            let kind_lbl = cfg
                .approved_server_kind
                .as_deref()
                .unwrap_or(GENERIC_SERVER);
            server_rows.push(row_sub(
                format!("Approved External Endpoint · {kind_lbl}"),
                format!(
                    "{approved} · Saved in local-engines.json (routing {} — when enabled with \
                     Offline Session off, local and External Local chat dispatch prefer this \
                     numeric loopback endpoint).",
                    pick(routing_on, "enabled", "paused")
                ),
                row_wrap()
                    .child(btn(
                        "local-engines-routing-toggle",
                        pick(routing_on, "Pause Routing Pref", "Enable Routing Pref"),
                        if routing_on { Btn::Primary } else { Btn::Ghost },
                        sess.locked || break_mode != BreakUiMode::Normal,
                        cx.listener(move |this, _, _, cx| {
                            let next = !routing_on;
                            this.mutate_engines_config_async(
                                move |c| {
                                    c.routing_enabled = next;
                                    Ok(pick(
                                        next,
                                        "Enabled external loopback routing in local-engines.json. \
                                         Local and External Local chat dispatch now prefer this \
                                         approved numeric loopback endpoint whenever Offline \
                                         Session is off.",
                                        "Paused external loopback routing in local-engines.json. \
                                         Local chat dispatch uses built-in or configured \
                                         endpoints.",
                                    )
                                    .into())
                                },
                                cx,
                            );
                        }),
                    ))
                    .child(btn(
                        "local-engines-clear-approved",
                        "Clear",
                        Btn::Ghost,
                        sess.locked || break_mode != BreakUiMode::Normal,
                        cx.listener(|this, _, _, cx| {
                            this.mutate_engines_config_async(
                                |c| {
                                    c.approved_server_url = None;
                                    c.approved_server_kind = None;
                                    c.routing_enabled = false;
                                    Ok("Cleared approved external loopback endpoint.".into())
                                },
                                cx,
                            );
                        }),
                    )),
                cx,
            ));
        }

        if servers.is_empty() && !scanning {
            server_rows.push(
                render_empty_state(
                    "local-servers-empty",
                    "No local inference servers detected",
                    "Start Ollama, LM Studio, mlx-serve, oMLX, llama-server, TensorFold, Splash, \
                     or Darkbloom Local on 127.0.0.1, then click Refresh Servers.",
                    None,
                    cx,
                )
                .into_any_element(),
            );
        } else {
            for (ix, srv) in servers.into_iter().enumerate() {
                let is_approved = cfg.approved_server_url.as_deref() == Some(srv.base_url.as_str());
                let (dot_tone, status_label) = match srv.health_status.as_deref() {
                    Some("warming") => (NoticeTone::SecurityOrange, "Warming"),
                    Some("loading") => (NoticeTone::SecurityOrange, "Loading"),
                    Some("unavailable") => (NoticeTone::ErrorRed, "Unavailable"),
                    _ => (NoticeTone::LiveGreen, "Verified loopback"),
                };
                let dot_hex = dot_tone.border_hex(cx.theme().is_dark());
                let ver_part = srv
                    .server_version
                    .as_deref()
                    .map(|v| format!(" · {v}"))
                    .unwrap_or_default();
                let ev_part = srv
                    .best_evidence
                    .map(|e| format!(" · {}", e.label()))
                    .unwrap_or_default();
                let ctx_part = srv
                    .max_context_limit
                    .map(|c| format!(" · max ctx {c}"))
                    .unwrap_or_default();
                let models_preview = if srv.models.is_empty() {
                    "0 models loaded".to_string()
                } else {
                    let head: Vec<String> = srv
                        .models
                        .iter()
                        .take(3)
                        .map(|m| middle_truncate(m, 44))
                        .collect();
                    let extra = srv.models.len().saturating_sub(head.len());
                    if extra > 0 {
                        format!(
                            "{}: {} (+{extra} more)",
                            human_plural(srv.models.len(), "model", "models"),
                            head.join(", ")
                        )
                    } else {
                        format!(
                            "{}: {}",
                            human_plural(srv.models.len(), "model", "models"),
                            head.join(", ")
                        )
                    }
                };
                let url_for_btn = srv.base_url.clone();
                let kind_for_btn = srv.kind.clone();
                server_rows.push(
                    card_box(format!("loopback-srv-card-{ix}"), cx)
                        .child(
                            wrap_bar()
                                .justify_between()
                                .child(
                                    wrap_bar()
                                        .gap_1p5()
                                        .child(div().size(px(8.)).rounded_full().bg(rgb(dot_hex)))
                                        .child(section_heading_xs(format!(
                                            "{} · {}{ver_part}",
                                            srv.kind, srv.base_url
                                        )))
                                        .child(status_pill(status_label, dot_tone, cx)),
                                )
                                .child(btn(
                                    format!("loopback-srv-approve-{ix}"),
                                    pick(is_approved, "Approved", "Approve Endpoint"),
                                    if is_approved {
                                        Btn::Ghost
                                    } else {
                                        Btn::Primary
                                    },
                                    is_approved || sess.locked || break_mode != BreakUiMode::Normal,
                                    cx.listener(move |this, _, _, cx| {
                                        let u = url_for_btn.clone();
                                        let k = kind_for_btn.clone();
                                        this.mutate_engines_config_async(
                                            move |c| {
                                                let Some(canon) =
                                                    canonicalize_loopback_to_numeric(&u)
                                                else {
                                                    return Err("Refused non-loopback URL.".into());
                                                };
                                                c.approved_server_url = Some(canon.clone());
                                                c.approved_server_kind = Some(k.clone());
                                                Ok(format!(
                                                    "Approved {k} ({canon}). Enable routing above \
                                                     when ready."
                                                ))
                                            },
                                            cx,
                                        );
                                    }),
                                )),
                        )
                        .child(quiet_value(
                            format!("{models_preview}{ev_part}{ctx_part}"),
                            cx,
                        ))
                        .when(
                            !srv.capability_badges.is_empty() || !srv.caveat_badges.is_empty(),
                            |c| {
                                c.child(
                                    wrap_bar()
                                        .gap_1()
                                        .children(srv.capability_badges.iter().map(|cap| {
                                            status_pill(cap.clone(), NoticeTone::InfoBlue, cx)
                                        }))
                                        .children(srv.caveat_badges.iter().map(|cav| {
                                            let tone = if cav.contains("RAM-Only") {
                                                NoticeTone::LiveGreen
                                            } else {
                                                NoticeTone::SecurityOrange
                                            };
                                            status_pill(cav.clone(), tone, cx)
                                        })),
                                )
                            },
                        )
                        .child(quiet_value(srv.locality_note, cx))
                        .into_any_element(),
                );
            }
        }

        // Custom loopback endpoint input (for oMLX, mlx-exl3, custom ports).
        let custom_inp_c = custom_inp.clone();
        server_rows.push(
            col()
                .child(input_bar(
                    "local-engines-custom-input",
                    custom_inp.as_ref(),
                    btn(
                        "local-engines-custom-add",
                        "Add Endpoint",
                        Btn::Ghost,
                        sess.locked || break_mode != BreakUiMode::Normal,
                        cx.listener(move |this, _, _, cx| {
                            let raw = read_input_trimmed(&custom_inp_c, cx);
                            let trimmed = raw.trim_end_matches('/');
                            let normalized = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
                            let Some(canon) = canonicalize_loopback_to_numeric(normalized) else {
                                this.update_local_ui(cx, |s| {
                                    s.engines.config_notice = None;
                                    s.engines.config_error = Some(
                                        "Refused non-loopback URL. Use plain \
                                         http://127.0.0.1:<port> or http://[::1]:<port>."
                                            .into(),
                                    );
                                });
                                return;
                            };
                            this.mutate_engines_config_async(
                                move |c| {
                                    if c.custom_endpoints.contains(&canon) {
                                        return Ok(format!("{canon} is already saved."));
                                    }
                                    if c.custom_endpoints.len() >= MAX_CUSTOM_ENDPOINTS {
                                        return Err(format!(
                                            "Maximum of {MAX_CUSTOM_ENDPOINTS} custom endpoints reached."
                                        ));
                                    }
                                    c.custom_endpoints.push(canon.clone());
                                    Ok(format!(
                                        "Saved custom loopback endpoint {canon}. Click Refresh \
                                         Servers to probe it."
                                    ))
                                },
                                cx,
                            );
                        }),
                    ),
                ))
                .when(!cfg.custom_endpoints.is_empty(), |el| {
                    el.child(wrap_bar().gap_1().children(
                        cfg.custom_endpoints.iter().enumerate().map(|(ix, ep)| {
                            let ep_rm = ep.clone();
                            btn(
                                format!("local-engines-custom-rm-{ix}"),
                                format!("{ep} ×"),
                                Btn::Ghost,
                                sess.locked || break_mode != BreakUiMode::Normal,
                                cx.listener(move |this, _, _, cx| {
                                    let target = ep_rm.clone();
                                    this.mutate_engines_config_async(
                                        move |c| {
                                            c.custom_endpoints.retain(|u| u != &target);
                                            Ok(format!("Removed {target}."))
                                        },
                                        cx,
                                    );
                                }),
                            )
                        }),
                    ))
                })
                .into_any_element(),
        );

        col()
            .child(grouped_rows("studio-local-servers-group", server_rows, cx))
            .child(self.render_managed_mlx_section(sess.locked, fixture, break_mode, cx))
            .into_any_element()
    }

    fn collect_mlx_model_picks(
        ui: &crate::spheres::local::state::LocalUiState,
    ) -> Vec<(String, String, u64)> {
        let mut seen = BTreeSet::new();
        ui.studio_imported_models
            .iter()
            .filter(|m| m.format.eq_ignore_ascii_case("mlx"))
            .map(|m| (m.display_name.clone(), m.path.clone(), m.total_bytes))
            .chain(
                ui.studio_pinned_store
                    .artifacts
                    .iter()
                    .filter(|a| a.format == ArtifactFormat::MlxSnapshot)
                    .filter_map(|a| {
                        let p = a.local_dir.clone().or_else(|| match &a.provenance {
                            ArtifactProvenance::LocalFile { path } => Some(path.clone()),
                            _ => None,
                        })?;
                        let bytes = a.resource_estimate.download_bytes_known.unwrap_or(0);
                        Some((a.display_name.clone(), p, bytes))
                    }),
            )
            .filter(|(_, path, _)| !path.is_empty() && seen.insert(path.clone()))
            .take(6)
            .collect()
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn render_managed_mlx_section(
        &self,
        locked: bool,
        fixture: bool,
        break_mode: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let probing = break_mode == BreakUiMode::Normal && ui.engines.mlx_probing;
        let det = if break_mode == BreakUiMode::Normal {
            ui.engines.mlx_detection.clone()
        } else {
            MlxDetectionReport::default()
        };
        let selected_kind = ui.engines.mlx_selected_kind;
        let phase = if break_mode == BreakUiMode::Normal {
            ui.engines.mlx_phase.clone()
        } else {
            ManagedMlxPhase::Stopped
        };
        let err = if break_mode == BreakUiMode::Normal {
            ui.engines.mlx_error.clone()
        } else {
            None
        };
        let model_inp = ui.engines.inputs.mlx_model_path.clone();
        let mlx_picks: Vec<(String, String)> = if break_mode == BreakUiMode::Normal {
            Self::collect_mlx_model_picks(ui)
                .into_iter()
                .map(|(n, p, _)| (n, p))
                .collect()
        } else {
            Vec::new()
        };
        let active_bin = det.binaries.iter().find(|b| b.kind == selected_kind);
        let is_running = matches!(
            phase,
            ManagedMlxPhase::Starting { .. } | ManagedMlxPhase::Running { .. }
        );
        let can_start = !locked
            && !fixture
            && break_mode == BreakUiMode::Normal
            && !is_running
            && active_bin.is_some_and(|b| b.pin_error.is_none());

        let (status_badge, status_tone, status_detail) = match &phase {
            ManagedMlxPhase::Stopped => (
                "Stopped",
                NoticeTone::Neutral,
                "Strictly bound to an ephemeral 127.0.0.1 port with offline env and Seatbelt \
                 confinement. Stops automatically on Lock, Sleep, or window close."
                    .to_string(),
            ),
            ManagedMlxPhase::Starting {
                kind,
                model_label,
                stage,
                ..
            } => (
                "Starting",
                NoticeTone::SecurityOrange,
                format!("{} · {model_label} · {stage}", kind.label()),
            ),
            ManagedMlxPhase::Running {
                kind,
                base_url,
                pid,
                served_model_id,
                health,
                last_checked,
                ..
            } => (
                if health == "ready" {
                    "Running"
                } else {
                    "Degraded"
                },
                if health == "ready" {
                    NoticeTone::LiveGreen
                } else {
                    NoticeTone::SecurityOrange
                },
                format!(
                    "{} (PID {pid}) · {base_url} · model {served_model_id} · health: {health} \
                     (checked {last_checked})",
                    kind.label()
                ),
            ),
            ManagedMlxPhase::Failed(msg) => ("Failed", NoticeTone::ErrorRed, msg.clone()),
        };

        let mut rows: Vec<AnyElement> = vec![
            action_row(
                "Managed Apple Silicon Runtime (mlx-serve / oMLX)",
                status_detail,
                (
                    "mlx-runtime-detect-btn",
                    pick(probing, "Detecting…", "Detect Runtimes"),
                    Btn::Ghost,
                    probing || locked || fixture || break_mode != BreakUiMode::Normal,
                ),
                cx.listener(|this, _, _, cx| this.trigger_mlx_detection(cx)),
                cx,
            ),
            row_sub(
                "Runtime Engine & Installation Status",
                if fixture && break_mode == BreakUiMode::Normal {
                    "Offline fixture mode active — host runtime detection is skipped.".into()
                } else if let Some(b) = active_bin {
                    if let Some(pe) = &b.pin_error {
                        format!("{} — blocked: {pe}", b.path.display())
                    } else {
                        format!("Installed · {} · {}", b.source_label, b.path.display())
                    }
                } else if ui.engines.mlx_probed && break_mode == BreakUiMode::Normal {
                    format!(
                        "{} not installed (checked Cloak runtime-packs, runtimes, Homebrew, and \
                         ~/.local/bin; unverified symlinks skipped).",
                        selected_kind.label()
                    )
                } else {
                    "Not checked yet (click Detect Runtimes).".into()
                },
                row_wrap()
                    .child(status_pill(status_badge, status_tone, cx))
                    .child(btn(
                        "mlx-kind-serve",
                        "mlx-serve",
                        if selected_kind == ManagedMlxKind::MlxServe {
                            Btn::Primary
                        } else {
                            Btn::Ghost
                        },
                        is_running || locked || break_mode != BreakUiMode::Normal,
                        cx.listener(|this, _, _, cx| {
                            this.update_local_ui(cx, |s| {
                                s.engines.mlx_selected_kind = ManagedMlxKind::MlxServe;
                                s.engines.mlx_error = None;
                            });
                        }),
                    ))
                    .child(btn(
                        "mlx-kind-omlx",
                        "oMLX",
                        if selected_kind == ManagedMlxKind::Omlx {
                            Btn::Primary
                        } else {
                            Btn::Ghost
                        },
                        is_running || locked || break_mode != BreakUiMode::Normal,
                        cx.listener(|this, _, _, cx| {
                            this.update_local_ui(cx, |s| {
                                s.engines.mlx_selected_kind = ManagedMlxKind::Omlx;
                                s.engines.mlx_error = None;
                            });
                        }),
                    )),
                cx,
            ),
        ];

        if !det.skipped_symlinks.is_empty() {
            rows.push(
                quiet_value(
                    format!(
                        "Skipped symlinked runtime paths: {}",
                        det.skipped_symlinks.join(", ")
                    ),
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(msg) = err {
            rows.push(bordered_alert_card(
                Some("mlx-runtime-err"),
                NoticeTone::ErrorRed,
                "Managed Runtime Error",
                "mlx-runtime-err-text",
                msg,
                None,
                cx,
            ));
        }
        let controls = row_wrap()
            .child(btn(
                "mlx-model-browse-btn",
                "Choose Folder…",
                Btn::Ghost,
                locked || is_running || break_mode != BreakUiMode::Normal,
                cx.listener(|this, _, window, cx| this.pick_mlx_model_folder(window, cx)),
            ))
            .child(btn(
                "mlx-runtime-start-btn",
                "Start",
                Btn::Primary,
                !can_start,
                cx.listener(|this, _, _, cx| this.start_managed_mlx_runtime(cx)),
            ))
            .child(btn(
                "mlx-runtime-stop-btn",
                "Stop",
                Btn::Danger,
                !is_running,
                cx.listener(|this, _, _, cx| {
                    this.update_local_ui(cx, |s| s.engines.stop_managed_mlx());
                }),
            ))
            .when(matches!(phase, ManagedMlxPhase::Running { .. }), |bar| {
                bar.child(btn(
                    "mlx-runtime-health-btn",
                    "Check Health",
                    Btn::Ghost,
                    locked || fixture || break_mode != BreakUiMode::Normal,
                    cx.listener(|this, _, _, cx| this.check_managed_mlx_health_now(cx)),
                ))
            });
        rows.push(
            input_bar("mlx-model-path-input", model_inp.as_ref(), controls).into_any_element(),
        );
        if !mlx_picks.is_empty() {
            let inp_c = model_inp.clone();
            rows.push(
                wrap_bar()
                    .gap_1()
                    .children(mlx_picks.into_iter().enumerate().map(|(ix, (name, path))| {
                        let slot = inp_c.clone();
                        btn(
                            format!("mlx-quick-pick-{ix}"),
                            middle_truncate(&name, 30),
                            Btn::Ghost,
                            is_running || locked || break_mode != BreakUiMode::Normal,
                            cx.listener(move |_, _, window, cx| {
                                if let Some(s) = slot.as_ref() {
                                    let p = path.clone();
                                    s.update(cx, |st, cx| st.set_value(p, window, cx));
                                }
                            }),
                        )
                    }))
                    .into_any_element(),
            );
        }
        grouped_rows("studio-mlx-managed-group", rows, cx).into_any_element()
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    fn render_managed_mlx_section(
        &self,
        _locked: bool,
        _fixture: bool,
        _break_mode: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = vec![kv_sub(
            "Managed Runtime (mlx-serve / oMLX)",
            "Managed mlx-serve and oMLX runtimes require Apple Silicon macOS (arm64). \
             Use Ollama, LM Studio, llama-server, vLLM, or SGLang above on this host.",
            "Apple Silicon macOS only",
            cx,
        )];
        grouped_rows("studio-mlx-managed-group", rows, cx).into_any_element()
    }

    // ========================================================================
    // 11. UI Rendering: Unsloth / MLX LoRA Fine-Tuning Studio
    // ========================================================================

    pub(crate) fn render_lora_studio_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let sess = self.session.read(cx).clone();
        let fixture = self.service.is_fixture_mode();
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let break_mode = self.break_ui_mode(cx);
        let probing = break_mode == BreakUiMode::Normal && ui.engines.lora_probing;
        let toolchain = if break_mode == BreakUiMode::Normal {
            ui.engines.lora_toolchain.clone()
        } else {
            LoraToolchainReport {
                probed: true,
                gpu_backend: "Preview GPU".to_owned(),
                ram_gib: 32,
                summary: format!(
                    "Preview mode ({}) — host toolchain probing and disk access disabled.",
                    break_mode.label()
                ),
                ..LoraToolchainReport::default()
            }
        };
        let ds_inp = ui.engines.inputs.lora_dataset_path.clone();
        let ds_raw = read_input_trimmed(&ds_inp, cx);
        let ds_loading = break_mode == BreakUiMode::Normal && ui.engines.lora_dataset_loading;
        let ds_preview = if break_mode == BreakUiMode::Normal {
            ui.engines.matching_dataset_preview(&ds_raw).cloned()
        } else {
            None
        };
        let (ds_error, jobs, jobs_err, action_notice, action_err, run) =
            if break_mode == BreakUiMode::Normal {
                (
                    ui.engines.lora_dataset_error.clone(),
                    ui.engines.lora_jobs.clone(),
                    ui.engines.lora_jobs_error.clone(),
                    ui.engines.lora_action_notice.clone(),
                    ui.engines.lora_action_error.clone(),
                    ui.engines.lora_run.clone(),
                )
            } else {
                (None, Vec::new(), None, None, None, LoraRunView::default())
            };
        let base_inp = ui.engines.inputs.lora_base_model.clone();
        let out_inp = ui.engines.inputs.lora_output_dir.clone();
        let rank_inp = ui.engines.inputs.lora_rank.clone();
        let alpha_inp = ui.engines.inputs.lora_alpha.clone();
        let epochs_inp = ui.engines.inputs.lora_epochs.clone();
        let lr_inp = ui.engines.inputs.lora_lr.clone();

        let local_model_picks: Vec<(String, String, u64)> = if break_mode == BreakUiMode::Normal {
            Self::collect_mlx_model_picks(ui)
        } else {
            Vec::new()
        };

        let (form_vals, form_res) = self.read_validated_lora_form(cx);
        let form_errors = match &form_res {
            Ok(_) => Vec::new(),
            Err(e) => e.clone(),
        };
        let selected_base = read_input_trimmed(&base_inp, cx);
        let selected_bytes = local_model_picks
            .iter()
            .find(|(_, p, _)| p == &selected_base)
            .map(|(_, _, b)| *b)
            .filter(|&b| b > 0);
        let ram_gib = if toolchain.ram_gib > 0 {
            toolchain.ram_gib
        } else {
            detect_system_memory_gib()
                .unwrap_or(16)
                .min(u32::MAX as u64) as u32
        };
        let fit_plan: AppleSiliconLoraPlan = estimate_apple_silicon_lora_plan(
            selected_bytes.unwrap_or(4 * GIB),
            4096,
            (ram_gib as u64).saturating_mul(GIB),
            0,
            form_vals.rank,
            1,
            4,
        );
        let (tc_badge, tc_tone) = if toolchain.active_runner.is_some() {
            ("Toolchain ready", NoticeTone::LiveGreen)
        } else if toolchain.probed {
            ("Not installed", NoticeTone::SecurityOrange)
        } else {
            ("Not checked", NoticeTone::Neutral)
        };
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let remote_blocked = form_res
            .as_ref()
            .is_ok_and(|f| !f.is_local_model && !online_ok);
        let schema_incompat_msg = toolchain.active_runner.and_then(|r| {
            ds_preview
                .as_ref()
                .and_then(|p| schema_incompatibility_reason(r, p.schema_label))
        });
        let schema_incompatible = schema_incompat_msg.is_some();
        let can_save =
            form_res.is_ok() && !sess.locked && break_mode == BreakUiMode::Normal && !run.running;
        let can_start = can_save
            && !fixture
            && toolchain.active_runner.is_some()
            && !remote_blocked
            && !schema_incompatible;

        let mut rows: Vec<AnyElement> = vec![
            section_sub(
                "Unsloth & MLX LoRA Fine-Tuning Studio",
                "Validate local datasets from Local → Recipes, estimate memory fit, export \
                 reproducible configs, or train locally when an optional toolchain is installed.",
                cx,
            )
            .into_any_element(),
            row_sub(
                "Local Toolchain & Hardware Fit",
                format!(
                    "{} · Python: {} · unsloth: {} · mlx_lm: {} · torch: {}",
                    if toolchain.summary.is_empty() {
                        "Click Check Toolchain to inspect Python, Unsloth, and mlx_lm."
                    } else {
                        toolchain.summary.as_str()
                    },
                    toolchain.python_version.as_deref().unwrap_or("missing"),
                    pick(toolchain.has_unsloth, "yes", "no"),
                    pick(toolchain.has_mlx_lm, "yes", "no"),
                    pick(toolchain.has_torch, "yes", "no"),
                ),
                row_wrap()
                    .child(status_pill(tc_badge, tc_tone, cx))
                    .child(btn(
                        "lora-probe-toolchain-btn",
                        pick(probing, "Checking…", "Check Toolchain"),
                        Btn::Ghost,
                        probing || sess.locked || break_mode != BreakUiMode::Normal,
                        cx.listener(|this, _, _, cx| this.trigger_lora_toolchain_probe(cx)),
                    )),
                cx,
            ),
            kv_sub(
                format!(
                    "Memory Fit Estimate ({})",
                    selected_bytes.map_or_else(
                        || "4 GB placeholder".into(),
                        |b| format!("{} weights", format_bytes(b))
                    )
                ),
                format!(
                    "{} · Weights {} · LoRA {} · AdamW {} · Activations {}",
                    fit_plan.summary,
                    format_bytes(fit_plan.base_weights_bytes),
                    format_bytes(fit_plan.lora_adapters_bytes),
                    format_bytes(fit_plan.optimizer_states_bytes),
                    format_bytes(fit_plan.activations_kv_bytes),
                ),
                pick(fit_plan.fits, "Fits", "Tight"),
                cx,
            ),
        ];

        // Base model input + quick-picks
        let base_inp_c = base_inp.clone();
        rows.push(
            col()
                .child(quiet_value("Base Model (local folder or HF repo ID)", cx))
                .child(input_bar(
                    "lora-base-model-input",
                    base_inp.as_ref(),
                    quiet_value("", cx),
                ))
                .when(!local_model_picks.is_empty(), |el| {
                    el.child(
                        wrap_bar()
                            .gap_1()
                            .children(local_model_picks.iter().enumerate().map(
                                |(ix, (name, path, _))| {
                                    let slot = base_inp_c.clone();
                                    let p = path.clone();
                                    btn(
                                        format!("lora-base-pick-{ix}"),
                                        middle_truncate(name, 28),
                                        Btn::Ghost,
                                        run.running
                                            || sess.locked
                                            || break_mode != BreakUiMode::Normal,
                                        cx.listener(move |_, _, window, cx| {
                                            if let Some(s) = slot.as_ref() {
                                                s.update(cx, |st, cx| {
                                                    st.set_value(p.clone(), window, cx)
                                                });
                                            }
                                        }),
                                    )
                                },
                            )),
                    )
                })
                .into_any_element(),
        );

        // Dataset JSONL picker + inspect + preview
        let ds_inp_c = ds_inp.clone();
        rows.push(
            col()
                .child(quiet_value(
                    "Dataset JSONL (ChatML / ShareGPT / DPO / GRPO)",
                    cx,
                ))
                .child(input_bar(
                    "lora-dataset-path-input",
                    ds_inp.as_ref(),
                    row_wrap()
                        .child(btn(
                            "lora-pick-jsonl-btn",
                            "Choose JSONL…",
                            Btn::Ghost,
                            run.running || sess.locked || break_mode != BreakUiMode::Normal,
                            cx.listener(|this, _, window, cx| {
                                this.pick_lora_dataset(false, window, cx)
                            }),
                        ))
                        .child(btn(
                            "lora-pick-dir-btn",
                            "Choose Folder…",
                            Btn::Ghost,
                            run.running || sess.locked || break_mode != BreakUiMode::Normal,
                            cx.listener(|this, _, window, cx| {
                                this.pick_lora_dataset(true, window, cx)
                            }),
                        ))
                        .child(btn(
                            "lora-inspect-ds-btn",
                            pick(ds_loading, "Inspecting…", "Preview"),
                            Btn::Ghost,
                            ds_loading
                                || run.running
                                || sess.locked
                                || break_mode != BreakUiMode::Normal,
                            cx.listener(move |this, _, _, cx| {
                                let raw = read_input_trimmed(&ds_inp_c, cx);
                                if !raw.is_empty() {
                                    this.inspect_lora_dataset_path(expand_tilde(&raw), cx);
                                }
                            }),
                        )),
                ))
                .into_any_element(),
        );
        if let Some(err) = ds_error {
            rows.push(bordered_alert_card(
                Some("lora-ds-err"),
                NoticeTone::ErrorRed,
                "Dataset Error",
                "lora-ds-err-text",
                err,
                None,
                cx,
            ));
        }
        if let Some(ref prev) = ds_preview {
            let cap_note = if prev.row_count_capped { "+" } else { "" };
            let bad_note = if prev.invalid_lines > 0 {
                format!(" · {} invalid lines skipped", prev.invalid_lines)
            } else {
                String::new()
            };
            let split_note = if prev.has_valid_split {
                " · valid.jsonl present"
            } else {
                ""
            };
            let excerpt = if prev.excerpt_lines.is_empty() {
                "(no valid JSON object rows)".to_string()
            } else {
                prev.excerpt_lines.join("\n")
            };
            rows.push(
                card_box("lora-ds-preview-card", cx)
                    .child(section_heading_xs(format!(
                        "{} · {}{cap_note} {} · {}{split_note}{bad_note}",
                        prev.schema_label,
                        prev.row_count,
                        pick(prev.row_count == 1, "row", "rows"),
                        format_bytes(prev.file_bytes)
                    )))
                    .child(quiet_value(
                        format!(
                            "Source: {} ({})",
                            middle_truncate(&prev.selected_path.display().to_string(), 64),
                            if prev.is_directory {
                                "directory → train.jsonl"
                            } else {
                                "single JSONL file"
                            }
                        ),
                        cx,
                    ))
                    .child(selectable_mono("lora-ds-excerpt", excerpt, cx))
                    .into_any_element(),
            );
        }

        // Hyperparameters (rank / alpha / epochs / LR) + output dir
        let mk_num_field =
            |id: &'static str, lbl: &'static str, slot: &Option<Entity<InputState>>, cx: &App| {
                col()
                    .w(px(110.))
                    .min_w(px(90.))
                    .child(quiet_value(lbl, cx))
                    .when_some(slot.as_ref(), |el, inp| {
                        el.child(Input::new(inp).id(id).w_full())
                    })
            };
        let (r_c, a_c, e_c, l_c) = (
            rank_inp.clone(),
            alpha_inp.clone(),
            epochs_inp.clone(),
            lr_inp.clone(),
        );
        rows.push(
            col()
                .child(
                    wrap_bar()
                        .gap_2()
                        .child(mk_num_field("lora-rank-in", "Rank (4–128)", &rank_inp, cx))
                        .child(mk_num_field(
                            "lora-alpha-in",
                            "Alpha (1–512)",
                            &alpha_inp,
                            cx,
                        ))
                        .child(mk_num_field(
                            "lora-epochs-in",
                            "Epochs (1–20)",
                            &epochs_inp,
                            cx,
                        ))
                        .child(mk_num_field("lora-lr-in", "LR (1e-6–1e-2)", &lr_inp, cx)),
                )
                .child(
                    wrap_bar()
                        .gap_1()
                        .child(quiet_value(
                            format!("Derived mlx_lm iters: {}", form_vals.computed_iters),
                            cx,
                        ))
                        .children(
                            [
                                ("r=8 / α=16", "8", "16", "2", "1e-4"),
                                ("r=16 / α=32", "16", "32", "3", "2e-4"),
                                ("r=32 / α=64", "32", "64", "3", "1e-4"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(ix, (lbl, rv, av, ev, lv))| {
                                let (rs, as_, es, ls) =
                                    (r_c.clone(), a_c.clone(), e_c.clone(), l_c.clone());
                                btn(
                                    format!("lora-preset-{ix}"),
                                    lbl,
                                    Btn::Ghost,
                                    run.running || sess.locked || break_mode != BreakUiMode::Normal,
                                    cx.listener(move |_, _, window, cx| {
                                        for (slot, val) in
                                            [(&rs, rv), (&as_, av), (&es, ev), (&ls, lv)]
                                        {
                                            if let Some(inp) = slot.as_ref() {
                                                let v = val.to_owned();
                                                inp.update(cx, |st, cx| {
                                                    st.set_value(v, window, cx)
                                                });
                                            }
                                        }
                                    }),
                                )
                            }),
                        ),
                )
                .child(quiet_value(
                    "Adapter Output Dir (inside Cloak data dir)",
                    cx,
                ))
                .child(input_bar(
                    "lora-output-dir-input",
                    out_inp.as_ref(),
                    quiet_value("", cx),
                ))
                .into_any_element(),
        );

        if form_vals.alpha < form_vals.rank && form_errors.is_empty() {
            rows.push(
                quiet_value(
                    "Note: alpha is smaller than rank (standard default is alpha = 2 × rank).",
                    cx,
                )
                .into_any_element(),
            );
        }
        if !form_errors.is_empty() {
            rows.push(bordered_alert_card(
                Some("lora-validation-err"),
                NoticeTone::SecurityOrange,
                "Check Training Configuration",
                "lora-validation-err-text",
                form_errors.join("\n"),
                None,
                cx,
            ));
        }
        if remote_blocked {
            rows.push(bordered_alert_card(
                Some("lora-remote-blocked"),
                NoticeTone::SecurityOrange,
                "Remote Base Model Blocked",
                "lora-remote-blocked-text",
                "Switch to Private cloud (with Offline Session off) or pick a local non-symlink \
                 model folder before starting training."
                    .into(),
                None,
                cx,
            ));
        }
        if let Some(reason) = schema_incompat_msg {
            rows.push(bordered_alert_card(
                Some("lora-schema-warn"),
                NoticeTone::SecurityOrange,
                "Dataset Schema Notice",
                "lora-schema-warn-text",
                reason.into(),
                None,
                cx,
            ));
        }

        // Primary actions: Start Training / Stop / Save Config
        let start_label = match toolchain.active_runner {
            Some(r) => format!("Start Training ({})", r.label()),
            None => "Start Training".into(),
        };
        let setup_note: String = if toolchain.active_runner.is_none() {
            "Install Unsloth toolchain to run local fine-tuning. \
             Save Config writes lora_config.yaml, unsloth_recipe.json, and a durable job record \
             without simulating progress."
                .into()
        } else {
            "Saves lora_config.yaml + unsloth_recipe.json, appends a durable record to \
             lora-jobs.json, and streams live stdout/stderr."
                .into()
        };
        rows.push(row_sub(
            "Run or Export Training Plan",
            setup_note,
            row_wrap()
                .child(btn(
                    "lora-save-config-btn",
                    "Save Config / Recipe",
                    Btn::Ghost,
                    !can_save,
                    cx.listener(|this, _, _, cx| this.save_lora_config_only(cx)),
                ))
                .child(btn(
                    "lora-copy-cli-btn",
                    "Copy CLI",
                    Btn::Ghost,
                    form_res.is_err() || sess.locked || break_mode != BreakUiMode::Normal,
                    cx.listener({
                        let data_dir = self.service.data_dir();
                        let active_runner = toolchain.active_runner;
                        let active_schema = ds_preview.as_ref().map(|p| p.schema_label);
                        let cli_cmd = form_res
                            .as_ref()
                            .map(|f| {
                                format_reproducible_lora_cli(
                                    &data_dir,
                                    f,
                                    active_runner,
                                    active_schema,
                                )
                            })
                            .unwrap_or_default();
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cli_cmd.clone()));
                            this.update_local_ui(cx, |s| {
                                s.engines.lora_action_notice =
                                    Some("Copied reproducible LoRA CLI command.".into());
                            });
                        }
                    }),
                ))
                .when(!run.running, |bar| {
                    bar.child(btn(
                        "lora-start-train-btn",
                        start_label,
                        Btn::Primary,
                        !can_start,
                        cx.listener(|this, _, _, cx| this.start_lora_training_run(cx)),
                    ))
                })
                .when(run.running, |bar| {
                    bar.child(act_btn(
                        "lora-stop-train-btn",
                        "Stop Training",
                        Btn::Danger,
                        cx.listener(|this, _, _, cx| this.stop_lora_training_run(cx)),
                    ))
                }),
            cx,
        ));

        if let Some(err) = action_err {
            rows.push(bordered_alert_card(
                Some("lora-action-err"),
                NoticeTone::ErrorRed,
                "LoRA Action Error",
                "lora-action-err-text",
                err,
                None,
                cx,
            ));
        }
        if let Some(note) = action_notice {
            rows.push(bordered_alert_card(
                Some("lora-action-notice"),
                NoticeTone::Neutral,
                "LoRA Studio",
                "lora-action-notice-text",
                note,
                None,
                cx,
            ));
        }

        // Live training status & log tail
        if run.running || run.status_line.is_some() || !run.log_tail.is_empty() {
            let metric_line = run.latest_metric.as_ref().map(|m| {
                let mut parts = vec![format!("Iter {}/{}", m.iter, run.total_iters)];
                if let Some(tl) = m.train_loss.filter(|v| v.is_finite()) {
                    parts.push(format!("train loss {tl:.4}"));
                }
                if let Some(vl) = m.val_loss.filter(|v| v.is_finite()) {
                    parts.push(format!("val loss {vl:.4}"));
                }
                if let Some(tps) = m.tokens_per_sec.filter(|v| v.is_finite()) {
                    parts.push(format!("{tps:.1} tok/s"));
                }
                if let Some(eta) = m.eta_seconds {
                    parts.push(format!("ETA {eta}s"));
                }
                parts.join(" · ")
            });
            let logs = run.log_tail.iter().cloned().collect::<Vec<_>>().join("\n");
            rows.push(
                card_box("lora-live-run-card", cx)
                    .child(section_heading_xs(format!(
                        "{} — {}",
                        run.runner_label.unwrap_or("LoRA Runner"),
                        run.status_line.as_deref().unwrap_or("Active")
                    )))
                    .when_some(metric_line, |c, ml| c.child(quiet_value(ml, cx)))
                    .when(!logs.is_empty(), |c| {
                        c.child(inset_text_box(logs, false, cx))
                    })
                    .into_any_element(),
            );
        }

        // Durable job records (`<data_dir>/lora-jobs.json`, strictly read-only on load)
        if let Some(err) = jobs_err {
            rows.push(bordered_alert_card(
                Some("lora-jobs-err"),
                NoticeTone::ErrorRed,
                "Saved LoRA Jobs Issue",
                "lora-jobs-err-text",
                err,
                None,
                cx,
            ));
        }
        if !jobs.is_empty() {
            rows.push(
                quiet_value(
                    format!(
                        "Saved LoRA Jobs (lora-jobs.json · {})",
                        human_plural(jobs.len(), "record", "records")
                    ),
                    cx,
                )
                .into_any_element(),
            );
            for (ix, job) in jobs.into_iter().take(10).enumerate() {
                let is_live = run.running && run.job_id.as_deref() == Some(job.job_id.as_str());
                let display_status = if job.status == "running" && !is_live {
                    "running (prior session)"
                } else {
                    job.status.as_str()
                };
                let short_id: String = job.job_id.chars().take(8).collect();
                rows.push(
                    div()
                        .id(format!("lora-job-row-{ix}"))
                        .child(kv_sub(
                            format!(
                                "{short_id} · {}",
                                middle_truncate(&job.spec.model_repo_or_path, 48)
                            ),
                            format!(
                                "r={} · {} iters · lr {:.1e} · out {}",
                                job.spec.lora_rank,
                                job.spec.iters,
                                job.spec.learning_rate,
                                middle_truncate(&job.spec.adapter_out_dir, 48)
                            ),
                            display_status.to_string(),
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }

        grouped_rows("studio-lora-finetune-group", rows, cx).into_any_element()
    }
}
