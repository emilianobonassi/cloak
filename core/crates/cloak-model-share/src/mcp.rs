//! Sprint 3 local-only `cloak_swarm_*` MCP tool dispatcher & owner-review download proposal store.
//!
//! Security boundary:
//! - All 6 `cloak_swarm_*` tools are strictly local-only (`remote_safe: false`).
//! - `cloak_swarm_search`, `cloak_swarm_status`, `cloak_swarm_inspect_sha256`, and
//!   `cloak_swarm_dedupe_scan` make ZERO network requests and NEVER mutate weight files.
//! - `cloak_swarm_propose_download` writes an owner-only (`0600`) proposal into
//!   `model-share/openface-cache/swarm-proposals.json` (surfaced in Personal Agent Home Proposals
//!   & the Model Swarm Hub) — an agent can NEVER silently initiate network downloads or seeding.

use std::path::{Path, PathBuf};

use chrono::Utc;
use cloak_core::{
    DEFAULT_GUARD_MAX_BYTES, DomainMcpCallContext, OwnerOnlyJournal, guard_untrusted_text,
    validate_remote_domain_mcp_call,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::openface::OpenFaceBrowseQuery;
use crate::runtime::global_share_runtime;
use crate::snapshot::{find_in_local_snapshot_by_sha256, search_local_snapshot};
use crate::storage_interop::{
    discover_default_model_dirs_for_home, export_install_to_hf_cache, is_protected_dedupe_path,
    scan_and_dedupe_local_weights,
};

const MAX_PENDING_SWARM_PROPOSALS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmDownloadProposal {
    pub id: String,
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infohash_v2: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_patterns: Vec<String>,
    pub rationale: String,
    pub proposed_by: String,
    pub status: String, // "pending" | "approved" | "dismissed"
    pub created_at: String,
    pub verified_in_local_snapshot: bool,
}

fn proposals_journal(data_dir: &Path) -> OwnerOnlyJournal<Vec<SwarmDownloadProposal>> {
    OwnerOnlyJournal::new(data_dir.join("model-share/openface-cache/swarm-proposals.json"))
}

pub fn list_swarm_proposals(data_dir: &Path) -> Result<Vec<SwarmDownloadProposal>, String> {
    proposals_journal(data_dir)
        .load_read_only()
        .map_err(|e| e.to_string())
}

pub fn resolve_swarm_proposal(
    data_dir: &Path,
    proposal_id: &str,
    new_status: &str,
) -> Result<bool, String> {
    if !matches!(new_status, "approved" | "dismissed") {
        return Err("proposal status must be 'approved' or 'dismissed'".into());
    }
    let id = proposal_id.trim();
    proposals_journal(data_dir)
        .mutate(|list| {
            let mut found = false;
            for item in list.iter_mut() {
                if item.id == id {
                    item.status = new_status.to_string();
                    found = true;
                }
            }
            Ok(found)
        })
        .map_err(|e| e.to_string())
}

/// Dispatches all 6 local-only `cloak_swarm_*` MCP tools with strict remote-MCP blocking,
/// untrusted-text & secret guards, and zero network egress.
pub fn dispatch_swarm_mcp_tool(
    data_dir: &Path,
    home: &Path,
    name: &str,
    args: &Value,
    ctx: &DomainMcpCallContext,
) -> Result<Value, (u16, &'static str, String)> {
    validate_remote_domain_mcp_call(
        name,
        ctx.is_remote,
        ctx.security_profile,
        ctx.offline_session_enforced,
    )?;

    match name {
        "cloak_swarm_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let category = args
                .get("category")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let sort_by = args
                .get("sortBy")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let max_size_bytes = args.get("maxSizeBytes").and_then(Value::as_u64);
            let safe_only = args
                .get("safeOnly")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let official_only = args
                .get("officialOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(15)
                .clamp(1, 50) as u32;
            let q = OpenFaceBrowseQuery {
                mirror_url: None,
                query,
                repo_type: Some("all".into()),
                category,
                health: None,
                sort_by,
                limit: Some(limit),
                offset: Some(0),
                max_size_bytes,
                safe_only,
                official_only,
            };
            let res = search_local_snapshot(data_dir, &q)
                .map_err(|e| (400, "swarm_search_error", e.to_string()))?;
            serde_json::to_value(res).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        "cloak_swarm_status" => {
            let snap = global_share_runtime()
                .snapshot(data_dir)
                .map_err(|e| (500, "swarm_status_error", e))?;
            serde_json::to_value(snap).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        "cloak_swarm_inspect_sha256" => {
            let sha = args
                .get("sha256")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    (
                        400,
                        "invalid_request",
                        "Missing required 'sha256' parameter.".into(),
                    )
                })?;
            let hits = find_in_local_snapshot_by_sha256(data_dir, sha)
                .map_err(|e| (400, "swarm_inspect_error", e.to_string()))?;
            Ok(json!({
                "sha256": sha.to_ascii_lowercase(),
                "source": "local-verified-snapshot",
                "hits": hits,
            }))
        }
        "cloak_swarm_propose_download" => {
            let repo_id = args
                .get("repoId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    (
                        400,
                        "invalid_request",
                        "Missing required 'repoId' (org/name).".into(),
                    )
                })?;
            let mut parts = repo_id.split('/');
            if !matches!((parts.next(), parts.next(), parts.next()), (Some(o), Some(r), None) if !o.is_empty() && !r.is_empty())
                || repo_id.contains("..")
                || !repo_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
            {
                return Err((
                    400,
                    "invalid_request",
                    format!("Invalid repository identifier '{repo_id}'."),
                ));
            }
            let infohash_v2 = args
                .get("infohashV2")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());
            if let Some(ref ih) = infohash_v2
                && (ih.len() != 64 || !ih.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err((
                    400,
                    "invalid_request",
                    "infohashV2 must be a 64-character hex digest.".into(),
                ));
            }
            let include_patterns: Vec<String> = args
                .get("includePatterns")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty() && s.len() <= 160)
                        .take(16)
                        .collect()
                })
                .unwrap_or_default();
            let rationale = args
                .get("rationale")
                .and_then(Value::as_str)
                .unwrap_or("Proposed for owner review via OpenFace Swarm MCP.")
                .trim()
                .chars()
                .take(400)
                .collect::<String>();
            let verdict = guard_untrusted_text(&rationale, DEFAULT_GUARD_MAX_BYTES, &[], &[]);
            if !verdict.allowed {
                return Err((
                    400,
                    "disclosure_guard_blocked",
                    verdict.findings.first().cloned().unwrap_or_else(|| {
                        "Proposal rationale blocked by Cloak disclosure guard.".into()
                    }),
                ));
            }
            let verified_in_local_snapshot = search_local_snapshot(
                data_dir,
                &OpenFaceBrowseQuery {
                    query: repo_id.to_string(),
                    repo_type: Some("all".into()),
                    limit: Some(10),
                    ..Default::default()
                },
            )
            .ok()
            .is_some_and(|resp| {
                resp.items.iter().any(|r| {
                    r.item.repo_id.eq_ignore_ascii_case(repo_id)
                        && infohash_v2
                            .as_deref()
                            .is_none_or(|ih| r.item.infohash_v2.eq_ignore_ascii_case(ih))
                })
            });

            let proposal = SwarmDownloadProposal {
                id: format!("swarm-prop-{}", Uuid::new_v4().simple()),
                repo_id: repo_id.to_string(),
                infohash_v2,
                include_patterns,
                rationale,
                proposed_by: ctx
                    .caller_label
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Connected Agent".into()),
                status: "pending".into(),
                created_at: Utc::now().to_rfc3339(),
                verified_in_local_snapshot,
            };
            proposals_journal(data_dir)
                .mutate(|list| {
                    list.push(proposal.clone());
                    if list.len() > MAX_PENDING_SWARM_PROPOSALS {
                        let excess = list.len() - MAX_PENDING_SWARM_PROPOSALS;
                        list.drain(0..excess);
                    }
                    Ok(())
                })
                .map_err(|e| (500, "swarm_proposal_error", e.to_string()))?;

            Ok(json!({
                "queued": true,
                "proposal": proposal,
                "note": concat!(
                    "Queued for owner review in Cloak (Local -> Swarm & Proposals inbox). ",
                    "No network download was started automatically."
                ),
            }))
        }
        "cloak_swarm_export_hf_cache" => {
            let install_id = args
                .get("installId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    (
                        400,
                        "invalid_request",
                        "Missing required 'installId'.".into(),
                    )
                })?;
            let preserve_ref = args
                .get("preserveExistingRef")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let res = export_install_to_hf_cache(data_dir, install_id, None, preserve_ref)
                .map_err(|e| (400, "hf_cache_export_error", e.to_string()))?;
            serde_json::to_value(res).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        "cloak_swarm_dedupe_scan" => {
            let requested: Vec<PathBuf> = args
                .get("dirs")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                        .collect()
                })
                .unwrap_or_default();
            let protected_data_root = std::fs::canonicalize(data_dir).ok();
            let real_home = cloak_core::user_home_dir();
            let include_env = real_home
                .as_deref()
                .and_then(|h| std::fs::canonicalize(h).ok())
                .zip(std::fs::canonicalize(home).ok())
                .is_some_and(|(a, b)| a == b);
            let allowed_roots: Vec<PathBuf> =
                discover_default_model_dirs_for_home(Some(home), include_env)
                    .into_iter()
                    .filter_map(|r| std::fs::canonicalize(PathBuf::from(r.path)).ok())
                    .filter(|p| !is_protected_dedupe_path(p, protected_data_root.as_deref()))
                    .collect();
            let scan_dirs: Vec<PathBuf> = if requested.is_empty() {
                if allowed_roots.is_empty() {
                    return serde_json::to_value(crate::storage_interop::WeightDedupeReport {
                        dry_run: true,
                        scanned_dirs: Vec::new(),
                        files_scanned: 0,
                        prehash_candidates: 0,
                        files_hashed: 0,
                        duplicate_groups: Vec::new(),
                        duplicate_files: 0,
                        reclaimable_bytes: 0,
                        files_deduped: 0,
                        reclaimed_bytes: 0,
                        cow_unsupported_skipped: 0,
                        note: "No discovered local AI model cache directories found on disk."
                            .into(),
                    })
                    .map_err(|e| (500, "serialize_error", e.to_string()));
                }
                allowed_roots
            } else {
                let mut validated = Vec::with_capacity(requested.len());
                for raw in requested {
                    let canon = std::fs::canonicalize(&raw).map_err(|_| {
                        (
                            403,
                            "forbidden_dedupe_dir",
                            "MCP dedupe scan only permits existing discovered AI model cache directories.".into(),
                        )
                    })?;
                    if is_protected_dedupe_path(&canon, protected_data_root.as_deref())
                        || !allowed_roots.iter().any(|root| canon.starts_with(root))
                    {
                        return Err((
                            403,
                            "forbidden_dedupe_dir",
                            concat!(
                                "MCP dedupe scan is restricted to discovered AI model cache directories; ",
                                "Cloak data and sensitive host paths are blocked."
                            )
                            .into(),
                        ));
                    }
                    validated.push(canon);
                }
                validated
            };
            // Always dry-run from MCP so an agent can never modify user files without explicit click.
            let report = scan_and_dedupe_local_weights(data_dir, &scan_dirs, false)
                .map_err(|e| (400, "swarm_dedupe_error", e.to_string()))?;
            serde_json::to_value(report).map_err(|e| (500, "serialize_error", e.to_string()))
        }
        _ => Err((
            404,
            "unknown_tool",
            format!("Unknown Swarm MCP tool '{name}'."),
        )),
    }
}
