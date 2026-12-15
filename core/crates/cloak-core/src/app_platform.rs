//! Generic cross-sphere app platform primitives shared across Cloud, Private, Work, Regents, and Connected Apps.
//!
//! Centralizes six invariants so adding new apps stays O(1) without duplicating security, storage,
//! egress, disclosure, MCP routing, or approval-queue plumbing:
//! 1. [`OwnerOnlyJournal`] — symlink-safe, size-bounded, `0600` atomic JSON journal (zero writes on clean read).
//! 2. [`evaluate_egress_policy`] — single fail-closed posture × transport evaluator.
//! 3. [`guard_untrusted_text`] — unified byte-cap, prompt-injection, disclosure, and secret-scrub gate.
//! 4. [`mint_two_step_jcs_digests`] — RFC 8785 JCS Step A (plan) + Step B (funding) approval binding.
//! 5. [`domain_mcp_registry`] & [`dispatch_domain_mcp_tool_sync`] — descriptor-driven MCP catalog & dispatcher.
//! 6. [`collect_pending_proposals`] — read-only cross-sphere approval queue aligned with Personal Agent Home.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::marker::PhantomData;
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::arkhai::{
    ArkhaiMcpContext, arkhai_mcp_tool_definitions, dispatch_arkhai_mcp_tool_with_context,
};
use crate::imd::{
    REMOTE_MCP_IMD_PROPOSE_TOOLS, REMOTE_MCP_IMD_READ_TOOLS, imd_mcp_tool_definitions,
};
use crate::jcs::{JcsError, sha256_prefixed_jcs};
use crate::local_ai_wave2::{
    LoraTrainingJob, dispatch_local_ai_mcp_tool, local_ai_mcp_tool_definitions,
};
use crate::notebooks::{
    NotebookDocument, NotebookMcpContext, NotebookPublishStatus,
    dispatch_notebook_mcp_tool_with_context, notebook_mcp_tool_definitions,
};
use crate::pearl::{PEARL_MCP_READ_TOOLS, pearl_mcp_tool_definitions};
use crate::poidh::{REMOTE_MCP_POIDH_READ_TOOLS, poidh_mcp_tool_definitions};
use crate::regents_work::validate_tor_socks_proxy;
use crate::remote_mcp::{
    REMOTE_MCP_ARKHAI_PROPOSE_TOOLS, REMOTE_MCP_ARKHAI_READ_TOOLS, REMOTE_MCP_CONTEXT_TOOLS,
    REMOTE_MCP_NOTEBOOK_PROPOSE_TOOLS, REMOTE_MCP_NOTEBOOK_READ_TOOLS,
    REMOTE_MCP_SCIENCE_PROPOSE_TOOLS, REMOTE_MCP_SCIENCE_READ_TOOLS,
    REMOTE_MCP_TASKMARKET_PROPOSE_TOOLS, REMOTE_MCP_TASKMARKET_READ_TOOLS,
};
use crate::science::{
    ScienceMcpContext, ScienceOpKind, ScienceOpPhase, ScienceOperation,
    dispatch_science_mcp_tool_with_context, science_mcp_tool_definitions,
};
use crate::scrub_engine::ScrubEngine;
use crate::security_profile::SecurityProfile;
use crate::storage;
use crate::taskmarket::{
    ArtifactLeakScan, BriefSafetyReport, OpPhase, TaskmarketOperation,
    scan_brief_for_prompt_injection, scan_for_disclosure, taskmarket_mcp_tool_definitions,
};

pub const DEFAULT_JOURNAL_MAX_BYTES: u64 = 4 * 1024 * 1024;
pub const DEFAULT_GUARD_MAX_BYTES: usize = 256 * 1024;
pub const MAX_GUARD_FINDINGS: usize = 128;

// ---------------------------------------------------------------------------
// 1. OwnerOnlyJournal<T> — symlink-safe, size-bounded, 0600 atomic JSON store
// ---------------------------------------------------------------------------

/// Rejects `..` traversal and symlinks on `path` and every existing component
/// (allowing only macOS's standard `/var -> private/var` and `/tmp -> private/tmp` system links).
pub fn reject_symlink_path(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty path"));
    }
    let mut acc = PathBuf::new();
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("refusing parent traversal in path: {}", path.display()),
            ));
        }
        acc.push(comp.as_os_str());
        if !matches!(comp, Component::Normal(_)) {
            continue;
        }
        match fs::symlink_metadata(&acc) {
            Ok(meta) if meta.file_type().is_symlink() => {
                #[cfg(target_os = "macos")]
                if matches!(acc.to_str(), Some("/var") | Some("/tmp"))
                    && fs::read_link(&acc)
                        .ok()
                        .as_deref()
                        .and_then(Path::to_str)
                        .is_some_and(|t| t == "private/var" || t == "private/tmp")
                {
                    continue;
                }
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("refusing symlink path: {}", acc.display()),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Reads and parses a bounded, non-symlink JSON file without ever mutating disk.
/// Uses `O_NOFOLLOW` on Unix and validates open-fd metadata to prevent symlink-swap TOCTOU.
pub fn read_bounded_json<T: DeserializeOwned>(path: &Path, max_bytes: u64) -> io::Result<Option<T>> {
    reject_symlink_path(path)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "journal path must be a regular file"));
    }
    if meta.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("journal exceeds {max_bytes}-byte cap ({} bytes)", meta.len()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "journal exceeded size cap during read"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Reusable owner-only (`0600`) atomic JSON journal with symlink rejection and bounded reads.
#[derive(Debug, Clone)]
pub struct OwnerOnlyJournal<T> {
    path: PathBuf,
    max_bytes: u64,
    _marker: PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned + Default> OwnerOnlyJournal<T> {
    pub fn new(path: PathBuf) -> Self {
        Self::with_max_bytes(path, DEFAULT_JOURNAL_MAX_BYTES)
    }

    pub fn with_max_bytes(path: PathBuf, max_bytes: u64) -> Self {
        Self { path, max_bytes, _marker: PhantomData }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Pure read-only load: never creates directories or writes disk.
    pub fn load_read_only(&self) -> io::Result<T> {
        Ok(read_bounded_json(&self.path, self.max_bytes)?.unwrap_or_default())
    }

    fn write_locked(&self, value: &T) -> io::Result<()> {
        let encoded = serde_json::to_vec_pretty(value)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if encoded.len() as u64 > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("journal write exceeds {}-byte cap ({} bytes)", self.max_bytes, encoded.len()),
            ));
        }
        reject_symlink_path(&self.path)?;
        storage::write_owner_only_atomically(&self.path, &encoded)
    }

    /// Reads without creating directories or lock files when clean; acquires lock and persists
    /// atomically (`0600`) ONLY when `reconcile` reports `dirty == true`.
    pub fn read_or_reconcile(&self, mut reconcile: impl FnMut(&mut T) -> bool) -> io::Result<(T, bool)> {
        let mut preview: T = read_bounded_json(&self.path, self.max_bytes)?.unwrap_or_default();
        if !reconcile(&mut preview) {
            return Ok((preview, false));
        }
        reject_symlink_path(&self.path)?;
        if let Some(parent) = self.path.parent() {
            storage::make_owner_only_dir(parent)?;
        }
        storage::with_file_lock(&self.path, || {
            let mut value: T = read_bounded_json(&self.path, self.max_bytes)?.unwrap_or_default();
            let dirty = reconcile(&mut value);
            if dirty {
                self.write_locked(&value)?;
            }
            Ok((value, dirty))
        })
    }

    /// Atomically mutates and persists the journal under file lock with `0600` permissions.
    pub fn mutate<R>(&self, f: impl FnOnce(&mut T) -> io::Result<R>) -> io::Result<R> {
        reject_symlink_path(&self.path)?;
        if let Some(parent) = self.path.parent() {
            storage::make_owner_only_dir(parent)?;
        }
        storage::with_file_lock(&self.path, || {
            let mut value: T = read_bounded_json(&self.path, self.max_bytes)?.unwrap_or_default();
            let out = f(&mut value)?;
            self.write_locked(&value)?;
            Ok(out)
        })
    }
}

/// Version-safe saved-record reconciliation (e.g. Yukon #26 saved receipts, Taskmarket/Arkhai records).
/// Prevents silent overwrites when an upstream row mutates after the owner pinned/saved it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SavedRecordDrift {
    Unchanged,
    MutatedUpstream,
    RemovedUpstream,
}

pub fn reconcile_saved_record_digest(
    saved_digest: &str,
    live_digest: Option<&str>,
) -> SavedRecordDrift {
    let saved = saved_digest.trim();
    match live_digest.map(str::trim) {
        Some(live) if !saved.is_empty() && live == saved => SavedRecordDrift::Unchanged,
        Some(_) => SavedRecordDrift::MutatedUpstream,
        None => SavedRecordDrift::RemovedUpstream,
    }
}

/// Strips CR/LF, control characters, and Unicode bidi overrides from copy-only guarded shell comments.
pub fn sanitize_shell_comment(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
        })
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

// ---------------------------------------------------------------------------
// 2. EgressPolicy — single fail-closed SecurityProfile × Transport evaluator
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EgressTransport {
    LocalOnly,
    HttpsTorCapable,
    TorOnionRequired,
    P2pClearnetUdp,
    DirectPrivateCloudOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressDecision {
    pub allowed: bool,
    pub use_tor: bool,
    pub code: String,
    pub reason: Option<String>,
}

/// Evaluates whether an app integration may make network egress under live Cloak posture.
pub fn evaluate_egress_policy(
    profile: SecurityProfile,
    offline_enforced: bool,
    prefer_tor: bool,
    has_tor_socket: bool,
    transport: EgressTransport,
) -> EgressDecision {
    let allow = |use_tor: bool| EgressDecision {
        allowed: true,
        use_tor,
        code: if use_tor { "allowed_tor" } else { "allowed_direct" }.into(),
        reason: None,
    };
    let deny = |code: &str, msg: &str| EgressDecision {
        allowed: false,
        use_tor: false,
        code: code.into(),
        reason: Some(msg.into()),
    };

    if transport == EgressTransport::LocalOnly {
        return EgressDecision { allowed: true, use_tor: false, code: "allowed_local".into(), reason: None };
    }
    if offline_enforced {
        return deny("offline_session_active", "Strict Offline Session is active — all external network egress is blocked.");
    }
    match profile {
        SecurityProfile::LocalOnly => {
            deny("local_only_profile", "Local only Security Profile blocks external network connections.")
        }
        SecurityProfile::AnonCloud => match transport {
            EgressTransport::P2pClearnetUdp => deny("tor_required", "Clearnet P2P/UDP transports are blocked under Anon only (Tor-only posture)."),
            EgressTransport::DirectPrivateCloudOnly => deny("profile_blocked", "This integration requires All modes (Private Cloud) and is disabled under Anon only."),
            EgressTransport::HttpsTorCapable | EgressTransport::TorOnionRequired if has_tor_socket => allow(true),
            EgressTransport::HttpsTorCapable | EgressTransport::TorOnionRequired => deny("tor_not_running", "Start Tor before connecting under Anon only."),
            EgressTransport::LocalOnly => allow(false),
        },
        SecurityProfile::PrivateCloud => match transport {
            EgressTransport::TorOnionRequired if has_tor_socket => allow(true),
            EgressTransport::TorOnionRequired => deny("tor_not_running", "This service requires an active Tor circuit."),
            EgressTransport::HttpsTorCapable if prefer_tor && has_tor_socket => allow(true),
            EgressTransport::HttpsTorCapable if prefer_tor => deny("tor_not_running", "Tor routing is enabled, but Tor is not running."),
            EgressTransport::HttpsTorCapable | EgressTransport::P2pClearnetUdp | EgressTransport::DirectPrivateCloudOnly | EgressTransport::LocalOnly => allow(false),
        },
    }
}

/// Evaluates egress policy and validates any Tor SOCKS proxy string when Tor routing is required.
pub fn evaluate_egress_policy_with_proxy(
    profile: SecurityProfile,
    offline_enforced: bool,
    prefer_tor: bool,
    tor_socks_proxy: Option<&str>,
    transport: EgressTransport,
) -> EgressDecision {
    let valid_proxy = tor_socks_proxy
        .map(|raw| validate_tor_socks_proxy(true, Some(raw), "invalid_tor_proxy").is_ok())
        .unwrap_or(false);
    let decision = evaluate_egress_policy(profile, offline_enforced, prefer_tor, valid_proxy, transport);
    if !decision.allowed && decision.code == "tor_not_running" && tor_socks_proxy.is_some_and(|s| !s.trim().is_empty()) {
        return EgressDecision {
            allowed: false,
            use_tor: false,
            code: "invalid_tor_proxy".into(),
            reason: Some("Tor SOCKS proxy must be a loopback socks5/socks5h URL or safe unix socket path.".into()),
        };
    }
    decision
}

// ---------------------------------------------------------------------------
// 3. DisclosureAndInjectionGuard — unified untrusted-text & secret gate
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureGuardVerdict {
    pub allowed: bool,
    pub disclosure_blocked: bool,
    pub byte_len: usize,
    pub max_bytes: usize,
    pub scrubbed_secret_count: usize,
    pub scrubbed_entity_count: usize,
    pub scrubbed_text: String,
    pub prompt_injection: BriefSafetyReport,
    pub leak_scan: ArtifactLeakScan,
    pub findings: Vec<String>,
}

/// Runs byte-cap, prompt-injection scan, private-corpus disclosure scan, and PrivacyShield + ScrubEngine scrubbing.
/// Fails closed whenever any secret is detected or scrubbed (`scrubbed_secret_count > 0`), retains zero raw secrets,
/// and caps findings at [`MAX_GUARD_FINDINGS`].
pub fn guard_untrusted_text(
    text: &str,
    max_bytes: usize,
    private_terms: &[String],
    private_corpus: &[(String, String)],
) -> DisclosureGuardVerdict {
    let byte_len = text.len();
    let mut findings = Vec::new();
    if byte_len > max_bytes {
        findings.push(format!("Input exceeds {max_bytes}-byte limit ({byte_len} bytes)."));
        return DisclosureGuardVerdict {
            allowed: false,
            disclosure_blocked: true,
            byte_len,
            max_bytes,
            scrubbed_secret_count: 0,
            scrubbed_entity_count: 0,
            scrubbed_text: String::new(),
            prompt_injection: BriefSafetyReport::default(),
            leak_scan: ArtifactLeakScan { passed: false, findings: findings.clone(), ..Default::default() },
            findings,
        };
    }
    let prompt_injection = scan_brief_for_prompt_injection(text);
    let mut leak_scan = scan_for_disclosure(text.as_bytes(), private_terms, private_corpus);
    let scrub_res = ScrubEngine::scrub_text(text, true, private_terms);
    let scrubbed_secret_count = scrub_res.secret_count;

    if scrubbed_secret_count > 0 {
        leak_scan.passed = false;
        if leak_scan.secret_count < scrubbed_secret_count {
            leak_scan.secret_count = scrubbed_secret_count;
        }
        let msg = format!(
            "Privacy Shield detected {scrubbed_secret_count} credential/secret pattern(s) — blocked automatically."
        );
        if !leak_scan.findings.iter().any(|f| f == &msg) {
            leak_scan.findings.push(msg);
        }
    }
    leak_scan.findings.truncate(MAX_GUARD_FINDINGS);
    findings.extend(leak_scan.findings.iter().cloned());
    if prompt_injection.flagged {
        findings.extend(prompt_injection.reasons.iter().cloned());
    }
    findings.truncate(MAX_GUARD_FINDINGS);
    let disclosure_blocked = !leak_scan.passed || scrubbed_secret_count > 0;
    let allowed = !disclosure_blocked && !prompt_injection.flagged;
    DisclosureGuardVerdict {
        allowed,
        disclosure_blocked,
        byte_len,
        max_bytes,
        scrubbed_secret_count,
        scrubbed_entity_count: scrub_res.entity_count,
        scrubbed_text: scrub_res.scrubbed,
        prompt_injection,
        leak_scan,
        findings,
    }
}

// ---------------------------------------------------------------------------
// 4. TwoStepApprovalDigests — RFC 8785 JCS Step A (plan) + Step B (funding)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoStepApprovalDigests {
    pub step_a_digest: String,
    pub step_b_digest: String,
    pub policy_epoch: u64,
    pub posture_hash: String,
}

/// Deterministic RFC 8785 JCS posture fingerprint for `Proposal` stale-plan detection.
pub fn compute_posture_hash(
    profile: SecurityProfile,
    offline_enforced: bool,
    policy_epoch: u64,
) -> String {
    sha256_prefixed_jcs(&json!({
        "offlineSessionEnforced": offline_enforced,
        "policyEpoch": policy_epoch,
        "securityProfile": profile,
    }))
    .unwrap_or_else(|_| format!("sha256:fallback-{policy_epoch}"))
}

/// Mints cryptographically chained Step A (`authorizesFunds: false`) and Step B (`authorizesFunds: true`) JCS digests.
pub fn mint_two_step_jcs_digests(
    domain: &str,
    action: &str,
    policy_epoch: u64,
    posture_hash: &str,
    plan_payload: &Value,
    funding_envelope: &Value,
) -> Result<TwoStepApprovalDigests, JcsError> {
    let step_a_digest = sha256_prefixed_jcs(&json!({
        "action": action,
        "authorizesFunds": false,
        "domain": domain,
        "plan": plan_payload,
        "policyEpoch": policy_epoch,
        "postureHash": posture_hash,
        "schema": "cloak.approval.step-a.v1",
    }))?;
    let step_b_digest = sha256_prefixed_jcs(&json!({
        "action": action,
        "authorizesFunds": true,
        "domain": domain,
        "funding": funding_envelope,
        "policyEpoch": policy_epoch,
        "postureHash": posture_hash,
        "schema": "cloak.approval.step-b.v1",
        "stepADigest": step_a_digest,
    }))?;
    Ok(TwoStepApprovalDigests {
        step_a_digest,
        step_b_digest,
        policy_epoch,
        posture_hash: posture_hash.to_string(),
    })
}

// ---------------------------------------------------------------------------
// 5. DomainMcpRegistry — single source of truth for MCP tools & remote grants
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainGrant {
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub propose: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainMcpDescriptor {
    pub domain_id: &'static str,
    pub display_name: &'static str,
    pub sphere: &'static str,
    pub tab_id: &'static str,
    pub posture_support: &'static str,
    pub prefixes: &'static [&'static str],
    pub read_tools: &'static [&'static str],
    pub propose_tools: &'static [&'static str],
    pub corpus_tools: &'static [&'static str],
    pub remote_safe: bool,
    pub remote_propose_safe: bool,
    pub remote_private_cloud_only: bool,
}

const LOCAL_AI_READ_TOOLS: &[&str] = &[
    "cloak_models_matrix",
    "cloak_sessions_import_scrub",
    "cloak_kv_cache_inspect",
    "cloak_speculative_check",
];
const LOCAL_AI_PROPOSE_TOOLS: &[&str] = &[
    "cloak_models_adopt_scan",
    "cloak_lora_plan_or_propose",
    "cloak_routines_manage",
];
const REGENTS_READ_TOOLS: &[&str] = &["cloak_regents_describe", "cloak_regents_prepare"];
const MALIBU_READ_TOOLS: &[&str] = &["cloak_malibu_describe", "cloak_malibu_host_status"];

const DOMAIN_REGISTRY: &[DomainMcpDescriptor] = &[
    DomainMcpDescriptor {
        domain_id: "taskmarket",
        display_name: "Taskmarket",
        sphere: "localWork",
        tab_id: "taskmarket",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_tm_"],
        read_tools: REMOTE_MCP_TASKMARKET_READ_TOOLS,
        propose_tools: REMOTE_MCP_TASKMARKET_PROPOSE_TOOLS,
        corpus_tools: &[
            "cloak_tm_abstract_task",
            "cloak_tm_draft_task_request",
            "cloak_tm_stage_and_check",
        ],
        remote_safe: true,
        remote_propose_safe: true,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "science",
        display_name: "Bio & Molecule",
        sphere: "localWork",
        tab_id: "bio",
        posture_support: "localFirst",
        prefixes: &["cloak_bio_", "cloak_mol_", "cloak_science_"],
        read_tools: REMOTE_MCP_SCIENCE_READ_TOOLS,
        propose_tools: REMOTE_MCP_SCIENCE_PROPOSE_TOOLS,
        corpus_tools: &[
            "cloak_bio_research",
            "cloak_mol_stage_upload",
            "cloak_bio_stage_openlabs_post",
        ],
        remote_safe: true,
        remote_propose_safe: true,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "notebooks",
        display_name: "Notebooks",
        sphere: "local",
        tab_id: "notebooks",
        posture_support: "localFirst",
        prefixes: &["cloak_notebook_"],
        read_tools: REMOTE_MCP_NOTEBOOK_READ_TOOLS,
        propose_tools: REMOTE_MCP_NOTEBOOK_PROPOSE_TOOLS,
        corpus_tools: &["cloak_notebook_publish_proposal"],
        remote_safe: true,
        remote_propose_safe: true,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "local_ai",
        display_name: "Local AI",
        sphere: "local",
        tab_id: "models",
        posture_support: "localFirst",
        prefixes: &[
            "cloak_models_",
            "cloak_sessions_",
            "cloak_kv_cache_",
            "cloak_lora_",
            "cloak_speculative_",
            "cloak_routines_",
        ],
        read_tools: LOCAL_AI_READ_TOOLS,
        propose_tools: LOCAL_AI_PROPOSE_TOOLS,
        corpus_tools: &[],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: false,
    },
    DomainMcpDescriptor {
        domain_id: "imd",
        display_name: "IMD Swarm",
        sphere: "localWork",
        tab_id: "imd",
        posture_support: "torSupported",
        prefixes: &["cloak_imd_"],
        read_tools: REMOTE_MCP_IMD_READ_TOOLS,
        propose_tools: REMOTE_MCP_IMD_PROPOSE_TOOLS,
        corpus_tools: &["cloak_imd_draft_request", "cloak_imd_propose_request"],
        remote_safe: true,
        remote_propose_safe: true,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "arkhai",
        display_name: "Arkhai SCM",
        sphere: "localWork",
        tab_id: "arkhai",
        posture_support: "torSupported",
        prefixes: &["cloak_arkhai_"],
        read_tools: REMOTE_MCP_ARKHAI_READ_TOOLS,
        propose_tools: REMOTE_MCP_ARKHAI_PROPOSE_TOOLS,
        corpus_tools: &["cloak_arkhai_compare_quotes", "cloak_arkhai_propose_deal"],
        remote_safe: true,
        remote_propose_safe: true,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "pearl",
        display_name: "Pearl Inference",
        sphere: "localWork",
        tab_id: "pearl",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_pearl_"],
        read_tools: PEARL_MCP_READ_TOOLS,
        propose_tools: &["cloak_pearl_propose_run"],
        corpus_tools: &[],
        remote_safe: true,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "regents",
        display_name: "Regents",
        sphere: "regents",
        tab_id: "gallery",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_regents_"],
        read_tools: REGENTS_READ_TOOLS,
        propose_tools: &[],
        corpus_tools: &[],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "malibu",
        display_name: "Malibu",
        sphere: "localWork",
        tab_id: "malibu",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_malibu_"],
        read_tools: MALIBU_READ_TOOLS,
        propose_tools: &[],
        corpus_tools: &[],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "yukon",
        display_name: "Yukon",
        sphere: "localWork",
        tab_id: "yukon",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_yukon_"],
        read_tools: crate::yukon::YUKON_MCP_READ_TOOLS,
        propose_tools: crate::yukon::YUKON_MCP_PROPOSE_TOOLS,
        corpus_tools: &["cloak_yukon_propose_submission", "cloak_yukon_ledger"],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "agent_home",
        display_name: "Agent Home",
        sphere: "connectedApps",
        tab_id: "agentHome",
        posture_support: "localFirst",
        prefixes: &["cloak_pack_"],
        read_tools: &["cloak_pack_get", "cloak_pack_list_handoffs"],
        propose_tools: &["cloak_pack_rehearse_handoff"],
        corpus_tools: &[],
        remote_safe: true,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "poidh",
        display_name: "POIDH",
        sphere: "localWork",
        tab_id: "poidh",
        posture_support: "torSupported",
        prefixes: &["cloak_poidh_"],
        read_tools: REMOTE_MCP_POIDH_READ_TOOLS,
        propose_tools: crate::poidh::REMOTE_MCP_POIDH_PROPOSE_TOOLS,
        corpus_tools: &["cloak_poidh_preflight_proof", "cloak_poidh_propose_tx"],
        remote_safe: true,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "zama",
        display_name: "Zama Confidential Tokens",
        sphere: "privateFunds",
        tab_id: "zama",
        posture_support: "privateCloudOnly",
        prefixes: &[],
        read_tools: crate::zama::ZAMA_MCP_READ_TOOLS,
        propose_tools: crate::zama::ZAMA_MCP_PROPOSE_TOOLS,
        corpus_tools: &["cloak_zama_propose_payment"],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "darkbloom",
        display_name: "Darkbloom",
        sphere: "localWork",
        tab_id: "darkbloom",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_darkbloom_"],
        read_tools: crate::darkbloom_mcp::DARKBLOOM_MCP_READ_TOOLS,
        propose_tools: crate::darkbloom_mcp::DARKBLOOM_MCP_PROPOSE_TOOLS,
        corpus_tools: &[],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
    DomainMcpDescriptor {
        domain_id: "model_swarm",
        display_name: "OpenFace Swarm",
        sphere: "local",
        tab_id: "swarm",
        posture_support: "localFirst",
        prefixes: &["cloak_swarm_"],
        read_tools: &[
            "cloak_swarm_search",
            "cloak_swarm_status",
            "cloak_swarm_inspect_sha256",
            "cloak_swarm_dedupe_scan",
        ],
        propose_tools: &[
            "cloak_swarm_propose_download",
            "cloak_swarm_export_hf_cache",
        ],
        corpus_tools: &[],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: false,
    },
    DomainMcpDescriptor {
        domain_id: "antseed",
        display_name: "Antseed",
        sphere: "localWork",
        tab_id: "antseed",
        posture_support: "privateCloudOnly",
        prefixes: &["cloak_antseed_"],
        read_tools: crate::antseed_mcp::ANTSEED_MCP_READ_TOOLS,
        propose_tools: crate::antseed_mcp::ANTSEED_MCP_PROPOSE_TOOLS,
        corpus_tools: &[],
        remote_safe: false,
        remote_propose_safe: false,
        remote_private_cloud_only: true,
    },
];

pub fn domain_mcp_registry() -> &'static [DomainMcpDescriptor] {
    DOMAIN_REGISTRY
}

pub fn find_domain_for_tool(name: &str) -> Option<&'static DomainMcpDescriptor> {
    DOMAIN_REGISTRY.iter().find(|d| {
        d.read_tools.contains(&name)
            || d.propose_tools.contains(&name)
            || d.prefixes.iter().any(|p| name.starts_with(p))
    })
}

pub fn is_registered_remote_safe_tool(name: &str) -> bool {
    if REMOTE_MCP_CONTEXT_TOOLS.contains(&name) {
        return true;
    }
    DOMAIN_REGISTRY.iter().any(|d| {
        d.remote_safe
            && (d.read_tools.contains(&name)
                || (d.remote_propose_safe && d.propose_tools.contains(&name)))
    })
}

pub fn domain_needs_private_corpus(name: &str) -> bool {
    DOMAIN_REGISTRY.iter().any(|d| d.corpus_tools.contains(&name))
}

/// Returns every domain MCP tool definition once so `capabilities` and `tools/list` stay in 1:1 parity.
pub fn all_domain_mcp_tool_definitions() -> Vec<Value> {
    let mut out = taskmarket_mcp_tool_definitions();
    out.extend(imd_mcp_tool_definitions());
    out.extend(local_ai_mcp_tool_definitions());
    out.extend(science_mcp_tool_definitions());
    out.extend(notebook_mcp_tool_definitions());
    out.extend(arkhai_mcp_tool_definitions());
    out.extend(pearl_mcp_tool_definitions());
    out.extend(malibu_mcp_tool_definitions());
    out.extend(crate::yukon::yukon_mcp_tool_definitions());
    out.extend(poidh_mcp_tool_definitions());
    out.extend(crate::zama::zama_mcp_tool_definitions());
    out.extend(crate::darkbloom_mcp::darkbloom_mcp_tool_definitions());
    out.extend(crate::antseed_mcp::antseed_mcp_tool_definitions());
    out.extend(crate::agent_home::agent_home_mcp_tool_definitions());
    out.extend(swarm_mcp_tool_definitions());
    out
}

pub fn swarm_mcp_tool_definitions() -> Vec<Value> {
    vec![
        mcp_tool_def(
            "cloak_swarm_search",
            "Search the locally cached, Ed25519-witness-verified OpenFace model catalog using SQLite FTS5 (zero network egress).",
            json!({
                "query": { "type": "string", "description": "Search keywords (model family, org, quant, task)." },
                "category": { "type": "string", "enum": ["all", "chat", "coding", "vision", "audio", "embeddings", "image", "dataset"] },
                "sortBy": { "type": "string", "enum": ["recommended", "most_seeded", "endangered", "smallest", "newest"] },
                "maxSizeBytes": { "type": "integer", "minimum": 1 },
                "safeOnly": { "type": "boolean" },
                "officialOnly": { "type": "boolean" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
            }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_swarm_status",
            concat!(
                "Read-only status of Cloak OpenFace & ModelTorrent Swarm: ",
                "verified local bundles, active transfers, seeding policy preset, and sandbox posture."
            ),
            json!({}),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_swarm_inspect_sha256",
            "Offline reverse SHA-256 provenance lookup against the verified OpenFace catalog snapshot (zero network egress).",
            json!({
                "sha256": { "type": "string", "description": "64-character lowercase hex SHA-256 digest of a local weight file." }
            }),
            &["sha256"],
            true,
        ),
        mcp_tool_def(
            "cloak_swarm_propose_download",
            concat!(
                "Create a pending owner-review proposal in Cloak's Proposals inbox to download ",
                "a verified OpenFace model or quant (never downloads without owner approval)."
            ),
            json!({
                "repoId": { "type": "string", "description": "OpenFace repository org/name (e.g. Qwen/Qwen3-8B-GGUF)." },
                "infohashV2": { "type": "string", "description": "Optional 64-hex BEP-52 infohash_v2 pin." },
                "includePatterns": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional selective quant patterns (e.g. [\"*Q4_K_M*.gguf\"])."
                },
                "rationale": { "type": "string", "description": "Short reason shown to the owner in Cloak's Proposals inbox." }
            }),
            &["repoId"],
            true,
        ),
        mcp_tool_def(
            "cloak_swarm_export_hf_cache",
            concat!(
                "Export an already-committed, SHA-256-verified Cloak Swarm bundle ",
                "into the standard Hugging Face Hub cache using Copy-on-Write clones."
            ),
            json!({
                "installId": { "type": "string", "description": "Committed installId from cloak_swarm_status." },
                "preserveExistingRef": { "type": "boolean" }
            }),
            &["installId"],
            true,
        ),
        mcp_tool_def(
            "cloak_swarm_dedupe_scan",
            concat!(
                "Dry-run scan of opt-in local AI model caches (Hugging Face, Ollama, LM Studio, ",
                "llama.cpp, ComfyUI) to report byte-identical duplicate weights and reclaimable GB (never mutates files)."
            ),
            json!({
                "dirs": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional directory overrides; omits to scan standard AI cache roots."
                }
            }),
            &[],
            true,
        ),
    ]
}

/// Shared JSON-Schema builder for domain MCP tool definitions (`strict_additional = true` sets `additionalProperties: false`).
pub fn mcp_tool_def(name: &str, desc: &str, props: Value, required: &[&str], strict_additional: bool) -> Value {
    let mut schema = json!({ "type": "object", "properties": props });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    if strict_additional {
        schema["additionalProperties"] = json!(false);
    }
    json!({ "name": name, "description": desc, "inputSchema": schema })
}

pub fn malibu_mcp_tool_definitions() -> Vec<Value> {
    vec![
        mcp_tool_def(
            "cloak_malibu_describe",
            "Describe Malibu Apple Silicon host/client posture, honest weight-hash vs compute-integrity disclosures, and live egress allowance (read-only; cannot alter Security Profile).",
            json!({ "note": { "type": "string", "description": "Optional caller note checked through Cloak's untrusted-text & secret guard." } }),
            &[],
            true,
        ),
        mcp_tool_def(
            "cloak_malibu_host_status",
            "Read-only local Malibu host inspection (CLI/LaunchAgent presence and owner-only journal summary; never returns secrets or executes shell commands).",
            json!({}),
            &[],
            true,
        ),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MalibuHostProposal {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub exact_effect: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub proposed_by: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MalibuHostJournal {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub last_cli_version: Option<String>,
    #[serde(default)]
    pub last_pool_status: Option<String>,
    #[serde(default)]
    pub last_observed_at: Option<String>,
    #[serde(default)]
    pub proposals: Vec<MalibuHostProposal>,
}

fn dispatch_malibu_mcp_tool(
    data_dir: &Path,
    home_dir: &Path,
    name: &str,
    args: &Value,
    ctx: &DomainMcpCallContext,
) -> Result<Value, (u16, &'static str, String)> {
    let eff_profile = ctx.security_profile.unwrap_or(SecurityProfile::LocalOnly);
    let egress = evaluate_egress_policy(
        eff_profile,
        ctx.offline_session_enforced,
        false,
        false,
        EgressTransport::DirectPrivateCloudOnly,
    );
    match name {
        "cloak_malibu_describe" => {
            if let Some(raw) = args.get("note").and_then(Value::as_str)
                && (raw.contains("MAL1-") || raw.contains("mp_"))
            {
                return Err((
                    400,
                    "disclosure_guard_blocked",
                    "Malibu credentials (MAL1- / mp_) are blocked from MCP tool inputs.".into(),
                ));
            }
            let note_verdict = args
                .get("note")
                .and_then(Value::as_str)
                .map(|raw| guard_untrusted_text(raw, DEFAULT_GUARD_MAX_BYTES, &[], &[]));
            if let Some(ref v) = note_verdict
                && !v.allowed
            {
                return Err((
                    400,
                    "disclosure_guard_blocked",
                    v.findings
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "Input blocked by Cloak disclosure guard.".into()),
                ));
            }
            Ok(json!({
                "domain": "malibu",
                "postureSupport": "privateCloudOnly",
                "securityProfile": eff_profile.as_str(),
                "offlineSessionEnforced": ctx.offline_session_enforced,
                "egress": egress,
                "apiBase": "https://api.malibu.tech/v1",
                "defaultModel": "glm-5.3-flash-uncensored",
                "disclosures": {
                    "creditsNotice": "USDC earnings are recorded per served work on Base Mainnet (chain 8453) with payouts gated by coordinator beta flag; MALIBU beta points have no withdrawals yet and no ROI claims.",
                    "usdcEarningsNotice": "USDC earnings are recorded per served work on Base Mainnet (chain 8453); payouts remain gated by coordinator beta flag (payoutsEnabled).",
                    "malibuPointsNotice": "MALIBU beta points track Provisional/Trusted tier progress; held points are not released and have no withdrawals yet. No ROI or $/time claims.",
                    "plaintextBoundary": "Serving Apple Silicon hosts see request plaintext; Cloak Privacy Shield scrubs PII/secrets before prompts leave your Mac.",
                    "verificationBoundary": "Weight hashes are verified (all_verified), which is NOT cryptographic compute-integrity proof or hardware TEE attestation.",
                    "appAttestBoundary": "macOS 27+ Apple App Attest binds to Malibu.app's bundle ID; Cloak never forges another app's attestation."
                },
                "noteChecked": note_verdict.is_some(),
            }))
        }
        "cloak_malibu_host_status" => {
            let journal_path = data_dir.join("malibu").join("journal.json");
            let journal = OwnerOnlyJournal::<MalibuHostJournal>::new(journal_path)
                .load_read_only()
                .map_err(|e| (500, "malibu_journal_error", e.to_string()))?;
            let home_cli_candidates = [
                home_dir.join("macprovider/macprovider-cli"),
                home_dir.join(".local/bin/macprovider-cli"),
                home_dir.join(".local/bin/malibu-cli"),
            ];
            let system_cli_candidates = [
                PathBuf::from("/Applications/Malibu.app/Contents/MacOS/macprovider-cli"),
                PathBuf::from("/opt/homebrew/bin/malibu-cli"),
                PathBuf::from("/usr/local/bin/malibu-cli"),
            ];
            let plist_path = home_dir.join("Library/LaunchAgents/live.malibu.provider.plist");
            let config_path = home_dir.join(".config/macprovider/config.yaml");
            let manifest_path =
                home_dir.join("Library/Application Support/macprovider/install_manifest.json");
            let safe_exists = |p: &Path| {
                reject_symlink_path(p).is_ok()
                    && fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
            };
            let home_cli_present = home_cli_candidates.iter().any(|p| safe_exists(p));
            let cli_present =
                home_cli_present || system_cli_candidates.iter().any(|p| safe_exists(p));
            let pending_proposals = journal
                .proposals
                .iter()
                .filter(|p| p.status == "pending")
                .count();
            Ok(json!({
                "domain": "malibu",
                "postureSupport": "privateCloudOnly",
                "egress": egress,
                "localHost": {
                    "cliBinaryPresent": cli_present,
                    "homeCliBinaryPresent": home_cli_present,
                    "launchAgentPresent": safe_exists(&plist_path),
                    "configPresent": safe_exists(&config_path),
                    "installManifestPresent": safe_exists(&manifest_path),
                    "lastCliVersion": journal.last_cli_version,
                    "lastPoolStatus": journal.last_pool_status,
                    "lastObservedAt": journal.last_observed_at,
                },
                "pendingProposalCount": pending_proposals,
            }))
        }
        _ => Err((404, "unknown_tool", format!("Unknown Malibu MCP tool '{name}'."))),
    }
}

pub fn domain_catalog_json() -> Value {
    json!({
        "domains": DOMAIN_REGISTRY.iter().map(|d| json!({
            "domainId": d.domain_id,
            "displayName": d.display_name,
            "sphere": d.sphere,
            "tabId": d.tab_id,
            "postureSupport": d.posture_support,
            "toolCount": d.read_tools.len() + d.propose_tools.len(),
            "readToolCount": d.read_tools.len(),
            "proposeToolCount": d.propose_tools.len(),
            "remoteSafe": d.remote_safe,
            "remoteProposeSafe": d.remote_propose_safe,
        })).collect::<Vec<_>>()
    })
}

#[derive(Debug, Clone)]
pub struct DomainMcpCallContext {
    pub caller_label: Option<String>,
    pub is_remote: bool,
    pub security_profile: Option<SecurityProfile>,
    pub offline_session_enforced: bool,
    pub require_tor: Option<bool>,
    pub tor_socks_port: Option<u16>,
    pub tor_socks_unix_path: Option<String>,
    pub private_terms: Vec<String>,
    pub private_corpus: Vec<(String, String)>,
}

/// Shared fail-closed remote MCP domain security gate enforced across ALL domains
/// (including `cloak_tm_*` async dispatch and synchronous domain dispatchers).
pub fn validate_remote_domain_mcp_call(
    name: &str,
    is_remote: bool,
    security_profile: Option<SecurityProfile>,
    offline_session_enforced: bool,
) -> Result<&'static DomainMcpDescriptor, (u16, &'static str, String)> {
    let desc = find_domain_for_tool(name)
        .ok_or_else(|| (404, "unknown_tool", format!("Unknown domain MCP tool '{name}'.")))?;
    if is_remote {
        if !desc.remote_safe || !is_registered_remote_safe_tool(name) {
            return Err((
                403,
                "remote_mcp_tool_forbidden",
                format!("Tool '{name}' is not permitted over Remote MCP Bridge."),
            ));
        }
        if desc.remote_private_cloud_only
            && (offline_session_enforced || security_profile != Some(SecurityProfile::PrivateCloud))
        {
            return Err((
                403,
                "network_gate_blocked",
                "Remote MCP domain tools require All modes (PrivateCloud) with Offline Session off.".into(),
            ));
        }
    }
    Ok(desc)
}

/// Dispatches synchronous domain MCP tools (`science`, `notebooks`, `local_ai`, `regents`)
/// with uniform fail-closed remote posture enforcement.
pub fn dispatch_domain_mcp_tool_sync(
    data_dir: &Path,
    home_dir: &Path,
    name: &str,
    args: &Value,
    ctx: &DomainMcpCallContext,
) -> Result<Value, (u16, &'static str, String)> {
    let desc = validate_remote_domain_mcp_call(
        name,
        ctx.is_remote,
        ctx.security_profile,
        ctx.offline_session_enforced,
    )?;
    match desc.domain_id {
        "science" => {
            let sctx = ScienceMcpContext {
                caller_label: ctx.caller_label.clone(),
                is_remote: ctx.is_remote,
                security_profile: ctx.security_profile,
                offline_session_enforced: Some(ctx.offline_session_enforced),
                require_tor: ctx.require_tor,
                tor_socks_port: ctx.tor_socks_port,
                tor_socks_unix_path: ctx.tor_socks_unix_path.clone(),
                private_terms: ctx.private_terms.clone(),
                private_corpus: ctx.private_corpus.clone(),
            };
            dispatch_science_mcp_tool_with_context(data_dir, name, args, &sctx)
        }
        "notebooks" => {
            let nctx = NotebookMcpContext {
                caller_label: ctx.caller_label.clone(),
                is_remote: ctx.is_remote,
                security_profile: ctx.security_profile,
                offline_session_enforced: Some(ctx.offline_session_enforced),
                private_terms: ctx.private_terms.clone(),
                private_corpus: ctx.private_corpus.clone(),
            };
            dispatch_notebook_mcp_tool_with_context(data_dir, name, args, &nctx)
        }
        "arkhai" => {
            let actx = ArkhaiMcpContext {
                caller_label: ctx.caller_label.clone(),
                is_remote: ctx.is_remote,
                security_profile: ctx.security_profile,
                offline_session_enforced: Some(ctx.offline_session_enforced),
                has_tor_socket: ctx.tor_socks_port.is_some()
                    || ctx.tor_socks_unix_path.as_deref().is_some_and(|s| !s.trim().is_empty()),
                private_terms: ctx.private_terms.clone(),
                private_corpus: ctx.private_corpus.clone(),
            };
            dispatch_arkhai_mcp_tool_with_context(data_dir, name, args, &actx)
        }
        "local_ai" | "regents" => {
            let eff_profile = if ctx.offline_session_enforced || desc.domain_id == "regents" {
                SecurityProfile::LocalOnly
            } else {
                ctx.security_profile.unwrap_or(SecurityProfile::LocalOnly)
            };
            dispatch_local_ai_mcp_tool(data_dir, home_dir, name, args, eff_profile)
                .map_err(|msg| (400, "local_ai_mcp_error", msg))
        }
        "malibu" => dispatch_malibu_mcp_tool(data_dir, home_dir, name, args, ctx),
        "antseed" => crate::antseed_mcp::dispatch_antseed_mcp_tool(data_dir, name, args, ctx),
        "yukon" => crate::yukon::dispatch_yukon_mcp_tool(data_dir, home_dir, name, args, ctx),
        "zama" => crate::zama::dispatch_zama_mcp_tool(data_dir, name, args, ctx),
        "darkbloom" => crate::darkbloom_mcp::dispatch_darkbloom_mcp_tool(data_dir, home_dir, name, args, ctx),
        "agent_home" => {
            let actx = crate::agent_home::AgentHomeMcpContext {
                principal_id: None,
                caller_label: ctx.caller_label.clone().unwrap_or_else(|| "Connected Agent".into()),
                harness_id: None,
                is_remote: ctx.is_remote,
                security_profile: ctx.security_profile,
                offline_session_enforced: ctx.offline_session_enforced,
            };
            crate::agent_home::dispatch_agent_home_mcp_tool(data_dir, name, args, &actx)
                .map_err(|e| (e.http_status(), e.code(), e.to_string()))
        }
        other => Err((
            400,
            "async_domain_required",
            format!("Domain '{other}' must be dispatched through the async MCP path."),
        )),
    }
}

// ---------------------------------------------------------------------------
// 6. UnifiedProposalQueue — read-only cross-sphere pending approval inbox
// ---------------------------------------------------------------------------

/// Proposal status aligned with `cloak-personal-agent-home-architecture.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PendingProposalStatus {
    Pending,
    Approved,
    Denied,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingProposalItem {
    pub id: String,
    pub domain_id: String,
    pub domain_title: String,
    pub sphere: String,
    pub tab_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    pub title: String,
    pub exact_effect: String,
    pub proposed_by: String,
    pub status: PendingProposalStatus,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micro_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingProposalsSnapshot {
    pub policy_epoch: u64,
    pub posture_hash: String,
    pub pending_count: usize,
    pub stale_count: usize,
    pub counts_by_domain: BTreeMap<String, usize>,
    pub items: Vec<PendingProposalItem>,
}

#[allow(clippy::too_many_arguments)]
fn proposal_item(
    id: impl Into<String>, domain: (&str, &str, &str, &str), target_id: Option<String>,
    title: impl Into<String>, exact_effect: impl Into<String>, proposed_by: impl Into<String>,
    status: PendingProposalStatus, created_at: impl Into<String>,
    cost_micro_usd: Option<u64>, stale_reason: Option<String>,
) -> PendingProposalItem {
    PendingProposalItem {
        id: id.into(),
        domain_id: domain.0.into(),
        domain_title: domain.1.into(),
        sphere: domain.2.into(),
        tab_id: domain.3.into(),
        target_id,
        title: title.into(),
        exact_effect: exact_effect.into(),
        proposed_by: proposed_by.into(),
        status,
        created_at: created_at.into(),
        cost_micro_usd,
        stale_reason,
    }
}

/// Scans all local domain journals read-only (symlink-safe, 4 MiB-bounded) for proposals awaiting owner review.
pub fn collect_pending_proposals(
    data_dir: &Path,
    profile: SecurityProfile,
    offline_enforced: bool,
    policy_epoch: u64,
) -> PendingProposalsSnapshot {
    let now = Utc::now();
    let posture_hash = compute_posture_hash(profile, offline_enforced, policy_epoch);
    let mut items: Vec<PendingProposalItem> = Vec::new();
    let private_cloud_blocked = offline_enforced || profile != SecurityProfile::PrivateCloud;

    // 1. Taskmarket prepared operations
    let tm_path = data_dir.join("taskmarket").join("journal.json");
    if let Ok(Some(ops)) = read_bounded_json::<Vec<TaskmarketOperation>>(&tm_path, DEFAULT_JOURNAL_MAX_BYTES) {
        for op in ops.into_iter().filter(|o| o.phase == OpPhase::Prepared) {
            let (status, stale_reason) = if op.approval_expires_at.is_some_and(|exp| exp <= now) {
                (PendingProposalStatus::Stale, Some("Approval window expired — re-prepare before executing.".into()))
            } else if private_cloud_blocked {
                (PendingProposalStatus::Stale, Some("Taskmarket requires All modes (PrivateCloud) with Offline Session off.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            let title = if op.approval_summary.trim().is_empty() { format!("Taskmarket {:?}", op.kind) } else { op.approval_summary.clone() };
            items.push(proposal_item(
                op.op_id.to_string(), ("taskmarket", "Taskmarket", "localWork", "taskmarket"),
                op.task_id.clone(), title, op.exact_effect.clone(), op.proposed_by.unwrap_or_else(|| "Agent".into()),
                status, op.created_at.to_rfc3339(), (op.approved_max_micro_usd > 0).then_some(op.approved_max_micro_usd), stale_reason,
            ));
        }
    }

    // 2. Bio / Molecule prepared science operations
    let sci_path = data_dir.join("science").join("ops-journal.json");
    if let Ok(Some(ops)) = read_bounded_json::<Vec<ScienceOperation>>(&sci_path, DEFAULT_JOURNAL_MAX_BYTES) {
        for op in ops.into_iter().filter(|o| o.phase == ScienceOpPhase::Prepared) {
            let requires_private_cloud = matches!(
                op.kind,
                ScienceOpKind::MoleculeStageUpload
                    | ScienceOpKind::MoleculeRoleChange
                    | ScienceOpKind::StageOpenLabsPost
                    | ScienceOpKind::LaunchpadAction
                    | ScienceOpKind::MoleculeTokenizationProposal
            );
            let is_local_draft_room = op
                .target_lab_id
                .as_deref()
                .is_some_and(|id| id.starts_with("mol-local-"));
            let blocked_by_posture = if is_local_draft_room
                && matches!(
                    op.kind,
                    ScienceOpKind::MoleculeStageUpload | ScienceOpKind::MoleculeRoleChange
                )
            {
                false
            } else {
                offline_enforced
                    || profile == SecurityProfile::LocalOnly
                    || (requires_private_cloud && profile != SecurityProfile::PrivateCloud)
            };
            let reason = if requires_private_cloud && profile != SecurityProfile::PrivateCloud && !offline_enforced {
                "Bio & Molecule writes require All modes (PrivateCloud) with Offline Session off."
            } else {
                "Blocked by Local only / Offline posture."
            };
            items.push(proposal_item(
                op.op_id.to_string(),
                ("science", "Bio & Molecule", "localWork", "bio"),
                op.target_lab_id.clone(),
                op.summary.clone(),
                op.exact_effect.clone(),
                op.proposed_by.clone().unwrap_or_else(|| "Connected Agent".into()),
                if blocked_by_posture { PendingProposalStatus::Stale } else { PendingProposalStatus::Pending },
                op.updated_at.to_rfc3339(),
                op.payment_binding.as_ref().map(|b| b.max_cost_micro_usd),
                blocked_by_posture.then(|| reason.into()),
            ));
        }
    }

    // 3. Marimo Notebook uncommitted proposed cell edits
    let nb_path = data_dir.join("notebooks").join("index.json");
    if let Ok(Some(docs)) = read_bounded_json::<Vec<NotebookDocument>>(&nb_path, DEFAULT_JOURNAL_MAX_BYTES) {
        for doc in docs {
            for edit in doc.proposed_edits.into_iter().filter(|e| !e.committed) {
                let effect = if edit.rationale.trim().is_empty() { format!("Update cell {} (local reversible edit)", edit.cell_id) } else { edit.rationale };
                items.push(proposal_item(
                    edit.proposal_id, ("notebooks", "Notebooks", "local", "notebooks"), Some(doc.document_id.clone()),
                    format!("Cell edit in {}", doc.title), effect, edit.proposed_by, PendingProposalStatus::Pending, "", None, None,
                ));
            }
            let hub_blocked = offline_enforced || profile != SecurityProfile::PrivateCloud;
            for prop in doc
                .publish_proposals
                .into_iter()
                .filter(|p| p.status == NotebookPublishStatus::Prepared)
            {
                items.push(PendingProposalItem {
                    id: prop.proposal_id,
                    domain_id: "notebooks".into(),
                    domain_title: "Notebooks".into(),
                    sphere: "local".into(),
                    tab_id: "notebooks".into(),
                    target_id: Some(doc.document_id.clone()),
                    title: format!("Publish '{}' to marimoHub", doc.title),
                    exact_effect: format!(
                        "Review {} file(s) (sha256:{}) before uploading to {} ({})",
                        prop.disclosure.included_files.len(),
                        &prop.payload_sha256[..12.min(prop.payload_sha256.len())],
                        prop.hub_url,
                        prop.remote_project
                    ),
                    proposed_by: prop.proposed_by,
                    status: if hub_blocked {
                        PendingProposalStatus::Stale
                    } else {
                        PendingProposalStatus::Pending
                    },
                    created_at: prop.created_at.to_rfc3339(),
                    cost_micro_usd: None,
                    stale_reason: hub_blocked.then(|| {
                        "Self-hosted marimoHub sync requires All modes (PrivateCloud) with Strict Offline Session off.".into()
                    }),
                });
            }
        }
    }

    // 4. Local AI MLX LoRA training plans awaiting approval
    let lora_path = data_dir.join("lora-jobs.json");
    if let Ok(Some(jobs)) = read_bounded_json::<Vec<LoraTrainingJob>>(&lora_path, DEFAULT_JOURNAL_MAX_BYTES) {
        for job in jobs.into_iter().filter(|j| j.status == "awaiting_approval") {
            items.push(proposal_item(
                job.job_id, ("local_ai", "Local AI", "local", "models"), None,
                format!("LoRA training ({} iters, rank {})", job.spec.iters, job.spec.lora_rank),
                format!("Train local adapter from {} on this Mac", job.spec.model_repo_or_path),
                "Connected Agent", PendingProposalStatus::Pending, job.created_at, None, None,
            ));
        }
    }

    // 5. Arkhai SCM agent proposals (`arkhai_deals.json` -> `proposals[]`) and pending deals/drafts
    let mut seen_arkhai_ids: BTreeSet<String> = BTreeSet::new();
    for rel in ["arkhai_deals.json", "arkhai/deals.json"] {
        let Ok(Some(val)) = read_bounded_json::<Value>(&data_dir.join(rel), DEFAULT_JOURNAL_MAX_BYTES) else { continue };
        if let Some(proposals) = val.get("proposals").and_then(Value::as_array) {
            for prop in proposals.iter().filter(|p| p.get("status").and_then(Value::as_str) == Some("pendingOwnerApproval")) {
                let id = prop.get("proposalId").or_else(|| prop.get("id")).and_then(Value::as_str).unwrap_or("arkhai-proposal").to_string();
                if !seen_arkhai_ids.insert(id.clone()) { continue; }
                let gpu = prop.get("gpu").and_then(Value::as_str).unwrap_or("GPU");
                let count = prop.get("gpuCount").and_then(Value::as_u64).unwrap_or(1);
                let hours = prop.get("hours").and_then(Value::as_u64).unwrap_or(1);
                let title = prop.get("reference").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
                    .map(|r| format!("Arkhai · {r} ({count} × {gpu}, {hours} h)"))
                    .unwrap_or_else(|| format!("Arkhai SCM · {count} × {gpu} ({hours} h)"));
                let effect = prop.get("rationale").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
                    .unwrap_or("Review escrowed Arkhai SCM compute terms before owner approval.");
                let expired = prop.get("reclaimDeadlineUtc").and_then(Value::as_str)
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok()).is_some_and(|dl| dl.with_timezone(&Utc) <= now);
                let stale_epoch = policy_epoch > 0 && prop.get("policyEpoch").and_then(Value::as_u64).is_some_and(|e| e != policy_epoch);
                let (status, stale_reason) = if expired {
                    (PendingProposalStatus::Stale, Some("Proposal reclaim deadline expired — request a fresh quote.".into()))
                } else if stale_epoch {
                    (PendingProposalStatus::Stale, Some("Security posture changed after rehearsal — re-prepare.".into()))
                } else if private_cloud_blocked {
                    (PendingProposalStatus::Stale, Some("Arkhai SCM requires All modes with Offline Session off.".into()))
                } else {
                    (PendingProposalStatus::Pending, None)
                };
                let cost = prop.get("escrowMicroUsd").and_then(Value::as_u64)
                    .or_else(|| prop.get("totalCents").and_then(Value::as_u64).and_then(|c| c.checked_mul(10_000)));
                let by = prop.get("callerLabel").or_else(|| prop.get("proposedBy")).and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty()).unwrap_or("Connected Agent");
                let created = prop.get("createdAt").or_else(|| prop.get("createdAtUtc")).and_then(Value::as_str).unwrap_or("");
                items.push(proposal_item(id, ("arkhai", "Arkhai SCM", "localWork", "arkhai"), None, title, effect, by, status, created, cost, stale_reason));
            }
        }
        let Some(entries) = val.as_array().or_else(|| val.get("deals").and_then(Value::as_array)) else { continue };
        for entry in entries {
            let phase = entry.get("status").or_else(|| entry.get("phase")).or_else(|| entry.get("stage")).and_then(Value::as_str).unwrap_or("");
            if !(entry.get("pendingApproval").and_then(Value::as_bool).unwrap_or(false)
                || matches!(phase, "proposed" | "prepared" | "pendingApproval" | "awaitingApproval"))
            {
                continue;
            }
            let id = entry.get("id").or_else(|| entry.get("dealId")).and_then(Value::as_str).unwrap_or("arkhai-proposal").to_string();
            if !seen_arkhai_ids.insert(id.clone()) { continue; }
            let stale_epoch = policy_epoch > 0 && entry.get("policyEpoch").and_then(Value::as_u64).is_some_and(|e| e != policy_epoch);
            let (status, stale_reason) = if stale_epoch {
                (PendingProposalStatus::Stale, Some("Security posture changed after rehearsal — re-prepare.".into()))
            } else if private_cloud_blocked {
                (PendingProposalStatus::Stale, Some("Arkhai SCM requires All modes with Offline Session off.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            let cost = entry.get("escrowMicroUsd").and_then(Value::as_u64)
                .or_else(|| entry.get("totalCents").and_then(Value::as_u64).and_then(|c| c.checked_mul(10_000)));
            items.push(proposal_item(
                id, ("arkhai", "Arkhai SCM", "localWork", "arkhai"), None,
                entry.get("title").or_else(|| entry.get("reference")).and_then(Value::as_str).unwrap_or("Arkhai SCM Proposal"),
                entry.get("exactEffect").or_else(|| entry.get("summary")).and_then(Value::as_str).unwrap_or("Review escrowed contract terms before approval."),
                entry.get("proposedBy").or_else(|| entry.get("proposalSource")).and_then(Value::as_str).unwrap_or("Connected Agent"),
                status, entry.get("updatedAt").or_else(|| entry.get("createdAt")).and_then(Value::as_str).unwrap_or(""), cost, stale_reason,
            ));
        }
    }

    // 6. Personal Agent Home proposals (`agent-home/packs.json` -> `proposals[]`, plus legacy `proposals.json`)
    //    and Yukon pending receipt drift.
    let mut seen_ah_ids: BTreeSet<String> = BTreeSet::new();
    let persisted_ah_epoch = crate::agent_home::PolicyEpochStore::open(data_dir).current(now).ok().flatten().map(|s| s.policy_epoch).unwrap_or(0);
    let effective_ah_epoch = policy_epoch.max(persisted_ah_epoch);
    for (ah_path, wrapped) in [(data_dir.join("agent-home").join("packs.json"), true), (data_dir.join("agent-home").join("proposals.json"), false)] {
        let Ok(Some(raw)) = read_bounded_json::<Value>(&ah_path, DEFAULT_JOURNAL_MAX_BYTES) else { continue };
        let Some(props) = (if wrapped { raw.get("proposals").and_then(Value::as_array) } else { raw.as_array() }) else { continue };
        for p in props {
            let st_raw = p.get("status").and_then(Value::as_str).unwrap_or("");
            if !matches!(st_raw, "pending" | "stale") { continue; }
            let id = p.get("proposalId").or_else(|| p.get("id")).and_then(Value::as_str).unwrap_or("proposal").to_string();
            if !seen_ah_ids.insert(id.clone()) { continue; }
            let expired = p.get("expiresAt").and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok()).is_some_and(|exp| exp.with_timezone(&Utc) <= now);
            let drifted = effective_ah_epoch > 0 && p.get("policyEpoch").and_then(Value::as_u64).is_some_and(|e| e != effective_ah_epoch);
            let (status, stale_reason) = if expired {
                (PendingProposalStatus::Stale, Some("Proposal expired — ask the agent to rehearse a fresh handoff.".into()))
            } else if st_raw == "stale" || drifted {
                (PendingProposalStatus::Stale, Some("Security posture changed after rehearsal — re-prepare.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            let dom_id = if wrapped { "agent_home" } else { p.get("domain").and_then(Value::as_str).unwrap_or("agent_home") };
            items.push(proposal_item(
                id.clone(), (dom_id, "Agent Home", "connectedApps", "agentHome"), Some(id),
                p.get("plainEnglishSummary").or_else(|| p.get("title")).and_then(Value::as_str).unwrap_or(if wrapped { "Project Handoff Proposal" } else { "Agent Proposal" }),
                p.get("exactEffect").and_then(Value::as_str).unwrap_or(if wrapped { "Save verified handoff file (0600, non-overwriting)." } else { "Review proposed agent action." }),
                p.get("principalLabel").or_else(|| p.get("destinationLabel")).and_then(Value::as_str).unwrap_or("Connected Agent"),
                status, p.get("createdAt").or_else(|| p.get("expiresAt")).and_then(Value::as_str).unwrap_or(""),
                p.get("costCeilingMicroUsd").and_then(Value::as_u64).filter(|&c| c > 0), stale_reason,
            ));
        }
    }

    let yukon_path = data_dir.join("yukon").join("state.json");
    if let Ok(Some(val)) = read_bounded_json::<Value>(&yukon_path, DEFAULT_JOURNAL_MAX_BYTES)
        && let Some(pending) = val.get("pendingReceipts").and_then(Value::as_object)
    {
        for (track_id, row) in pending {
            let title = row.get("trackName").and_then(Value::as_str).map(|n| format!("Saved receipt update ({n})")).unwrap_or_else(|| "Yukon receipt pending review".into());
            items.push(proposal_item(
                format!("yukon-receipt-{track_id}"), ("yukon", "Yukon", "localWork", "yukon"), Some(track_id.clone()),
                title, "Review changed or unsaved Yukon benchmark receipt before committing.", "Yukon Workbench",
                PendingProposalStatus::Pending, row.get("savedAt").and_then(Value::as_str).unwrap_or(""), None, None,
            ));
        }
    }

    let yukon_ops_path = data_dir.join("yukon").join("ops.json");
    if let Ok(Some(journal)) = read_bounded_json::<crate::yukon_ops::YukonOpsJournal>(&yukon_ops_path, DEFAULT_JOURNAL_MAX_BYTES) {
        let blocked_posture = offline_enforced || profile != SecurityProfile::PrivateCloud;
        for op in journal.ops.into_iter().filter(|o| o.phase.is_pending_review()) {
            let expired = op
                .closes_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|dl| dl.with_timezone(&Utc) <= now);
            let (status, stale_reason) = if expired {
                (PendingProposalStatus::Stale, Some("Yukon track deadline has passed.".into()))
            } else if blocked_posture && op.phase != crate::yukon_ops::YukonOpPhase::Staged {
                (PendingProposalStatus::Stale, Some("Yukon submission review requires All modes (PrivateCloud) with Offline Session off.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            let title = match op.phase {
                crate::yukon_ops::YukonOpPhase::NeedsAttention => format!("Reconcile Yukon attempt · {}", op.track_title),
                crate::yukon_ops::YukonOpPhase::PendingOwnerApproval => format!("Review Yukon proposal · {}", op.track_title),
                _ => format!("Staged Yukon candidate · {}", op.track_title),
            };
            items.push(PendingProposalItem {
                id: op.op_id.to_string(),
                domain_id: "yukon".into(),
                domain_title: "Yukon".into(),
                sphere: "localWork".into(),
                tab_id: "yukon".into(),
                target_id: Some(op.track_id.to_string()),
                title,
                exact_effect: format!("{} · {} files ({} B) · {}", op.scope_label, op.files.len(), op.total_bytes, op.candidate_sha256.chars().take(19).collect::<String>()),
                proposed_by: op.proposed_by,
                status,
                created_at: op.updated_at,
                cost_micro_usd: Some(0),
                stale_reason,
            });
        }
    }

    let malibu_path = data_dir.join("malibu").join("journal.json");
    if let Ok(Some(journal)) = read_bounded_json::<MalibuHostJournal>(&malibu_path, DEFAULT_JOURNAL_MAX_BYTES) {
        let non_empty = |s: String, fallback: String| if s.trim().is_empty() { fallback } else { s };
        for prop in journal.proposals.into_iter().filter(|p| matches!(p.status.as_str(), "pending" | "stale")) {
            let epoch_drifted = policy_epoch > 0 && prop.policy_epoch > 0 && prop.policy_epoch != policy_epoch;
            let (status, stale_reason) = if private_cloud_blocked {
                (PendingProposalStatus::Stale, Some("Malibu requires All modes (PrivateCloud) with Offline Session off.".into()))
            } else if prop.status == "stale" || epoch_drifted {
                (PendingProposalStatus::Stale, Some("Security posture changed after verification — re-inspect before running.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            items.push(proposal_item(
                prop.id, ("malibu", "Malibu", "localWork", "malibu"), None,
                non_empty(prop.title, format!("Malibu host {}", prop.kind)),
                non_empty(prop.exact_effect, "Review verified SHA-256 Malibu host installer script before executing.".into()),
                non_empty(prop.proposed_by, "Malibu Workbench".into()),
                status, prop.created_at, None, stale_reason,
            ));
        }
    }

    let poidh_ops_path = data_dir.join("poidh").join("ops.json");
    if let Ok(Some(ops)) =
        read_bounded_json::<Vec<crate::poidh::PoidhOpRecord>>(&poidh_ops_path, DEFAULT_JOURNAL_MAX_BYTES)
    {
        for op in ops
            .into_iter()
            .filter(|o| o.status == crate::poidh::PoidhOpStatus::Prepared && o.proposed_by.is_some())
        {
            let expired = DateTime::parse_from_rfc3339(&op.expires_at_utc)
                .ok()
                .is_some_and(|exp| exp.with_timezone(&Utc) <= now);
            let epoch_drifted = op
                .policy_epoch
                .is_none_or(|e| e == 0 || (effective_ah_epoch > 0 && e != effective_ah_epoch));
            let (status, stale_reason) = if expired {
                (
                    PendingProposalStatus::Stale,
                    Some("Prepared quote expired — ask the agent to prepare a fresh proposal.".into()),
                )
            } else if epoch_drifted {
                (
                    PendingProposalStatus::Stale,
                    Some("Security posture changed after preparation — re-prepare before signing.".into()),
                )
            } else if private_cloud_blocked {
                (
                    PendingProposalStatus::Stale,
                    Some("POIDH transactions require All modes with Offline Session off.".into()),
                )
            } else {
                (PendingProposalStatus::Pending, None)
            };
            let title = format!("POIDH · {} ({})", op.action_label, op.network.display_name());
            let effect = op
                .proposal_rationale
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    op.summary_lines
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "Review simulated POIDH v3 transaction before Touch ID signing.".into())
                });
            let proposer = op.proposed_by.unwrap_or_else(|| "Connected Agent".into());
            items.push(proposal_item(
                op.op_id.clone(),
                ("poidh", "POIDH", "localWork", "poidh"),
                Some(op.op_id),
                title,
                effect,
                proposer,
                status,
                op.created_at_utc,
                None,
                stale_reason,
            ));
        }
    }

    let swarm_props_path = data_dir.join("model-share").join("openface-cache").join("swarm-proposals.json");
    if let Ok(Some(rows)) = read_bounded_json::<Vec<Value>>(&swarm_props_path, DEFAULT_JOURNAL_MAX_BYTES) {
        for row in rows {
            if row.get("status").and_then(Value::as_str) != Some("pending") {
                continue;
            }
            let id = row.get("id").and_then(Value::as_str).unwrap_or("swarm-prop").to_string();
            let repo = row.get("repoId").and_then(Value::as_str).unwrap_or("OpenFace model");
            let quant = row.get("includePatterns").and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            let title = if quant.is_empty() {
                format!("Download {repo}")
            } else {
                format!("Download {repo} ({quant})")
            };
            let effect = row.get("rationale").and_then(Value::as_str).filter(|s| !s.trim().is_empty())
                .unwrap_or("Review verified OpenFace manifest & SHA-256 pins before starting download.");
            let by = row.get("proposedBy").and_then(Value::as_str).unwrap_or("Connected Agent");
            let created = row.get("createdAt").and_then(Value::as_str).unwrap_or("");
            let (status, stale_reason) = if private_cloud_blocked {
                (PendingProposalStatus::Stale, Some("Requires Cloud Allowed (All modes) with Offline Session off to download.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            items.push(proposal_item(
                id, ("model_swarm", "OpenFace Swarm", "local", "swarm"), Some(repo.to_string()),
                title, effect, by, status, created, None, stale_reason,
            ));
        }
    }

    // 7. IMD paid-request proposals (`imd/proposals.json`) awaiting human GUI + Touch ID review.
    let imd_props_path = data_dir.join("imd").join("proposals.json");
    if let Ok(Some(raw)) = read_bounded_json::<Value>(&imd_props_path, DEFAULT_JOURNAL_MAX_BYTES)
        && let Some(props) = raw.get("proposals").and_then(Value::as_array)
    {
        for p in props {
            if p.get("state").and_then(|s| s.get("state")).and_then(Value::as_str) != Some("prepared") {
                continue;
            }
            let id = p.get("proposalId").and_then(Value::as_str).unwrap_or("imd-proposal").to_string();
            let kind = p.get("outputKind").and_then(Value::as_str).unwrap_or("report");
            let brief = p.get("brief").and_then(Value::as_str).unwrap_or("").trim();
            let preview: String = brief.chars().take(90).collect();
            let (status, stale_reason) = if private_cloud_blocked {
                (PendingProposalStatus::Stale, Some("IMD requires All modes (PrivateCloud) with Offline Session off.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            items.push(proposal_item(
                id.clone(), ("imd", "IMD Swarm", "localWork", "imd"), Some(id),
                format!("IMD {kind} request proposal"),
                if preview.is_empty() { "Review disclosure-checked IMD request before quoting or paying.".into() } else { preview },
                "Connected Agent", status, p.get("createdAt").and_then(Value::as_str).unwrap_or(""), None, stale_reason,
            ));
        }
    }

    let siwa_path = data_dir.join("siwa").join("state.json");
    if let Ok(Some(state)) = read_bounded_json::<Value>(&siwa_path, DEFAULT_JOURNAL_MAX_BYTES)
        && let Some(rows) = state.get("grantProposals").and_then(Value::as_array)
    {
        for row in rows.iter().filter(|r| r.get("status").and_then(Value::as_str) == Some("pending")) {
            let pid = row.get("proposalId").and_then(Value::as_str).unwrap_or("").to_string();
            if pid.is_empty() {
                continue;
            }
            let prop_epoch = row.get("policyEpoch").and_then(Value::as_u64).unwrap_or(0);
            let epoch_drifted = policy_epoch > 0 && prop_epoch > 0 && prop_epoch != policy_epoch;
            let agent_name = row.get("agentName").and_then(Value::as_str).unwrap_or("SIWA Agent");
            let actions: Vec<&str> = row
                .get("allowedActions")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let max_calls = row.get("maxCalls").and_then(Value::as_u64).unwrap_or(1);
            let (status, stale_reason) = if epoch_drifted {
                (PendingProposalStatus::Stale, Some("Security posture changed since this grant was proposed — re-propose it to review.".into()))
            } else {
                (PendingProposalStatus::Pending, None)
            };
            items.push(PendingProposalItem {
                id: pid.clone(),
                domain_id: "siwa".into(),
                domain_title: "SIWA Agents".into(),
                sphere: "connectedApps".into(),
                tab_id: "agentHome".into(),
                target_id: Some(pid),
                title: format!("Grant access for {agent_name}"),
                exact_effect: format!("Allow {} (up to {} calls) after OS owner verification.", actions.join(", "), max_calls),
                proposed_by: "Cloak CLI (siwa grant)".into(),
                status,
                created_at: row.get("createdAt").and_then(Value::as_str).unwrap_or("").into(),
                cost_micro_usd: None,
                stale_reason,
            });
        }
    }

    {
        let zama_path = crate::zama::default_zama_journal_path(data_dir);
        if let Ok(Some(zama_journal)) = read_bounded_json::<crate::zama::ZamaJournal>(&zama_path, DEFAULT_JOURNAL_MAX_BYTES) {
            let blocked_posture = offline_enforced || profile != SecurityProfile::PrivateCloud;
            for prop in zama_journal
                .proposals
                .into_iter()
                .filter(|p| matches!(p.status, crate::zama::ZamaProposalStatus::PendingOwnerApproval | crate::zama::ZamaProposalStatus::Stale))
            {
                let expired = DateTime::parse_from_rfc3339(&prop.expires_at)
                    .map(|exp| exp.with_timezone(&Utc) <= now)
                    .unwrap_or(true);
                let epoch_drifted = policy_epoch > 0 && prop.policy_epoch > 0 && prop.policy_epoch != policy_epoch;
                let (status, stale_reason) = if expired {
                    (PendingProposalStatus::Stale, Some("Zama payment proposal expired — ask the agent to prepare a fresh proposal.".into()))
                } else if blocked_posture {
                    (PendingProposalStatus::Stale, Some("Zama requires All modes (PrivateCloud) with Offline Session off.".into()))
                } else if prop.status == crate::zama::ZamaProposalStatus::Stale || epoch_drifted {
                    (PendingProposalStatus::Stale, Some("Security posture changed after preparation — re-prepare before signing.".into()))
                } else {
                    (PendingProposalStatus::Pending, None)
                };
                items.push(PendingProposalItem {
                    id: prop.proposal_id,
                    domain_id: "zama".into(),
                    domain_title: "Zama Confidential Tokens".into(),
                    sphere: "privateFunds".into(),
                    tab_id: "zama".into(),
                    target_id: Some(prop.wrapper_address.clone()),
                    title: format!("Confidential transfer of {} ({})", prop.asset_symbol, prop.network.display_name()),
                    exact_effect: format!(
                        "Send {} atomic units of {} to {} (max fee {} wei)",
                        prop.amount_atomic, prop.asset_symbol, prop.recipient, prop.max_fee_wei
                    ),
                    proposed_by: prop.proposed_by,
                    status,
                    created_at: prop.created_at,
                    cost_micro_usd: (prop.max_cost_micro_usd > 0).then_some(prop.max_cost_micro_usd),
                    stale_reason,
                });
            }
        }
    }
    items.extend(crate::antseed_mcp::collect_antseed_pending_proposals(
        data_dir,
        private_cloud_blocked,
        policy_epoch,
        now,
    ));

    let mut counts_by_domain: BTreeMap<String, usize> = BTreeMap::new();
    let mut pending_count = 0usize;
    let mut stale_count = 0usize;
    for item in &items {
        *counts_by_domain.entry(item.domain_id.clone()).or_insert(0) += 1;
        match item.status {
            PendingProposalStatus::Pending => pending_count += 1,
            PendingProposalStatus::Stale => stale_count += 1,
            PendingProposalStatus::Approved | PendingProposalStatus::Denied => {}
        }
    }

    PendingProposalsSnapshot {
        policy_epoch,
        posture_hash,
        pending_count,
        stale_count,
        counts_by_domain,
        items,
    }
}
