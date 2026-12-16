//! Scoped local-only Visa Work MCP tools (`cloak_visa_*`) with Plane A/B financial isolation,
//! human-only security posture enforcement, and `ApprovalBindingV3` free-submission proposals.
//!
//! # Invariants
//! 1. **Plane A / Plane B Financial Isolation:** `cloak_visa_status` and `cloak_visa_list_tasks`
//!    structurally omit owner wallet addresses, OUSD balances, allowances, raw staged file bytes,
//!    and transient Visa owner approval URLs.
//! 2. **Human-Only Security Posture:** Connected agents can never alter `SecurityProfile`,
//!    `offlineSessionEnforced`, Tor routing, or `SpendPolicy`.
//! 3. **Zero-Fee Propose-Only Submission:** `cloak_visa_propose_submission` never submits or
//!    spends funds; it stages an `ApprovalBindingV3`-bound free (`0 OUSD`) proposal in an
//!    owner-only journal (`visa/proposals.json`) surfaced in Cloak's Unified Proposals Inbox.

use std::io;
use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Brief, DISCLOSURE, Draft, MAX_DRAFT, change_in, live_policy_snapshot, runtime, tasks};
use crate::app_platform::{
    DEFAULT_JOURNAL_MAX_BYTES, DomainMcpCallContext, EgressTransport, OwnerOnlyJournal,
    PendingProposalItem, PendingProposalStatus, evaluate_egress_policy, guard_untrusted_text,
    mcp_tool_def, read_bounded_json,
};
use crate::approval_contract::{APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage};
use crate::jcs::sha256_prefixed_jcs;
use crate::security_profile::SecurityProfile;

pub const VISA_MCP_READ_TOOLS: &[&str] = &[
    "cloak_visa_status",
    "cloak_visa_list_tasks",
    "cloak_visa_review_draft",
];

pub const VISA_MCP_PROPOSE_TOOLS: &[&str] =
    &["cloak_visa_draft_save", "cloak_visa_propose_submission"];

const FORBIDDEN_POSTURE_TOKENS: &[&str] = &[
    "posture",
    "security_profile",
    "securityprofile",
    "toggle_offline",
    "offline_session",
    "toggle_tor",
    "disable_tor",
    "spend_policy",
    "spend_guard",
    "privacy_shield",
    "modify_security",
];

const MAX_STORED_PROPOSALS: usize = 64;
const PROPOSAL_TTL_MINUTES: i64 = 30;

/// Agent-staged free (`0 OUSD`) Visa submission proposal bound to `ApprovalBindingV3`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisaProposal {
    pub id: String,
    pub project: String,
    pub task_id: String,
    pub task_title: String,
    pub draft_revision: u64,
    pub draft_sha256: String,
    pub terms_sha256: String,
    pub exact_effect: String,
    pub rationale: String,
    pub proposed_by: String,
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
    pub policy_epoch: u64,
    pub posture_hash: String,
    pub max_cost_micro_usd: u64,
    pub approval_binding_v3: ApprovalBindingV3,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisaProposalsJournal {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub proposals: Vec<VisaProposal>,
}

fn proposals_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("visa").join("proposals.json")
}

pub fn load_proposals_read_only(data_dir: &Path, project: &str) -> Vec<VisaProposal> {
    let Ok(Some(journal)) = read_bounded_json::<VisaProposalsJournal>(
        &proposals_path(data_dir),
        DEFAULT_JOURNAL_MAX_BYTES,
    ) else {
        return Vec::new();
    };
    journal
        .proposals
        .into_iter()
        .filter(|p| p.project == project)
        .collect()
}

pub(crate) fn find_pending_proposal(data_dir: &Path, proposal_id: &str) -> Option<VisaProposal> {
    let journal = read_bounded_json::<VisaProposalsJournal>(
        &proposals_path(data_dir),
        DEFAULT_JOURNAL_MAX_BYTES,
    )
    .ok()??;
    journal
        .proposals
        .into_iter()
        .find(|p| p.id == proposal_id && p.status == "pending")
}

pub(crate) fn dismiss_proposal(data_dir: &Path, proposal_id: &str) -> io::Result<bool> {
    update_proposal_status(data_dir, proposal_id, "dismissed")
}

pub(crate) fn update_proposal_status(
    data_dir: &Path,
    proposal_id: &str,
    next_status: &str,
) -> io::Result<bool> {
    let mut found = false;
    OwnerOnlyJournal::<VisaProposalsJournal>::new(proposals_path(data_dir)).read_or_reconcile(
        |journal| {
            if let Some(item) = journal.proposals.iter_mut().find(|p| p.id == proposal_id)
                && item.status != next_status
            {
                item.status = next_status.into();
                found = true;
                return true;
            }
            false
        },
    )?;
    Ok(found)
}

pub(crate) fn draft_content_sha256(draft: &Draft) -> io::Result<String> {
    let files: Vec<Value> = draft
        .files
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "mime": f.mime,
                "digest": f.digest,
                "size": f.size,
            })
        })
        .collect();
    sha256_prefixed_jcs(&json!({
        "taskId": draft.task.id,
        "revision": draft.revision,
        "text": draft.text,
        "files": files,
    }))
    .map_err(|_| super::invalid("Could not hash the saved Visa draft."))
}

pub(crate) fn proposal_artifact_sha256(
    task_id: &str,
    draft_revision: u64,
    draft_sha256: &str,
    terms_sha256: &str,
) -> io::Result<String> {
    sha256_prefixed_jcs(&json!({
        "schema": "cloak.visa.free-submit.v1",
        "taskId": task_id,
        "draftRevision": draft_revision,
        "draftSha256": draft_sha256,
        "termsSha256": terms_sha256,
        "maxCostMicroUsd": 0,
        "currency": "OUSD",
    }))
    .map_err(|_| super::invalid("Could not hash the Visa submission proposal."))
}

fn contains_forbidden_posture_token(raw: &str) -> bool {
    let norm = raw.to_ascii_lowercase().replace('-', "_");
    FORBIDDEN_POSTURE_TOKENS
        .iter()
        .any(|tok| norm.contains(tok))
}

fn project_key_from_args(args: &Value) -> Result<String, (u16, &'static str, String)> {
    match args.get("projectId").and_then(Value::as_str).map(str::trim) {
        None | Some("") | Some("personal") => Ok("personal".into()),
        Some(raw) => Uuid::parse_str(raw).map(|id| id.to_string()).map_err(|_| {
            (
                400,
                "invalid_params",
                "Field 'projectId' must be a valid UUID.".into(),
            )
        }),
    }
}

pub fn visa_mcp_tool_definitions() -> Vec<Value> {
    vec![
        mcp_tool_def(
            "cloak_visa_status",
            concat!(
                "Read-only Plane A operational health for Cloak Visa Work: CLI verification status, ",
                "live Security Profile egress allowance, draft/submission/proposal counts, and live ",
                "PolicyEpoch. Structurally omits wallet addresses, OUSD balances, and approval URLs."
            ),
            json!({
                "projectId": {
                    "type": "string",
                    "description": "Optional project UUID (defaults to personal workspace)."
                }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_visa_list_tasks",
            concat!(
                "Read-only list of cached Visa-screened Tempo tasks and local draft summaries ",
                "(metadata only; zero network egress and zero raw staged file bytes)."
            ),
            json!({
                "projectId": { "type": "string", "description": "Optional project UUID." },
                "query": { "type": "string", "description": "Optional case-insensitive title/ID filter." },
                "eligibleOnly": { "type": "boolean", "description": "If true, only return free eligible bounties." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_visa_draft_save",
            concat!(
                "Save or update a local text draft for a Visa task inside Cloak's sealed local ",
                "journal with Privacy Shield secret/disclosure scanning and optimistic revision check. ",
                "Never sends data over the network or submits work."
            ),
            json!({
                "projectId": { "type": "string", "description": "Optional project UUID." },
                "taskId": { "type": "string", "description": "Task identifier from cloak_visa_list_tasks." },
                "title": { "type": "string", "description": "Optional task title when starting a new local draft." },
                "description": { "type": "string", "description": "Optional brief summary when starting a new local draft." },
                "text": { "type": "string", "description": "Draft response text (<= 64 KB; secrets blocked)." },
                "expectedRevision": { "type": "integer", "minimum": 0, "description": "Expected draft revision (0 for new draft)." }
            }),
            &["taskId", "text"],
            true,
        ),
        mcp_tool_def(
            "cloak_visa_review_draft",
            concat!(
                "Run offline Privacy Shield, prompt-injection, private-corpus disclosure, and staged ",
                "file SHA-256 verification on a saved Visa draft (zero network egress)."
            ),
            json!({
                "projectId": { "type": "string", "description": "Optional project UUID." },
                "taskId": { "type": "string", "description": "Saved draft task ID to review." }
            }),
            &["taskId"],
            true,
        ),
        mcp_tool_def(
            "cloak_visa_propose_submission",
            concat!(
                "Stage a human-reviewable free (0 OUSD) Visa submission proposal bound to an exact ",
                "ApprovalBindingV3 digest and live PolicyEpochStore. Never executes or broadcasts; ",
                "appears in Cloak's Proposals Inbox for explicit Touch ID / OS owner approval."
            ),
            json!({
                "projectId": { "type": "string", "description": "Optional project UUID." },
                "taskId": { "type": "string", "description": "Eligible Visa-screened task ID." },
                "expectedRevision": { "type": "integer", "minimum": 1, "description": "Exact saved draft revision." },
                "rationale": { "type": "string", "description": "Short plain-English summary shown to the owner." },
                "maxCostMicroUsd": { "type": "integer", "minimum": 0, "description": "Must be 0 (free submissions only)." }
            }),
            &["taskId", "expectedRevision", "rationale"],
            true,
        ),
    ]
}

pub fn dispatch_visa_mcp_tool(
    data_dir: &Path,
    name: &str,
    args: &Value,
    ctx: &DomainMcpCallContext,
) -> Result<Value, (u16, &'static str, String)> {
    if ctx.is_remote {
        return Err((
            403,
            "remote_mcp_tool_forbidden",
            format!("Tool '{name}' is local-only and cannot be called over Remote MCP Bridge."),
        ));
    }
    let eff_profile = ctx.security_profile.unwrap_or(SecurityProfile::LocalOnly);
    let egress = evaluate_egress_policy(
        eff_profile,
        ctx.offline_session_enforced,
        false,
        false,
        EgressTransport::DirectPrivateCloudOnly,
    );
    let project = project_key_from_args(args)?;
    let live_policy = live_policy_snapshot(data_dir, eff_profile, ctx.offline_session_enforced);

    match name {
        "cloak_visa_status" => {
            let inspection = runtime::inspect();
            let (enabled, disclosure_ok, connected, setting_up, drafts, results, submissions) =
                change_in(data_dir, false, |j| {
                    let ws = j.projects.get(&project);
                    let draft_count = ws.map_or(0, |p| p.drafts.len());
                    let result_count = ws.map_or(0, |p| p.results.len());
                    let sub_count = j
                        .submissions
                        .iter()
                        .filter(|s| s.project == project)
                        .count();
                    Ok((
                        j.enabled,
                        j.disclosure == Some(DISCLOSURE),
                        j.binding.is_some(),
                        j.setting_up,
                        draft_count,
                        result_count,
                        sub_count,
                    ))
                })
                .map_err(|e| (500, "visa_journal_error", e.to_string()))?;
            let pending_proposals = load_proposals_read_only(data_dir, &project)
                .into_iter()
                .filter(|p| p.status == "pending")
                .count();
            Ok(json!({
                "domain": "visa",
                "project": project,
                "postureSupport": "privateCloudOnly",
                "securityProfile": eff_profile.as_str(),
                "offlineSessionEnforced": ctx.offline_session_enforced,
                "egress": egress,
                "policyEpoch": live_policy.policy_epoch,
                "postureHash": live_policy.posture_hash,
                "cliReady": inspection.ready,
                "cliVersion": inspection.version,
                "cliDetail": inspection.detail,
                "enabled": enabled,
                "disclosureAccepted": disclosure_ok,
                "agentConnected": connected,
                "settingUp": setting_up,
                "draftCount": drafts,
                "cachedListingCount": results,
                "submissionCount": submissions,
                "pendingProposalCount": pending_proposals,
                "financialIsolation": "Wallet addresses, OUSD balances, allowances, and approval links are intentionally omitted from agent MCP tools."
            }))
        }
        "cloak_visa_list_tasks" => {
            let filter = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let eligible_only = args
                .get("eligibleOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 100) as usize;
            let (listings, drafts, searched) = change_in(data_dir, false, |j| {
                let Some(ws) = j.projects.get(&project) else {
                    return Ok((Vec::new(), Vec::new(), None));
                };
                let listings: Vec<Value> = ws
                    .results
                    .iter()
                    .filter(|l| !eligible_only || l.eligible)
                    .filter(|l| {
                        filter.is_empty()
                            || l.task.title.to_lowercase().contains(&filter)
                            || l.task.id.to_lowercase().contains(&filter)
                    })
                    .take(limit)
                    .map(|l| {
                        json!({
                            "taskId": l.task.id,
                            "title": l.task.title,
                            "rewardMicroOusd": l.task.reward,
                            "depositMicroOusd": l.deposit,
                            "feeCapMicroOusd": l.fee_cap,
                            "dueUnix": l.task.due,
                            "flagged": l.task.flagged,
                            "verifiedWorker": l.verified_worker,
                            "eligible": l.eligible,
                            "termsSha256": l.terms,
                        })
                    })
                    .collect();
                let drafts: Vec<Value> = ws
                    .drafts
                    .values()
                    .filter(|d| {
                        filter.is_empty()
                            || d.task.title.to_lowercase().contains(&filter)
                            || d.task.id.to_lowercase().contains(&filter)
                    })
                    .take(limit)
                    .map(|d| {
                        json!({
                            "taskId": d.task.id,
                            "title": d.task.title,
                            "revision": d.revision,
                            "updatedUnix": d.updated,
                            "textBytes": d.text.len(),
                            "fileCount": d.files.len(),
                        })
                    })
                    .collect();
                Ok((listings, drafts, ws.searched))
            })
            .map_err(|e| (500, "visa_journal_error", e.to_string()))?;
            Ok(json!({
                "project": project,
                "lastSearchedUnix": searched,
                "listings": listings,
                "drafts": drafts,
            }))
        }
        "cloak_visa_draft_save" => {
            let task_id = args
                .get("taskId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 256)
                .ok_or_else(|| (400, "invalid_params", "Field 'taskId' is required.".into()))?;
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| (400, "invalid_params", "Field 'text' is required.".into()))?;
            if text.trim().is_empty() || text.len() > MAX_DRAFT {
                return Err((
                    400,
                    "invalid_params",
                    "Draft text must be non-empty and under 64 KB.".into(),
                ));
            }
            let scan =
                guard_untrusted_text(text, MAX_DRAFT, &ctx.private_terms, &ctx.private_corpus);
            if !scan.allowed || scan.scrubbed_entity_count > 0 {
                return Err((
                    400,
                    "disclosure_guard_blocked",
                    scan.findings.first().cloned().unwrap_or_else(|| {
                        "Draft contains sensitive data or untrusted instructions and was blocked."
                            .into()
                    }),
                ));
            }
            let expected_rev = args.get("expectedRevision").and_then(Value::as_u64);
            let title_arg = args.get("title").and_then(Value::as_str).map(str::trim);
            let desc_arg = args.get("description").and_then(Value::as_str);
            let now = Utc::now().timestamp();
            let (new_rev, draft_sha) = change_in(data_dir, true, |j| {
                if j.submissions.iter().any(|s| {
                    s.project == project
                        && s.task == task_id
                        && s.outcome != tasks::Outcome::Declined
                }) {
                    return Err(super::invalid(
                        "This task already has a Visa submission. Check Activity.",
                    ));
                }
                let ws = j.projects.entry(project.clone()).or_default();
                let current_rev = ws.drafts.get(task_id).map_or(0, |d| d.revision);
                if let Some(exp) = expected_rev
                    && exp != current_rev
                {
                    return Err(super::invalid(
                        "A newer draft revision exists. Reload before saving.",
                    ));
                }
                if let Some(prev) = ws.drafts.get(task_id)
                    && !prev.files.is_empty()
                {
                    return Err(super::invalid(
                        "This draft currently holds staged files. Remove them in Cloak before saving text.",
                    ));
                }
                let brief = ws
                    .results
                    .iter()
                    .find(|l| l.task.id == task_id)
                    .map(|l| l.task.clone())
                    .or_else(|| ws.drafts.get(task_id).map(|d| d.task.clone()))
                    .unwrap_or_else(|| Brief {
                        id: task_id.into(),
                        title: title_arg
                            .filter(|s| !s.is_empty())
                            .unwrap_or(task_id)
                            .chars()
                            .take(256)
                            .collect(),
                        description: desc_arg
                            .unwrap_or("")
                            .chars()
                            .take(4096)
                            .collect(),
                        flagged: false,
                        reward: None,
                        source: None,
                        due: None,
                        review_seconds: None,
                    });
                let next_rev = current_rev
                    .checked_add(1)
                    .ok_or_else(|| super::invalid("Draft revision overflow."))?;
                let draft = Draft {
                    task: brief,
                    text: text.to_string(),
                    files: Vec::new(),
                    revision: next_rev,
                    updated: now,
                };
                let sha = draft_content_sha256(&draft)?;
                ws.drafts.insert(task_id.to_string(), draft);
                j.record(&project, "Agent saved local Visa draft");
                Ok((next_rev, sha))
            })
            .map_err(|e| (400, "visa_draft_error", e.to_string()))?;
            Ok(json!({
                "saved": true,
                "submitted": false,
                "project": project,
                "taskId": task_id,
                "revision": new_rev,
                "draftSha256": draft_sha,
            }))
        }
        "cloak_visa_review_draft" => {
            let task_id = args
                .get("taskId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| (400, "invalid_params", "Field 'taskId' is required.".into()))?;
            let (draft, eligible) =
                change_in(data_dir, false, |j| {
                    let ws = j.projects.get(&project).ok_or_else(|| {
                        super::invalid("No saved Visa draft found for this task.")
                    })?;
                    let draft = ws.drafts.get(task_id).cloned().ok_or_else(|| {
                        super::invalid("No saved Visa draft found for this task.")
                    })?;
                    let eligible = ws
                        .results
                        .iter()
                        .any(|l| l.task.id == task_id && l.eligible);
                    Ok((draft, eligible))
                })
                .map_err(|e| (404, "visa_draft_not_found", e.to_string()))?;
            let draft_sha =
                draft_content_sha256(&draft).map_err(|e| (500, "jcs_error", e.to_string()))?;
            let (review_clean, findings) = if !draft.files.is_empty() {
                let mut clean = true;
                let mut notes = Vec::new();
                for file in &draft.files {
                    match file.review() {
                        Ok(true) => {}
                        Ok(false) => {
                            clean = false;
                            notes.push(format!("File '{}' requires manual review.", file.name));
                        }
                        Err(err) => {
                            clean = false;
                            notes.push(err.to_string());
                        }
                    }
                }
                (clean, notes)
            } else {
                let scan = guard_untrusted_text(
                    &draft.text,
                    MAX_DRAFT,
                    &ctx.private_terms,
                    &ctx.private_corpus,
                );
                let clean = scan.allowed
                    && scan.scrubbed_entity_count == 0
                    && !draft.text.trim().is_empty();
                (clean, scan.findings)
            };
            Ok(json!({
                "project": project,
                "taskId": task_id,
                "revision": draft.revision,
                "draftSha256": draft_sha,
                "reviewClean": review_clean,
                "listingEligible": eligible,
                "findings": findings,
                "egress": egress,
            }))
        }
        "cloak_visa_propose_submission" => {
            let task_id = args
                .get("taskId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 256)
                .ok_or_else(|| (400, "invalid_params", "Field 'taskId' is required.".into()))?;
            let expected_rev = args
                .get("expectedRevision")
                .and_then(Value::as_u64)
                .filter(|&r| r > 0)
                .ok_or_else(|| {
                    (
                        400,
                        "invalid_params",
                        "Field 'expectedRevision' must be >= 1.".into(),
                    )
                })?;
            let rationale = args
                .get("rationale")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    (
                        400,
                        "invalid_params",
                        "Field 'rationale' is required.".into(),
                    )
                })?;
            if contains_forbidden_posture_token(rationale)
                || contains_forbidden_posture_token(task_id)
            {
                return Err((
                    403,
                    "modify_security_posture_forbidden",
                    "Agents cannot modify Cloak Security Profile, Offline Session, or Spend Policy."
                        .into(),
                ));
            }
            let max_cost = args
                .get("maxCostMicroUsd")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if max_cost > 0 {
                return Err((
                    400,
                    "visa_fee_not_supported",
                    "Cloak only supports free (0 OUSD) Visa submissions.".into(),
                ));
            }
            if ctx.offline_session_enforced || eff_profile != SecurityProfile::PrivateCloud {
                return Err((
                    403,
                    "network_gate_blocked",
                    "Visa submission proposals require All modes (PrivateCloud) with Offline Session off."
                        .into(),
                ));
            }
            let rationale_scan =
                guard_untrusted_text(rationale, 2048, &ctx.private_terms, &ctx.private_corpus);
            if !rationale_scan.allowed || rationale_scan.scrubbed_entity_count > 0 {
                return Err((
                    400,
                    "disclosure_guard_blocked",
                    "Proposal rationale contains sensitive data or untrusted instructions.".into(),
                ));
            }
            let (draft, listing) = change_in(data_dir, false, |j| {
                if j.submissions.iter().any(|s| {
                    s.project == project
                        && s.task == task_id
                        && s.outcome != tasks::Outcome::Declined
                }) {
                    return Err(super::invalid(
                        "This task already has an active or completed Visa submission.",
                    ));
                }
                let ws = j
                    .projects
                    .get(&project)
                    .ok_or_else(|| super::invalid("Save a draft before proposing submission."))?;
                let draft = ws
                    .drafts
                    .get(task_id)
                    .filter(|d| d.revision == expected_rev)
                    .cloned()
                    .ok_or_else(|| {
                        super::invalid("Expected draft revision does not match saved draft.")
                    })?;
                let listing = ws
                    .results
                    .iter()
                    .find(|l| l.task.id == task_id && l.eligible)
                    .cloned()
                    .ok_or_else(|| {
                        super::invalid(
                            "Only Visa-screened free bounties in the current listing can be proposed.",
                        )
                    })?;
                Ok((draft, listing))
            })
            .map_err(|e| (400, "visa_proposal_rejected", e.to_string()))?;

            if !draft.files.is_empty() {
                for file in &draft.files {
                    let clean = file
                        .review()
                        .map_err(|e| (400, "disclosure_guard_blocked", e.to_string()))?;
                    if !clean {
                        return Err((
                            400,
                            "disclosure_guard_blocked",
                            "Remove flagged or unscanned files before proposing submission.".into(),
                        ));
                    }
                }
            } else {
                let scan = guard_untrusted_text(
                    &draft.text,
                    MAX_DRAFT,
                    &ctx.private_terms,
                    &ctx.private_corpus,
                );
                if !scan.allowed || scan.scrubbed_entity_count > 0 || draft.text.trim().is_empty() {
                    return Err((
                        400,
                        "disclosure_guard_blocked",
                        "Saved draft failed disclosure review and cannot be proposed.".into(),
                    ));
                }
            }

            let draft_sha =
                draft_content_sha256(&draft).map_err(|e| (500, "jcs_error", e.to_string()))?;
            let artifact_sha =
                proposal_artifact_sha256(task_id, draft.revision, &draft_sha, &listing.terms)
                    .map_err(|e| (500, "jcs_error", e.to_string()))?;
            let now = Utc::now();
            let expires_at = now + Duration::minutes(PROPOSAL_TTL_MINUTES);
            let approval_id = Uuid::new_v4();
            let destination = format!("visa:taskmarket:submit:{task_id}");
            let binding = ApprovalBindingV3 {
                schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
                approval_id,
                operation_kind: "cloak_visa_propose_submission".into(),
                stage: ApprovalStage::FinalPublish,
                destination: destination.clone(),
                artifact_or_args_sha256: artifact_sha.clone(),
                max_cost_micro_usd: 0,
                currency: "OUSD".into(),
                expires_at_rfc3339: expires_at.to_rfc3339(),
                policy_epoch: live_policy.policy_epoch,
                posture_hash: live_policy.posture_hash.clone(),
                challenge_nonce: Uuid::new_v4().simple().to_string(),
                approving_principal_id: Uuid::nil(),
                approving_device_id: "pending-owner-approval".into(),
            };
            let proposed_by = ctx
                .caller_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Connected Agent")
                .to_string();
            let exact_effect = format!(
                "Submit rev {} of '{}' via Visa with a 0 OUSD fee limit ({})",
                draft.revision,
                listing.task.title,
                &artifact_sha[..19.min(artifact_sha.len())]
            );
            let proposal = VisaProposal {
                id: approval_id.to_string(),
                project: project.clone(),
                task_id: task_id.to_string(),
                task_title: listing.task.title.clone(),
                draft_revision: draft.revision,
                draft_sha256: draft_sha.clone(),
                terms_sha256: listing.terms.clone(),
                exact_effect,
                rationale: rationale.to_string(),
                proposed_by,
                status: "pending".into(),
                created_at: now.to_rfc3339(),
                expires_at: expires_at.to_rfc3339(),
                policy_epoch: live_policy.policy_epoch,
                posture_hash: live_policy.posture_hash.clone(),
                max_cost_micro_usd: 0,
                approval_binding_v3: binding.clone(),
            };
            let stored = proposal.clone();
            OwnerOnlyJournal::<VisaProposalsJournal>::new(proposals_path(data_dir))
                .read_or_reconcile(|journal| {
                    journal.schema_version = 1;
                    journal.proposals.insert(0, stored.clone());
                    if journal.proposals.len() > MAX_STORED_PROPOSALS {
                        journal.proposals.truncate(MAX_STORED_PROPOSALS);
                    }
                    true
                })
                .map_err(|e| (500, "visa_journal_write_error", e.to_string()))?;
            Ok(json!({
                "status": "pendingOwnerApproval",
                "executed": false,
                "proposalId": proposal.id,
                "taskId": proposal.task_id,
                "draftRevision": proposal.draft_revision,
                "artifactSha256": artifact_sha,
                "maxCostMicroUsd": 0,
                "currency": "OUSD",
                "policyEpoch": proposal.policy_epoch,
                "postureHash": proposal.posture_hash,
                "expiresAt": proposal.expires_at,
                "approvalBindingV3": binding,
                "note": "Staged in Cloak Proposals Inbox. Review and approve with Touch ID or OS confirmation in Work -> Visa."
            }))
        }
        _ => Err((
            404,
            "unknown_tool",
            format!("Unknown Visa MCP tool '{name}'."),
        )),
    }
}

/// Projects pending Visa agent proposals into Cloak's read-only Unified Proposals Inbox.
pub fn collect_visa_pending_proposals(
    data_dir: &Path,
    private_cloud_blocked: bool,
    policy_epoch: u64,
    now: DateTime<Utc>,
) -> Vec<PendingProposalItem> {
    let Ok(Some(journal)) = read_bounded_json::<VisaProposalsJournal>(
        &proposals_path(data_dir),
        DEFAULT_JOURNAL_MAX_BYTES,
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for prop in journal
        .proposals
        .into_iter()
        .filter(|p| matches!(p.status.as_str(), "pending" | "stale"))
    {
        let expired = DateTime::parse_from_rfc3339(&prop.expires_at)
            .ok()
            .is_some_and(|exp| exp.with_timezone(&Utc) <= now);
        let epoch_drifted =
            policy_epoch > 0 && prop.policy_epoch > 0 && prop.policy_epoch != policy_epoch;
        let (status, stale_reason) = if expired {
            (
                PendingProposalStatus::Stale,
                Some("Proposal expired — ask the agent to stage a fresh Visa proposal.".into()),
            )
        } else if private_cloud_blocked {
            (
                PendingProposalStatus::Stale,
                Some("Visa requires All modes (PrivateCloud) with Offline Session off.".into()),
            )
        } else if prop.status == "stale" || epoch_drifted {
            (
                PendingProposalStatus::Stale,
                Some(
                    "Security posture changed after staging — re-propose before submitting.".into(),
                ),
            )
        } else {
            (PendingProposalStatus::Pending, None)
        };
        out.push(PendingProposalItem {
            id: prop.id,
            domain_id: "visa".into(),
            domain_title: "Visa".into(),
            sphere: "localWork".into(),
            tab_id: "visa".into(),
            target_id: Some(prop.task_id),
            title: format!("Visa · Free submit '{}'", prop.task_title),
            exact_effect: prop.exact_effect,
            proposed_by: prop.proposed_by,
            status,
            created_at: prop.created_at,
            cost_micro_usd: Some(0),
            stale_reason,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_home::{PolicyDimensions, PolicyEpochStore};
    use crate::app_platform::collect_pending_proposals;
    use tempfile::tempdir;

    fn local_ctx(profile: SecurityProfile, offline: bool) -> DomainMcpCallContext {
        DomainMcpCallContext {
            caller_label: Some("Claude Code".into()),
            is_remote: false,
            security_profile: Some(profile),
            offline_session_enforced: offline,
            require_tor: Some(false),
            tor_socks_port: None,
            tor_socks_unix_path: None,
            private_terms: vec!["SecretCodename".into()],
            private_corpus: vec![],
        }
    }

    fn seed_eligible_listing(dir: &Path, task_id: &str) {
        let terms = format!("sha256:{}", "b".repeat(64));
        change_in(dir, true, |j| {
            j.enabled = true;
            j.disclosure = Some(DISCLOSURE);
            j.binding = Some(runtime::Account {
                agent: "agent-secret-id".into(),
                name: "Worker".into(),
                wallet: "0x1111111111111111111111111111111111111111".into(),
                directory: "production".into(),
                balance: Some(9_999_000),
                allowance: Some(5_000_000),
                refreshed: Utc::now().timestamp(),
            });
            let ws = j.projects.entry("personal".into()).or_default();
            ws.results.push(tasks::Listing {
                task: Brief {
                    id: task_id.into(),
                    title: "Public docs summary".into(),
                    description: "Write 3 concise bullets.".into(),
                    flagged: false,
                    reward: Some(3_000_000),
                    source: Some(terms.clone()),
                    due: Some(Utc::now().timestamp() + 7200),
                    review_seconds: Some(3600),
                },
                deposit: Some(0),
                fee_cap: Some(0),
                visibility: Some("public".into()),
                verified_worker: true,
                terms,
                eligible: true,
            });
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn status_enforces_plane_ab_financial_isolation() {
        let dir = tempdir().unwrap();
        seed_eligible_listing(dir.path(), "t-iso");
        let ctx = local_ctx(SecurityProfile::PrivateCloud, false);
        let out =
            dispatch_visa_mcp_tool(dir.path(), "cloak_visa_status", &json!({}), &ctx).unwrap();
        let raw = out.to_string();
        assert!(!raw.contains("0x1111111111111111111111111111111111111111"));
        assert!(!raw.contains("9999000"));
        assert!(!raw.contains("agent-secret-id"));
        assert_eq!(out["agentConnected"], true);
        assert_eq!(out["cachedListingCount"], 1);
    }

    #[test]
    fn remote_mcp_is_always_rejected() {
        let dir = tempdir().unwrap();
        let mut ctx = local_ctx(SecurityProfile::PrivateCloud, false);
        ctx.is_remote = true;
        let err =
            dispatch_visa_mcp_tool(dir.path(), "cloak_visa_status", &json!({}), &ctx).unwrap_err();
        assert_eq!(err.0, 403);
        assert_eq!(err.1, "remote_mcp_tool_forbidden");
    }

    #[test]
    fn draft_save_review_propose_and_unified_inbox_roundtrip() {
        let dir = tempdir().unwrap();
        seed_eligible_listing(dir.path(), "t-flow");
        let dims = PolicyDimensions {
            security_profile: SecurityProfile::PrivateCloud,
            ..Default::default()
        };
        let policy = PolicyEpochStore::open(dir.path())
            .observe(dims, Utc::now())
            .unwrap();
        let ctx = local_ctx(SecurityProfile::PrivateCloud, false);

        // Private term blocked on draft save
        let blocked = dispatch_visa_mcp_tool(
            dir.path(),
            "cloak_visa_draft_save",
            &json!({"taskId": "t-flow", "text": "Includes SecretCodename leak", "expectedRevision": 0}),
            &ctx,
        )
        .unwrap_err();
        assert_eq!(blocked.1, "disclosure_guard_blocked");

        // Clean save succeeds
        let saved = dispatch_visa_mcp_tool(
            dir.path(),
            "cloak_visa_draft_save",
            &json!({"taskId": "t-flow", "text": "Clean three-bullet public summary.", "expectedRevision": 0}),
            &ctx,
        )
        .unwrap();
        assert_eq!(saved["revision"], 1);

        // Review passes
        let rev = dispatch_visa_mcp_tool(
            dir.path(),
            "cloak_visa_review_draft",
            &json!({"taskId": "t-flow"}),
            &ctx,
        )
        .unwrap();
        assert_eq!(rev["reviewClean"], true);
        assert_eq!(rev["listingEligible"], true);

        // Non-zero fee proposal rejected
        let fee_err = dispatch_visa_mcp_tool(
            dir.path(),
            "cloak_visa_propose_submission",
            &json!({"taskId": "t-flow", "expectedRevision": 1, "rationale": "Ready", "maxCostMicroUsd": 100}),
            &ctx,
        )
        .unwrap_err();
        assert_eq!(fee_err.1, "visa_fee_not_supported");

        // Posture modification attempt rejected
        let posture_err = dispatch_visa_mcp_tool(
            dir.path(),
            "cloak_visa_propose_submission",
            &json!({"taskId": "t-flow", "expectedRevision": 1, "rationale": "Also toggle_offline off"}),
            &ctx,
        )
        .unwrap_err();
        assert_eq!(posture_err.1, "modify_security_posture_forbidden");

        // Valid free 0-OUSD proposal stages ApprovalBindingV3
        let prop = dispatch_visa_mcp_tool(
            dir.path(),
            "cloak_visa_propose_submission",
            &json!({"taskId": "t-flow", "expectedRevision": 1, "rationale": "Checked and ready for free submit"}),
            &ctx,
        )
        .unwrap();
        assert_eq!(prop["status"], "pendingOwnerApproval");
        assert_eq!(prop["executed"], false);
        assert_eq!(prop["approvalBindingV3"]["schemaVersion"], 3);
        assert_eq!(prop["approvalBindingV3"]["stage"], "finalPublish");
        assert_eq!(prop["approvalBindingV3"]["maxCostMicroUsd"], 0);
        assert_eq!(
            prop["approvalBindingV3"]["policyEpoch"],
            policy.policy_epoch
        );

        // Surfaces in Unified Proposals Inbox & marks stale when offline/epoch drifts
        let inbox = collect_pending_proposals(
            dir.path(),
            SecurityProfile::PrivateCloud,
            false,
            policy.policy_epoch,
        );
        assert_eq!(inbox.counts_by_domain.get("visa"), Some(&1));
        assert_eq!(inbox.pending_count, 1);

        let drifted = collect_pending_proposals(
            dir.path(),
            SecurityProfile::PrivateCloud,
            false,
            policy.policy_epoch + 1,
        );
        assert_eq!(drifted.stale_count, 1);
    }
}
