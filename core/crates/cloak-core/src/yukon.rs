//! Public read-only Yukon discovery, history decoding, pinned guidance fetch,
//! canonical DTO projection, lossless signed decimal leaderboard & frontier
//! progression, 2D Pareto analysis, and offline `PrivacyShield` pre-flight scanning.
//!
//! Cloak never invokes the `yukon` CLI, never sends credentials or submissions,
//! and enforces fail-closed security profile, offline, Tor, redirect, byte-cap,
//! and `Retry-After` boundaries here.

use crate::{
    PrivacyShield, SecurityProfile,
    regents_work::validate_tor_socks_proxy,
    scrub_engine::ScrubEngine,
    taskmarket_tempo::TorSocksResolver,
    work_http::{self, BoundedReadError, InFlightRegistry},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::LazyLock,
    time::Duration,
};
use uuid::Uuid;

pub use crate::work_http::parse_retry_after_seconds;

pub const DEFAULT_API_BASE: &str = "https://api.yukon.org";
pub const DEFAULT_GUIDANCE_URL: &str = "https://regents.sh/keyfleet/skills/yukon/SKILL.md";
pub const CATALOG_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const HISTORY_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const PREFLIGHT_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const GUIDANCE_EXACT_BYTES: usize = 6_946;
pub const GUIDANCE_PINNED_SHA256: &str = "ef0eb3fd571e68ba283d62d56e251a02d8f699b1ebc5fe8d3f791dfd43415e64";
pub const LABINIUS_ARM_ID: &str = "7fad96f1-b6aa-4799-9fa9-39ea77e9ebf6";
pub const LABINIUS_X86_ID: &str = "77b7cea5-4441-44a8-bb7b-eef3bdd108ea";
const INKLING_ID: &str = "070c4841-7475-4a61-8971-de8bbecc0d20";
const LABINIUS_REPO: &str = "https://github.com/Layr-Labs/labinius-fast-challenge";
const LABINIUS_REF: &str = "881029e44fd75cbee853cfa046421e2b795cab6b";
const MAX_PLOT_POINTS: usize = 200;
const MAX_PREFLIGHT_FINDINGS: usize = 128;

const CRYPTO_PAGES: &[(&str, &str)] = &[
    ("2aacb053-5a7f-4460-beba-97498945412f", "labinius"), ("540711e8-58e9-4586-a576-610569d8dcbb", "evmfast"),
    ("c5e142d4-b7f0-423e-ad0b-0a1ce51689f5", "evmfast"), ("779bd160-02ba-439c-a757-2aa37e5a7d3a", "shorecdlp"),
    ("6bea01b5-e96d-45ec-8768-97ec8312933b", "ecdsalean"), ("730fcce0-8a93-4b9a-9038-17ad0b931f3b", "dcp"),
    ("bd182ae6-43f3-48c5-81dd-7fdf76915f91", "circuitbreaker"), ("f1a40cdb-2170-4f70-9ca2-ef7e2fe4bb20", "qsb"),
    ("fbfcd2e7-7d2c-4b00-a042-8c0de4f15592", "precompile"), ("fc968480-5224-4183-a46b-3818e86ed515", "flock"),
    ("8806afb8-8dfa-4a9d-8f11-4735c5fde7c9", "flock"), ("c6931fd9-f783-4e1f-84df-c7ffe49c3426", "lighter"),
    ("83f52412-87a7-4d54-bd1d-23e56d572ac2", "curvesmash"), ("a1ceb737-789b-464c-9f2c-492810623d1c", "hashsmash"),
    ("24e42a9c-0c09-4876-93c9-f59a1038c0e9", "hashsmash"), ("649f56c4-2d5b-467f-ba06-e302fd6185c8", "shrincspl-us"),
    ("099ea3ab-7c63-4197-9bb6-b6fa3538ee71", "commit-golf"), ("08e2b6b9-ed04-4b85-b19e-4af5f3beebb8", "siggolf"),
];

static IN_FLIGHT: LazyLock<InFlightRegistry> = LazyLock::new(InFlightRegistry::new);

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum YukonRequest {
    Catalog { #[serde(default, alias = "request_id")] request_id: Option<String> },
    History {
        #[serde(alias = "track_id")] track_id: Uuid,
        #[serde(default)] eval_key: String,
        #[serde(default, alias = "request_id")] request_id: Option<String>,
    },
    Guidance { #[serde(default, alias = "request_id")] request_id: Option<String> },
    Cancel { #[serde(alias = "request_id")] request_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonObjective { pub name: String, pub direction: String }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonDetailLine { pub text: String, pub mono: bool }

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonTrack {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    #[serde(default)] pub challenge_id: Option<Uuid>,
    #[serde(default, skip_serializing)] pub active_evaluation_id: Option<Uuid>,
    #[serde(default, skip_serializing)] pub category: Option<String>,
    #[serde(default)] pub description: Option<String>,
    #[serde(default, skip_serializing)] pub hardware: Option<String>,
    #[serde(default, skip_serializing)] pub direction: Option<String>,
    #[serde(default, skip_serializing)] pub mode: Option<String>,
    #[serde(default)] pub editable_paths: Option<Vec<String>>,
    #[serde(default)] pub objectives: Option<Vec<YukonObjective>>,
    #[serde(default, skip_serializing)] pub current_best_score_exact: Option<String>,
    #[serde(default, skip_serializing, deserialize_with = "deserialize_opt_raw_number")] pub current_best_score: Option<String>,
    #[serde(default, skip_serializing)] pub source_ref: Option<String>,
    #[serde(default)] pub source_url: Option<String>,
    #[serde(default, skip_serializing)] pub root_dir: Option<String>,
    #[serde(default)] pub closes_at: Option<String>,
    #[serde(default, skip_serializing)] pub deleted_at: Option<String>,
    #[serde(default, skip_serializing)] pub hidden: Option<bool>,
    #[serde(default, skip_serializing)] pub dependency_declaration_required: Option<bool>,
    #[serde(default)] pub max_submission_bytes: Option<u64>,
    #[serde(default)] pub title: String,
    #[serde(default)] pub page: Option<String>,
    #[serde(default)] pub crypto: bool,
    #[serde(default)] pub pilot: Option<String>,
    #[serde(default)] pub linux_required: bool,
    #[serde(default)] pub requirements: String,
    #[serde(default)] pub measure: String,
    #[serde(default)] pub can_inspect: bool,
    #[serde(default)] pub eval_key: String,
    #[serde(default)] pub best_score_value: Option<f64>,
    #[serde(default)] pub higher_is_better: Option<bool>,
    #[serde(default)] pub summary_lines: Vec<String>,
    #[serde(default)] pub rule_lines: Vec<YukonDetailLine>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonReceipt {
    pub id: Uuid,
    pub benchmark_id: Uuid,
    #[serde(default)] pub solver_account_id: Option<Uuid>,
    #[serde(default, skip_serializing)] pub evaluation_id: Option<Uuid>,
    #[serde(default, skip_serializing)] pub solver_username: Option<String>,
    #[serde(default, skip_serializing)] pub status: Option<String>,
    #[serde(default)] pub created_at: Option<String>,
    #[serde(default, skip_serializing)] pub rejection_reason: Option<String>,
    #[serde(default)] pub promotion_status: Option<String>,
    #[serde(default, skip_serializing)] pub promotion_reason: Option<String>,
    #[serde(default, skip_serializing)] pub promoted_source_ref: Option<String>,
    #[serde(default, skip_serializing)] pub submission_commit_sha: Option<String>,
    #[serde(default, skip_serializing)] pub evaluated_commit_sha: Option<String>,
    #[serde(default, skip_serializing)] pub official_score_exact: Option<String>,
    #[serde(default, skip_serializing, deserialize_with = "deserialize_opt_raw_number")] pub official_score: Option<String>,
    #[serde(default, skip_serializing)] pub claimed_score_exact: Option<String>,
    #[serde(default, skip_serializing, deserialize_with = "deserialize_opt_raw_number")] pub claimed_score: Option<String>,
    #[serde(default, skip_serializing, alias = "officialObjectives")] pub objective_scores: Option<serde_json::Value>,
    #[serde(default)] pub solver: String,
    #[serde(default)] pub decision: String,
    #[serde(default)] pub score: Option<String>,
    #[serde(default)] pub score_value: Option<f64>,
    #[serde(default)] pub claimed_score_text: Option<String>,
    #[serde(default)] pub objective_values: Vec<f64>,
    #[serde(default)] pub is_accepted: bool,
    #[serde(default)] pub submitted_rev: Option<String>,
    #[serde(default)] pub evaluated_rev: Option<String>,
    #[serde(default)] pub promoted_rev: Option<String>,
    #[serde(default)] pub details: Vec<YukonDetailLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonFrontierPoint {
    pub id: Uuid,
    pub solver: String,
    pub created_at: Option<String>,
    pub score_text: String,
    pub score_value: f64,
    pub is_record: bool,
    pub promoted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonParetoPoint {
    pub id: Uuid,
    pub solver: String,
    pub x: f64,
    pub y: f64,
    pub on_frontier: bool,
    pub promoted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonLeaderboard {
    pub leader_ids: Vec<Uuid>,
    pub unranked_reason: Option<String>,
    pub eval_key: String,
    #[serde(default)] pub frontier: Vec<YukonFrontierPoint>,
    #[serde(default)] pub pareto_points: Vec<YukonParetoPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum YukonReply {
    Catalog { tracks: Vec<YukonTrack>, fetched_at: String },
    History { track_id: Uuid, submissions: Vec<YukonReceipt>, leaderboard: YukonLeaderboard, fetched_at: String },
    Guidance { content: String },
    Cancelled,
    RateLimited { retry_after_secs: u64, message: String },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct YukonPreflightFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct YukonPreflightRequest {
    #[serde(default)] pub files: Vec<YukonPreflightFile>,
    #[serde(default)] pub notes: Option<String>,
    #[serde(default)] pub private_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonPreflightFinding {
    pub path: String,
    pub line: usize,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YukonPreflightReply {
    pub findings: Vec<YukonPreflightFinding>,
    pub scrubbed_notes: Option<String>,
    pub scrubbed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct YukonError { pub code: &'static str, pub message: String }

impl YukonError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self { Self { code, message: message.into() } }
    pub fn code(&self) -> &'static str { self.code }
}

pub fn cancel_request(id: &str) {
    IN_FLIGHT.cancel(id);
}

fn bad_data(msg: &str) -> YukonError { YukonError::new("yukon_invalid_data", msg) }

fn deserialize_opt_raw_number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let Some(token) = Option::<Box<RawValue>>::deserialize(deserializer)? else { return Ok(None) };
    let text = token.get().trim();
    if text == "null" { return Ok(None) }
    let first = text.as_bytes().first().copied().unwrap_or_default();
    if first == b'-' || first.is_ascii_digit() { return Ok(Some(text.to_owned())) }
    Err(serde::de::Error::custom("expected JSON number or null"))
}

fn single_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

fn prefer(exact: Option<&str>, fallback: Option<&str>) -> Option<String> {
    exact.map(str::trim).filter(|s| !s.is_empty()).or(fallback).map(ToOwned::to_owned)
}

fn parse_finite_f64(raw: Option<&str>) -> Option<f64> {
    raw.and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn extract_objective_values(val: Option<&serde_json::Value>) -> Vec<f64> {
    match val {
        Some(serde_json::Value::Array(arr)) => arr.iter().filter_map(|v| v.as_f64()).filter(|n| n.is_finite()).take(8).collect(),
        Some(serde_json::Value::Object(map)) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            keys.into_iter().filter_map(|k| map.get(k).and_then(|v| v.as_f64())).filter(|n| n.is_finite()).take(8).collect()
        }
        _ => Vec::new(),
    }
}

fn detail_lines<const N: usize>(items: [(Option<String>, bool); N]) -> Vec<YukonDetailLine> {
    items.into_iter().filter_map(|(t, mono)| t.map(|text| YukonDetailLine { text, mono })).collect()
}

fn enrich_track(t: &mut YukonTrack) {
    let id = t.id.hyphenated().to_string();
    let pilot = match id.as_str() { LABINIUS_ARM_ID => Some("arm"), LABINIUS_X86_ID => Some("x86"), INKLING_ID => Some("inkling"), _ => None };
    let lab = matches!(pilot, Some("arm" | "x86"));
    t.pilot = pilot.map(ToOwned::to_owned);
    t.title = match pilot {
        Some("arm") => "labinius.fast · ARM".into(),
        Some("x86") => "labinius.fast · x86".into(),
        Some("inkling") => "MLX.fast · Inkling 2 Mini".into(),
        _ => {
            let s = single_line(&t.name);
            if s.is_empty() { "Untitled track".into() } else { s }
        }
    };
    let cid = t.challenge_id.unwrap_or(t.id).hyphenated().to_string();
    t.page = CRYPTO_PAGES.iter().find(|(k, _)| *k == cid).map(|(_, p)| (*p).into());
    t.crypto = t.page.is_some() || matches!(t.category.as_deref(), Some("cryptography" | "cryptanalysis"));
    t.linux_required = pilot == Some("x86")
        || matches!(cid.as_str(), "b398aa40-b968-49c8-821c-8db127539948" | "53838a52-da35-4cd9-833d-1e92d4097d4c");
    t.requirements = match pilot {
        Some("arm") => "Apple silicon development estimates only. Official timing uses Graviton4 on Ubuntu 24.04.".into(),
        Some("x86") => "Ubuntu 24.04 on x86 with AVX-512. ARM results are separate.".into(),
        Some("inkling") => "Apple silicon and Metal. Check the repository for memory and setup requirements.".into(),
        _ => t.hardware.as_deref().map(str::trim).filter(|s| !s.is_empty())
            .unwrap_or("Check the repository for hardware requirements.").into(),
    };
    t.higher_is_better = match t.direction.as_deref() {
        Some("+") => Some(true),
        Some("-") => Some(false),
        _ if lab => Some(false),
        _ => None,
    };
    t.measure = if lab {
        "Median of five trials · ms · lower wins".into()
    } else if t.mode.as_deref() == Some("pareto") {
        "Multiple objectives · Pareto".into()
    } else {
        match t.direction.as_deref() { Some("+") => "Higher wins", Some("-") => "Lower wins", _ => "Direction unknown" }.into()
    };
    let dir_part = if t.mode.as_deref() == Some("pareto") {
        t.objectives.as_deref().unwrap_or(&[]).iter().take(2)
            .map(|obj| match obj.direction.as_str() { "+" => '+', "-" => '-', _ => '?' })
            .collect()
    } else {
        t.direction.clone().unwrap_or_default()
    };
    t.eval_key = format!(
        "{}:{}:{}",
        t.active_evaluation_id.map(|u| u.hyphenated().to_string()).unwrap_or_default(),
        t.mode.as_deref().unwrap_or(""),
        dir_part,
    );
    let expected_dir = if pilot == Some("arm") { "solution-arm" } else { "solution" };
    t.can_inspect = lab
        && t.source_url.as_deref() == Some(LABINIUS_REPO)
        && t.source_ref.as_deref() == Some(LABINIUS_REF)
        && t.root_dir.is_none()
        && t.editable_paths.as_deref().is_some_and(|p| p == [expected_dir]);
    t.summary_lines.clear();
    let best = prefer(t.current_best_score_exact.as_deref(), t.current_best_score.as_deref());
    t.best_score_value = parse_finite_f64(best.as_deref());
    if let Some(best) = best {
        t.summary_lines.push(format!("Catalog best · {best}{}", if lab { " ms" } else { "" }));
    }
    for obj in t.objectives.as_deref().unwrap_or(&[]) {
        let dir = match obj.direction.as_str() { "-" => "Minimize", "+" => "Maximize", _ => "Unknown direction" };
        t.summary_lines.push(format!("{} · {dir}", if obj.name.is_empty() { "Objective" } else { &obj.name }));
    }
    if let Some(paths) = t.editable_paths.as_deref().filter(|p| !p.is_empty()) {
        t.summary_lines.push(format!("Allowed paths · {}", paths.join(", ")));
    }
    t.rule_lines = detail_lines([
        (Some(t.name.clone()), false),
        (Some(id), true),
        (t.source_ref.as_ref().map(|r| format!("Revision · {r}")), true),
        (t.max_submission_bytes.map(|n| format!("Upload limit · {n} {}", if n == 1 { "byte" } else { "bytes" })), false),
        (t.dependency_declaration_required.filter(|&v| v).map(|_| "Declare reused work or explicitly declare none.".into()), false),
    ]);
}

fn enrich_receipt(r: &mut YukonReceipt) {
    r.solver = r.solver_username.as_deref().map(single_line).filter(|s| !s.is_empty())
        .or_else(|| r.solver_account_id.map(|u| u.hyphenated().to_string())).unwrap_or_else(|| "Unknown solver".into());
    r.is_accepted = r.status.as_deref() == Some("accepted");
    r.decision = match r.status.as_deref() {
        Some(s @ ("accepted" | "rejected" | "cancelled" | "failed" | "queued" | "running" | "pending" | "interrupted")) => {
            let mut chars = s.chars();
            chars.next().map(|f| f.to_uppercase().to_string() + chars.as_str()).unwrap_or_else(|| "Unknown".into())
        }
        None => "Unknown".into(),
        Some(other) => {
            let s = single_line(other);
            if s.is_empty() { "Unknown".into() } else { format!("Unknown · {s}") }
        }
    };
    r.score = prefer(r.official_score_exact.as_deref(), r.official_score.as_deref());
    r.score_value = parse_finite_f64(r.score.as_deref());
    r.claimed_score_text = prefer(r.claimed_score_exact.as_deref(), r.claimed_score.as_deref());
    r.objective_values = extract_objective_values(r.objective_scores.as_ref());
    r.submitted_rev = r.submission_commit_sha.clone();
    r.evaluated_rev = r.evaluated_commit_sha.clone();
    r.promoted_rev = r.promoted_source_ref.clone();
    r.details = detail_lines([
        (r.solver_account_id.map(|u| format!("Solver ID · {}", u.hyphenated())), true),
        (r.claimed_score_text.as_ref().map(|s| format!("Claimed · {s}")), false),
        (r.rejection_reason.clone(), false),
        (r.promotion_reason.clone(), false),
        (r.evaluation_id.map(|u| format!("Evaluation · {}", u.hyphenated())), true),
        (r.submission_commit_sha.as_ref().map(|s| format!("Submitted revision · {s}")), true),
        (r.evaluated_commit_sha.as_ref().map(|s| format!("Evaluated revision · {s}")), true),
        (r.promoted_source_ref.as_ref().map(|s| format!("Promoted revision · {s}")), true),
    ]);
}

pub fn decode_catalog_bytes(bytes: &[u8]) -> Result<Vec<YukonTrack>, YukonError> {
    #[derive(Deserialize)]
    struct Wire { benchmarks: Vec<YukonTrack> }
    let wire: Wire = serde_json::from_slice(bytes)
        .map_err(|_| bad_data("Yukon returned incomplete or mismatched data. Retry to update the saved view."))?;
    let mut seen = HashSet::new();
    let mut tracks = Vec::with_capacity(wire.benchmarks.len());
    for mut row in wire.benchmarks {
        if row.hidden != Some(false) || row.deleted_at.is_some() || row.status == "deleted" { continue }
        if !seen.insert(row.id) { return Err(bad_data("Yukon returned duplicate tracks.")) }
        enrich_track(&mut row);
        tracks.push(row);
    }
    tracks.sort_by(|a, b| {
        matches!(b.pilot.as_deref(), Some("arm" | "x86"))
            .cmp(&matches!(a.pilot.as_deref(), Some("arm" | "x86")))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(tracks)
}

pub fn decode_history_bytes(bytes: &[u8], expected_track: Uuid) -> Result<Vec<YukonReceipt>, YukonError> {
    #[derive(Deserialize)]
    struct Wire { submissions: Vec<YukonReceipt> }
    let msg = "Yukon returned incomplete or mismatched data. Retry to update the saved view.";
    let wire: Wire = serde_json::from_slice(bytes).map_err(|_| bad_data(msg))?;
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(wire.submissions.len());
    for mut row in wire.submissions {
        if row.benchmark_id != expected_track || !seen.insert(row.id) { return Err(bad_data(msg)) }
        enrich_receipt(&mut row);
        rows.push(row);
    }
    rows.sort_by(|a, b| {
        b.created_at.as_deref().unwrap_or("").cmp(a.created_at.as_deref().unwrap_or("")).then_with(|| a.id.cmp(&b.id))
    });
    Ok(rows)
}

pub fn verify_guidance_bytes(bytes: &[u8]) -> Result<String, YukonError> {
    let err = || YukonError::new("yukon_checksum_mismatch", "Guidance checksum or size did not match this Cloak build. Installation cancelled.");
    if bytes.len() != GUIDANCE_EXACT_BYTES || hex::encode(Sha256::digest(bytes)) != GUIDANCE_PINNED_SHA256 {
        return Err(err());
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| err())
}

fn parse_plain_decimal(raw: &str) -> Option<(bool, &str, &str)> {
    if raw.is_empty() || raw.len() > 1024 { return None }
    let (neg, body) = match raw.strip_prefix('-') { Some(r) if !r.is_empty() => (true, r), Some(_) => return None, None => (false, raw) };
    let (i, f) = match body.split_once('.') { Some((i, f)) if !i.is_empty() && !f.is_empty() => (i, f), Some(_) => return None, None => (body, "") };
    if !i.bytes().all(|b| b.is_ascii_digit()) || !f.bytes().all(|b| b.is_ascii_digit()) { return None }
    let (ip, fp) = (i.trim_start_matches('0'), f.trim_end_matches('0'));
    Some((neg && !(ip.is_empty() && fp.is_empty()), ip, fp))
}

fn cmp_plain_decimal(a: (bool, &str, &str), b: (bool, &str, &str)) -> Ordering {
    match (a.0, b.0) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.1.len().cmp(&b.1.len()).then_with(|| a.1.cmp(b.1)).then_with(|| a.2.cmp(b.2)),
        (true, true) => b.1.len().cmp(&a.1.len()).then_with(|| b.1.cmp(a.1)).then_with(|| b.2.cmp(a.2)),
    }
}

fn is_promoted(status: Option<&str>) -> bool {
    status.is_some_and(|s| s.eq_ignore_ascii_case("promoted"))
}

fn build_pareto_points(track_id: Uuid, eval_id: Uuid, dirs: &str, submissions: &[YukonReceipt]) -> Vec<YukonParetoPoint> {
    let bytes = dirs.as_bytes();
    if bytes.len() < 2 || !matches!(bytes[0], b'+' | b'-') || !matches!(bytes[1], b'+' | b'-') {
        return Vec::new();
    }
    let (max_x, max_y) = (bytes[0] == b'+', bytes[1] == b'+');
    let mut pts: Vec<YukonParetoPoint> = submissions.iter()
        .filter(|r| r.benchmark_id == track_id && r.evaluation_id == Some(eval_id) && r.status.as_deref() == Some("accepted"))
        .filter_map(|r| {
            let (&x, &y) = (r.objective_values.first()?, r.objective_values.get(1)?);
            Some(YukonParetoPoint {
                id: r.id, solver: if r.solver.is_empty() { "Unknown solver".into() } else { r.solver.clone() },
                x, y, on_frontier: false, promoted: is_promoted(r.promotion_status.as_deref()),
            })
        })
        .collect();
    for i in 0..pts.len() {
        let (ix, iy) = (pts[i].x, pts[i].y);
        let dominated = pts.iter().enumerate().any(|(j, other)| {
            if i == j { return false }
            let bx = if max_x { other.x >= ix } else { other.x <= ix };
            let by = if max_y { other.y >= iy } else { other.y <= iy };
            let sx = if max_x { other.x > ix } else { other.x < ix };
            let sy = if max_y { other.y > iy } else { other.y < iy };
            bx && by && (sx || sy)
        });
        pts[i].on_frontier = !dominated;
    }
    pts.sort_by(|a, b| b.on_frontier.cmp(&a.on_frontier).then_with(|| a.x.total_cmp(&b.x)).then_with(|| a.id.cmp(&b.id)));
    pts.truncate(MAX_PLOT_POINTS);
    pts
}

fn build_frontier_points(
    mut ordered: Vec<(&YukonReceipt, (bool, &str, &str), &str)>,
    higher_wins: bool,
) -> Vec<YukonFrontierPoint> {
    ordered.sort_by(|a, b| {
        a.0.created_at.as_deref().unwrap_or("").cmp(b.0.created_at.as_deref().unwrap_or("")).then_with(|| a.0.id.cmp(&b.0.id))
    });
    let mut best: Option<(bool, &str, &str)> = None;
    let mut all = Vec::with_capacity(ordered.len());
    for (row, dec, raw_text) in ordered {
        let Some(score_value) = parse_finite_f64(Some(raw_text)) else { continue };
        let is_record = best.is_none_or(|prev| {
            let ord = cmp_plain_decimal(dec, prev);
            if higher_wins { ord == Ordering::Greater } else { ord == Ordering::Less }
        });
        if is_record { best = Some(dec); }
        all.push(YukonFrontierPoint {
            id: row.id, solver: if row.solver.is_empty() { "Unknown solver".into() } else { row.solver.clone() },
            created_at: row.created_at.clone(), score_text: raw_text.to_owned(),
            score_value, is_record, promoted: is_promoted(row.promotion_status.as_deref()),
        });
    }
    if all.len() <= MAX_PLOT_POINTS { return all }
    let (last_idx, stride) = (all.len() - 1, (all.len() / MAX_PLOT_POINTS).max(2));
    let sampled: Vec<_> = all.into_iter().enumerate()
        .filter(|(idx, pt)| pt.is_record || pt.promoted || *idx == 0 || *idx == last_idx || *idx % stride == 0)
        .map(|(_, pt)| pt)
        .collect();
    if sampled.len() <= MAX_PLOT_POINTS { return sampled }
    let mut records: Vec<_> = sampled.into_iter().filter(|p| p.is_record || p.promoted).collect();
    records.truncate(MAX_PLOT_POINTS);
    records
}

/// Arbitrary-precision signed plain-decimal scalar leaderboard, frontier progression,
/// and 2D Pareto analysis; fails closed on exact/numeric score conflicts.
pub fn rank_leaderboard(track_id: Uuid, key: &str, submissions: &[YukonReceipt]) -> YukonLeaderboard {
    let mk = |ids: Vec<Uuid>, reason: Option<&str>, frontier: Vec<YukonFrontierPoint>, pareto_points: Vec<YukonParetoPoint>| YukonLeaderboard {
        leader_ids: ids,
        unranked_reason: reason.map(Into::into),
        eval_key: key.to_owned(),
        frontier,
        pareto_points,
    };
    let mut parts = key.splitn(3, ':');
    let eval_id = parts.next().and_then(|s| Uuid::parse_str(s).ok());
    let mode = parts.next().unwrap_or("");
    let direction = parts.next().unwrap_or("");
    let Some(eval_id) = eval_id else {
        return mk(vec![], Some("Current evaluation unknown. Public results remain unranked."), vec![], vec![]);
    };
    let pareto_points = if mode == "pareto" { build_pareto_points(track_id, eval_id, direction, submissions) } else { vec![] };
    let higher_wins = match (mode, direction) {
        ("scalar", "+") => true,
        ("scalar", "-") => false,
        _ => return mk(vec![], Some("No comparable scalar ranking for this track. Check Yukon for official standings."), vec![], pareto_points),
    };
    let mut best: HashMap<Uuid, ((bool, &str, &str), Uuid)> = HashMap::new();
    let mut frontier_entries = Vec::new();
    for row in submissions {
        if row.benchmark_id != track_id || row.evaluation_id != Some(eval_id) || row.status.as_deref() != Some("accepted") {
            continue;
        }
        let Some(solver) = row.solver_account_id else { continue };
        let (exact, numeric) = (row.official_score_exact.as_deref(), row.official_score.as_deref());
        let (Some(primary), secondary) = (exact.or(numeric), exact.and(numeric)) else { continue };
        let Some(parsed) = parse_plain_decimal(primary) else {
            return mk(vec![], Some("Official scores use an unsupported format. Public history remains unranked."), vec![], vec![]);
        };
        if let Some(other) = secondary {
            let Some(other_parsed) = parse_plain_decimal(other) else {
                return mk(vec![], Some("Official scores use an unsupported format. Public history remains unranked."), vec![], vec![]);
            };
            if cmp_plain_decimal(parsed, other_parsed) != Ordering::Equal {
                return mk(vec![], Some("Official score fields disagreed. Public history remains unranked."), vec![], vec![]);
            }
        }
        frontier_entries.push((row, parsed, primary));
        let replace = match best.get(&solver) {
            None => true,
            Some((prev, prev_id)) => {
                let ord = cmp_plain_decimal(parsed, *prev);
                (if higher_wins { ord == Ordering::Greater } else { ord == Ordering::Less }) || (ord == Ordering::Equal && row.id < *prev_id)
            }
        };
        if replace {
            best.insert(solver, (parsed, row.id));
        }
    }
    if best.is_empty() {
        return mk(vec![], Some("No comparable accepted scores. Check Yukon for official rankings and multi-objective results."), vec![], vec![]);
    }
    let frontier = build_frontier_points(frontier_entries, higher_wins);
    let mut ranked: Vec<_> = best.into_values().collect();
    ranked.sort_by(|(a_val, a_id), (b_val, b_id)| {
        let ord = if higher_wins { cmp_plain_decimal(*b_val, *a_val) } else { cmp_plain_decimal(*a_val, *b_val) };
        ord.then_with(|| a_id.cmp(b_id))
    });
    mk(ranked.into_iter().take(10).map(|(_, id)| id).collect(), None, frontier, vec![])
}

/// Pure offline Privacy Shield scan for editable scope files and submission/discussion drafts.
/// Never retains raw secret values and never performs network I/O.
pub fn preflight_scan(req: YukonPreflightRequest) -> Result<YukonPreflightReply, YukonError> {
    let total_bytes: usize = req.files.iter().map(|f| f.content.len()).sum::<usize>()
        .saturating_add(req.notes.as_ref().map_or(0, String::len));
    if total_bytes > PREFLIGHT_MAX_BYTES {
        return Err(YukonError::new("yukon_oversized", "Pre-flight scan input exceeded the 16 MiB safety limit."));
    }
    let mut findings = Vec::new();
    for file in &req.files {
        if findings.len() >= MAX_PREFLIGHT_FINDINGS { break }
        let whole = PrivacyShield::detect_secrets(&file.content);
        if whole.is_empty() { continue }
        let mut matched_kinds = HashSet::new();
        for (idx, line) in file.content.lines().enumerate() {
            for hit in PrivacyShield::detect_secrets(line) {
                matched_kinds.insert(hit.kind.clone());
                findings.push(YukonPreflightFinding { path: file.path.clone(), line: idx + 1, kind: hit.kind });
                if findings.len() >= MAX_PREFLIGHT_FINDINGS { break }
            }
            if findings.len() >= MAX_PREFLIGHT_FINDINGS { break }
        }
        for hit in whole {
            if findings.len() >= MAX_PREFLIGHT_FINDINGS { break }
            if !matched_kinds.contains(&hit.kind) {
                let pem_line = file.content.lines().position(|l| l.contains("PRIVATE KEY")).map_or(1, |i| i + 1);
                findings.push(YukonPreflightFinding { path: file.path.clone(), line: pem_line, kind: hit.kind });
            }
        }
    }
    let (scrubbed_notes, scrubbed_count) = match req.notes {
        Some(notes) => {
            let res = ScrubEngine::scrub_text(&notes, true, &req.private_terms);
            (Some(res.scrubbed), res.secret_count + res.entity_count)
        }
        None => (None, 0),
    };
    Ok(YukonPreflightReply { findings, scrubbed_notes, scrubbed_count })
}

pub async fn run(
    profile: SecurityProfile, offline: bool, via_tor: bool, tor_socks_proxy: Option<&str>, request: YukonRequest,
) -> Result<YukonReply, YukonError> {
    run_with_base(DEFAULT_API_BASE, DEFAULT_GUIDANCE_URL, profile, offline, via_tor, tor_socks_proxy, request).await
}

pub async fn run_with_base(
    api_base: &str, guidance_url: &str, profile: SecurityProfile, offline: bool,
    via_tor: bool, tor_socks_proxy: Option<&str>, request: YukonRequest,
) -> Result<YukonReply, YukonError> {
    if let YukonRequest::Cancel { request_id } = request {
        cancel_request(&request_id);
        return Ok(YukonReply::Cancelled);
    }
    if offline { return Err(YukonError::new("yukon_policy_blocked", "Offline Session is on. Yukon reads are paused.")) }
    if profile != SecurityProfile::PrivateCloud {
        return Err(YukonError::new("yukon_policy_blocked", "Public Yukon reads require All modes in Settings → General → Connections."));
    }
    let base = api_base.trim_end_matches('/');
    let (request_id, url, accept, limit) = match &request {
        YukonRequest::Catalog { request_id } => (request_id.as_deref(), format!("{base}/api/benchmarks"), "application/json", CATALOG_MAX_BYTES),
        YukonRequest::History { track_id, request_id, .. } => (
            request_id.as_deref(), format!("{base}/api/benchmarks/{}/submissions", track_id.hyphenated()), "application/json", HISTORY_MAX_BYTES,
        ),
        YukonRequest::Guidance { request_id } => (request_id.as_deref(), guidance_url.to_owned(), "text/markdown", GUIDANCE_EXACT_BYTES),
        YukonRequest::Cancel { .. } => unreachable!(),
    };
    let (mut rx, _guard) = match IN_FLIGHT.register(request_id, "canceled", "in_progress") {
        Ok(pair) => pair,
        Err("canceled") => return Ok(YukonReply::Cancelled),
        Err(_) => return Err(YukonError::new("yukon_in_progress", "Request already in progress.")),
    };
    let tor_msg = "Start Tor to read public Yukon data, or turn off Tor for cloud connections.";
    validate_tor_socks_proxy(via_tor, tor_socks_proxy, tor_msg).map_err(|m| YukonError::new("yukon_needs_tor", m))?;
    let unreach = || YukonError::new("yukon_unreachable", "Couldn’t reach Yukon. Check your connection and retry.");
    let tor = TorSocksResolver::new(tor_socks_proxy.map(ToOwned::to_owned));
    let client = tor.build_http_client(
        via_tor, Duration::from_secs(60), None, tor_msg,
        |m| YukonError::new("yukon_needs_tor", m), |_| unreach(),
    )?;
    let fetch_fut = async {
        let mut resp = client.get(&url).header("Accept", accept).send().await.map_err(|_| unreach())?;
        let status = resp.status().as_u16();
        if status == 429 || (status == 503 && work_http::retry_after_seconds(resp.headers()).is_some()) {
            let secs = work_http::retry_after_seconds(resp.headers()).unwrap_or(60);
            return Ok(YukonReply::RateLimited {
                retry_after_secs: secs, message: work_http::rate_limit_message(resp.headers(), "retrying Yukon"),
            });
        }
        if status != 200 { return Err(YukonError::new("yukon_http_status", format!("Yukon returned HTTP {status}."))) }
        let bytes = work_http::read_bounded_bytes(&mut resp, limit).await.map_err(|e| match e {
            BoundedReadError::Oversized => YukonError::new("yukon_oversized", "Yukon’s response exceeded Cloak’s safety size limit. Previous saved data is unchanged."),
            BoundedReadError::Transport => unreach(),
        })?;
        let fetched_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        match request {
            YukonRequest::Catalog { .. } => Ok(YukonReply::Catalog { tracks: decode_catalog_bytes(&bytes)?, fetched_at }),
            YukonRequest::History { track_id, eval_key, .. } => {
                let submissions = decode_history_bytes(&bytes, track_id)?;
                let leaderboard = rank_leaderboard(track_id, &eval_key, &submissions);
                Ok(YukonReply::History { track_id, submissions, leaderboard, fetched_at })
            }
            YukonRequest::Guidance { .. } => Ok(YukonReply::Guidance { content: verify_guidance_bytes(&bytes)? }),
            YukonRequest::Cancel { .. } => unreachable!(),
        }
    };
    tokio::select! {
        biased;
        _ = &mut rx => Ok(YukonReply::Cancelled),
        res = fetch_fut => res,
    }
}
