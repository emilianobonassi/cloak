//! Shared deep module for Cloak Work → IMD (PR 1–2A: macOS-first shared Rust core).
//! PR 2B (`feat/imd-pr2b-mcp-cache`) layers persistent offline cache, deliverable
//! quarantine, and `cloak_imd_*` MCP tools cleanly on top of this module.

pub mod client;
pub mod models;

use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::imd::client::{
    ImdClientError, ImdHttpTransport, ImdNetworkPolicy, ReqwestImdTransport, cancel_imd_request,
    fetch_imd_route, register_imd_request,
};
use crate::imd::models::{
    IMD_EXPLORER_BASE_URL, ImdCapabilityMatrix, ImdPageView, ImdRoute, ImdWatchEntry,
    normalize_evm_address, parse_imd_lookup,
};
use crate::security_profile::SecurityProfile;
use crate::storage::{read_json_opt, with_file_lock, write_owner_only_atomically};
use crate::taskmarket::{ArtifactLeakScan, scan_for_disclosure, sha256_hex_bytes};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdPolicyInput {
    pub security_profile: SecurityProfile,
    #[serde(default)]
    pub offline_session_enforced: bool,
    #[serde(default = "default_true")]
    pub via_tor: bool,
    #[serde(default)]
    pub tor_socks_proxy: Option<String>,
}

fn default_true() -> bool {
    true
}

impl ImdPolicyInput {
    pub fn to_network_policy(&self) -> ImdNetworkPolicy {
        ImdNetworkPolicy {
            profile: self.security_profile,
            offline: self.offline_session_enforced,
            via_tor: self.via_tor,
            tor_ready: self.tor_socks_proxy.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdWorkspaceState {
    pub watched_count: usize,
    pub capabilities: ImdCapabilityMatrix,
    pub watchlist: Vec<ImdWatchEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdInspectReply {
    pub route: ImdRoute,
    pub page: ImdPageView,
    pub summary: String,
    pub received_at: String,
    pub as_of: String,
    pub version_protocol: u64,
    pub version_commit: Option<String>,
    pub capabilities: ImdCapabilityMatrix,
    pub safe_chat_draft_fresh: String,
    pub safe_chat_draft_stale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdDraftCheckReply {
    pub output_kind: String,
    pub draft_check_token: String,
    pub disclosure_scan: ArtifactLeakScan,
    pub browser_handoff_url: String,
    pub public_source_url: Option<String>,
    pub boundary_notice: String,
}

pub struct ImdController;

impl ImdController {
    fn watchlist_path(data_dir: &Path) -> PathBuf {
        data_dir.join("imd").join("watchlist.json")
    }

    pub fn load_watchlist(data_dir: &Path) -> Vec<ImdWatchEntry> {
        read_json_opt(&Self::watchlist_path(data_dir)).unwrap_or_default()
    }

    fn update_watchlist(
        data_dir: &Path,
        mutate: impl FnOnce(&mut Vec<ImdWatchEntry>),
    ) -> Result<Vec<ImdWatchEntry>, String> {
        let path = Self::watchlist_path(data_dir);
        with_file_lock::<Vec<ImdWatchEntry>, std::io::Error>(&path, || {
            let mut list: Vec<ImdWatchEntry> = read_json_opt(&path).unwrap_or_default();
            mutate(&mut list);
            if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
                write_owner_only_atomically(&path, &bytes)?;
            }
            Ok(list)
        })
        .map_err(|e| format!("failed to persist IMD watchlist: {e}"))
    }

    pub fn load_state(data_dir: &Path, policy: &ImdPolicyInput) -> ImdWorkspaceState {
        let watchlist = Self::load_watchlist(data_dir);
        let net = policy.to_network_policy();
        ImdWorkspaceState {
            watched_count: watchlist.len(),
            capabilities: ImdCapabilityMatrix::evaluate(
                net.profile, net.offline, net.via_tor, net.tor_ready, None, &[],
            ),
            watchlist,
        }
    }

    pub fn add_watch_target(
        data_dir: &Path,
        raw_input: &str,
        label: Option<&str>,
    ) -> Result<Vec<ImdWatchEntry>, String> {
        let (kind, value) = if let Some(addr) = normalize_evm_address(raw_input) {
            ("wallet".to_string(), addr)
        } else if let Some(ImdRoute::Worker(seat)) = parse_imd_lookup(raw_input) {
            ("seat".to_string(), seat.to_string())
        } else {
            return Err("Enter a valid 0x Ethereum address or numeric IMD seat ID.".into());
        };
        let clean_label = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(64).collect::<String>());
        Self::update_watchlist(data_dir, |list| {
            if let Some(existing) = list.iter_mut().find(|e| e.kind == kind && e.value == value) {
                if clean_label.is_some() {
                    existing.label = clean_label;
                }
            } else {
                list.insert(
                    0,
                    ImdWatchEntry { kind, value, label: clean_label, added_at: Utc::now().to_rfc3339() },
                );
                list.truncate(100);
            }
        })
    }

    pub fn remove_watch_target(
        data_dir: &Path,
        kind: &str,
        value: &str,
    ) -> Result<Vec<ImdWatchEntry>, String> {
        Self::update_watchlist(data_dir, |list| {
            list.retain(|e| !(e.kind == kind && e.value.eq_ignore_ascii_case(value)));
        })
    }

    pub fn cancel(request_id: &str) {
        cancel_imd_request(request_id);
    }

    pub async fn inspect_with_transport<F>(
        route: &ImdRoute,
        policy: &ImdPolicyInput,
        transport: &dyn ImdHttpTransport,
        live_policy: F,
        previous_summary: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<ImdInspectReply, ImdClientError>
    where
        F: Fn() -> ImdNetworkPolicy + Send + Sync,
    {
        let net = policy.to_network_policy();
        let (rx, _guard) = register_imd_request(request_id)?;
        let fetched = tokio::select! {
            _ = rx => return Err(ImdClientError::Cancelled),
            res = fetch_imd_route(transport, route, &net, live_policy, Utc::now()) => res?,
        };
        let summary = fetched.page.summary.clone();
        let prev = previous_summary.filter(|p| *p != summary.as_str());
        let safe_fresh = fetched.page.safe_chat_draft(route, &fetched.as_of, false, prev);
        let safe_stale = fetched.page.safe_chat_draft(route, &fetched.as_of, true, prev);
        Ok(ImdInspectReply {
            route: route.clone(),
            page: fetched.page,
            summary,
            received_at: fetched.received_at,
            as_of: fetched.as_of,
            version_protocol: fetched.protocol_version,
            version_commit: fetched.version_commit,
            capabilities: fetched.capabilities,
            safe_chat_draft_fresh: safe_fresh,
            safe_chat_draft_stale: safe_stale,
        })
    }

    pub async fn inspect_live<F>(
        route: &ImdRoute,
        policy: &ImdPolicyInput,
        live_policy: F,
        previous_summary: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<ImdInspectReply, ImdClientError>
    where
        F: Fn() -> ImdNetworkPolicy + Send + Sync,
    {
        let net = policy.to_network_policy();
        net.check_allowed()?;
        let transport = ReqwestImdTransport::new(net.via_tor, policy.tor_socks_proxy.clone())?;
        Self::inspect_with_transport(route, policy, &transport, live_policy, previous_summary, request_id)
            .await
    }

    pub fn check_draft_disclosure(
        output_kind: &str,
        brief: &str,
        public_source_url: Option<&str>,
        private_terms: &[String],
        private_corpus: &[(String, String)],
    ) -> Result<ImdDraftCheckReply, String> {
        let kind = match output_kind.trim() {
            "report" | "website" | "research_goal" => output_kind.trim().to_string(),
            _ => return Err("Choose a supported output kind: report, website, or research_goal.".into()),
        };
        let clean_brief = brief.trim();
        if clean_brief.is_empty() || clean_brief.chars().count() > 8_000 {
            return Err("Brief must be between 1 and 8,000 characters.".into());
        }
        let clean_url = match public_source_url.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(u) => {
                let parsed = reqwest::Url::parse(u)
                    .map_err(|_| "Public source URL must be a valid https:// URL.".to_string())?;
                if parsed.scheme() != "https"
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                {
                    return Err("Public source URL must be https:// without credentials.".into());
                }
                Some(parsed.to_string())
            }
        };
        let combined = match &clean_url {
            Some(u) => format!("{clean_brief}\n{u}"),
            None => clean_brief.to_string(),
        };
        let mut disclosure_scan = scan_for_disclosure(combined.as_bytes(), private_terms, private_corpus);
        if !disclosure_scan.corpus_overlap_hits.is_empty() {
            disclosure_scan.passed = false;
        }
        let token_input = format!("v1|{kind}|{clean_brief}|{}", clean_url.as_deref().unwrap_or(""));
        let scope_note = if private_corpus.is_empty() {
            "Checked locally against secrets, PII, and private terms (no local notes/library corpus matched)."
                .to_string()
        } else {
            let n = private_corpus.len();
            let unit = if n == 1 { "document" } else { "documents" };
            format!("Checked locally against secrets, PII, private terms, and {n} local private {unit}.")
        };
        Ok(ImdDraftCheckReply {
            output_kind: kind,
            draft_check_token: sha256_hex_bytes(token_input.as_bytes()),
            disclosure_scan,
            browser_handoff_url: format!("{IMD_EXPLORER_BASE_URL}/requests/new"),
            public_source_url: clean_url,
            boundary_notice: format!("{scope_note} Nothing has been sent to api.imd.fun or signed."),
        })
    }
}
