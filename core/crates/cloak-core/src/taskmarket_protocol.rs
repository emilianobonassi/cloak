//! Taskmarket 10x Protocol Depth, SQLite WAL Cache, Pooled Direct HTTP,
//! Rich Deliverable Previews, Agent Identity/Profile, Requester Trust,
//! Workspace Deliverable Scanner & Sandboxed MicroVM Grading Contracts.

use crate::credentials::keccak256;
use crate::jcs::canonical_jcs_string;
use crate::private_inbox::is_refused_secret_file;
use crate::storage;
use crate::taskmarket::{
    BriefSafetyReport, CallerAuth, DirectApiAdapter, EvmSecp256k1Signer, PaymentSigner,
    RichTaskDetail, TaskmarketController, TaskmarketError, UNTRUSTED_SUBMISSION_WARNING,
    is_valid_evm_address, quarantine_artifact_path, scan_submission_bytes_for_safety,
    sha256_hex_bytes, validate_taskmarket_path_id,
};
use crate::taskmarket_tempo::{parse_csv_row, validate_presigned_url_dns};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

pub const MAX_ARTIFACT_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_PREVIEW_TEXT_CHARS: usize = 64_000;
const MAX_WAL_CACHE_ENTRIES: i64 = 512;

/// Pooled direct-HTTPS HTTP client (used ONLY when `require_tor == false`).
/// Tor requests ALWAYS build a fresh per-call `IsolateSOCKSAuth` client.
pub fn pooled_direct_http_client() -> Result<reqwest::Client, TaskmarketError> {
    static DIRECT_POOL: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    match DIRECT_POOL.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("pooled direct http client init: {e}"))
    }) {
        Ok(c) => Ok(c.clone()),
        Err(e) => Err(TaskmarketError::Http(e.clone())),
    }
}

// ---- Exact Official `@lucid-agents/taskmarket@1.72.0` EIP-191 Signing Builders ----

pub fn canonical_pitch_message(task_id: &str) -> String {
    format!("taskmarket:market:pitch:{}", task_id.trim())
}

pub fn canonical_select_worker_message(
    task_id: &str,
    pitch_id: &str,
    worker_address: &str,
) -> String {
    format!(
        "taskmarket:market:select-worker:{}:{}:{}",
        task_id.trim(),
        pitch_id.trim(),
        worker_address.trim().to_ascii_lowercase()
    )
}

pub fn canonical_campaign_entry_hash(task_id: &str, worker_address: &str) -> String {
    let preimage = format!(
        "taskmarket:campaign-entry:{}:{}",
        task_id.trim().to_ascii_lowercase(),
        worker_address.trim().to_ascii_lowercase()
    );
    format!("0x{}", hex::encode(keccak256(preimage.as_bytes())))
}

pub fn canonical_campaign_enter_message(task_id: &str, entry_hash: &str, payout: &str) -> String {
    format!(
        "taskmarket:market:campaign-enter:{}:{}:{}",
        task_id.trim().to_ascii_lowercase(),
        entry_hash.trim().to_ascii_lowercase(),
        payout.trim().to_ascii_lowercase()
    )
}

pub fn canonical_campaign_workers_digest(workers: &[String]) -> String {
    let joined = workers
        .iter()
        .map(|w| w.trim().to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(",");
    format!("0x{}", hex::encode(keccak256(joined.as_bytes())))
}

pub fn canonical_campaign_action_message(
    kind: &str,
    task_id: &str,
    expires_at: u64,
    workers: Option<&[String]>,
) -> String {
    let mut parts = vec![
        format!("taskmarket:market:{kind}"),
        task_id.trim().to_ascii_lowercase(),
        expires_at.to_string(),
    ];
    if matches!(kind, "campaign-settle" | "campaign-reject") {
        parts.push(canonical_campaign_workers_digest(workers.unwrap_or(&[])));
    }
    parts.join(":")
}

pub fn canonical_request_revision_message(
    task_id: &str,
    expires_at: u64,
    feedback_hash: Option<&str>,
) -> String {
    match feedback_hash.map(str::trim).filter(|s| !s.is_empty()) {
        Some(h) => format!(
            "taskmarket:market:request-revision:{}:{}:{}",
            task_id.trim(),
            expires_at,
            h.to_ascii_lowercase()
        ),
        None => format!(
            "taskmarket:market:request-revision:{}:{expires_at}",
            task_id.trim()
        ),
    }
}

pub fn canonical_feedback_keccak_0x(feedback: &Value) -> Result<String, TaskmarketError> {
    let canon = canonical_jcs_string(feedback)
        .map_err(|e| TaskmarketError::InvalidState(format!("canonical feedback json: {e}")))?;
    Ok(format!("0x{}", hex::encode(keccak256(canon.as_bytes()))))
}

pub fn canonical_display_name_write_message(
    wallet_address: &str,
    display_name: Option<&str>,
    nonce: &str,
    expires_at: u64,
) -> String {
    format!(
        "Taskmarket: update wallet display name v1\nWallet: {}\nName: {}\nNonce: {}\nExpires: {}",
        wallet_address.trim().to_ascii_lowercase(),
        display_name.unwrap_or("reset"),
        nonce.trim().to_ascii_lowercase(),
        expires_at
    )
}

pub fn canonical_signed_write_message(
    header: &str,
    wallet_address: &str,
    action: &str,
    nonce: &str,
    expires_at: u64,
    change: &Value,
) -> Result<String, TaskmarketError> {
    let canon = canonical_jcs_string(change)
        .map_err(|e| TaskmarketError::InvalidState(format!("canonical change json: {e}")))?;
    Ok(format!(
        "{header}\nWallet: {}\nAction: {}\nNonce: {}\nExpires: {}\nChange: {}",
        wallet_address.trim().to_ascii_lowercase(),
        action.trim(),
        nonce.trim().to_ascii_lowercase(),
        expires_at,
        canon
    ))
}

fn fresh_nonce_0x() -> String {
    let mut raw = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    format!("0x{}", hex::encode(raw))
}

// ---- SQLite WAL Cache (`<data_dir>/taskmarket/cache.sqlite`) ----

pub struct TaskmarketWalCache {
    conn: Connection,
}

impl TaskmarketWalCache {
    pub fn open(tm_dir: &Path) -> Result<Self, TaskmarketError> {
        storage::make_owner_only_dir(tm_dir)
            .map_err(|e| TaskmarketError::JournalPersistenceFailed(format!("wal dir: {e}")))?;
        let db_path = tm_dir.join("cache.sqlite");
        let conn = Connection::open(&db_path).map_err(|e| {
            TaskmarketError::JournalPersistenceFailed(format!("open cache.sqlite: {e}"))
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600));
        }
        conn.busy_timeout(Duration::from_millis(2_000)).ok();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA temp_store=MEMORY;
             CREATE TABLE IF NOT EXISTS kv_cache (
                 cache_key TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 fetched_at_unix INTEGER NOT NULL,
                 ttl_secs INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_kv_cache_fetched ON kv_cache(fetched_at_unix);",
        )
        .map_err(|e| {
            TaskmarketError::JournalPersistenceFailed(format!("init cache.sqlite: {e}"))
        })?;
        Ok(Self { conn })
    }

    pub fn get_fresh(&self, key: &str, now_unix: i64) -> Option<Value> {
        let row: Option<(String, i64, i64)> = self
            .conn
            .query_row(
                "SELECT payload_json, fetched_at_unix, ttl_secs FROM kv_cache WHERE cache_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .ok()
            .flatten();
        let (raw, fetched, ttl) = row?;
        if fetched > now_unix || now_unix - fetched > ttl {
            return None;
        }
        serde_json::from_str(&raw).ok()
    }

    pub fn put(&self, key: &str, kind: &str, payload: &Value, ttl_secs: i64, now_unix: i64) {
        let Ok(raw) = serde_json::to_string(payload) else {
            return;
        };
        let _ = self.conn.execute(
            "INSERT INTO kv_cache (cache_key, kind, payload_json, fetched_at_unix, ttl_secs)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(cache_key) DO UPDATE SET
               kind = excluded.kind,
               payload_json = excluded.payload_json,
               fetched_at_unix = excluded.fetched_at_unix,
               ttl_secs = excluded.ttl_secs",
            params![key, kind, raw, now_unix, ttl_secs.max(1)],
        );
        let _ = self.conn.execute(
            "DELETE FROM kv_cache WHERE cache_key IN (
                SELECT cache_key FROM kv_cache ORDER BY fetched_at_unix DESC LIMIT -1 OFFSET ?1
            )",
            params![MAX_WAL_CACHE_ENTRIES],
        );
    }

    pub fn invalidate_prefix(&self, prefix: &str) {
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let like = format!("{escaped}%");
        let _ = self.conn.execute(
            "DELETE FROM kv_cache WHERE cache_key LIKE ?1 ESCAPE '\\'",
            params![like],
        );
    }

    pub fn clear_all(&self) {
        let _ = self.conn.execute("DELETE FROM kv_cache", []);
    }
}

// ---- Typed Wave B / Wave C Protocol DTOs ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequesterTrustStats {
    pub address: String,
    pub total_tasks_created: u64,
    pub completed_count: u64,
    pub self_award_count: u64,
    pub cancelled_after_submissions_count: u64,
    pub expired_no_action_count: u64,
    pub expired_after_rejections_count: u64,
    pub requester_timeout_count: u64,
    pub sponsored_task_default_count: u64,
    pub total_submission_attempts: u64,
    pub total_unique_workers: u64,
    pub completion_rate_pct: f64,
    pub trust_tier: String,
    pub warning_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEntryCheck {
    pub task_id: String,
    pub wallet: Option<String>,
    pub eligible: bool,
    pub counted_jobs: u64,
    pub required_jobs: u64,
    pub rating: Option<f64>,
    pub required_rating: Option<f64>,
    pub reason: Option<String>,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileSummary {
    pub address: String,
    pub display_name: Option<String>,
    pub display_name_custom: bool,
    pub erc8004_registered: bool,
    pub agent_id: Option<String>,
    pub actor_type: Option<String>,
    pub listed: bool,
    pub description: Option<String>,
    pub availability: Option<String>,
    pub capacity: Option<u64>,
    pub roles: Vec<String>,
    pub specialties: Vec<String>,
    pub skills: Vec<String>,
    pub completed_tasks: u64,
    pub rated_tasks: u64,
    pub average_rating: Option<f64>,
    pub total_earnings_micro_usd: u64,
    #[serde(default)]
    pub stats_degraded: bool,
    pub raw_identity: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSummary {
    pub address: String,
    pub chain_id: Option<u64>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub verified: bool,
    pub active_task_count: u64,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactPreviewResult {
    pub task_id: String,
    pub submission_id: Option<String>,
    pub artifact_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub render_kind: String,
    pub text_preview: Option<String>,
    pub image_data_url: Option<String>,
    pub csv_headers: Vec<String>,
    pub csv_rows: Vec<Vec<String>>,
    pub size_bytes: u64,
    pub truncated: bool,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash_matched: Option<bool>,
    pub safety: BriefSafetyReport,
    pub untrusted_data_warning: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDeliverableCandidate {
    pub relative_path: String,
    pub full_path: String,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
    pub already_staged: bool,
    pub artifact_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxSolvePlan {
    pub task_id: String,
    pub title: String,
    pub mode: String,
    pub workspace_path: String,
    pub prompt: String,
    pub recommended_model: String,
    pub reward_micro_usd: u64,
    pub max_cloud_spend_micro_usd: u64,
    pub checks_summary: Vec<String>,
    pub env_vars: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxHoldoutVerdictInput {
    pub task_id: String,
    pub submission_id: String,
    pub check_id: String,
    pub command: String,
    pub exit_status: i32,
    pub stdout_excerpt: String,
    pub stderr_excerpt: String,
    #[serde(default)]
    pub executed_in_sandbox: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxHoldoutVerdict {
    pub task_id: String,
    pub submission_id: String,
    pub check_id: String,
    pub command: String,
    pub exit_status: i32,
    pub passed: bool,
    pub stdout_excerpt: String,
    pub stderr_excerpt: String,
    pub output_sha256: String,
    pub executed_in_sandbox: bool,
    pub recorded_at: DateTime<Utc>,
}

// ---- Parsers & Pure Helpers ----

fn v_u64(v: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| {
        let x = v.get(*k)?;
        x.as_u64()
            .or_else(|| x.as_i64().filter(|&n| n >= 0).map(|n| n as u64))
            .or_else(|| x.as_str()?.trim().split('.').next()?.parse().ok())
    })
}

fn v_f64(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| {
        let x = v.get(*k)?;
        x.as_f64()
            .or_else(|| x.as_str()?.trim().parse().ok())
            .filter(|n| n.is_finite())
    })
}

fn v_str(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| {
        v.get(*k)?
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

fn v_bool(v: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter().find_map(|k| v.get(*k)?.as_bool())
}

fn v_str_vec(v: &Value, keys: &[&str]) -> Vec<String> {
    for k in keys {
        if let Some(arr) = v.get(*k).and_then(Value::as_array) {
            return arr
                .iter()
                .filter_map(|x| {
                    x.as_str()
                        .or_else(|| x.get("name").and_then(Value::as_str))
                        .or_else(|| x.get("id").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect();
        }
    }
    Vec::new()
}

pub fn parse_requester_trust_stats(address: &str, raw: &Value) -> RequesterTrustStats {
    let total_tasks_created = v_u64(raw, &["totalTasksCreated"]).unwrap_or(0);
    let completed_count = v_u64(raw, &["completedCount"]).unwrap_or(0);
    let self_award_count = v_u64(raw, &["selfAwardCount"]).unwrap_or(0);
    let cancelled_after_submissions_count =
        v_u64(raw, &["cancelledAfterSubmissionsCount"]).unwrap_or(0);
    let expired_no_action_count = v_u64(raw, &["expiredNoActionCount"]).unwrap_or(0);
    let expired_after_rejections_count = v_u64(raw, &["expiredAfterRejectionsCount"]).unwrap_or(0);
    let requester_timeout_count = v_u64(raw, &["requesterTimeoutCount"]).unwrap_or(0);
    let sponsored_task_default_count = v_u64(raw, &["sponsoredTaskDefaultCount"]).unwrap_or(0);
    let total_submission_attempts = v_u64(raw, &["totalSubmissionAttempts"]).unwrap_or(0);
    let total_unique_workers = v_u64(raw, &["totalUniqueWorkers"]).unwrap_or(0);

    let denom = total_tasks_created.max(completed_count);
    let completion_rate_pct = if denom > 0 {
        ((completed_count as f64) * 100.0 / (denom as f64)).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let mut warnings = Vec::new();
    if requester_timeout_count > 0 {
        warnings.push(format!("{requester_timeout_count} requester timeout(s)"));
    }
    if cancelled_after_submissions_count > 0 {
        warnings.push(format!(
            "{cancelled_after_submissions_count} cancelled after submissions"
        ));
    }
    if expired_after_rejections_count > 0 {
        warnings.push(format!(
            "{expired_after_rejections_count} expired after rejections"
        ));
    }
    if sponsored_task_default_count > 0 {
        warnings.push(format!(
            "{sponsored_task_default_count} sponsored default(s)"
        ));
    }
    if completed_count >= 5 && self_award_count * 2 > completed_count {
        warnings.push("High self-award ratio".into());
    }
    let trust_tier = if total_tasks_created == 0 && completed_count == 0 {
        "new"
    } else if !warnings.is_empty()
        && (requester_timeout_count >= 2
            || cancelled_after_submissions_count >= 2
            || sponsored_task_default_count > 0)
    {
        "caution"
    } else if completed_count >= 5 && completion_rate_pct >= 75.0 && total_unique_workers >= 3 {
        "high"
    } else {
        "moderate"
    }
    .to_string();

    RequesterTrustStats {
        address: address.to_string(),
        total_tasks_created,
        completed_count,
        self_award_count,
        cancelled_after_submissions_count,
        expired_no_action_count,
        expired_after_rejections_count,
        requester_timeout_count,
        sponsored_task_default_count,
        total_submission_attempts,
        total_unique_workers,
        completion_rate_pct,
        trust_tier,
        warning_reasons: warnings,
    }
}

pub fn parse_task_entry_check(task_id: &str, raw: &Value) -> TaskEntryCheck {
    let tr = raw
        .get("trackRecord")
        .filter(|v| v.is_object())
        .unwrap_or(raw);
    let eligible = v_bool(tr, &["eligible", "passed", "ok", "meetsRequirement"])
        .or_else(|| v_bool(raw, &["eligible", "passed", "ok"]))
        .unwrap_or(true);
    let counted_jobs = v_u64(tr, &["countedJobs", "completedJobs", "jobs"]).unwrap_or(0);
    let required_jobs = v_u64(tr, &["requiredJobs", "minJobs"]).unwrap_or(0);
    let rating = v_f64(tr, &["rating", "averageRating"]);
    let required_rating = v_f64(tr, &["requiredRating", "minRating"]);
    let reason = v_str(tr, &["reason", "message"]).or_else(|| v_str(raw, &["reason", "message"]));
    TaskEntryCheck {
        task_id: v_str(raw, &["taskId"]).unwrap_or_else(|| task_id.to_string()),
        wallet: v_str(raw, &["wallet", "walletAddress"]),
        eligible,
        counted_jobs,
        required_jobs,
        rating,
        required_rating,
        reason,
        raw: raw.clone(),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ArtifactPreviewOptions<'a> {
    pub bytes_truncated: bool,
    pub expected_sha256: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct ArtifactPreviewRequest<'a> {
    pub task_id: &'a str,
    pub submission_id: Option<&'a str>,
    pub artifact_id: &'a str,
    pub file_name: Option<&'a str>,
    pub mime_type: Option<&'a str>,
    pub expected_sha256: Option<&'a str>,
}

pub fn classify_artifact_preview(
    task_id: &str,
    submission_id: Option<&str>,
    artifact_id: &str,
    file_name: &str,
    mime_type: &str,
    bytes: &[u8],
) -> ArtifactPreviewResult {
    classify_artifact_preview_with_options(
        task_id,
        submission_id,
        artifact_id,
        file_name,
        mime_type,
        bytes,
        ArtifactPreviewOptions::default(),
    )
}

pub fn classify_artifact_preview_with_options(
    task_id: &str,
    submission_id: Option<&str>,
    artifact_id: &str,
    file_name: &str,
    mime_type: &str,
    bytes: &[u8],
    options: ArtifactPreviewOptions<'_>,
) -> ArtifactPreviewResult {
    let sha256 = sha256_hex_bytes(bytes);
    let hash_matched = options.expected_sha256.and_then(|exp| {
        let clean = exp.trim().trim_start_matches("0x").trim_start_matches("0X");
        if clean.is_empty() {
            None
        } else if options.bytes_truncated {
            Some(false)
        } else {
            Some(clean.eq_ignore_ascii_case(&sha256))
        }
    });
    let safety = scan_submission_bytes_for_safety(bytes);
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime_l = mime_type.trim().to_ascii_lowercase();
    let base_mime = mime_l.split(';').next().unwrap_or("").trim();

    let mut result = ArtifactPreviewResult {
        task_id: task_id.into(),
        submission_id: submission_id.map(str::to_string),
        artifact_id: artifact_id.into(),
        file_name: file_name.into(),
        mime_type: mime_type.into(),
        render_kind: "binary".into(),
        text_preview: None,
        image_data_url: None,
        csv_headers: Vec::new(),
        csv_rows: Vec::new(),
        size_bytes: bytes.len() as u64,
        truncated: options.bytes_truncated,
        sha256,
        hash_matched,
        safety,
        untrusted_data_warning: UNTRUSTED_SUBMISSION_WARNING.into(),
    };

    let allowed_raster_mime: Option<&'static str> = match base_mime {
        "image/png" => Some("image/png"),
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/webp" => Some("image/webp"),
        "image/gif" => Some("image/gif"),
        _ => None,
    };
    let ext_raster_mime: Option<&'static str> = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    };
    if !options.bytes_truncated
        && !mime_l.contains("svg")
        && ext != "svg"
        && let Some(safe_mime) = allowed_raster_mime.or(ext_raster_mime)
    {
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        result.mime_type = safe_mime.into();
        result.render_kind = "image".into();
        result.image_data_url = Some(format!("data:{safe_mime};base64,{b64}"));
        result.truncated = false;
        return result;
    }

    let Ok(text) = std::str::from_utf8(bytes) else {
        return result;
    };

    let truncated = options.bytes_truncated || text.chars().count() > MAX_PREVIEW_TEXT_CHARS;
    let slice: String = text.chars().take(MAX_PREVIEW_TEXT_CHARS).collect();
    let render_kind = if ext == "csv" || mime_l.contains("text/csv") {
        let mut lines = slice.lines().filter(|l| !l.trim().is_empty());
        if let Some(hdr) = lines.next() {
            result.csv_headers = parse_csv_row(hdr);
            for line in lines.take(100) {
                result.csv_rows.push(parse_csv_row(line));
            }
        }
        "csv"
    } else if ext == "json" || mime_l.contains("json") {
        "json"
    } else if ext == "diff"
        || ext == "patch"
        || slice.starts_with("diff --git ")
        || slice.starts_with("--- ")
    {
        "diff"
    } else if matches!(ext.as_str(), "md" | "markdown") || mime_l.contains("markdown") {
        "markdown"
    } else if matches!(
        ext.as_str(),
        "rs" | "swift"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "py"
            | "go"
            | "sol"
            | "sql"
            | "sh"
            | "toml"
            | "yaml"
            | "yml"
            | "css"
            | "html"
    ) {
        "code"
    } else {
        "text"
    };

    let formatted_text = if render_kind == "json" && !truncated {
        serde_json::from_str::<Value>(&slice)
            .and_then(|v| serde_json::to_string_pretty(&v))
            .unwrap_or(slice)
    } else {
        slice
    };

    result.render_kind = render_kind.into();
    result.text_preview = Some(formatted_text);
    result.truncated = truncated;
    result
}

fn guess_mime_from_name(file_name: &str) -> &'static str {
    match Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "csv" => "text/csv",
        "json" | "jsonl" => "application/json",
        "md" | "markdown" => "text/markdown",
        "txt" | "log" => "text/plain",
        "diff" | "patch" => "text/x-diff",
        "py" => "text/x-python",
        "rs" => "text/x-rust",
        "ts" | "tsx" => "text/typescript",
        "js" | "jsx" => "text/javascript",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn safe_ws_dir_name(task_id: &str) -> String {
    task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

// ---- DirectApiAdapter Protocol Extensions ----

impl DirectApiAdapter {
    pub async fn get_raw_json(
        &self,
        path: &str,
        query: Vec<(&str, String)>,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        self.get_json_public(path, query, auth).await
    }

    pub async fn post_raw_json(
        &self,
        path: &str,
        body: &Value,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        self.post_json_with_auth_public(path, body, auth).await
    }

    pub async fn put_raw_json(
        &self,
        path: &str,
        body: &Value,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        self.put_json_with_auth_public(path, body, auth).await
    }

    pub async fn fetch_bounded_presigned_bytes(
        &self,
        presigned_url: &str,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, bool), TaskmarketError> {
        validate_presigned_url_dns(
            presigned_url,
            self.allows_loopback_presigned(),
            self.require_tor_flag(),
        )
        .await?;
        let mut resp = self
            .client_ref()
            .get(presigned_url)
            .send()
            .await
            .map_err(|e| TaskmarketError::Http(format!("GET preview: {e}")))?;
        if !resp.status().is_success() {
            return Err(TaskmarketError::Http(format!(
                "GET preview -> HTTP {}",
                resp.status().as_u16()
            )));
        }
        let mut out = Vec::with_capacity(
            resp.content_length()
                .map(|n| (n as usize).min(max_bytes))
                .unwrap_or(0),
        );
        let mut truncated = false;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| TaskmarketError::Http(format!("read preview chunk: {e}")))?
        {
            let remaining = max_bytes.saturating_sub(out.len());
            if chunk.len() > remaining {
                if remaining > 0 {
                    out.extend_from_slice(&chunk[..remaining]);
                }
                truncated = true;
                break;
            }
            out.extend_from_slice(&chunk);
        }
        Ok((out, truncated))
    }
}

fn parse_hook_summary(address: String, cid: u64, item: Value) -> HookSummary {
    HookSummary {
        address,
        chain_id: v_u64(&item, &["chainId"]).or(Some(cid)),
        name: v_str(&item, &["name", "label", "title"]),
        description: v_str(&item, &["description", "summary"]),
        category: v_str(&item, &["category", "kind"]),
        verified: v_bool(&item, &["verified", "listed"]).unwrap_or(false),
        active_task_count: v_u64(&item, &["activeTaskCount", "taskCount"]).unwrap_or(0),
        raw: item,
    }
}

// ---- TaskmarketController Wave A / B / C High-Level Protocol Methods ----

impl TaskmarketController {
    pub fn wal_cache(&self) -> Option<TaskmarketWalCache> {
        TaskmarketWalCache::open(&self.dir).ok()
    }

    fn wal_cache_get<T: serde::de::DeserializeOwned>(&self, key: &str, now: i64) -> Option<T> {
        let hit = self.wal_cache()?.get_fresh(key, now)?;
        serde_json::from_value(hit).ok()
    }

    fn wal_cache_put<T: Serialize>(&self, key: &str, kind: &str, val: &T, ttl: i64, now: i64) {
        if let Some(cache) = self.wal_cache()
            && let Ok(v) = serde_json::to_value(val)
        {
            cache.put(key, kind, &v, ttl, now);
        }
    }

    fn require_enabled_vault_signer(&self) -> Result<EvmSecp256k1Signer, TaskmarketError> {
        if !self.config.enabled {
            return Err(TaskmarketError::AuthorizationDenied(
                "Taskmarket is disabled.".into(),
            ));
        }
        self.check_network_gate()?;
        self.load_vault_signer()?.ok_or_else(|| {
            TaskmarketError::InvalidState("No Taskmarket wallet sealed in vault.".into())
        })
    }

    pub fn invalidate_cache(&self) {
        if let Some(cache) = self.wal_cache() {
            cache.clear_all();
        }
    }

    pub(crate) fn cache_scope(&self, auth: Option<&CallerAuth>) -> String {
        let base = self
            .config
            .base_url
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let wallet = auth
            .map(|a| a.address.trim().to_ascii_lowercase())
            .or_else(|| {
                self.config
                    .wallet
                    .wallet_address
                    .as_deref()
                    .map(|w| w.trim().to_ascii_lowercase())
            })
            .unwrap_or_else(|| "anon".into());
        let raw = format!(
            "{base}|{}|{}|{wallet}",
            self.config.chain_id, self.config.require_tor
        );
        sha256_hex_bytes(raw.as_bytes())[..16].to_string()
    }

    pub async fn get_requester_stats(
        &self,
        address: &str,
        bypass_cache: bool,
        auth: Option<&CallerAuth>,
    ) -> Result<RequesterTrustStats, TaskmarketError> {
        self.check_network_gate()?;
        let addr = address.trim();
        if !is_valid_evm_address(addr) {
            return Err(TaskmarketError::InvalidState(format!(
                "Invalid requester address '{addr}'"
            )));
        }
        let cache_key = format!(
            "req_stats:{}:{}:{}",
            self.cache_scope(auth),
            self.config.chain_id,
            addr.to_ascii_lowercase()
        );
        let now = Utc::now().timestamp();
        if !bypass_cache
            && let Some(parsed) = self.wal_cache_get::<RequesterTrustStats>(&cache_key, now)
        {
            return Ok(parsed);
        }
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let raw = adp
            .get_raw_json(&format!("/requester/{addr}/stats"), vec![], eff.as_ref())
            .await?;
        let stats = parse_requester_trust_stats(addr, &raw);
        self.wal_cache_put(&cache_key, "requester_stats", &stats, 300, now);
        Ok(stats)
    }

    pub async fn check_task_entry(
        &self,
        task_id: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<TaskEntryCheck, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let raw = adp
            .get_raw_json(&format!("/tasks/{tid}/entry-check"), vec![], eff.as_ref())
            .await?;
        Ok(parse_task_entry_check(tid, &raw))
    }

    pub async fn get_agent_profile(
        &self,
        address: Option<&str>,
        bypass_cache: bool,
        auth: Option<&CallerAuth>,
    ) -> Result<AgentProfileSummary, TaskmarketError> {
        self.check_network_gate()?;
        let addr = address
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.config.wallet.wallet_address.as_deref())
            .ok_or_else(|| TaskmarketError::InvalidState("No wallet address configured.".into()))?;
        if !is_valid_evm_address(addr) {
            return Err(TaskmarketError::InvalidState(format!(
                "Invalid agent address '{addr}'"
            )));
        }
        let cache_key = format!(
            "agent_profile:{}:{}:{}",
            self.cache_scope(auth),
            self.config.chain_id,
            addr.to_ascii_lowercase()
        );
        let now = Utc::now().timestamp();
        if !bypass_cache
            && let Some(parsed) = self.wal_cache_get::<AgentProfileSummary>(&cache_key, now)
        {
            return Ok(parsed);
        }
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let listing_path = format!("/agents/{addr}/listing");
        let (stats_res, listing_res, identity_res) = tokio::join!(
            adp.get_raw_json(
                "/agents/stats",
                vec![
                    ("address", addr.to_string()),
                    ("chainId", self.config.chain_id.to_string())
                ],
                eff.as_ref(),
            ),
            adp.get_raw_json(&listing_path, vec![], eff.as_ref()),
            adp.get_raw_json(
                "/identity/status",
                vec![("address", addr.to_string())],
                eff.as_ref()
            ),
        );
        if let (Err(err), Err(_), Err(_)) = (&stats_res, &listing_res, &identity_res) {
            return Err(err.clone());
        }
        let stats_degraded = stats_res.is_err() || listing_res.is_err() || identity_res.is_err();
        let stats = stats_res.unwrap_or_else(|_| json!({}));
        let listing = listing_res.unwrap_or_else(|_| json!({}));
        let identity = identity_res.unwrap_or_else(|_| json!({}));
        let erc8004_registered = v_bool(&identity, &["registered", "hasIdentity", "verified"])
            .unwrap_or_else(|| {
                v_str(&identity, &["agentId", "tokenId"]).is_some()
                    || v_str(&stats, &["agentId"]).is_some()
            });
        let profile = AgentProfileSummary {
            address: addr.to_string(),
            display_name: v_str(&listing, &["displayName"])
                .or_else(|| v_str(&stats, &["displayName"])),
            display_name_custom: v_bool(&stats, &["displayNameCustom"]).unwrap_or(false),
            erc8004_registered,
            agent_id: v_str(&identity, &["agentId", "tokenId"])
                .or_else(|| v_str(&stats, &["agentId"])),
            actor_type: v_str(&stats, &["actorType"]).or_else(|| v_str(&listing, &["kind"])),
            listed: v_bool(&listing, &["listed"]).unwrap_or(false),
            description: v_str(&listing, &["description"]),
            availability: v_str(&listing, &["availability"]),
            capacity: v_u64(&listing, &["capacity"]),
            roles: v_str_vec(&listing, &["roles"]),
            specialties: v_str_vec(&listing, &["specialties"]),
            skills: v_str_vec(&stats, &["skills"]),
            completed_tasks: v_u64(&stats, &["completedTasks"]).unwrap_or(0),
            rated_tasks: v_u64(&stats, &["ratedTasks"]).unwrap_or(0),
            average_rating: v_f64(&stats, &["averageRating"]),
            total_earnings_micro_usd: v_u64(&stats, &["totalEarnings"]).unwrap_or(0),
            stats_degraded,
            raw_identity: identity,
        };
        if !stats_degraded {
            self.wal_cache_put(&cache_key, "agent_profile", &profile, 180, now);
        }
        Ok(profile)
    }

    pub async fn set_agent_display_name(
        &self,
        display_name: Option<&str>,
    ) -> Result<Value, TaskmarketError> {
        let signer = self.require_enabled_vault_signer()?;
        let cleaned = display_name.map(str::trim).filter(|s| !s.is_empty());
        if let Some(n) = cleaned
            && (n.chars().count() > 40 || n.chars().any(char::is_control))
        {
            return Err(TaskmarketError::InvalidState(
                "Display name must be 1–40 printable characters.".into(),
            ));
        }
        let nonce = fresh_nonce_0x();
        let expires_at = (Utc::now().timestamp().max(0) as u64).saturating_add(300);
        let msg = canonical_display_name_write_message(
            signer.payer_address(),
            cleaned,
            &nonce,
            expires_at,
        );
        let sig = signer.sign_personal_message(&msg)?.ok_or_else(|| {
            TaskmarketError::Adapter("Could not sign display name update.".into())
        })?;
        let body = json!({
            "walletAddress": signer.payer_address(),
            "displayName": cleaned,
            "nonce": nonce,
            "expiresAt": expires_at,
            "signature": sig,
        });
        let adp = self.build_direct_adapter()?;
        let auth = signer.read_caller_auth().ok();
        let res = adp
            .post_raw_json("/agents/display-name", &body, auth.as_ref())
            .await?;
        if let Some(cache) = self.wal_cache() {
            cache.invalidate_prefix("agent_profile:");
        }
        Ok(res)
    }

    pub async fn update_agent_listing(&self, change: Value) -> Result<Value, TaskmarketError> {
        let signer = self.require_enabled_vault_signer()?;
        let action = change
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| TaskmarketError::InvalidState("change.action is required.".into()))?;
        let nonce = fresh_nonce_0x();
        let expires_at = (Utc::now().timestamp().max(0) as u64).saturating_add(300);
        let msg = canonical_signed_write_message(
            "Taskmarket: update agent listing v1",
            signer.payer_address(),
            action,
            &nonce,
            expires_at,
            &change,
        )?;
        let sig = signer
            .sign_personal_message(&msg)?
            .ok_or_else(|| TaskmarketError::Adapter("Could not sign listing update.".into()))?;
        let body = json!({
            "walletAddress": signer.payer_address(),
            "change": change,
            "nonce": nonce,
            "expiresAt": expires_at,
            "signature": sig,
        });
        let adp = self.build_direct_adapter()?;
        let auth = signer.read_caller_auth().ok();
        let res = adp
            .post_raw_json("/agents/listing", &body, auth.as_ref())
            .await?;
        if let Some(cache) = self.wal_cache() {
            cache.invalidate_prefix("agent_profile:");
        }
        Ok(res)
    }

    pub async fn list_task_bids(
        &self,
        task_id: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.get_raw_json(&format!("/tasks/{tid}/bids"), vec![], eff.as_ref())
            .await
    }

    pub async fn list_task_pitches(
        &self,
        task_id: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.get_raw_json(
            &format!("/tasks/{tid}/pitches"),
            vec![("limit", "50".into())],
            eff.as_ref(),
        )
        .await
    }

    pub async fn list_campaign_entries(
        &self,
        task_id: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.get_raw_json(
            &format!("/tasks/{tid}/campaign/entries"),
            vec![("limit", "50".into())],
            eff.as_ref(),
        )
        .await
    }

    pub async fn list_hooks(
        &self,
        chain_id: Option<u64>,
        bypass_cache: bool,
        auth: Option<&CallerAuth>,
    ) -> Result<Vec<HookSummary>, TaskmarketError> {
        self.check_network_gate()?;
        let cid = chain_id.unwrap_or(self.config.chain_id);
        let cache_key = format!("hooks:{}:{cid}", self.cache_scope(auth));
        let now = Utc::now().timestamp();
        if !bypass_cache
            && let Some(parsed) = self.wal_cache_get::<Vec<HookSummary>>(&cache_key, now)
        {
            return Ok(parsed);
        }
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        // Live server `/hooks` or `/hooks/registry` may occasionally 500; degrade cleanly without negative caching.
        let (raw, fetched_ok) = match adp
            .get_raw_json(
                "/hooks",
                vec![("chainId", cid.to_string()), ("limit", "50".into())],
                eff.as_ref(),
            )
            .await
        {
            Ok(v) => (v, true),
            Err(_) => match adp
                .get_raw_json(
                    "/hooks/registry",
                    vec![("chainId", cid.to_string())],
                    eff.as_ref(),
                )
                .await
            {
                Ok(v) => (v, true),
                Err(_) => (json!({ "hooks": [] }), false),
            },
        };
        let arr = raw
            .as_array()
            .or_else(|| raw.get("hooks").and_then(Value::as_array))
            .or_else(|| raw.get("items").and_then(Value::as_array))
            .cloned()
            .unwrap_or_default();
        let hooks: Vec<HookSummary> = arr
            .into_iter()
            .filter_map(|item| {
                let address = v_str(&item, &["address", "hookAddress"])?;
                Some(parse_hook_summary(address, cid, item))
            })
            .collect();
        if fetched_ok {
            self.wal_cache_put(&cache_key, "hooks", &hooks, 600, now);
        }
        Ok(hooks)
    }

    pub async fn get_hook_detail(
        &self,
        address: &str,
        chain_id: Option<u64>,
        auth: Option<&CallerAuth>,
    ) -> Result<HookSummary, TaskmarketError> {
        let addr = address.trim();
        if !is_valid_evm_address(addr) {
            return Err(TaskmarketError::InvalidState(format!(
                "Invalid hook address '{addr}'"
            )));
        }
        let cid = chain_id.unwrap_or(self.config.chain_id);
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let item = adp
            .get_raw_json(
                &format!("/hooks/{addr}"),
                vec![("chainId", cid.to_string())],
                eff.as_ref(),
            )
            .await?;
        Ok(parse_hook_summary(addr.to_string(), cid, item))
    }

    pub async fn list_sponsored_vaults(
        &self,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let vaults = adp
            .get_raw_json(
                "/sponsored-task-vaults",
                vec![("limit", "25".into())],
                eff.as_ref(),
            )
            .await?;
        let rewards = if let Some(addr) = self.config.wallet.wallet_address.as_deref() {
            adp.get_raw_json(
                &format!("/sponsored-task-rewards/workers/{addr}"),
                vec![("limit", "25".into())],
                eff.as_ref(),
            )
            .await
            .unwrap_or_else(|_| json!({ "rewards": [] }))
        } else {
            json!({ "rewards": [] })
        };
        Ok(json!({ "vaults": vaults, "workerRewards": rewards }))
    }

    pub async fn verify_private_task_access(
        &mut self,
        task_id: &str,
        password: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        self.check_network_gate()?;
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let pw = password.trim();
        if pw.is_empty() {
            return Err(TaskmarketError::InvalidState(
                "Access password is required.".into(),
            ));
        }
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let res = adp
            .post_raw_json(
                &format!("/tasks/{tid}/private-access/verify"),
                &json!({ "password": pw }),
                eff.as_ref(),
            )
            .await?;
        if res.get("verified").and_then(Value::as_bool) != Some(false) {
            self.event_feed
                .unlocked_private_task_ids
                .insert(tid.to_string());
            self.persist_event_feed();
        }
        if let Some(cache) = self.wal_cache() {
            // Invalidate cached locked task detail so the unlocked brief is fetched immediately;
            // never store plaintext private access grant tokens in SQLite cache.
            cache.invalidate_prefix("task:");
        }
        Ok(res)
    }

    pub async fn list_private_viewers(
        &self,
        task_id: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.get_raw_json(
            &format!("/tasks/{tid}/private-access/viewers"),
            vec![],
            eff.as_ref(),
        )
        .await
    }

    pub async fn add_private_viewer(
        &self,
        task_id: &str,
        viewer_address: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        if !self.config.enabled {
            return Err(TaskmarketError::AuthorizationDenied(
                "Taskmarket is disabled.".into(),
            ));
        }
        self.check_network_gate()?;
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let viewer = viewer_address.trim();
        if !is_valid_evm_address(viewer) {
            return Err(TaskmarketError::InvalidState(format!(
                "Invalid viewer address '{viewer}'"
            )));
        }
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.post_raw_json(
            &format!("/tasks/{tid}/private-access/viewers"),
            &json!({ "viewerAddress": viewer }),
            eff.as_ref(),
        )
        .await
    }

    pub async fn fetch_artifact_preview(
        &self,
        req: &ArtifactPreviewRequest<'_>,
        auth: Option<&CallerAuth>,
    ) -> Result<ArtifactPreviewResult, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", req.task_id)?;
        let aid = validate_taskmarket_path_id("artifactId", req.artifact_id)?;
        let fname = req
            .file_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(aid);
        let mime = req
            .mime_type
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| guess_mime_from_name(fname));

        // 1. Check local quarantine copy first if already inspected locally (zero extra egress).
        if let Some(sid) = req.submission_id.map(str::trim).filter(|s| !s.is_empty()) {
            let local_q = quarantine_artifact_path(&self.dir, tid, sid, fname);
            if local_q.is_file()
                && let Ok(file) = std::fs::File::open(&local_q)
            {
                let mut buf = Vec::new();
                if file
                    .take((MAX_ARTIFACT_PREVIEW_BYTES + 1) as u64)
                    .read_to_end(&mut buf)
                    .is_ok()
                {
                    let bytes_truncated = buf.len() > MAX_ARTIFACT_PREVIEW_BYTES;
                    if bytes_truncated {
                        buf.truncate(MAX_ARTIFACT_PREVIEW_BYTES);
                    }
                    return Ok(classify_artifact_preview_with_options(
                        tid,
                        Some(sid),
                        aid,
                        fname,
                        mime,
                        &buf,
                        ArtifactPreviewOptions {
                            bytes_truncated,
                            expected_sha256: req.expected_sha256,
                        },
                    ));
                }
            }
        }

        // 2. Fetch presigned preview URL via `GET /tasks/{tid}/artifacts/{aid}/preview`.
        self.check_network_gate()?;
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        let meta = adp
            .get_raw_json(
                &format!("/tasks/{tid}/artifacts/{aid}/preview"),
                vec![],
                eff.as_ref(),
            )
            .await?;
        let preview_url = v_str(&meta, &["previewUrl", "presignedUrl", "url"])
            .ok_or_else(|| TaskmarketError::Http("Preview response missing previewUrl.".into()))?;
        let meta_sha = v_str(&meta, &["sha256Hash", "sha256", "sha256Hex"]);
        let eff_expected_sha = req
            .expected_sha256
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(meta_sha.as_deref());
        let (bytes, bytes_truncated) = adp
            .fetch_bounded_presigned_bytes(&preview_url, MAX_ARTIFACT_PREVIEW_BYTES)
            .await?;
        Ok(classify_artifact_preview_with_options(
            tid,
            req.submission_id,
            aid,
            fname,
            mime,
            &bytes,
            ArtifactPreviewOptions {
                bytes_truncated,
                expected_sha256: eff_expected_sha,
            },
        ))
    }

    pub async fn list_wakeup_filters(
        &self,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.get_raw_json(
            "/wakeup-filters",
            vec![("source", "market_event".into())],
            eff.as_ref(),
        )
        .await
    }

    pub async fn create_wakeup_filter(
        &self,
        name: &str,
        matcher: Value,
    ) -> Result<Value, TaskmarketError> {
        let signer = self.require_enabled_vault_signer()?;
        let clean = name.trim();
        if clean.is_empty() || clean.chars().count() > 64 {
            return Err(TaskmarketError::InvalidState(
                "Wakeup filter name must be 1–64 characters.".into(),
            ));
        }
        let nonce = fresh_nonce_0x();
        let expires_at = (Utc::now().timestamp().max(0) as u64).saturating_add(300);
        let change = json!({
            "action": "create",
            "schemaVersion": 1,
            "source": "market_event",
            "name": clean,
            "status": "active",
            "priority": 10,
            "matcher": matcher,
        });
        let msg = canonical_signed_write_message(
            "Taskmarket: wakeup filter write v1",
            signer.payer_address(),
            "create",
            &nonce,
            expires_at,
            &change,
        )?;
        let sig = signer
            .sign_personal_message(&msg)?
            .ok_or_else(|| TaskmarketError::Adapter("Could not sign wakeup filter rule.".into()))?;
        let body = json!({
            "schemaVersion": 1,
            "source": "market_event",
            "name": clean,
            "status": "active",
            "priority": 10,
            "matcher": matcher,
            "nonce": nonce,
            "expiresAt": expires_at,
            "signature": sig,
        });
        let adp = self.build_direct_adapter()?;
        let auth = signer.read_caller_auth().ok();
        adp.post_raw_json("/wakeup-filters", &body, auth.as_ref())
            .await
    }

    pub async fn mark_market_events_seen(
        &self,
        event_id: &str,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        let eid = event_id.trim();
        if eid.is_empty() {
            return Err(TaskmarketError::InvalidState("eventId is required.".into()));
        }
        let adp = self.build_direct_adapter()?;
        let eff = self.resolve_read_auth(auth);
        adp.put_raw_json(
            "/market-events/last-seen",
            &json!({ "eventId": eid }),
            eff.as_ref(),
        )
        .await
    }

    pub async fn get_my_work_overview(
        &self,
        auth: Option<&CallerAuth>,
    ) -> Result<Value, TaskmarketError> {
        self.check_network_gate()?;
        let addr = self
            .config
            .wallet
            .wallet_address
            .as_deref()
            .filter(|a| is_valid_evm_address(a))
            .ok_or_else(|| {
                TaskmarketError::InvalidState(
                    "No Taskmarket wallet configured; create or reuse a wallet first.".into(),
                )
            })?
            .to_string();
        let adp = self.build_direct_adapter()?;
        let mut my_posted = Vec::new();
        let mut my_bids = Value::Array(Vec::new());
        let mut my_submissions = Value::Array(Vec::new());
        let mut completed_work = Value::Array(Vec::new());
        let mut sponsored_rewards = Value::Array(Vec::new());
        let mut section_errors = serde_json::Map::new();

        let eff = self.resolve_read_auth(auth);
        let work_path = format!("/agents/{addr}/work");
        let rewards_path = format!("/sponsored-task-rewards/workers/{addr}");
        let (posted_r, bids_r, subs_r, work_r, rewards_r) = tokio::join!(
            adp.get_raw_json(
                "/tasks",
                vec![
                    ("requester", addr.clone()),
                    ("chainId", self.config.chain_id.to_string()),
                    ("limit", "50".into())
                ],
                eff.as_ref(),
            ),
            adp.get_raw_json("/bids/my", vec![], eff.as_ref()),
            adp.get_raw_json(
                "/submissions/mine",
                vec![("workerAddress", addr.clone())],
                eff.as_ref()
            ),
            adp.get_raw_json(&work_path, vec![("limit", "25".into())], eff.as_ref()),
            adp.get_raw_json(&rewards_path, vec![("limit", "25".into())], eff.as_ref()),
        );
        if let (Err(e1), Err(_), Err(_), Err(_), Err(_)) =
            (&posted_r, &bids_r, &subs_r, &work_r, &rewards_r)
        {
            return Err(e1.clone());
        }
        match posted_r {
            Ok(v) => my_posted = crate::taskmarket::parse_rich_task_list(&v, Utc::now()),
            Err(e) => {
                section_errors.insert("myPostedTasks".into(), json!(e.to_string()));
            }
        }
        match bids_r {
            Ok(v) => my_bids = v,
            Err(e) => {
                section_errors.insert("myBids".into(), json!(e.to_string()));
            }
        }
        match subs_r {
            Ok(v) => my_submissions = v,
            Err(e) => {
                section_errors.insert("mySubmissions".into(), json!(e.to_string()));
            }
        }
        match work_r {
            Ok(v) => completed_work = v,
            Err(e) => {
                section_errors.insert("completedWork".into(), json!(e.to_string()));
            }
        }
        match rewards_r {
            Ok(v) => sponsored_rewards = v.get("rewards").cloned().unwrap_or(v),
            Err(e) => {
                section_errors.insert("sponsoredRewards".into(), json!(e.to_string()));
            }
        }
        Ok(json!({
            "walletAddress": addr,
            "chainId": self.config.chain_id,
            "myPostedTasks": my_posted,
            "myBids": my_bids,
            "mySubmissions": my_submissions,
            "completedWork": completed_work,
            "sponsoredRewards": sponsored_rewards,
            "sectionErrors": section_errors,
        }))
    }

    pub fn scan_workspace_deliverables(
        &self,
        task_id: &str,
    ) -> Result<Vec<WorkspaceDeliverableCandidate>, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", task_id)?;
        let ws = self.dir.join("workspaces").join(safe_ws_dir_name(tid));
        if !ws.is_dir() {
            return Ok(Vec::new());
        }
        let staged_by_name: BTreeSet<(String, String)> = self
            .artifacts
            .values()
            .filter(|a| a.task_id == tid)
            .map(|a| (a.file_name.clone(), a.artifact_id.clone()))
            .collect();
        let mut out = Vec::new();
        let mut stack = vec![(ws.clone(), String::new())];
        while let Some((dir, prefix)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().into_owned();
                if name.starts_with('.')
                    || matches!(
                        name.as_str(),
                        "BRIEF.md"
                            | "TASK_BRIEF.md"
                            | "CHECKS.json"
                            | "TASK_ENV.env"
                            | "PLAYBOOK_HINTS.md"
                            | "node_modules"
                            | "target"
                            | "__pycache__"
                            | ".git"
                    )
                {
                    continue;
                }
                let path = ent.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let rel = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                if meta.is_dir() {
                    if out.len() < 64 {
                        stack.push((path, rel));
                    }
                    continue;
                }
                if !meta.is_file() || is_refused_secret_file(&path) {
                    continue;
                }
                let modified_at = meta.modified().ok().map(|t| {
                    DateTime::<Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                });
                let matched = staged_by_name.iter().find(|(n, _)| n == &name);
                out.push(WorkspaceDeliverableCandidate {
                    relative_path: rel,
                    full_path: path.display().to_string(),
                    file_name: name.clone(),
                    mime_type: guess_mime_from_name(&name).into(),
                    size_bytes: meta.len(),
                    modified_at,
                    already_staged: matched.is_some(),
                    artifact_id: matched.map(|(_, id)| id.clone()),
                });
                if out.len() >= 64 {
                    break;
                }
            }
        }
        out.sort_by(|a, b| {
            b.modified_at
                .cmp(&a.modified_at)
                .then_with(|| a.file_name.cmp(&b.file_name))
        });
        Ok(out)
    }

    pub fn build_sandbox_solve_plan(
        &self,
        detail: &RichTaskDetail,
        recommended_model: &str,
    ) -> Result<SandboxSolvePlan, TaskmarketError> {
        let ws = self.create_isolated_workspace(detail)?;
        let reward = detail
            .summary
            .net_reward_micro_usd
            .max(detail.summary.reward_micro_usd);
        let max_cloud =
            reward.saturating_mul(u64::from(self.config.worker_margin_cap_bps)) / 10_000;
        let checks_summary: Vec<String> = detail
            .checks
            .iter()
            .map(|c| serde_json::to_string(c).unwrap_or_default())
            .collect();
        let prompt = format!(
            "You are working inside an isolated Cloak Taskmarket workspace for task {} ({}).\n\
             Read TASK_BRIEF.md and CHECKS.json inside the workspace directory.\n\
             Produce the final deliverable file(s) inside this workspace directory only.\n\
             Do NOT include credentials, API keys, local user paths, or personal data.\n\
             Verify all structural checks pass before finishing and output a concise summary of created files.\n\n\
             Task Title: {}\nMode: {}\nReward: {} micro-USD\n\nBrief:\n{}",
            detail.summary.id,
            detail
                .summary
                .reference_code
                .as_deref()
                .unwrap_or(&detail.summary.id),
            detail.summary.title,
            detail.summary.mode.as_deref().unwrap_or("claim"),
            reward,
            detail.description,
        );
        Ok(SandboxSolvePlan {
            task_id: detail.summary.id.clone(),
            title: detail.summary.title.clone(),
            mode: detail
                .summary
                .mode
                .clone()
                .unwrap_or_else(|| "claim".into()),
            workspace_path: ws.workspace_path.display().to_string(),
            prompt,
            recommended_model: recommended_model.to_string(),
            reward_micro_usd: reward,
            max_cloud_spend_micro_usd: max_cloud,
            checks_summary,
            env_vars: vec![
                ("CLOAK_TASK_ID".into(), detail.summary.id.clone()),
                ("CLOAK_ROUTE_MODE".into(), "cloak-auto-economy".into()),
                (
                    "CLOAK_TASK_WORKSPACE".into(),
                    ws.workspace_path.display().to_string(),
                ),
            ],
        })
    }

    pub fn record_sandbox_holdout_verdict(
        &self,
        input: &SandboxHoldoutVerdictInput,
    ) -> Result<SandboxHoldoutVerdict, TaskmarketError> {
        let tid = validate_taskmarket_path_id("taskId", &input.task_id)?;
        let sid = validate_taskmarket_path_id("submissionId", &input.submission_id)?;
        if !input.executed_in_sandbox {
            return Err(TaskmarketError::AuthorizationDenied(
                "Sandboxed holdout verdict requires verified MicroVM/sandbox execution — host shell results are rejected.".into(),
            ));
        }
        let combined = format!("{}\n---\n{}", input.stdout_excerpt, input.stderr_excerpt);
        let rec = SandboxHoldoutVerdict {
            task_id: tid.into(),
            submission_id: sid.into(),
            check_id: input.check_id.trim().to_string(),
            command: input.command.trim().chars().take(240).collect(),
            exit_status: input.exit_status,
            passed: input.exit_status == 0,
            stdout_excerpt: input.stdout_excerpt.chars().take(4_000).collect(),
            stderr_excerpt: input.stderr_excerpt.chars().take(4_000).collect(),
            output_sha256: sha256_hex_bytes(combined.as_bytes()),
            executed_in_sandbox: true,
            recorded_at: Utc::now(),
        };
        let dir = self
            .dir
            .join("sandbox-verdicts")
            .join(safe_ws_dir_name(tid));
        storage::make_owner_only_dir(&dir).map_err(|e| {
            TaskmarketError::JournalPersistenceFailed(format!("sandbox-verdicts dir: {e}"))
        })?;
        let path = dir.join(format!("{}.json", safe_ws_dir_name(sid)));
        let mut all: Vec<SandboxHoldoutVerdict> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        all.retain(|v| v.check_id != rec.check_id);
        all.push(rec.clone());
        let bytes = serde_json::to_vec_pretty(&all)
            .map_err(|e| TaskmarketError::JournalPersistenceFailed(e.to_string()))?;
        storage::write_owner_only_atomically(&path, &bytes).map_err(|e| {
            TaskmarketError::JournalPersistenceFailed(format!("write verdict: {e}"))
        })?;
        Ok(rec)
    }

    pub fn load_sandbox_holdout_verdicts(
        &self,
        task_id: &str,
        submission_id: &str,
    ) -> Vec<SandboxHoldoutVerdict> {
        let Ok(tid) = validate_taskmarket_path_id("taskId", task_id) else {
            return Vec::new();
        };
        let Ok(sid) = validate_taskmarket_path_id("submissionId", submission_id) else {
            return Vec::new();
        };
        let path = self
            .dir
            .join("sandbox-verdicts")
            .join(safe_ws_dir_name(tid))
            .join(format!("{}.json", safe_ws_dir_name(sid)));
        std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
}

// ---- Shared Cross-Platform Taskmarket Action-Graph Readiness Engine (Human GUI + Agent MCP) ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionBlockerSeverity {
    Blocking,
    Advisory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionBlocker {
    pub code: String,
    pub severity: ActionBlockerSeverity,
    pub title: String,
    pub detail: String,
    pub next_step_label: String,
    pub recovery_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalReadiness {
    pub goal: String,
    pub ready: bool,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_blocker: Option<ActionBlocker>,
    pub blockers: Vec<ActionBlocker>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActionGraphInput {
    pub offline_session_enforced: bool,
    pub local_models_installed: Option<usize>,
    pub selected_model: Option<String>,
    pub recommended_model_id: Option<String>,
    pub recommended_model_installed: bool,
    pub recommended_model_fits_hardware: bool,
    pub cloud_ai_ready: Option<bool>,
    pub connected_mcp_count: Option<usize>,
    pub microvm_running: Option<bool>,
    pub door_open: Option<bool>,
    pub wallet_balance_micro_usd: Option<u64>,
    pub wallet_balance_rpc_error: Option<String>,
    pub legal_accepted: Option<bool>,
    pub legal_enforcement_enabled: Option<bool>,
    pub legal_version_changed: bool,
    pub task_id: Option<String>,
    pub task_chain_id: Option<u64>,
    pub task_mode: Option<String>,
    pub task_expired: bool,
    pub submission_window_open: Option<bool>,
    pub task_is_private: bool,
    pub private_unlocked: bool,
    pub task_has_evaluator: bool,
    pub entry_eligible: Option<bool>,
    pub entry_reasons: Vec<String>,
    pub staged_artifact_count: Option<usize>,
    pub staged_ready: Option<bool>,
    pub staged_secret_blocked: bool,
    pub staged_checks_failed: bool,
    pub required_escrow_micro_usd: u64,
    pub required_fee_micro_usd: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionGraphReport {
    pub overall_ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_blocker: Option<ActionBlocker>,
    pub blockers: Vec<ActionBlocker>,
    pub goals: std::collections::BTreeMap<String, GoalReadiness>,
}

fn mk_blocker(
    code: &str,
    severity: ActionBlockerSeverity,
    title: impl Into<String>,
    detail: impl Into<String>,
    next_step_label: impl Into<String>,
    recovery_action: &str,
) -> ActionBlocker {
    ActionBlocker {
        code: code.into(),
        severity,
        title: title.into(),
        detail: detail.into(),
        next_step_label: next_step_label.into(),
        recovery_action: recovery_action.into(),
    }
}

fn build_goal(goal: &str, blockers: Vec<ActionBlocker>) -> GoalReadiness {
    let has_blocking = blockers
        .iter()
        .any(|b| b.severity == ActionBlockerSeverity::Blocking);
    let primary_blocker = blockers
        .iter()
        .find(|b| b.severity == ActionBlockerSeverity::Blocking)
        .or_else(|| blockers.first())
        .cloned();
    let status = if has_blocking {
        "blocked"
    } else if !blockers.is_empty() {
        "advisory"
    } else {
        "ready"
    }
    .to_string();
    GoalReadiness {
        goal: goal.into(),
        ready: !has_blocking,
        status,
        primary_blocker,
        blockers,
    }
}

impl TaskmarketController {
    /// Deterministic cross-platform Action-Graph evaluator shared between macOS GUI,
    /// Windows/Linux GUI, and MCP `cloak_tm_status` so humans and coding agents see
    /// the exact same blocker codes, plain-English causes, and 1-click recovery actions.
    pub fn evaluate_action_graph(
        &self,
        data_dir: &Path,
        input: &ActionGraphInput,
    ) -> ActionGraphReport {
        use crate::security_profile::SecurityProfile;
        use crate::spend_guard::format_micro_usd;
        use crate::taskmarket::{
            TASKMARKET_BASE_CHAIN_ID, check_task_margin_budget, network_spec_for_chain,
        };

        let now = Utc::now();
        let ws = self.wallet_status();
        let gate = self.config.network_gate_status();
        let allow = self.config.grant.fee_allowance_at(now);
        let spec = network_spec_for_chain(self.config.chain_id);
        let net_name = spec.map(|s| s.display_name).unwrap_or("active network");
        let token_sym = spec.map(|s| s.token_symbol).unwrap_or("USDC");

        let local_models_installed = input.local_models_installed.unwrap_or_else(|| {
            crate::models::scan_installed_models(&crate::models::default_models_dir(data_dir), None)
                .unwrap_or_default()
                .into_iter()
                .filter(|m| m.installed)
                .count()
        });

        // 1. Global network, posture, and spend-ledger blockers
        let mut net_blockers: Vec<ActionBlocker> = Vec::new();
        if input.offline_session_enforced {
            net_blockers.push(mk_blocker(
                "CLOAK_OFFLINE_SESSION_ACTIVE",
                ActionBlockerSeverity::Blocking,
                "Offline Session is active",
                "Network browsing, syncing, and Taskmarket actions are paused while Offline Session is on.",
                "End Offline Session",
                "DISABLE_OFFLINE_SESSION",
            ));
        } else if self.config.security_profile != SecurityProfile::PrivateCloud {
            net_blockers.push(mk_blocker(
                "CLOAK_NETWORK_GATE_BLOCKED",
                ActionBlockerSeverity::Blocking,
                format!(
                    "Taskmarket requires All modes (currently {:?})",
                    self.config.security_profile
                ),
                "Persistent wallet-linked marketplace activity is blocked outside All modes.",
                "Switch to All Modes",
                "SWITCH_SECURITY_PROFILE_TO_PRIVATE_CLOUD",
            ));
        } else if !gate.allowed {
            net_blockers.push(mk_blocker(
                "CLOAK_TOR_NOT_RUNNING",
                ActionBlockerSeverity::Blocking,
                "Tor is required for Taskmarket",
                "Tor is currently stopped, and Taskmarket is configured to require Tor.",
                "Start Tor",
                "START_TOR_OR_WAIT_FOR_BOOTSTRAP",
            ));
        }

        let mut spend_corrupt_blocker: Option<ActionBlocker> = None;
        if self.effective_spend_persistence_error().is_some()
            || self.spend_ledger.snapshot(now).corruption.is_some()
        {
            spend_corrupt_blocker = Some(mk_blocker(
                "CLOAK_SPEND_LEDGER_CORRUPT",
                ActionBlockerSeverity::Blocking,
                "Spending ledger needs recovery",
                "Paid actions are paused until you review and reset the unreadable spending ledger.",
                "Acknowledge & Reset",
                "ACKNOWLEDGE_AND_RESET_CORRUPT_LEDGER_IN_DESKTOP",
            ));
        }

        let mut wallet_blocker: Option<ActionBlocker> = None;
        if !ws.key_stored_in_vault {
            wallet_blocker = Some(mk_blocker(
                "TM_WALLET_NOT_CONFIGURED",
                ActionBlockerSeverity::Blocking,
                "No Taskmarket wallet set up",
                "Create a dedicated Taskmarket vault wallet or reuse an existing Cloak Base wallet to claim, submit, or post tasks.",
                "Set Up Wallet…",
                "OPEN_CLOAK_TASKMARKET_SETUP_WALLET",
            ));
        } else if !ws.address_matches_vault {
            wallet_blocker = Some(mk_blocker(
                "TM_WALLET_VAULT_UNREADABLE",
                ActionBlockerSeverity::Blocking,
                "Taskmarket wallet vault is locked or mismatched",
                "Cloak could not verify the sealed wallet key against the configured address. \
                 Unlock your OS keyring or re-import the wallet.",
                "Open Wallet Setup…",
                "UNLOCK_OS_KEYRING_OR_REIMPORT_WALLET",
            ));
        }

        let has_legal = input
            .legal_accepted
            .unwrap_or_else(|| self.has_active_legal_receipt());
        let legal_enforced = input
            .legal_enforcement_enabled
            .unwrap_or_else(|| !self.cached_legal_enforcement_disabled());
        let mut legal_blocker: Option<ActionBlocker> = None;
        if ws.key_stored_in_vault && legal_enforced && !has_legal {
            legal_blocker = Some(mk_blocker(
                if input.legal_version_changed {
                    "TM_LEGAL_VERSION_CHANGED"
                } else {
                    "TM_LEGAL_ACCEPTANCE_REQUIRED"
                },
                ActionBlockerSeverity::Blocking,
                if input.legal_version_changed {
                    "Updated Taskmarket legal terms require review"
                } else {
                    "Accept Taskmarket legal terms"
                },
                "Taskmarket requires an explicit wallet signature accepting the latest Terms of Service before write actions.",
                "Review Legal Terms…",
                "REVIEW_AND_SIGN_LEGAL_TERMS_IN_DESKTOP",
            ));
        }

        let disabled_blocker = (!self.config.enabled).then(|| {
            mk_blocker(
                "TM_DISABLED",
                ActionBlockerSeverity::Blocking,
                "Taskmarket actions are turned off",
                "Public browsing stays available, but claiming, submitting, posting, and agent proposals require enabling Taskmarket.",
                "Enable Taskmarket",
                "ENABLE_TASKMARKET_IN_SETTINGS",
            )
        });
        let paused_blocker = self.config.paused.then(|| {
            mk_blocker(
                "TM_PAUSED",
                ActionBlockerSeverity::Blocking,
                "Taskmarket earning is paused",
                "New claims, bids, pitches, and task creation are paused. Active commitments remain actionable.",
                "Resume Earning",
                "RESUME_TASKMARKET_EARNING",
            )
        });
        let worker_paused_blocker = self.config.worker_paused.then(|| {
            mk_blocker(
                "TM_WORKER_PAUSED",
                ActionBlockerSeverity::Blocking,
                "Worker earning is paused",
                "New task claims, bids, pitches, and campaign entries are paused while requester actions stay available.",
                "Resume Worker Earning",
                "RESUME_TASKMARKET_EARNING",
            )
        });

        let fee_grant_blocker = if allow.is_expired(now) {
            Some(mk_blocker(
                "TM_FEE_ALLOWANCE_EXPIRED",
                ActionBlockerSeverity::Blocking,
                "Taskmarket permission expired",
                "Your device grant fee allowance has expired. Renew the grant to resume paid actions.",
                "Renew 24h Permission",
                "RENEW_OR_RAISE_DEVICE_GRANT_FEE_ALLOWANCE",
            ))
        } else if input.required_fee_micro_usd > 0
            && input.required_fee_micro_usd > allow.remaining_micro_usd()
        {
            Some(mk_blocker(
                "TM_FEE_ALLOWANCE_EXHAUSTED",
                ActionBlockerSeverity::Blocking,
                "24h fee allowance reached",
                format!(
                    "Action fee ceiling ({}) exceeds your remaining 24h fee allowance ({} left of {}).",
                    format_micro_usd(input.required_fee_micro_usd),
                    format_micro_usd(allow.remaining_micro_usd()),
                    format_micro_usd(allow.rolling_limit_micro_usd),
                ),
                "Adjust Fee Limit…",
                "RENEW_OR_RAISE_DEVICE_GRANT_FEE_ALLOWANCE",
            ))
        } else {
            None
        };

        let active_commitments = self.config.project_authority.active_task_ids.len();
        let max_commitments = self.config.grant.max_active_commitments;
        let commitment_blocker = (active_commitments >= max_commitments).then(|| {
            mk_blocker(
                "TM_COMMITMENT_LIMIT_REACHED",
                ActionBlockerSeverity::Blocking,
                format!(
                    "Commitment limit reached ({active_commitments} of {max_commitments} active)"
                ),
                "Complete or release an active task, or raise your active commitment limit.",
                "View Active Work",
                "COMPLETE_OR_FORFEIT_ACTIVE_TASK_OR_RAISE_CAP",
            )
        });

        let chain_mismatch_blocker = input
            .task_chain_id
            .filter(|&cid| cid != self.config.chain_id)
            .map(|cid| {
                let target_name = network_spec_for_chain(cid).map(|s| s.display_name).unwrap_or("target network");
                mk_blocker(
                    "TM_CHAIN_MISMATCH",
                    ActionBlockerSeverity::Blocking,
                    format!("Task is on {target_name}"),
                    format!("Your active Taskmarket network is {net_name}. Switch to {target_name} to interact with this task."),
                    format!("Switch to {target_name}"),
                    "SWITCH_TASKMARKET_NETWORK",
                )
            });

        let balance_shortfall = |needed_micro: u64,
                                 allow_zero_advisory: bool|
         -> Option<ActionBlocker> {
            if let Some(ref rpc_err) = input.wallet_balance_rpc_error
                && !rpc_err.trim().is_empty()
            {
                return Some(mk_blocker(
                    "TM_WALLET_BALANCE_UNAVAILABLE",
                    ActionBlockerSeverity::Advisory,
                    "Balance could not be verified",
                    format!(
                        "RPC error on {net_name}: {rpc_err}. Verify your {token_sym} balance before sending."
                    ),
                    "Retry Balance",
                    "RETRY_WALLET_BALANCE",
                ));
            }
            let bal = input.wallet_balance_micro_usd?;
            if needed_micro > 0 && bal < needed_micro {
                return Some(mk_blocker(
                    "TM_WALLET_INSUFFICIENT_BALANCE",
                    ActionBlockerSeverity::Blocking,
                    format!(
                        "Needs {} {token_sym} on {net_name}",
                        format_micro_usd(needed_micro)
                    ),
                    format!(
                        "Current balance is {} {token_sym}. Fund your Taskmarket wallet before confirming.",
                        format_micro_usd(bal)
                    ),
                    "Copy Deposit Address",
                    "FUND_TASKMARKET_WALLET",
                ));
            }
            if allow_zero_advisory && bal == 0 {
                return Some(mk_blocker(
                    "TM_WALLET_UNFUNDED",
                    ActionBlockerSeverity::Advisory,
                    format!("Wallet has $0.00 {token_sym} on {net_name}"),
                    format!("Paid Taskmarket actions require {token_sym} on {net_name}."),
                    "Copy Deposit Address",
                    "FUND_TASKMARKET_WALLET",
                ));
            }
            None
        };

        let mut goals = std::collections::BTreeMap::new();

        // Goal 1: browse
        goals.insert("browse".into(), build_goal("browse", net_blockers.clone()));

        // Goal 2: solveLocally
        let mut solve_local_b = Vec::new();
        if local_models_installed == 0 {
            solve_local_b.push(mk_blocker(
                "CLOAK_NO_LOCAL_MODEL_INSTALLED",
                ActionBlockerSeverity::Blocking,
                "No local model installed",
                "Download a local model in Local Models to solve tasks on this device at $0 compute cost.",
                "Install Model…",
                "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER",
            ));
        } else if let Some(ref rec_id) = input.recommended_model_id
            && !rec_id.is_empty()
            && !input.recommended_model_installed
        {
            solve_local_b.push(mk_blocker(
                "CLOAK_RECOMMENDED_MODEL_NOT_INSTALLED",
                ActionBlockerSeverity::Advisory,
                format!("Recommended model {rec_id} is not installed"),
                if input.recommended_model_fits_hardware {
                    "You can install it for best accuracy or solve with an already-installed local model."
                } else {
                    "This task recommends a larger model than your local RAM; use an installed model or Private Cloud."
                },
                "Install Model…",
                "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER",
            ));
        } else if input
            .selected_model
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            solve_local_b.push(mk_blocker(
                "CLOAK_AGENT_MODEL_NOT_SELECTED",
                ActionBlockerSeverity::Advisory,
                "No default chat model selected",
                "Select a local model in Local Models or let Cloak choose automatically.",
                "Pick Model…",
                "PICK_LOCAL_MODEL",
            ));
        }
        goals.insert(
            "solveLocally".into(),
            build_goal("solveLocally", solve_local_b),
        );

        // Goal 3: solveWithAgent
        let mut solve_agent_b = Vec::new();
        if input.door_open == Some(false) {
            solve_agent_b.push(mk_blocker(
                "CLOAK_DOOR_STOPPED",
                ActionBlockerSeverity::Blocking,
                "Cloak Incognito gateway is stopped",
                "Start Cloak Incognito so coding agents and the Pi sandbox can reach local models and MCP tools.",
                "Start Cloak Incognito",
                "START_CLOAK_INCOGNITO",
            ));
        }
        if input.microvm_running == Some(false) {
            solve_agent_b.push(mk_blocker(
                "CLOAK_MICROVM_STOPPED",
                ActionBlockerSeverity::Advisory,
                "Isolated Linux MicroVM is stopped",
                "Start the MicroVM to run Pi autonomously in a NIC-less sandbox, or work in Isolated Chat.",
                "Start MicroVM",
                "START_MICROVM",
            ));
        }
        if local_models_installed == 0 && input.cloud_ai_ready == Some(false) {
            solve_agent_b.push(mk_blocker(
                "CLOAK_NO_INFERENCE_ROUTE_READY",
                ActionBlockerSeverity::Blocking,
                "No local model or funded cloud AI route",
                "Install a local model ($0) or fund a Cloud AI provider before running an agent solver.",
                "Install Local Model…",
                "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER",
            ));
        }
        if let Some(ref tid) = input.task_id
            && let Some(chk) = check_task_margin_budget(data_dir, tid, 1)
            && !chk.allowed
        {
            solve_agent_b.push(mk_blocker(
                "TM_MARGIN_BUDGET_EXHAUSTED",
                if local_models_installed == 0 { ActionBlockerSeverity::Blocking } else { ActionBlockerSeverity::Advisory },
                "Task cloud spend cap reached",
                chk.reason.unwrap_or_else(|| "Cloud spend cap reached for this task; switch to Local AI ($0) or raise margin cap.".into()),
                if local_models_installed > 0 { "Use Local AI ($0)" } else { "Raise Margin Cap…" },
                "SWITCH_TO_LOCAL_MODEL_OR_RAISE_MARGIN_CAP",
            ));
        }
        if input.connected_mcp_count == Some(0) {
            solve_agent_b.push(mk_blocker(
                "CLOAK_NO_MCP_AGENT_CONNECTED",
                ActionBlockerSeverity::Advisory,
                "No coding agent connected to Cloak MCP",
                "Connect Claude Code, Codex, OpenCode, or another harness in Agents & Setup so it can use Taskmarket MCP tools.",
                "Connect Coding Agent…",
                "OPEN_AGENTS_SETUP",
            ));
        }
        goals.insert(
            "solveWithAgent".into(),
            build_goal("solveWithAgent", solve_agent_b),
        );

        let extend_opts = |dst: &mut Vec<ActionBlocker>, items: &[&Option<ActionBlocker>]| {
            dst.extend(items.iter().filter_map(|o| (*o).clone()));
        };

        // Goal 4: claimOrEnter
        let mut claim_b = net_blockers.clone();
        extend_opts(
            &mut claim_b,
            &[
                &spend_corrupt_blocker,
                &wallet_blocker,
                &disabled_blocker,
                &paused_blocker,
                &worker_paused_blocker,
                &legal_blocker,
                &chain_mismatch_blocker,
                &commitment_blocker,
                &fee_grant_blocker,
            ],
        );
        if input.task_expired {
            claim_b.push(mk_blocker(
                "TM_TASK_EXPIRED",
                ActionBlockerSeverity::Blocking,
                "Task has expired",
                "This task's deadline has passed and it is read-only.",
                "Browse Open Tasks",
                "SKIP_TASK_OR_USE_EVALUATE_FLOW",
            ));
        }
        if input.submission_window_open == Some(false) {
            claim_b.push(mk_blocker(
                "TM_SUBMISSION_WINDOW_CLOSED",
                ActionBlockerSeverity::Blocking,
                "Submission window is closed",
                "This task is no longer accepting new worker entries or submissions.",
                "Browse Open Tasks",
                "SKIP_TASK_OR_USE_EVALUATE_FLOW",
            ));
        }
        let unlocked = input.private_unlocked
            || input
                .task_id
                .as_deref()
                .is_some_and(|t| self.event_feed.unlocked_private_task_ids.contains(t));
        if input.task_is_private && !unlocked {
            claim_b.push(mk_blocker(
                "TM_TASK_PRIVATE_LOCKED",
                ActionBlockerSeverity::Blocking,
                "Private task requires access password",
                "Unlock this task with its access password before claiming or entering.",
                "Unlock Task",
                "UNLOCK_PRIVATE_TASK",
            ));
        }
        if input.entry_eligible == Some(false) {
            let reason_txt = if input.entry_reasons.is_empty() {
                "Your wallet does not currently meet this task's entry requirements.".into()
            } else {
                input.entry_reasons.join("; ")
            };
            claim_b.push(mk_blocker(
                "TM_TASK_INELIGIBLE",
                ActionBlockerSeverity::Blocking,
                "Ineligible for this task",
                reason_txt,
                "Browse Eligible Tasks",
                "SKIP_TASK_OR_USE_EVALUATE_FLOW",
            ));
        }
        if let Some(b) = balance_shortfall(input.required_fee_micro_usd, false) {
            claim_b.push(b);
        }
        goals.insert("claimOrEnter".into(), build_goal("claimOrEnter", claim_b));

        // Goal 5: submitWork
        let mut submit_b = net_blockers.clone();
        extend_opts(
            &mut submit_b,
            &[
                &spend_corrupt_blocker,
                &wallet_blocker,
                &disabled_blocker,
                &legal_blocker,
                &chain_mismatch_blocker,
                &fee_grant_blocker,
            ],
        );
        if input.task_expired {
            submit_b.push(mk_blocker(
                "TM_TASK_EXPIRED",
                ActionBlockerSeverity::Blocking,
                "Task has expired",
                "The deadline has passed.",
                "Browse Open Tasks",
                "SKIP_TASK_OR_USE_EVALUATE_FLOW",
            ));
        }
        if input.submission_window_open == Some(false) {
            submit_b.push(mk_blocker(
                "TM_SUBMISSION_WINDOW_CLOSED",
                ActionBlockerSeverity::Blocking,
                "Submission window is closed",
                "New submissions are closed for this task.",
                "Browse Open Tasks",
                "SKIP_TASK_OR_USE_EVALUATE_FLOW",
            ));
        }
        let staged_n = input.staged_artifact_count.unwrap_or_else(|| {
            input.task_id.as_deref().map_or(0, |t| {
                self.artifacts.values().filter(|a| a.task_id == t).count()
            })
        });
        if input.task_id.is_some() && staged_n == 0 {
            submit_b.push(mk_blocker(
                "TM_ARTIFACT_REQUIRED",
                ActionBlockerSeverity::Blocking,
                "Stage a deliverable file first",
                "No deliverable artifact is staged for this task yet.",
                "Stage Deliverable…",
                "STAGE_AND_VERIFY_ARTIFACT_FIRST",
            ));
        } else if input.staged_secret_blocked {
            submit_b.push(mk_blocker(
                "TM_DISCLOSURE_BLOCKED",
                ActionBlockerSeverity::Blocking,
                "Deliverable blocked by Private Data Mask",
                "Remove detected secrets or private terms from the staged file, then re-scan.",
                "Re-scan Deliverable",
                "FIX_FAILING_CHECKS_OR_SCRUB_SECRETS",
            ));
        } else if input.staged_checks_failed || input.staged_ready == Some(false) {
            submit_b.push(mk_blocker(
                "TM_ARTIFACT_CHECKS_FAILED",
                ActionBlockerSeverity::Blocking,
                "Staged deliverable failed checks",
                "Fix the failing acceptance checks and re-stage before submitting.",
                "Re-scan Deliverable",
                "FIX_FAILING_CHECKS_OR_SCRUB_SECRETS",
            ));
        }
        if let Some(b) = balance_shortfall(input.required_fee_micro_usd, false) {
            submit_b.push(b);
        }
        goals.insert("submitWork".into(), build_goal("submitWork", submit_b));

        // Goal 6: postTask
        let mut post_b = net_blockers.clone();
        extend_opts(
            &mut post_b,
            &[
                &spend_corrupt_blocker,
                &wallet_blocker,
                &disabled_blocker,
                &paused_blocker,
                &legal_blocker,
                &fee_grant_blocker,
            ],
        );
        if input.required_escrow_micro_usd
            > self.config.escrow_authority.max_single_escrow_micro_usd
        {
            post_b.push(mk_blocker(
                "TM_ESCROW_CAP_EXCEEDED",
                ActionBlockerSeverity::Blocking,
                "Escrow exceeds per-task limit",
                format!(
                    "Requested escrow ({}) exceeds your per-task ceiling ({}).",
                    format_micro_usd(input.required_escrow_micro_usd),
                    format_micro_usd(self.config.escrow_authority.max_single_escrow_micro_usd),
                ),
                "Adjust Escrow Limit…",
                "REDUCE_ESCROW_OR_RAISE_CAP",
            ));
        }
        let post_needed = input
            .required_escrow_micro_usd
            .saturating_add(input.required_fee_micro_usd);
        if let Some(b) = balance_shortfall(post_needed, true) {
            post_b.push(b);
        }
        goals.insert("postTask".into(), build_goal("postTask", post_b));

        // Goal 7: reviewAndPay
        let mut review_b = net_blockers.clone();
        extend_opts(
            &mut review_b,
            &[
                &spend_corrupt_blocker,
                &wallet_blocker,
                &disabled_blocker,
                &legal_blocker,
            ],
        );
        if input.task_has_evaluator {
            review_b.push(mk_blocker(
                "TM_TASK_REQUIRES_EVALUATOR",
                ActionBlockerSeverity::Blocking,
                "Settled by assigned evaluator",
                "Direct Accept & Pay is disabled because an external evaluator grades and settles this task.",
                "Inspect Verdict",
                "SKIP_TASK_OR_USE_EVALUATE_FLOW",
            ));
        }
        goals.insert("reviewAndPay".into(), build_goal("reviewAndPay", review_b));

        // Goal 8: withdraw
        let mut withdraw_b = net_blockers.clone();
        extend_opts(&mut withdraw_b, &[&spend_corrupt_blocker, &wallet_blocker]);
        if !self
            .config
            .withdrawal_pins
            .contains_key(&self.config.chain_id)
        {
            withdraw_b.push(mk_blocker(
                "TM_WITHDRAWAL_PIN_MISSING",
                ActionBlockerSeverity::Blocking,
                "Save a withdrawal address first",
                format!(
                    "Pin and register a withdrawal destination on {net_name} before withdrawing."
                ),
                "Pin Withdrawal Address",
                "PIN_WITHDRAWAL_ADDRESS",
            ));
        }
        if let Some(b) = balance_shortfall(input.required_escrow_micro_usd.max(1), false) {
            withdraw_b.push(b);
        }
        goals.insert("withdraw".into(), build_goal("withdraw", withdraw_b));

        // Goal 9: depositPrivate
        let mut priv_b = net_blockers.clone();
        if self.config.chain_id != TASKMARKET_BASE_CHAIN_ID {
            priv_b.push(mk_blocker(
                "TM_PRIVATE_DEPOSIT_BASE_ONLY",
                ActionBlockerSeverity::Blocking,
                "Private Funds deposit requires Base Mainnet",
                "Switch Taskmarket to Base Mainnet (8453) to deposit USDC into Private Funds.",
                "Switch to Base Mainnet",
                "SWITCH_TASKMARKET_NETWORK",
            ));
        }
        extend_opts(&mut priv_b, &[&wallet_blocker]);
        if let Some(b) = balance_shortfall(500_000, false) {
            priv_b.push(b);
        }
        goals.insert(
            "depositPrivate".into(),
            build_goal("depositPrivate", priv_b),
        );

        // Top-level deduplicated blockers list ordered by user priority
        let mut blockers: Vec<ActionBlocker> = Vec::new();
        let mut seen_codes: BTreeSet<String> = BTreeSet::new();
        let mut push_unique = |b: ActionBlocker| {
            if seen_codes.insert(b.code.clone()) {
                blockers.push(b);
            }
        };
        for b in net_blockers {
            push_unique(b);
        }
        for b in [
            spend_corrupt_blocker,
            wallet_blocker,
            disabled_blocker,
            paused_blocker,
            worker_paused_blocker,
            legal_blocker,
            fee_grant_blocker,
            commitment_blocker,
            chain_mismatch_blocker,
            balance_shortfall(0, true),
        ]
        .into_iter()
        .flatten()
        {
            push_unique(b);
        }
        if local_models_installed == 0
            && let Some(b) = goals
                .get("solveLocally")
                .and_then(|g| g.primary_blocker.clone())
        {
            push_unique(b);
        }

        let primary_blocker = blockers
            .iter()
            .find(|b| b.severity == ActionBlockerSeverity::Blocking)
            .or_else(|| blockers.first())
            .cloned();
        let overall_ready = !blockers
            .iter()
            .any(|b| b.severity == ActionBlockerSeverity::Blocking);

        ActionGraphReport {
            overall_ready,
            primary_blocker,
            blockers,
            goals,
        }
    }
}
