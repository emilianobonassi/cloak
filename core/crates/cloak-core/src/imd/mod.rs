//! Shared deep module for Cloak Work → IMD (PR 1–2A: macOS-first shared Rust core).
//! PR 2B (`feat/imd-pr2b-mcp-cache`) layers persistent offline cache, deliverable
//! quarantine, and `cloak_imd_*` MCP tools cleanly on top of this module.

pub mod client;
pub mod eip712;
pub mod journal;
pub mod mcp;
pub mod models;
pub mod paid_flow;
pub mod wallet;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::imd::client::{
    ImdClientError, ImdHttpTransport, ImdNetworkPolicy, ReqwestImdTransport, cancel_imd_request,
    fetch_imd_route, register_imd_request,
};
use crate::imd::eip712::IMD_CANONICAL_PAY_TO;
use crate::imd::journal::{ImdOperationJournal, OrderPaymentTrack};
use crate::imd::models::{
    IMD_EXPLORER_BASE_URL, ImdCapabilityMatrix, ImdPageView, ImdRoute, ImdWatchEntry,
    normalize_evm_address, parse_imd_lookup,
};
use crate::imd::paid_flow::ImdProposalStore;
use crate::imd::wallet::ImdWalletCustody;
use crate::security_profile::SecurityProfile;
use crate::storage::{
    SecretStore, quarantine_corrupt_file, remove_file_if_exists, with_file_lock,
    write_json_pretty_atomically,
};
use crate::taskmarket::{ArtifactLeakScan, scan_for_disclosure, sha256_hex_bytes};

pub use mcp::{
    ImdMcpContext, REMOTE_MCP_IMD_PROPOSE_TOOLS, REMOTE_MCP_IMD_READ_TOOLS, dispatch_imd_mcp_tool,
    imd_mcp_tool_definitions,
};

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
            tor_ready: self
                .tor_socks_proxy
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedImdSnapshot {
    pub route: ImdRoute,
    pub page: ImdPageView,
    pub previous_summary: Option<String>,
    pub received_at: String,
    pub as_of: String,
    pub version_commit: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedImdCache {
    pages: BTreeMap<String, CachedImdSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdWorkspaceState {
    pub watched_count: usize,
    pub capabilities: ImdCapabilityMatrix,
    pub watchlist: Vec<ImdWatchEntry>,
    pub cached_routes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdInspectReply {
    pub route: ImdRoute,
    pub page: ImdPageView,
    pub summary: String,
    pub previous_summary: Option<String>,
    pub received_at: String,
    pub as_of: String,
    pub from_cache: bool,
    pub version_protocol: u64,
    pub version_commit: Option<String>,
    pub capabilities: ImdCapabilityMatrix,
    pub safe_chat_draft_fresh: String,
    pub safe_chat_draft_stale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdActionGraphNode {
    pub action: String,
    pub status: String,
    pub reason: String,
    pub next_step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_tool: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImdActionGraph {
    pub network_ready: bool,
    pub local_wallet_configured: bool,
    pub wallet_corrupted: bool,
    pub spend_policy_configured: bool,
    pub journal_corrupted: bool,
    pub watched_wallets_count: usize,
    pub watched_seats_count: usize,
    pub pending_proposal_count: usize,
    pub uncertain_order_count: usize,
    pub canonical_pay_to: String,
    pub ownership_boundary: String,
    pub actions: Vec<ImdActionGraphNode>,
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

fn read_json_recover<T: DeserializeOwned + Default>(path: &Path, backup_stem: Option<&str>) -> T {
    let Ok(bytes) = std::fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        if let Some(stem) = backup_stem {
            let _ = quarantine_corrupt_file(path, &bytes, stem);
        }
        let _ = remove_file_if_exists(path);
        T::default()
    })
}

pub struct ImdController;

impl ImdController {
    fn watchlist_path(data_dir: &Path) -> PathBuf {
        data_dir.join("imd").join("watchlist.json")
    }
    fn cache_path(data_dir: &Path) -> PathBuf {
        data_dir.join("imd").join("cache.json")
    }

    fn upsert_cache_entry(data_dir: &Path, mut snap: CachedImdSnapshot) -> Option<String> {
        let path = Self::cache_path(data_dir);
        let key = snap.route.cache_key();
        with_file_lock::<Option<String>, std::io::Error>(&path, || {
            let mut cache: PersistedImdCache = read_json_recover(&path, None);
            let prev = cache
                .pages
                .get(&key)
                .map(|c| c.page.summary.clone())
                .filter(|p| p != &snap.page.summary);
            snap.previous_summary = prev.clone();
            cache.pages.insert(key, snap);
            while cache.pages.len() > 64 {
                cache.pages.pop_first();
            }
            write_json_pretty_atomically(&path, &cache)?;
            Ok(prev)
        })
        .unwrap_or(None)
    }

    pub fn load_watchlist(data_dir: &Path) -> Vec<ImdWatchEntry> {
        read_json_recover(&Self::watchlist_path(data_dir), Some("watchlist"))
    }

    fn update_watchlist(
        data_dir: &Path,
        mutate: impl FnOnce(&mut Vec<ImdWatchEntry>),
    ) -> Result<Vec<ImdWatchEntry>, String> {
        let path = Self::watchlist_path(data_dir);
        with_file_lock::<Vec<ImdWatchEntry>, std::io::Error>(&path, || {
            let mut list: Vec<ImdWatchEntry> = read_json_recover(&path, Some("watchlist"));
            mutate(&mut list);
            write_json_pretty_atomically(&path, &list)?;
            Ok(list)
        })
        .map_err(|e| format!("failed to persist IMD watchlist: {e}"))
    }

    pub fn load_state(data_dir: &Path, policy: &ImdPolicyInput) -> ImdWorkspaceState {
        let watchlist = Self::load_watchlist(data_dir);
        let cache: PersistedImdCache = read_json_recover(&Self::cache_path(data_dir), None);
        let net = policy.to_network_policy();
        ImdWorkspaceState {
            watched_count: watchlist.len(),
            capabilities: net.capabilities(None, &[]),
            watchlist,
            cached_routes: cache.pages.keys().cloned().collect(),
        }
    }

    /// Adds one or more external `0x` wallets and/or numeric `#seat` IDs (separated by
    /// commas, semicolons, spaces, or newlines) to the public watchlist without private keys.
    pub fn add_watch_target(
        data_dir: &Path,
        raw_input: &str,
        label: Option<&str>,
    ) -> Result<Vec<ImdWatchEntry>, String> {
        let tokens: Vec<&str> = raw_input
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if tokens.is_empty() || tokens.len() > 50 {
            return Err(
                "Enter 1 to 50 valid 0x Ethereum addresses or numeric IMD seat IDs.".into(),
            );
        }
        let mut parsed: Vec<(String, String)> = Vec::with_capacity(tokens.len());
        for tok in tokens {
            let entry = if let Some(addr) = normalize_evm_address(tok) {
                ("wallet".to_string(), addr)
            } else if let Some(ImdRoute::Worker(seat)) = parse_imd_lookup(tok) {
                ("seat".to_string(), seat.to_string())
            } else {
                return Err(
                    "Enter valid 0x Ethereum addresses or numeric IMD seat IDs (e.g. 0x…, #17)."
                        .into(),
                );
            };
            if !parsed.contains(&entry) {
                parsed.push(entry);
            }
        }
        let clean_label = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(64).collect::<String>());
        let now_rfc = Utc::now().to_rfc3339();
        Self::update_watchlist(data_dir, |list| {
            for (kind, value) in parsed.into_iter().rev() {
                if let Some(existing) = list
                    .iter_mut()
                    .find(|e| e.kind == kind && e.value.eq_ignore_ascii_case(&value))
                {
                    if clean_label.is_some() {
                        existing.label = clean_label.clone();
                    }
                } else {
                    list.insert(
                        0,
                        ImdWatchEntry {
                            kind,
                            value,
                            label: clean_label.clone(),
                            added_at: now_rfc.clone(),
                        },
                    );
                }
            }
            list.truncate(100);
        })
    }

    /// Computes a deterministic, Remote-MCP-safe action graph across network posture,
    /// local requester custody, spend caps, pending proposals, uncertain orders, and
    /// external watched wallets/seat NFTs (contains zero keys, addresses, or tx hashes).
    pub fn build_action_graph(data_dir: &Path, policy: &ImdPolicyInput) -> ImdActionGraph {
        let net = policy.to_network_policy();
        let net_block = net.check_allowed().err().map(|e| e.to_string());
        let network_ready = net_block.is_none();
        let watchlist = Self::load_watchlist(data_dir);
        let watched_wallets_count = watchlist.iter().filter(|w| w.kind == "wallet").count();
        let watched_seats_count = watchlist.iter().filter(|w| w.kind == "seat").count();
        let store = SecretStore::new(data_dir);
        let (local_wallet_configured, wallet_corrupted) =
            match ImdWalletCustody::wallet_status(data_dir, &store) {
                Ok(ws) => (ws.configured, false),
                Err(_) => (false, true),
            };
        let (spend_policy_configured, uncertain_order_count, journal_corrupted) =
            match ImdOperationJournal::load_state(data_dir) {
                Ok(st) => {
                    let policy_ok =
                        !st.policy.allowed_recipients.is_empty() && !st.policy.rules.is_empty();
                    let uncertain = st
                        .entries
                        .iter()
                        .filter(|e| {
                            matches!(
                                e.payment_track,
                                OrderPaymentTrack::SignedPending
                                    | OrderPaymentTrack::Uncertain { .. }
                            )
                        })
                        .count();
                    (policy_ok, uncertain, false)
                }
                Err(_) => (false, 0, true),
            };
        let pending_proposal_count = ImdProposalStore::pending_count(data_dir).unwrap_or(0);

        let watch_node = if watched_wallets_count == 0 && watched_seats_count == 0 {
            ImdActionGraphNode {
                action: "watch_portfolio".into(),
                status: "needsSetup".into(),
                reason: "No external wallets or Seat NFT IDs are watched yet.".into(),
                next_step: concat!(
                    "Add a public 0x wallet, one or more #seat IDs, or both ",
                    "in Work → IMD (zero keys needed)."
                )
                .into(),
                mcp_tool: Some("cloak_imd_get_worker".into()),
            }
        } else {
            let w_noun = if watched_wallets_count == 1 {
                "wallet"
            } else {
                "wallets"
            };
            let s_noun = if watched_seats_count == 1 {
                "Seat NFT"
            } else {
                "Seat NFTs"
            };
            ImdActionGraphNode {
                action: "watch_portfolio".into(),
                status: if network_ready { "ready" } else { "cachedOnly" }.into(),
                reason: format!(
                    "Watching {watched_wallets_count} {w_noun} and {watched_seats_count} {s_noun} with zero keys."
                ),
                next_step: if network_ready {
                    "Inspect watched wallets or individual Seat NFTs for live standing and work."
                        .into()
                } else {
                    net_block
                        .clone()
                        .unwrap_or_else(|| "Cached snapshots available offline.".into())
                },
                mcp_tool: Some("cloak_imd_get_worker".into()),
            }
        };

        let swarm_node = ImdActionGraphNode {
            action: "inspect_public_swarm".into(),
            status: if network_ready { "ready" } else { "cachedOnly" }.into(),
            reason: net_block.clone().unwrap_or_else(|| {
                "Public IMD swarm, seats, jobs, and goals are reachable.".into()
            }),
            next_step: if network_ready {
                "Inspect swarm workers or activity via cloak_imd_list_workers / cloak_imd_list_activity."
                    .into()
            } else {
                "Cached snapshots remain readable; enable All modes (+ Tor if required) for live updates."
                    .into()
            },
            mcp_tool: Some("cloak_imd_list_workers".into()),
        };

        let propose_node = ImdActionGraphNode {
            action: "draft_and_propose_request".into(),
            status: "ready".into(),
            reason: "Local leak checking and request proposals work offline without a wallet or Seat NFT."
                .into(),
            next_step: concat!(
                "Use cloak_imd_draft_request to check a brief or cloak_imd_propose_request ",
                "to stage a request for human Touch ID review."
            )
            .into(),
            mcp_tool: Some("cloak_imd_propose_request".into()),
        };

        let pay_node = if wallet_corrupted || journal_corrupted {
            ImdActionGraphNode {
                action: "human_paid_checkout".into(),
                status: "blocked".into(),
                reason: "Local IMD wallet or payment journal could not be read safely.".into(),
                next_step: "Unlock Keychain or restore your backup in Wallet Recovery (.cloakvault) before paying."
                    .into(),
                mcp_tool: None,
            }
        } else if !local_wallet_configured {
            ImdActionGraphNode {
                action: "human_paid_checkout".into(),
                status: "needsSetup".into(),
                reason: "No dedicated local IMD requester wallet exists yet (no Seat NFT required to hire)."
                    .into(),
                next_step: concat!(
                    "Human step: create a dedicated IMD Ethereum wallet in Work → IMD → Wallet & Settings, ",
                    "fund with Mainnet IMD + ETH gas, and set spend caps."
                )
                .into(),
                mcp_tool: None,
            }
        } else if uncertain_order_count > 0 {
            let o_noun = if uncertain_order_count == 1 {
                "payment"
            } else {
                "payments"
            };
            ImdActionGraphNode {
                action: "human_paid_checkout".into(),
                status: "blocked".into(),
                reason: format!(
                    "{uncertain_order_count} pending or uncertain IMD {o_noun} need reconciliation before retrying."
                ),
                next_step: "Reconcile the pending operation in Activity → Mine or via local cloak_imd_reconcile_order."
                    .into(),
                mcp_tool: Some("cloak_imd_reconcile_order".into()),
            }
        } else if !spend_policy_configured {
            ImdActionGraphNode {
                action: "human_paid_checkout".into(),
                status: "needsSetup".into(),
                reason: "Local IMD wallet exists, but spend caps and trusted treasury recipient are not set yet."
                    .into(),
                next_step: concat!(
                    "Human step: save spend caps and allow IMD's verified Mainnet treasury ",
                    "in Work → IMD → Wallet & Settings (or inline in Request)."
                )
                .into(),
                mcp_tool: None,
            }
        } else if !network_ready {
            ImdActionGraphNode {
                action: "human_paid_checkout".into(),
                status: "blocked".into(),
                reason: net_block
                    .clone()
                    .unwrap_or_else(|| "Outbound IMD network access is paused.".into()),
                next_step: "Enable All modes with Offline Session off (and start Tor if required) to quote and pay."
                    .into(),
                mcp_tool: None,
            }
        } else {
            ImdActionGraphNode {
                action: "human_paid_checkout".into(),
                status: "ready".into(),
                reason: concat!(
                    "Dedicated requester wallet and spend caps are configured for human Touch ID checkout ",
                    "(verify Mainnet IMD, ETH gas, and Permit2 allowance before paying)."
                )
                .into(),
                next_step: concat!(
                    "Stage a proposal via cloak_imd_propose_request, or let the human quote ",
                    "and approve with Touch ID in Work → IMD → Request."
                )
                .into(),
                mcp_tool: Some("cloak_imd_propose_request".into()),
            }
        };

        let owner_node = ImdActionGraphNode {
            action: "owner_seat_controls".into(),
            status: "externalOnly".into(),
            reason: concat!(
                "Seat NFTs stay in your external wallet; Cloak never imports NFT private keys, ",
                "and owner pause/unlink waits on IMD third-party app-links."
            )
            .into(),
            next_step: "Watch your external wallet or Seat #IDs in Cloak and manage owner actions on explorer.imd.fun."
                .into(),
            mcp_tool: None,
        };

        ImdActionGraph {
            network_ready,
            local_wallet_configured,
            wallet_corrupted,
            spend_policy_configured,
            journal_corrupted,
            watched_wallets_count,
            watched_seats_count,
            pending_proposal_count,
            uncertain_order_count,
            canonical_pay_to: IMD_CANONICAL_PAY_TO.into(),
            ownership_boundary: concat!(
                "Hiring the IMD swarm never requires owning a Seat NFT. Keep Seat NFTs on your ",
                "external wallet and add that 0x address or specific #seat IDs to Cloak's public watchlist."
            )
            .into(),
            actions: vec![watch_node, swarm_node, propose_node, pay_node, owner_node],
        }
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
        data_dir: &Path,
        route: &ImdRoute,
        policy: &ImdPolicyInput,
        transport: &dyn ImdHttpTransport,
        live_policy: F,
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
        let previous_summary = Self::upsert_cache_entry(
            data_dir,
            CachedImdSnapshot {
                route: route.clone(),
                page: fetched.page.clone(),
                previous_summary: None,
                received_at: fetched.received_at.clone(),
                as_of: fetched.as_of.clone(),
                version_commit: fetched.version_commit.clone(),
            },
        );
        let safe_fresh =
            fetched
                .page
                .safe_chat_draft(route, &fetched.as_of, false, previous_summary.as_deref());
        let safe_stale =
            fetched
                .page
                .safe_chat_draft(route, &fetched.as_of, true, previous_summary.as_deref());
        Ok(ImdInspectReply {
            route: route.clone(),
            page: fetched.page,
            summary,
            previous_summary,
            received_at: fetched.received_at,
            as_of: fetched.as_of,
            from_cache: false,
            version_protocol: fetched.protocol_version,
            version_commit: fetched.version_commit,
            capabilities: fetched.capabilities,
            safe_chat_draft_fresh: safe_fresh,
            safe_chat_draft_stale: safe_stale,
        })
    }

    pub async fn inspect_or_cached(
        data_dir: &Path,
        route: &ImdRoute,
        policy: &ImdPolicyInput,
        request_id: Option<&str>,
    ) -> Result<ImdInspectReply, ImdClientError> {
        let live_net = policy.to_network_policy();
        Self::inspect_or_cached_live(
            data_dir,
            route,
            policy,
            move || live_net.clone(),
            request_id,
        )
        .await
    }

    pub async fn inspect_or_cached_live<F>(
        data_dir: &Path,
        route: &ImdRoute,
        policy: &ImdPolicyInput,
        live_policy: F,
        request_id: Option<&str>,
    ) -> Result<ImdInspectReply, ImdClientError>
    where
        F: Fn() -> ImdNetworkPolicy + Send + Sync,
    {
        let net = policy.to_network_policy();
        if let Err(err) = net.check_allowed() {
            let mut cache: PersistedImdCache = read_json_recover(&Self::cache_path(data_dir), None);
            if let Some(c) = cache.pages.remove(&route.cache_key())
                && c.route == *route
                && !c.page.summary.trim().is_empty()
            {
                let safe_stale =
                    c.page
                        .safe_chat_draft(&c.route, &c.as_of, true, c.previous_summary.as_deref());
                let summary = c.page.summary.clone();
                return Ok(ImdInspectReply {
                    route: c.route,
                    page: c.page,
                    summary,
                    previous_summary: c.previous_summary,
                    received_at: c.received_at,
                    as_of: c.as_of,
                    from_cache: true,
                    version_protocol: 1,
                    version_commit: c.version_commit,
                    capabilities: net.capabilities(Some(1), &[]),
                    safe_chat_draft_fresh: safe_stale.clone(),
                    safe_chat_draft_stale: safe_stale,
                });
            }
            return Err(err);
        }
        let transport = ReqwestImdTransport::new(net.via_tor, policy.tor_socks_proxy.clone())?;
        Self::inspect_with_transport(data_dir, route, policy, &transport, live_policy, request_id)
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
            _ => {
                return Err(
                    "Choose a supported output kind: report, website, or research_goal.".into(),
                );
            }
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
        let mut disclosure_scan =
            scan_for_disclosure(combined.as_bytes(), private_terms, private_corpus);
        if !disclosure_scan.corpus_overlap_hits.is_empty() {
            disclosure_scan.passed = false;
        }
        let token_input = format!(
            "v1|{kind}|{clean_brief}|{}",
            clean_url.as_deref().unwrap_or("")
        );
        let scope_note = if private_corpus.is_empty() {
            "Checked locally against secrets, PII, and private terms (no local notes/library corpus matched)."
                .to_string()
        } else {
            let n = private_corpus.len();
            let unit = if n == 1 { "document" } else { "documents" };
            format!(
                "Checked locally against secrets, PII, private terms, and {n} local private {unit}."
            )
        };
        Ok(ImdDraftCheckReply {
            output_kind: kind,
            draft_check_token: sha256_hex_bytes(token_input.as_bytes()),
            disclosure_scan,
            browser_handoff_url: format!("{IMD_EXPLORER_BASE_URL}/requests/new"),
            public_source_url: clean_url,
            boundary_notice: format!(
                "{scope_note} Nothing has been sent to api.imd.fun or signed."
            ),
        })
    }
}
