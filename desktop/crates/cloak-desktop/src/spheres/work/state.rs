//! State machine for `WorkWorkbenchView` with monotonic `(generation, revision)` tokens,
//! explicit `is_visible` pause/resume lifecycle, typed `apply_sub_route`, unconditional
//! `LocalOnly`/`Offline`/lock teardown with in-flight HTTP abort, real `0.11.5` `cloak_core`
//! Taskmarket `browse_tasks` / `highlighted_tasks` / `get_task_link` dispatch, honest live Tor
//! detection (never hardcoding port 9050), Work -> Chat -> Work handoff, and zero `Normal`-mode
//! fabricated rows.

use super::darkbloom::{DarkbloomState, darkbloom_model_to_work_row, is_apple_silicon_host};
use super::gray::GrayWorkState;
use super::schema::{
    ActionBlocker, ActionGraphInput, ArkhaiSubTab, IsolatedTaskmarketDraft, LiveLoadState,
    LivePosture, WorkItemRow, WorkProposalDrawer, WorkTabId, arkhai_stage_label, build_work_rows,
    check_visa_tempo_collision, evaluate_action_graph, is_arkhai_deal_in_flight,
};
use crate::spheres::local::local_ui_entity;
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::agents::{DetectedCodingTool, LocalToolDetector};
use cloak_core::antseed_mcp::{AntseedOperationalHealthSnapshot, dispatch_antseed_mcp_tool};
use cloak_core::app_platform::{
    DomainMcpCallContext, EgressTransport, MalibuHostJournal, MalibuHostProposal,
    dispatch_domain_mcp_tool_sync, evaluate_egress_policy, read_bounded_json, reject_symlink_path,
};
use cloak_core::arkhai::registry::{clear_live_orderbook_cache, fetch_live_listings};
use cloak_core::arkhai::{
    AgentDealProposal, AlkahestDeal, AlkahestStage, ArkhaiGpu, ArkhaiJournal, ArkhaiNetwork,
    ArkhaiSnapshot, ComputeIntentRequest, ComputeRouteRecommendation, CreateDealRequest,
    DEFAULT_ARKHAI_REGISTRY_URL, HardwareProbeInput, LiveOrderbookSnapshot, QuoteExtractionResult,
    build_ephemeral_node_spec, build_shielded_funding_plan, evaluate_arkhai_network_posture,
    extract_and_scrub_quotes, format_usd_cents, route_compute_intent, verify_arkhai_contract,
};
use cloak_core::imd::journal::ImdJournalState;
use cloak_core::imd::models::{ImdCapabilityMatrix, ImdRoute, ImdWatchEntry};
use cloak_core::imd::paid_flow::ImdRequestProposal;
use cloak_core::imd::{CachedImdSnapshot, ImdController, ImdInspectReply, ImdPolicyInput};
use cloak_core::notebooks::{
    MarimoHubConfig, NotebookDocument, NotebookService, NotebookTemplateKind, build_template_cells,
    check_wasm_compatibility, load_hub_config, render_marimo_source,
};
use cloak_core::pearl::{
    PearlMcpDispatchContext, PearlPersistedState, PearlReceiptInput, PearlResidency,
    PearlSpendSummary, PearlUsageReceipt, ToolApprovalDecision, canonicalize_and_gate_tool_call,
    clear_pearl_receipts_preserving_spend, evaluate_pearl_readiness, has_stored_pearl_api_key,
    mutate_pearl_state, pearl_active_spend_summary, pearl_state_path, pearl_utc_day,
    record_pearl_receipt_durable, validate_custom_base_url,
};
use cloak_core::poidh::{
    PoidhCanonicalId, PoidhContractDescriptor, PoidhFeedFilter, PoidhFeedResult, PoidhLocalDraft,
    PoidhOpRecord, PoidhPinningStatus, PoidhRpcPolicy, PoidhWalletStatus, evaluate_poidh_egress,
    fetch_poidh_bounties_feed, poidh_pinning_status, poidh_v3_contract_registry,
    poidh_wallet_status, validate_proof_url,
};
use cloak_core::science::{
    ScienceController, ScienceIdentityStatus, ScienceNetworkGate, ScienceOpJournal,
    ScienceOperation, SciencePrivacyProfile, ScienceRuntimeConfig,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::taskmarket::{
    RichTaskDetail, RichTaskSummary, TaskmarketController, TaskmarketDispatchCtx,
    TaskmarketDispatchError, dispatch_taskmarket_action, task_link_target,
};
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_desktop_service::{DesktopService, ServiceSnapshot};
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{BreakUiMode, end_truncate, human_plural};
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AsyncToken {
    pub generation: u64,
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AntseedSubTab {
    #[default]
    Colony,
    Network,
    Use,
    Serve,
    Ants,
}

impl AntseedSubTab {
    pub const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::Colony, "Colony"),
        (Self::Network, "Network"),
        (Self::Use, "Use"),
        (Self::Serve, "Serve"),
        (Self::Ants, "ANTS"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AntseedOfferSort {
    #[default]
    Price,
    Latency,
    Name,
}

impl AntseedOfferSort {
    pub const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::Price, "Price"),
        (Self::Latency, "Latency"),
        (Self::Name, "Name"),
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntseedOfferSelection {
    pub offer_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub label: String,
    pub price_label: String,
    pub price_micro_usd: u64,
    pub latency_ms: u32,
    pub is_free: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AntseedProjectNav {
    pub active_sub_tab: AntseedSubTab,
    pub network_query: String,
    pub free_only: bool,
    pub sort: AntseedOfferSort,
    pub selected_offer: Option<AntseedOfferSelection>,
}

#[derive(Debug, Clone, Default)]
pub struct AntseedHealthReadout {
    pub health: AntseedOperationalHealthSnapshot,
    pub pending_proposals: usize,
    pub buyer_loopback_url: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AntseedMarketReadout {
    pub offers: Vec<AntseedOfferSelection>,
    pub has_cache: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskDetailIntent {
    Inspect,
    IsolatedChat,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingTaskDetailRetry {
    pub row: WorkItemRow,
    pub intent: TaskDetailIntent,
    pub error: String,
}

#[derive(Clone)]
enum TaskmarketFetchOp {
    RefreshAll {
        query: String,
    },
    Search {
        query: String,
    },
    Link {
        raw: String,
        api_base: &'static str,
    },
    Detail {
        task_id: String,
        link: String,
        expected_chain_id: Option<u64>,
    },
    HighlightedOnly,
}

#[derive(Default)]
struct TaskmarketFetchOutcome {
    rows: Option<Vec<WorkItemRow>>,
    resolved_detail: Option<WorkItemRow>,
    highlighted: Option<Vec<WorkItemRow>>,
    highlighted_partial_error: Option<String>,
    select_id: Option<String>,
    notice: Option<String>,
    error: Option<String>,
}

impl TaskmarketFetchOutcome {
    fn err(msg: String) -> Self {
        Self {
            error: Some(msg),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BioTemplatePreview {
    pub title: String,
    pub cell_count: usize,
    pub byte_len: usize,
    pub wasm_compatible: bool,
    pub wasm_note: String,
    pub source_excerpt: String,
}

#[derive(Debug, Clone)]
pub(crate) struct BioLocalReadout {
    pub notebooks: Vec<NotebookDocument>,
    pub hub_config: MarimoHubConfig,
    pub identities: Vec<ScienceIdentityStatus>,
    pub operations: Vec<ScienceOperation>,
    pub local_labs_count: usize,
    pub openlabs_drafts_count: usize,
    pub cached_research_count: usize,
    pub runtime_config: ScienceRuntimeConfig,
}

#[derive(Debug, Clone)]
pub(crate) struct PearlLocalReadout {
    pub persisted: PearlPersistedState,
    pub spend: PearlSpendSummary,
    pub has_api_key: bool,
    pub readiness_state: String,
    pub readiness_summary: String,
    pub readiness_next_step: String,
    pub blocker_count: usize,
    pub detected_tools: Vec<DetectedCodingTool>,
    pub state_file_exists: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PoidhLocalReadout {
    pub registry: Vec<PoidhContractDescriptor>,
    pub pinning: Option<PoidhPinningStatus>,
    pub wallet: Option<PoidhWalletStatus>,
    pub ops: Vec<PoidhOpRecord>,
    pub drafts: Vec<PoidhLocalDraft>,
}

#[derive(Debug, Clone)]
pub(crate) struct ImdLocalReadout {
    pub watchlist: Vec<ImdWatchEntry>,
    pub cached_pages: BTreeMap<String, CachedImdSnapshot>,
    pub journal: ImdJournalState,
    pub proposals: Vec<ImdRequestProposal>,
    pub wallet_seal_present: bool,
    pub quarantined_items: Vec<(String, u64)>,
    pub capabilities: ImdCapabilityMatrix,
}

#[derive(Debug, Clone)]
pub(crate) struct MalibuLocalReadout {
    pub api_base: String,
    pub default_model: String,
    pub egress_allowed: bool,
    pub egress_reason: Option<String>,
    pub plaintext_boundary: String,
    pub verification_boundary: String,
    pub app_attest_boundary: String,
    pub credits_notice: String,
    pub cli_present: bool,
    pub launch_agent_present: bool,
    pub config_present: bool,
    pub install_manifest_present: bool,
    pub last_cli_version: Option<String>,
    pub last_pool_status: Option<String>,
    pub last_observed_at: Option<String>,
    pub proposals: Vec<MalibuHostProposal>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ImdCacheFile {
    #[serde(default)]
    pages: BTreeMap<String, CachedImdSnapshot>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ImdProposalsFile {
    #[serde(default)]
    proposals: Vec<ImdRequestProposal>,
}

pub(crate) struct ArkhaiDealStageParams {
    pub reference: String,
    pub gpu: ArkhaiGpu,
    pub gpu_count: u32,
    pub hours: u32,
    pub hourly_vm_cents: u64,
    pub fees_cents: u64,
}

struct PrivateCloudFetchMeta<'a> {
    snap: &'a ServiceSnapshot,
    loading_msg: String,
    extra_abort: Option<Box<dyn FnOnce() + Send>>,
}

pub struct WorkWorkbenchView {
    pub(crate) workspace: WeakEntity<WorkspaceWindow>,
    pub(crate) workspace_entity_id: EntityId,
    pub(crate) window_id: String,
    pub(crate) service: DesktopService,
    pub(crate) session: Entity<AppSession>,
    pub(crate) host_readonly: Entity<HostReadOnlyStore>,
    pub(crate) active_tab: WorkTabId,
    pub(crate) is_visible: bool,
    pub(crate) filter_query: String,
    pub(crate) submitted_query: String,
    pub(crate) active_facet: String,
    pub(crate) break_ui_mode: BreakUiMode,
    pub(crate) rows_by_tab: BTreeMap<WorkTabId, Vec<WorkItemRow>>,
    pub(crate) live_taskmarket_rows: Vec<WorkItemRow>,
    pub(crate) highlighted_taskmarket_rows: Vec<WorkItemRow>,
    pub(crate) resolved_taskmarket_details: BTreeMap<(String, Option<u64>), WorkItemRow>,
    pub(crate) pending_detail_retry: Option<PendingTaskDetailRetry>,
    pub(crate) highlighted_partial_error: Option<String>,
    pub(crate) selected_item_id: Option<String>,
    pub(crate) last_taskmarket_selected_id: Option<String>,
    pub(crate) proposal_drawer: Option<WorkProposalDrawer>,
    pub(crate) last_isolated_draft: Option<IsolatedTaskmarketDraft>,
    pub(crate) visa_active_tempo_tasks: BTreeSet<String>,
    pub(crate) darkbloom: DarkbloomState,
    pub(crate) antseed_nav_by_project: BTreeMap<String, AntseedProjectNav>,
    pub(crate) arkhai_sub_tab: ArkhaiSubTab,
    pub(crate) arkhai_snapshot: LiveLoadState<ArkhaiSnapshot>,
    pub(crate) arkhai_orderbook: LiveLoadState<LiveOrderbookSnapshot>,
    pub(crate) arkhai_route: Option<ComputeRouteRecommendation>,
    pub(crate) arkhai_router_vram_gb: u32,
    pub(crate) arkhai_router_hours: u32,
    pub(crate) arkhai_router_private_weights: bool,
    pub(crate) arkhai_router_dedicated_vm: bool,
    pub(crate) arkhai_extraction: Option<QuoteExtractionResult>,
    pub(crate) arkhai_sell_gpu: ArkhaiGpu,
    pub(crate) arkhai_sell_hours: u32,
    pub(crate) arkhai_sell_bounty_cents: u64,
    pub(crate) arkhai_confirming_clear_deals: bool,
    pub(crate) bio_state: LiveLoadState<BioLocalReadout>,
    pub(crate) bio_template_preview: Option<BioTemplatePreview>,
    pub(crate) pearl_state: LiveLoadState<PearlLocalReadout>,
    pub(crate) poidh_state: LiveLoadState<PoidhLocalReadout>,
    pub(crate) poidh_feed: LiveLoadState<PoidhFeedResult>,
    pub(crate) poidh_via_tor: bool,
    pub(crate) poidh_preflight_note: Option<(bool, String)>,
    pub(crate) imd_state: LiveLoadState<ImdLocalReadout>,
    pub(crate) imd_live_inspect: LiveLoadState<ImdInspectReply>,
    pub(crate) imd_via_tor: bool,
    pub(crate) imd_draft_note: Option<(bool, String)>,
    pub(crate) malibu_state: LiveLoadState<MalibuLocalReadout>,
    pub(crate) gray: GrayWorkState,
    pub(crate) taskmarket_via_tor: bool,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) refresh_busy: bool,
    pub(crate) fetch_token: AsyncToken,
    pub(crate) in_flight_abort: Option<Box<dyn FnOnce() + Send>>,
    pub(crate) last_policy_epoch: u64,
    pub(crate) last_service_generation: u64,
    pub(crate) last_profile: SecurityProfile,
    pub(crate) last_offline: bool,
    pub(crate) last_tor_available: bool,
    pub(crate) last_locked: bool,
    pub(crate) pending_sync_search: Option<String>,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) mounted_window_id: Option<WindowId>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl Drop for WorkWorkbenchView {
    fn drop(&mut self) {
        self.darkbloom.cancel_in_flight();
        self.gray.cancel_in_flight();
        if let Some(abort) = self.in_flight_abort.take() {
            abort();
        }
    }
}

fn parse_tasks_val(val: &serde_json::Value, source: &str) -> Vec<WorkItemRow> {
    let tasks: Vec<RichTaskSummary> = val
        .get("tasks")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    tasks
        .iter()
        .map(|s| WorkItemRow::from_taskmarket_summary(s, "", source))
        .collect()
}

async fn dispatch_tm(
    ctrl: &mut TaskmarketController,
    data_dir: &Path,
    action: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let ctx = TaskmarketDispatchCtx::default();
    dispatch_taskmarket_action(ctrl, data_dir, action, params, &ctx)
        .await
        .map_err(|e| match e {
            TaskmarketDispatchError::InvalidParams(msg) => msg,
            TaskmarketDispatchError::Core(err) => err.to_string(),
        })?
        .ok_or_else(|| format!("Taskmarket action '{action}' returned no result."))
}

async fn fetch_tm_link(
    ctrl: &mut TaskmarketController,
    data_dir: &Path,
    raw: String,
    api: &'static str,
) -> Result<WorkItemRow, String> {
    let val = dispatch_tm(
        ctrl,
        data_dir,
        "get_task_link",
        serde_json::json!({ "link": raw }),
    )
    .await?;
    let detail: RichTaskDetail =
        serde_json::from_value(val).map_err(|e| format!("Invalid task response: {e}"))?;
    Ok(WorkItemRow::from_taskmarket_detail(&detail, api))
}

async fn fetch_tm_task(
    ctrl: &mut TaskmarketController,
    data_dir: &Path,
    task_id: &str,
    expected_chain_id: Option<u64>,
) -> Result<WorkItemRow, String> {
    if let Some(cid) = expected_chain_id {
        ctrl.config.chain_id = cid;
    }
    let val = dispatch_tm(
        ctrl,
        data_dir,
        "get_task",
        serde_json::json!({ "taskId": task_id }),
    )
    .await?;
    let detail: RichTaskDetail =
        serde_json::from_value(val).map_err(|e| format!("Invalid task response: {e}"))?;
    Ok(WorkItemRow::from_taskmarket_detail(
        &detail,
        "Taskmarket Detail",
    ))
}

async fn fetch_tm_browse(
    ctrl: &mut TaskmarketController,
    data_dir: &Path,
    query: &str,
) -> Result<Vec<WorkItemRow>, String> {
    let mut filter = serde_json::Map::new();
    if !query.trim().is_empty() {
        filter.insert("q".into(), serde_json::json!(query.trim()));
    }
    filter.insert("limit".into(), serde_json::json!(50));
    let val = dispatch_tm(
        ctrl,
        data_dir,
        "browse_tasks",
        serde_json::json!({ "filter": filter, "bypassCache": true }),
    )
    .await?;
    Ok(parse_tasks_val(&val, "Taskmarket Search"))
}

async fn fetch_tm_highlighted(
    ctrl: &mut TaskmarketController,
    data_dir: &Path,
) -> Result<(Vec<WorkItemRow>, Option<String>), String> {
    let val = dispatch_tm(ctrl, data_dir, "highlighted_tasks", serde_json::json!({})).await?;
    let partial = val.get("error").and_then(|e| e.as_str()).map(str::to_owned);
    Ok((parse_tasks_val(&val, "Highlighted Taskmarket"), partial))
}

async fn execute_taskmarket_op(
    op: TaskmarketFetchOp,
    data_dir: PathBuf,
    profile: SecurityProfile,
    tor_port: Option<u16>,
    tor_unix: Option<String>,
    require_tor: bool,
) -> TaskmarketFetchOutcome {
    let mut ctrl = match TaskmarketController::open(data_dir.clone()) {
        Ok(c) => c,
        Err(err) => return TaskmarketFetchOutcome::err(format!("Taskmarket unavailable: {err}")),
    };
    ctrl.config.security_profile = profile;
    ctrl.config.require_tor = require_tor;
    ctrl.config.tor_socks_port = tor_port;
    ctrl.config.tor_socks_unix_path = tor_unix;

    match op {
        TaskmarketFetchOp::Link { raw, api_base } => {
            match fetch_tm_link(&mut ctrl, &data_dir, raw, api_base).await {
                Ok(row) => {
                    let (rid, flagged) = (row.id.clone(), row.flagged_untrusted);
                    let (notice, error) = if flagged {
                        (
                            None,
                            Some(format!(
                                "Loaded {rid}, but safety checks flagged prompt-injection or secret patterns. Chat handoff blocked."
                            )),
                        )
                    } else {
                        (
                            Some(format!(
                                "Loaded task {rid} via {api_base} (safety scan clean)."
                            )),
                            None,
                        )
                    };
                    TaskmarketFetchOutcome {
                        rows: Some(vec![row.clone()]),
                        resolved_detail: Some(row),
                        select_id: Some(rid),
                        notice,
                        error,
                        ..TaskmarketFetchOutcome::default()
                    }
                }
                Err(err) => {
                    TaskmarketFetchOutcome::err(format!("Could not load Taskmarket link: {err}"))
                }
            }
        }
        TaskmarketFetchOp::Detail {
            task_id,
            link,
            expected_chain_id,
        } => {
            let res = if let Some((api_base, _)) = task_link_target(&link) {
                fetch_tm_link(&mut ctrl, &data_dir, link, api_base).await
            } else {
                fetch_tm_task(&mut ctrl, &data_dir, &task_id, expected_chain_id).await
            };
            match res {
                Ok(row) => {
                    if row.id != task_id {
                        return TaskmarketFetchOutcome::err(format!(
                            "Task detail mismatch: expected {task_id}, received {}.",
                            row.id
                        ));
                    }
                    if let Some(exp) = expected_chain_id
                        && row.chain_id != Some(exp)
                    {
                        return TaskmarketFetchOutcome::err(format!(
                            "Task network mismatch for {task_id}: expected chain {exp}, received {:?}.",
                            row.chain_id
                        ));
                    }
                    let (rid, flagged) = (row.id.clone(), row.flagged_untrusted);
                    let (notice, error) = if flagged {
                        (
                            None,
                            Some(format!(
                                "Loaded {rid}, but safety checks flagged prompt-injection or secret patterns. Chat handoff blocked."
                            )),
                        )
                    } else {
                        (
                            Some(format!(
                                "Resolved full Taskmarket brief for {rid} (safety scan clean)."
                            )),
                            None,
                        )
                    };
                    TaskmarketFetchOutcome {
                        resolved_detail: Some(row),
                        select_id: Some(rid),
                        notice,
                        error,
                        ..TaskmarketFetchOutcome::default()
                    }
                }
                Err(err) => TaskmarketFetchOutcome::err(format!(
                    "Could not load full task brief for {task_id}: {err}"
                )),
            }
        }
        TaskmarketFetchOp::Search { query } => {
            match fetch_tm_browse(&mut ctrl, &data_dir, &query).await {
                Ok(rows) => {
                    let notice = if rows.is_empty() {
                        if query.is_empty() {
                            "No live Taskmarket listings available right now.".into()
                        } else {
                            format!("No tasks matched \"{query}\".")
                        }
                    } else {
                        format!(
                            "Loaded {} from Taskmarket.",
                            human_plural(rows.len(), "task", "tasks")
                        )
                    };
                    TaskmarketFetchOutcome {
                        rows: Some(rows),
                        notice: Some(notice),
                        ..TaskmarketFetchOutcome::default()
                    }
                }
                Err(err) => {
                    TaskmarketFetchOutcome::err(format!("Could not search Taskmarket: {err}"))
                }
            }
        }
        TaskmarketFetchOp::HighlightedOnly => {
            match fetch_tm_highlighted(&mut ctrl, &data_dir).await {
                Ok((hl, partial)) => {
                    let n = hl.len();
                    TaskmarketFetchOutcome {
                        highlighted: Some(hl),
                        highlighted_partial_error: partial,
                        notice: Some(format!("Loaded {n} highlighted Taskmarket listing(s).")),
                        ..TaskmarketFetchOutcome::default()
                    }
                }
                Err(err) => TaskmarketFetchOutcome {
                    highlighted_partial_error: Some(err.clone()),
                    error: Some(format!("Could not load highlighted tasks: {err}")),
                    ..TaskmarketFetchOutcome::default()
                },
            }
        }
        TaskmarketFetchOp::RefreshAll { query } => {
            let main_res = if let Some((api_base, _)) = task_link_target(&query) {
                fetch_tm_link(&mut ctrl, &data_dir, query.clone(), api_base)
                    .await
                    .map(|r| {
                        let warn = r.flagged_untrusted.then(|| {
                            format!(
                                "Loaded {}, but safety checks flagged prompt-injection or secret patterns. Chat handoff blocked.",
                                r.id
                            )
                        });
                        (vec![r.clone()], Some(r.clone()), Some(r.id), warn)
                    })
            } else {
                fetch_tm_browse(&mut ctrl, &data_dir, &query)
                    .await
                    .map(|rows| (rows, None, None, None))
            };
            let hl_res = fetch_tm_highlighted(&mut ctrl, &data_dir).await;
            let (rows, resolved_detail, select_id, mut err_parts) = match main_res {
                Ok((r, det, sel, warn)) => (Some(r), det, sel, warn.into_iter().collect()),
                Err(e) => (None, None, None, vec![format!("Browse failed: {e}")]),
            };
            let (highlighted, partial_err) = match hl_res {
                Ok((hl, part)) => (Some(hl), part),
                Err(e) => {
                    err_parts.push(format!("Highlighted failed: {e}"));
                    (None, Some(e))
                }
            };
            let notice = rows.as_ref().map(|r| {
                if r.is_empty() {
                    "Taskmarket synced: no open listings matched.".into()
                } else {
                    format!(
                        "Taskmarket synced: {} loaded.",
                        human_plural(r.len(), "task", "tasks")
                    )
                }
            });
            TaskmarketFetchOutcome {
                rows,
                resolved_detail,
                highlighted,
                highlighted_partial_error: partial_err,
                select_id,
                notice,
                error: (!err_parts.is_empty()).then(|| err_parts.join(" · ")),
            }
        }
    }
}

impl WorkWorkbenchView {
    pub fn new(
        workspace: Entity<WorkspaceWindow>,
        window_id: String,
        service: DesktopService,
        session: Entity<AppSession>,
        host_readonly: Entity<HostReadOnlyStore>,
        initial_visible: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_sess = session.read(cx).clone();
        let rows_by_tab = WorkTabId::ALL
            .iter()
            .map(|&t| (t, build_work_rows(t, BreakUiMode::Normal)))
            .collect();
        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, s, cx| {
            let snap = s.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let host_sub = cx.observe(&host_readonly, |this, _, cx| {
            this.sync_deep_link(cx);
            cx.notify();
        });
        let ws_sub = cx.observe(&workspace, |this, w, cx| {
            let ws = w.read(cx);
            let now_vis = ws.active_sphere == CloakSphere::Work && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_vis, &snap, cx);
            if now_vis && this.active_tab == WorkTabId::Darkbloom {
                cx.notify();
            }
        });
        let local_ui = local_ui_entity(&window_id, cx);
        let initial_local_bench = local_ui
            .read(cx)
            .active_benchmark
            .as_ref()
            .map(|b| format!("{} on {}", b.suite.id(), b.endpoint));
        let local_ui_sub = cx.observe(&local_ui, |this, ui, cx| {
            this.darkbloom.active_local_benchmark = ui
                .read(cx)
                .active_benchmark
                .as_ref()
                .map(|b| format!("{} on {}", b.suite.id(), b.endpoint));
            if this.is_visible && this.active_tab == WorkTabId::Darkbloom {
                cx.notify();
            }
        });

        let mut view = Self {
            workspace: workspace.downgrade(),
            workspace_entity_id: ws_id,
            window_id,
            service,
            session,
            host_readonly,
            active_tab: WorkTabId::Overview,
            is_visible: initial_visible,
            filter_query: String::new(),
            submitted_query: String::new(),
            active_facet: "All".into(),
            break_ui_mode: BreakUiMode::Normal,
            rows_by_tab,
            live_taskmarket_rows: Vec::new(),
            highlighted_taskmarket_rows: Vec::new(),
            resolved_taskmarket_details: BTreeMap::new(),
            pending_detail_retry: None,
            highlighted_partial_error: None,
            selected_item_id: None,
            last_taskmarket_selected_id: None,
            proposal_drawer: None,
            last_isolated_draft: None,
            visa_active_tempo_tasks: BTreeSet::new(),
            darkbloom: DarkbloomState {
                active_local_benchmark: initial_local_bench,
                ..DarkbloomState::default()
            },
            antseed_nav_by_project: BTreeMap::new(),
            arkhai_sub_tab: ArkhaiSubTab::Market,
            arkhai_snapshot: LiveLoadState::NotLoaded,
            arkhai_orderbook: LiveLoadState::NotLoaded,
            arkhai_route: None,
            arkhai_router_vram_gb: 80,
            arkhai_router_hours: 4,
            arkhai_router_private_weights: false,
            arkhai_router_dedicated_vm: false,
            arkhai_extraction: None,
            arkhai_sell_gpu: ArkhaiGpu::H200,
            arkhai_sell_hours: 4,
            arkhai_sell_bounty_cents: 4_000,
            arkhai_confirming_clear_deals: false,
            bio_state: LiveLoadState::NotLoaded,
            bio_template_preview: None,
            pearl_state: LiveLoadState::NotLoaded,
            poidh_state: LiveLoadState::NotLoaded,
            poidh_feed: LiveLoadState::NotLoaded,
            poidh_via_tor: true,
            poidh_preflight_note: None,
            imd_state: LiveLoadState::NotLoaded,
            imd_live_inspect: LiveLoadState::NotLoaded,
            imd_via_tor: true,
            imd_draft_note: None,
            malibu_state: LiveLoadState::NotLoaded,
            gray: GrayWorkState::default(),
            taskmarket_via_tor: false,
            status_notice: None,
            error_notice: None,
            refresh_busy: false,
            fetch_token: AsyncToken {
                generation: 1,
                revision: 1,
            },
            in_flight_abort: None,
            last_policy_epoch: initial_sess.policy_epoch,
            last_service_generation: initial_sess.service_generation,
            last_profile: initial_sess.security_profile,
            last_offline: initial_sess.offline_session_enforced,
            last_tor_available: initial_sess.tor_available,
            last_locked: initial_sess.locked,
            pending_sync_search: None,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, host_sub, ws_sub, local_ui_sub],
        };
        view.sync_deep_link(cx);
        view
    }

    pub(crate) fn fail(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status_notice = None;
        self.error_notice = Some(msg.into());
        cx.notify();
    }

    pub(crate) fn snapshot_or_fail(&mut self, cx: &mut Context<Self>) -> Option<ServiceSnapshot> {
        match self.service.snapshot() {
            Ok(s) => Some(s),
            Err(err) => {
                self.fail(format!("DesktopService snapshot failed: {err}"), cx);
                None
            }
        }
    }

    fn posture_from_snap(&self, s: &ServiceSnapshot) -> LivePosture {
        LivePosture {
            policy_epoch: s.policy_epoch,
            service_generation: s.service_generation,
            revision: self.fetch_token.revision,
            profile: s.security_profile,
            offline: s.offline_session_enforced,
            tor_available: s.tor_available,
        }
    }

    /// Reads an actually live managed Tor SOCKS port or Unix socket path — NEVER hardcodes `9050`.
    pub(crate) fn live_managed_tor_endpoint(&self) -> (Option<u16>, Option<String>) {
        let port = std::env::var("CLOAK_TOR_SOCKS_PORT")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|&p| p > 0);
        let env_unix = std::env::var("CLOAK_TOR_SOCKS_UNIX")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && Path::new(s).exists());
        #[cfg(unix)]
        let data_unix = self
            .service
            .db_path()
            .parent()
            .map(default_tor_unix_socket_path)
            .filter(|p| p.exists())
            .and_then(|p| p.to_str().map(str::to_owned));
        #[cfg(not(unix))]
        let data_unix: Option<String> = None;
        (port, env_unix.or(data_unix))
    }

    pub(crate) fn live_tor_proxy_uri(&self, tor_available: bool) -> Option<String> {
        if !tor_available {
            return None;
        }
        let (port, unix) = self.live_managed_tor_endpoint();
        port.map(|p| format!("socks5h://127.0.0.1:{p}")).or(unix)
    }

    pub(crate) fn data_dir(&self) -> Option<PathBuf> {
        self.service.db_path().parent().map(Path::to_path_buf)
    }

    pub(crate) fn user_home_dir(&self, fallback: &Path) -> PathBuf {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| fallback.to_path_buf())
    }

    /// Typed sub-route entry point preserving case-sensitive `item_id`, `submitted_query`,
    /// loaded Taskmarket results, and `search_input` when returning to Work from Chat.
    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>) {
        let target = sub.map(WorkTabId::from_slug).unwrap_or(self.active_tab);
        let tab_changed = self.active_tab != target;
        if tab_changed && self.active_tab == WorkTabId::Taskmarket {
            self.last_taskmarket_selected_id = self.selected_item_id.clone();
        }
        self.invalidate_in_flight();
        self.active_tab = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_item_id = Some(id.to_owned());
            if target == WorkTabId::Taskmarket {
                self.last_taskmarket_selected_id = Some(id.to_owned());
            }
        } else if tab_changed {
            self.selected_item_id = if target == WorkTabId::Taskmarket {
                self.last_taskmarket_selected_id.clone()
            } else {
                None
            };
        }
        if tab_changed {
            self.active_facet = "All".into();
            if target == WorkTabId::Taskmarket {
                self.filter_query = self.submitted_query.clone();
                self.pending_sync_search = Some(self.submitted_query.clone());
                if self.break_ui_mode == BreakUiMode::Normal {
                    self.rows_by_tab
                        .insert(WorkTabId::Taskmarket, self.live_taskmarket_rows.clone());
                }
            } else if target == WorkTabId::Antseed {
                let q = self.antseed_nav().network_query.clone();
                self.filter_query = q.clone();
                self.pending_sync_search = Some(q);
            } else {
                self.filter_query.clear();
                self.pending_sync_search = Some(String::new());
            }
            self.status_notice = None;
            self.error_notice = None;
            self.pending_detail_retry = None;
            self.arkhai_confirming_clear_deals = false;
            self.darkbloom.pending_external_url = None;
            self.reset_scroll();
        }
        if target == WorkTabId::Darkbloom {
            self.darkbloom.needs_auto_refresh = true;
        }
        self.proposal_drawer = None;
    }

    pub(crate) fn sync_deep_link(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(CloakDestination::Work { sub, item_id }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::Work { .. })
            })
        else {
            return false;
        };
        self.apply_sub_route(Some(sub.canonical_slug()), item_id.as_deref());
        self.maybe_auto_refresh_darkbloom_from_session(cx);
        true
    }

    pub(crate) fn select_row_id(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected_item_id = Some(id.clone());
        if self.active_tab == WorkTabId::Taskmarket {
            self.last_taskmarket_selected_id = Some(id);
        }
        cx.notify();
    }

    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Search tasks, IDs, or paste taskmarket.dev/tasks/<id>...")
            });
            let sub = cx.subscribe_in(
                &input,
                window,
                |this, state, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => {
                        let val = state.read(cx).value().to_string();
                        this.filter_query = val.clone();
                        if this.active_tab == WorkTabId::Antseed
                            && this.antseed_nav().active_sub_tab == AntseedSubTab::Network
                        {
                            this.antseed_nav_mut().network_query = val;
                        }
                        this.reset_scroll();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } if this.active_tab == WorkTabId::Taskmarket => {
                        this.submit_taskmarket_search(cx);
                    }
                    _ => {}
                },
            );
            self.search_input = Some(input);
            self._subscriptions.push(sub);
        }
        if let Some(next_val) = self.pending_sync_search.take()
            && let Some(inp) = &self.search_input
        {
            inp.update(cx, |s, cx| s.set_value(next_val, window, cx));
        }
        if self.mounted_window_id.is_none() {
            let win_id = window.window_handle().window_id();
            let ws_id = self.workspace_entity_id;
            self.mounted_window_id = Some(win_id);
            self._subscriptions
                .push(cx.on_window_closed(move |cx, closed_id| {
                    if closed_id == win_id {
                        super::remove_work_view(ws_id, cx);
                    }
                }));
        }
    }

    pub(crate) fn invalidate_in_flight(&mut self) -> AsyncToken {
        self.darkbloom.cancel_in_flight();
        if let Some(abort) = self.in_flight_abort.take() {
            abort();
        }
        self.fetch_token.generation = self.fetch_token.generation.saturating_add(1);
        self.fetch_token.revision = self.fetch_token.revision.saturating_add(1);
        self.refresh_busy = false;
        if self
            .status_notice
            .as_deref()
            .is_some_and(|s| s.starts_with("Loading "))
        {
            self.status_notice = None;
        }
        self.fetch_token
    }

    pub(crate) fn on_visibility_changed(
        &mut self,
        now_visible: bool,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) {
        if self.is_visible == now_visible {
            return;
        }
        self.is_visible = now_visible;
        if !now_visible {
            self.invalidate_in_flight();
            self.gray.cancel_in_flight();
            self.darkbloom.pending_external_url = None;
        } else {
            self.sync_deep_link(cx);
            self.on_session_changed(sess, cx);
            if self.active_tab == WorkTabId::Darkbloom {
                self.darkbloom.needs_auto_refresh = true;
                self.maybe_auto_refresh_darkbloom(sess, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_session_posture(&mut self, sess: &AppSession) -> bool {
        let downgraded = sess.offline_session_enforced
            || sess.security_profile != SecurityProfile::PrivateCloud
            || sess.locked;
        let posture_changed = sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline
            || sess.tor_available != self.last_tor_available;
        let drifted = sess.policy_epoch != self.last_policy_epoch
            || sess.service_generation != self.last_service_generation
            || posture_changed
            || sess.locked != self.last_locked;
        if !drifted && !(sess.locked && self.proposal_drawer.is_some()) {
            return false;
        }
        if downgraded || drifted {
            self.invalidate_in_flight();
            self.darkbloom.on_posture_change(sess, downgraded, drifted);
            self.sync_tab_rows(WorkTabId::Darkbloom);
            self.gray.on_posture_change(sess, downgraded, drifted);
            self.sync_tab_rows(WorkTabId::Gray);
            if downgraded {
                self.arkhai_orderbook = LiveLoadState::NotLoaded;
                clear_live_orderbook_cache();
                self.arkhai_confirming_clear_deals = false;
                self.arkhai_route = None;
                self.poidh_feed = LiveLoadState::NotLoaded;
                self.imd_live_inspect = LiveLoadState::NotLoaded;
                self.sync_tab_rows(WorkTabId::Poidh);
                if sess.locked {
                    self.proposal_drawer = None;
                    self.bio_template_preview = None;
                }
            } else if posture_changed {
                self.arkhai_route = None;
            }
            let now = chrono::Utc::now();
            if let LiveLoadState::Loaded(snap) = &mut self.arkhai_snapshot {
                let posture = evaluate_arkhai_network_posture(
                    sess.security_profile,
                    sess.offline_session_enforced,
                    sess.tor_available,
                );
                let has_pending_expiry = snap.deals.iter().any(|d| {
                    let live_ok = !d.live_broadcast
                        || d.broadcast_status.as_deref() == Some("confirmed")
                        || d.escrow_uid.is_some();
                    live_ok
                        && matches!(
                            d.stage,
                            AlkahestStage::EscrowLocked | AlkahestStage::ArbiterCheck
                        )
                        && chrono::DateTime::parse_from_rfc3339(&d.terms.reclaim_deadline_utc)
                            .ok()
                            .is_some_and(|dl| now >= dl.with_timezone(&chrono::Utc))
                });
                if !has_pending_expiry
                    && let Some(data_dir) = self.service.db_path().parent()
                    && let Ok(fresh) =
                        ArkhaiJournal::open(data_dir).and_then(|j| j.snapshot(posture.clone(), now))
                {
                    *snap = fresh;
                } else {
                    snap.posture = posture;
                }
            }
            let imd_tor_proxy = self.live_tor_proxy_uri(sess.tor_available);
            if let LiveLoadState::Loaded(imd) = &mut self.imd_state {
                let policy = ImdPolicyInput {
                    security_profile: sess.security_profile,
                    offline_session_enforced: sess.offline_session_enforced,
                    via_tor: self.imd_via_tor,
                    tor_socks_proxy: imd_tor_proxy,
                };
                imd.capabilities = policy.to_network_policy().capabilities(None, &[]);
            }
            if let LiveLoadState::Loaded(malibu) = &mut self.malibu_state {
                let eg = evaluate_egress_policy(
                    sess.security_profile,
                    sess.offline_session_enforced,
                    false,
                    false,
                    EgressTransport::DirectPrivateCloudOnly,
                );
                malibu.egress_allowed = eg.allowed;
                malibu.egress_reason = eg.reason;
            }
            if let LiveLoadState::Loaded(pearl) = &mut self.pearl_state
                && let Some(data_dir) = self.service.db_path().parent()
                && read_bounded_json::<PearlPersistedState>(
                    &pearl_state_path(data_dir),
                    4 * 1024 * 1024,
                )
                .is_ok()
            {
                let ctx = PearlMcpDispatchContext {
                    data_dir,
                    security_profile: sess.security_profile,
                    has_api_key: pearl.has_api_key,
                    is_remote_lease: false,
                    offline_session_enforced: sess.offline_session_enforced,
                    tor_running: sess.tor_available,
                };
                let ready = evaluate_pearl_readiness(&ctx, &pearl.persisted, now);
                apply_pearl_readiness_json(pearl, &ready);
            }
        }
        if let Some(drawer) = self.proposal_drawer.as_mut()
            && drifted
        {
            drawer.revalidate(LivePosture {
                policy_epoch: sess.policy_epoch,
                service_generation: sess.service_generation,
                revision: self.fetch_token.revision,
                profile: sess.security_profile,
                offline: sess.offline_session_enforced,
                tor_available: sess.tor_available,
            });
        }
        self.last_policy_epoch = sess.policy_epoch;
        self.last_service_generation = sess.service_generation;
        self.last_profile = sess.security_profile;
        self.last_offline = sess.offline_session_enforced;
        self.last_tor_available = sess.tor_available;
        self.last_locked = sess.locked;
        true
    }

    pub(crate) fn on_session_changed(&mut self, sess: &AppSession, cx: &mut Context<Self>) {
        if self.sync_session_posture(sess) {
            self.maybe_auto_refresh_darkbloom(sess, cx);
            cx.notify();
        }
    }

    pub(crate) fn select_tab(
        &mut self,
        tab: WorkTabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab == tab {
            return;
        }
        self.apply_sub_route(Some(tab.slug()), None);
        if let Some(next_val) = self.pending_sync_search.take()
            && let Some(inp) = &self.search_input
        {
            inp.update(cx, |s, cx| s.set_value(next_val, window, cx));
        }
        self.maybe_auto_refresh_darkbloom_from_session(cx);
        cx.notify();
    }

    pub(crate) fn set_break_ui_mode(&mut self, mode: BreakUiMode, cx: &mut Context<Self>) {
        if self.break_ui_mode == mode {
            return;
        }
        self.invalidate_in_flight();
        self.break_ui_mode = mode;
        for &tab in WorkTabId::ALL {
            let rows = if mode == BreakUiMode::Normal {
                self.live_rows_for_tab(tab)
            } else {
                build_work_rows(tab, mode)
            };
            self.rows_by_tab.insert(tab, rows);
        }
        self.visa_active_tempo_tasks.clear();
        if matches!(
            mode,
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge
        ) {
            self.visa_active_tempo_tasks
                .insert("tm-tempo-4217-01".into());
        }
        self.selected_item_id = None;
        self.proposal_drawer = None;
        self.reset_scroll();
        self.status_notice = Some(format!(
            "BreakUI mode switched to {} (data boundary swap only).",
            mode.label()
        ));
        cx.notify();
    }

    pub(crate) fn filtered_rows(&self) -> Vec<WorkItemRow> {
        let server_matched = self.active_tab == WorkTabId::Taskmarket
            && self.break_ui_mode == BreakUiMode::Normal
            && !self.submitted_query.is_empty()
            && self.filter_query.trim() == self.submitted_query.trim();
        self.rows_by_tab
            .get(&self.active_tab)
            .map(|rows| {
                rows.iter()
                    .filter(|r| {
                        let q = if server_matched {
                            ""
                        } else {
                            &self.filter_query
                        };
                        r.matches_filter(q, &self.active_facet)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn total_tab_row_count(&self) -> usize {
        self.rows_by_tab.get(&self.active_tab).map_or(0, Vec::len)
    }

    pub(crate) fn selected_row(&self) -> Option<WorkItemRow> {
        let id = self.selected_item_id.as_deref()?;
        let row = self
            .rows_by_tab
            .get(&self.active_tab)?
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .or_else(|| {
                (self.active_tab == WorkTabId::Taskmarket)
                    .then(|| {
                        self.highlighted_taskmarket_rows
                            .iter()
                            .find(|r| r.id == id)
                            .cloned()
                    })
                    .flatten()
            })?;
        if row.tab == WorkTabId::Taskmarket && self.break_ui_mode == BreakUiMode::Normal {
            Some(self.cached_taskmarket_detail(&row).unwrap_or(row))
        } else {
            Some(row)
        }
    }

    pub(crate) fn live_rows_for_tab(&self, tab: WorkTabId) -> Vec<WorkItemRow> {
        match tab {
            WorkTabId::Darkbloom => {
                if is_apple_silicon_host(self.service.platform_capabilities())
                    && self.darkbloom.is_live_connected()
                {
                    self.darkbloom
                        .models
                        .iter()
                        .map(darkbloom_model_to_work_row)
                        .collect()
                } else {
                    Vec::new()
                }
            }
            WorkTabId::Taskmarket => self.live_taskmarket_rows.clone(),
            WorkTabId::Arkhai => self.arkhai_snapshot.loaded().map_or_else(Vec::new, |s| {
                let mut rows: Vec<WorkItemRow> =
                    s.deals.iter().map(WorkItemRow::from_arkhai_deal).collect();
                rows.extend(s.proposals.iter().map(WorkItemRow::from_arkhai_proposal));
                rows
            }),
            WorkTabId::Bio => self.bio_state.loaded().map_or_else(Vec::new, |b| {
                let mut rows: Vec<WorkItemRow> = b
                    .notebooks
                    .iter()
                    .map(WorkItemRow::from_bio_notebook)
                    .collect();
                rows.extend(b.operations.iter().map(WorkItemRow::from_bio_science_op));
                rows
            }),
            WorkTabId::Pearl => self.pearl_state.loaded().map_or_else(Vec::new, |p| {
                p.persisted
                    .recent_receipts
                    .iter()
                    .map(WorkItemRow::from_pearl_receipt)
                    .collect()
            }),
            WorkTabId::Poidh => {
                let mut rows: Vec<WorkItemRow> =
                    self.poidh_state.loaded().map_or_else(Vec::new, |p| {
                        p.ops.iter().map(WorkItemRow::from_poidh_op).collect()
                    });
                if let Some(feed) = self.poidh_feed.loaded() {
                    rows.extend(feed.items.iter().map(WorkItemRow::from_poidh_feed_item));
                }
                rows
            }
            WorkTabId::Imd => self.imd_state.loaded().map_or_else(Vec::new, |i| {
                let mut rows: Vec<WorkItemRow> = i
                    .proposals
                    .iter()
                    .map(WorkItemRow::from_imd_proposal)
                    .collect();
                rows.extend(
                    i.cached_pages
                        .iter()
                        .map(|(k, v)| WorkItemRow::from_imd_cached(k, v)),
                );
                rows.extend(
                    i.quarantined_items
                        .iter()
                        .map(|(name, bytes)| WorkItemRow::from_imd_quarantined(name, *bytes)),
                );
                rows
            }),
            WorkTabId::Malibu => self.malibu_state.loaded().map_or_else(Vec::new, |m| {
                m.proposals
                    .iter()
                    .map(WorkItemRow::from_malibu_proposal)
                    .collect()
            }),
            WorkTabId::Gray => self
                .gray
                .market_catalog
                .loaded()
                .map_or_else(Vec::new, |snap| {
                    snap.models
                        .iter()
                        .map(WorkItemRow::from_gray_market_model)
                        .collect()
                }),
            _ => Vec::new(),
        }
    }

    pub(crate) fn sync_tab_rows(&mut self, tab: WorkTabId) {
        if self.break_ui_mode == BreakUiMode::Normal {
            let rows = self.live_rows_for_tab(tab);
            self.rows_by_tab.insert(tab, rows);
        }
    }

    pub(crate) fn active_tab_empty_copy(&self, has_filter: bool) -> (&'static str, String) {
        let spec = self.active_tab.spec();
        if has_filter {
            return (
                "No matching records",
                format!("Try clearing filters ({}).", spec.filter_hint),
            );
        }
        if self.active_tab == WorkTabId::Darkbloom {
            if !is_apple_silicon_host(self.service.platform_capabilities()) {
                return (
                    "Apple Silicon Mac required",
                    concat!(
                        "Darkbloom Idle Earn host serving runs on Apple Silicon Macs. ",
                        "Switch to Taskmarket for supervised local tasks on this computer."
                    )
                    .into(),
                );
            }
            if self.darkbloom.busy {
                return (
                    "Checking local Darkbloom service",
                    "Inspecting ~/.darkbloom/desktop/connection.json over loopback 127.0.0.1."
                        .into(),
                );
            }
            if let Some(reason) = &self.darkbloom.stale_reason {
                return ("Darkbloom status stale", reason.clone());
            }
            if let Some((_, code, detail)) = &self.darkbloom.connection_error {
                let heading = if matches!(
                    code.as_str(),
                    "darkbloom_connection_unsafe" | "darkbloom_connection_invalid"
                ) {
                    "Darkbloom connection file rejected"
                } else {
                    "Darkbloom loopback unavailable"
                };
                return (heading, detail.clone());
            }
            if !self.darkbloom.has_completed_probe && self.darkbloom.status.is_none() {
                return (
                    "Local Darkbloom not checked yet",
                    "Click Refresh Local Service to inspect ~/.darkbloom/desktop/connection.json."
                        .into(),
                );
            }
            if !self.darkbloom.is_live_connected() {
                let installed = self.darkbloom.status.as_ref().is_some_and(|s| s.installed);
                return (
                    if installed {
                        "Darkbloom control service stopped"
                    } else {
                        "Darkbloom runtime not installed"
                    },
                    if installed {
                        "Launch Darkbloom.app or run `darkbloom desktop ensure`, then click Check Again."
                            .into()
                    } else {
                        "Install Apple-signed Darkbloom or start the local control service, then click Check Again."
                            .into()
                    },
                );
            }
            if let Some(err) = &self.darkbloom.models_error {
                return ("Could not load Darkbloom models", err.clone());
            }
            return (
                "No serving models reported",
                "Darkbloom connected cleanly with 0 serving models for the current RAM cap.".into(),
            );
        }
        if self.active_tab == WorkTabId::Taskmarket {
            return (
                "No live records yet",
                "No live tasks loaded yet. Search or paste taskmarket.dev/tasks/<id> above, or click Refresh when Cloud is allowed."
                    .into(),
            );
        }
        let load_note: Option<(bool, Option<&str>)> = match self.active_tab {
            WorkTabId::Arkhai => Some((
                self.arkhai_snapshot.loaded().is_some(),
                self.arkhai_snapshot.error(),
            )),
            WorkTabId::Bio => Some((self.bio_state.loaded().is_some(), self.bio_state.error())),
            WorkTabId::Pearl => Some((
                self.pearl_state.loaded().is_some(),
                self.pearl_state.error(),
            )),
            WorkTabId::Poidh => Some((
                self.poidh_state.loaded().is_some(),
                self.poidh_state.error(),
            )),
            WorkTabId::Imd => Some((self.imd_state.loaded().is_some(), self.imd_state.error())),
            WorkTabId::Malibu => Some((
                self.malibu_state.loaded().is_some(),
                self.malibu_state.error(),
            )),
            WorkTabId::Gray => Some((
                self.gray.market_catalog.loaded().is_some(),
                self.gray.market_catalog.error(),
            )),
            _ => None,
        };
        if let Some((loaded, err)) = load_note {
            if let Some(reason) = err {
                return ("Local snapshot error", reason.to_owned());
            }
            if !loaded {
                return (
                    "Snapshot not loaded yet",
                    format!(
                        "{} local state has not been inspected yet. Click Load Snapshot or Refresh (zero disk writes).",
                        spec.label
                    ),
                );
            }
            return (
                "No local records",
                format!(
                    "{} loaded cleanly with 0 {}.",
                    spec.label, spec.item_nouns.1
                ),
            );
        }
        (
            "No live records yet",
            format!(
                "No live {} loaded for this profile yet. Connect when Cloud is allowed or inspect local status in the detail panel.",
                spec.item_nouns.1
            ),
        )
    }

    pub(crate) fn pending_reconcile_count(&self, tab: WorkTabId) -> usize {
        if self.break_ui_mode == BreakUiMode::Normal && tab == WorkTabId::Arkhai {
            return self.arkhai_snapshot.loaded().map_or(0, |s| {
                s.action_graph.in_flight_tx_count
                    + s.reclaimable_deal_count
                    + s.pending_proposal_count
            });
        }
        self.rows_by_tab
            .get(&tab)
            .map_or(0, |rows| rows.iter().filter(|r| r.needs_reconcile).count())
    }

    pub(crate) fn active_blockers(&self, sess: &AppSession) -> Vec<ActionBlocker> {
        evaluate_action_graph(ActionGraphInput {
            tab: self.active_tab,
            profile: sess.security_profile,
            offline: sess.offline_session_enforced,
            tor_available: sess.tor_available,
            locked: sess.locked,
            caps: self.service.platform_capabilities(),
            pending_reconcile_count: self.pending_reconcile_count(self.active_tab),
            has_tempo_collision: !self.visa_active_tempo_tasks.is_empty(),
            pearl_cap_reached: self.active_tab == WorkTabId::Pearl && self.is_pearl_cap_reached(),
            has_open_proposal: self.proposal_drawer.is_some(),
        })
    }

    pub(crate) fn is_network_allowed(&self, sess: &AppSession) -> bool {
        !sess.offline_session_enforced && sess.security_profile == SecurityProfile::PrivateCloud
    }

    /// Strictly side-effect-free Pearl spend summary & cap from `pearl_state.json`
    /// (zero disk writes or quarantine mutations on blank or corrupt profiles).
    pub(crate) fn read_only_pearl_spend(&self) -> Option<(PearlSpendSummary, u64)> {
        match &self.pearl_state {
            LiveLoadState::Loaded(ro) => {
                return Some((
                    ro.spend.clone(),
                    ro.persisted.profile.daily_spend_cap_micro_usd,
                ));
            }
            LiveLoadState::Error { .. } => return None,
            LiveLoadState::NotLoaded => {}
        }
        let data_dir = self.data_dir()?;
        let path = pearl_state_path(&data_dir);
        let parsed = read_bounded_json::<PearlPersistedState>(&path, 4 * 1024 * 1024).ok()??;
        let now = chrono::Utc::now();
        let summary = pearl_active_spend_summary(&data_dir, now);
        Some((summary, parsed.profile.daily_spend_cap_micro_usd))
    }

    pub(crate) fn is_pearl_cap_reached(&self) -> bool {
        self.read_only_pearl_spend()
            .is_some_and(|(s, cap)| cap > 0 && s.effective_today_micro_usd >= cap)
    }

    pub(crate) fn proposal_block_reason(
        &self,
        drawer: &WorkProposalDrawer,
        sess: &AppSession,
    ) -> Option<String> {
        if sess.locked {
            return Some("Session locked — approval refused.".into());
        }
        if let Some(stale) = &drawer.stale_reason {
            return Some(stale.clone());
        }
        if drawer.outcome_status.is_some() {
            return Some("Preview already staged for this revision.".into());
        }
        if !drawer.ack_checked {
            return Some("Check the required risk acknowledgment first.".into());
        }
        let is_arkhai_local_sim = drawer.tab == WorkTabId::Arkhai
            && (drawer.operation_id == "arkhai.approve_agent_proposal.v3"
                || drawer
                    .clear_sign_lines
                    .iter()
                    .any(|(k, v)| k == "Mode" && v == "Local Simulation"));
        if drawer.tab.spec().requires_private_cloud_online
            && !is_arkhai_local_sim
            && !self.is_network_allowed(sess)
        {
            return Some(
                "Network execution blocked by global privacy profile. Switch to Cloud allowed in Settings."
                    .into(),
            );
        }
        if drawer.tab == WorkTabId::Poidh && !sess.tor_available {
            return Some(
                "POIDH Step-1 shielded transfer requires active Tor routing; clearnet fallback is blocked."
                    .into(),
            );
        }
        if drawer.tab == WorkTabId::Pearl && self.is_pearl_cap_reached() {
            return Some("Pearl durable UTC spend cap reached.".into());
        }
        if drawer.tab == WorkTabId::Taskmarket
            && let Some(cid) = drawer.chain_id
            && let Some(msg) =
                check_visa_tempo_collision(cid, &drawer.row_id, &self.visa_active_tempo_tasks)
        {
            return Some(msg);
        }
        None
    }

    /// Unified main-search dispatch on Taskmarket: routes both `https://taskmarket.dev/tasks/<id>`
    /// and scheme-less `taskmarket.dev/tasks/<id>` to `get_task_link`, and normal queries to
    /// `browse_tasks` into ONE real results collection.
    pub(crate) fn submit_taskmarket_search(&mut self, cx: &mut Context<Self>) {
        let query = self.filter_query.trim().to_owned();
        self.submitted_query = query.clone();
        if let Some((api_base, _)) = task_link_target(&query) {
            self.run_taskmarket_fetch(
                TaskmarketFetchOp::Link {
                    raw: query,
                    api_base,
                },
                cx,
            );
        } else {
            self.run_taskmarket_fetch(TaskmarketFetchOp::Search { query }, cx);
        }
    }

    pub(crate) fn load_highlighted_tasks(&mut self, cx: &mut Context<Self>) {
        self.run_taskmarket_fetch(TaskmarketFetchOp::HighlightedOnly, cx);
    }

    pub(crate) fn cache_resolved_taskmarket_detail(&mut self, detail: &WorkItemRow) {
        if detail.tab != WorkTabId::Taskmarket || !detail.has_full_taskmarket_detail() {
            return;
        }
        self.resolved_taskmarket_details
            .insert((detail.id.clone(), detail.chain_id), detail.clone());
        let matches = |r: &WorkItemRow| {
            r.id == detail.id
                && (r.chain_id == detail.chain_id
                    || (r.chain_id.is_none()
                        && (r.identifier == detail.identifier
                            || task_link_target(&r.identifier)
                                == task_link_target(&detail.identifier))))
        };
        let mut updated_live = false;
        for row in &mut self.live_taskmarket_rows {
            if matches(row) {
                *row = detail.clone();
                updated_live = true;
            }
        }
        if !updated_live {
            self.live_taskmarket_rows.insert(0, detail.clone());
        }
        for row in &mut self.highlighted_taskmarket_rows {
            if matches(row) {
                *row = detail.clone();
            }
        }
        if self.break_ui_mode == BreakUiMode::Normal {
            self.rows_by_tab
                .insert(WorkTabId::Taskmarket, self.live_taskmarket_rows.clone());
        }
    }

    pub(crate) fn cached_taskmarket_detail(&self, row: &WorkItemRow) -> Option<WorkItemRow> {
        if row.has_full_taskmarket_detail() {
            return Some(row.clone());
        }
        if let Some(hit) = self
            .resolved_taskmarket_details
            .get(&(row.id.clone(), row.chain_id))
            && hit.id == row.id
            && hit.chain_id == row.chain_id
        {
            return Some(hit.clone());
        }
        if row.chain_id.is_none()
            && let Some(target) = task_link_target(&row.identifier)
        {
            return self
                .resolved_taskmarket_details
                .values()
                .find(|hit| {
                    hit.id == row.id && task_link_target(&hit.identifier).as_ref() == Some(&target)
                })
                .cloned();
        }
        None
    }

    fn ensure_row_in_live_taskmarket(&mut self, row: &WorkItemRow) {
        if !self
            .live_taskmarket_rows
            .iter()
            .any(|r| r.id == row.id && r.chain_id == row.chain_id)
        {
            self.live_taskmarket_rows.insert(0, row.clone());
            if self.break_ui_mode == BreakUiMode::Normal {
                self.rows_by_tab
                    .insert(WorkTabId::Taskmarket, self.live_taskmarket_rows.clone());
            }
        }
        self.selected_item_id = Some(row.id.clone());
        self.last_taskmarket_selected_id = Some(row.id.clone());
    }

    /// Resolves full `RichTaskDetail` (from exact `(task_id, Option<chain_id>)` cache or via live
    /// `get_task_link` / `get_task`) before completing Inspect or Isolated Chat on Taskmarket rows.
    /// Never launches a truncated 220-char summary draft; surfaces inline Retry when unavailable.
    pub(crate) fn open_taskmarket_row(
        &mut self,
        row: WorkItemRow,
        intent: TaskDetailIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row.tab != WorkTabId::Taskmarket || self.break_ui_mode != BreakUiMode::Normal {
            self.select_row_id(row.id.clone(), cx);
            if intent == TaskDetailIntent::IsolatedChat {
                self.launch_isolated_taskmarket_draft_ready(&row, window, cx);
            }
            return;
        }
        self.pending_detail_retry = None;
        if let Some(resolved) = self.cached_taskmarket_detail(&row) {
            self.cache_resolved_taskmarket_detail(&resolved);
            self.selected_item_id = Some(resolved.id.clone());
            self.last_taskmarket_selected_id = Some(resolved.id.clone());
            if intent == TaskDetailIntent::IsolatedChat {
                self.launch_isolated_taskmarket_draft_ready(&resolved, window, cx);
            } else {
                self.error_notice = None;
                cx.notify();
            }
            return;
        }
        self.ensure_row_in_live_taskmarket(&row);
        self.fetch_taskmarket_detail_for_row(row, intent, window, cx);
    }

    pub(crate) fn retry_pending_taskmarket_detail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pending) = self.pending_detail_retry.clone() {
            self.open_taskmarket_row(pending.row, pending.intent, window, cx);
        }
    }

    fn fetch_taskmarket_detail_for_row(
        &mut self,
        row: WorkItemRow,
        intent: TaskDetailIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_visible {
            return;
        }
        let fail_with_retry = |this: &mut Self, msg: String, cx: &mut Context<Self>| {
            this.pending_detail_retry = Some(PendingTaskDetailRetry {
                row: row.clone(),
                intent,
                error: msg.clone(),
            });
            this.status_notice = None;
            this.fail(msg, cx);
        };
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return fail_with_retry(
                self,
                "Unlock Cloak to load the full task brief before opening Isolated Chat.".into(),
                cx,
            );
        }
        if snap.offline_session_enforced || snap.security_profile != SecurityProfile::PrivateCloud {
            return fail_with_retry(
                self,
                "Full task brief unavailable while privacy mode blocks network calls. Switch to Cloud allowed and click Retry."
                    .into(),
                cx,
            );
        }
        let require_tor = self.taskmarket_via_tor;
        let (tor_port, tor_unix) = self.live_managed_tor_endpoint();
        if require_tor && (!snap.tor_available || (tor_port.is_none() && tor_unix.is_none())) {
            return fail_with_retry(
                self,
                "Managed Tor daemon is not running yet. Start Tor or switch Tor to Direct, then click Retry."
                    .into(),
                cx,
            );
        }
        let Some(data_dir) = self.service.db_path().parent().map(Path::to_path_buf) else {
            return fail_with_retry(self, "Profile data directory is unavailable.".into(), cx);
        };

        let token = self.invalidate_in_flight();
        self.refresh_busy = true;
        self.pending_detail_retry = None;
        self.error_notice = None;
        self.status_notice = Some(format!("Loading full brief for {}…", row.id));
        let (captured_epoch, captured_gen, profile) = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
        );
        let op = TaskmarketFetchOp::Detail {
            task_id: row.id.clone(),
            link: row.identifier.clone(),
            expected_chain_id: row.chain_id,
        };
        let win_handle = window.window_handle();
        let (tx, rx) = smol::channel::bounded::<TaskmarketFetchOutcome>(1);
        let handle = self.service.runtime_bridge().spawn(async move {
            let outcome =
                execute_taskmarket_op(op, data_dir, profile, tor_port, tor_unix, require_tor).await;
            let _ = tx.send(outcome).await;
        });
        self.in_flight_abort = Some(Box::new(move || handle.abort()));

        cx.spawn(async move |weak, cx| {
            let Ok(out) = rx.recv().await else { return };
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.fetch_token != token || !this.is_visible {
                        return;
                    }
                    let Ok(live) = this.service.snapshot() else {
                        this.refresh_busy = false;
                        this.in_flight_abort = None;
                        this.status_notice = None;
                        cx.notify();
                        return;
                    };
                    if live.locked
                        || live.offline_session_enforced
                        || live.security_profile != SecurityProfile::PrivateCloud
                        || live.policy_epoch != captured_epoch
                        || live.service_generation != captured_gen
                    {
                        this.refresh_busy = false;
                        this.in_flight_abort = None;
                        this.status_notice = None;
                        cx.notify();
                        return;
                    }
                    this.refresh_busy = false;
                    this.in_flight_abort = None;
                    if let Some(detail_row) = out.resolved_detail {
                        this.pending_detail_retry = None;
                        this.cache_resolved_taskmarket_detail(&detail_row);
                        this.selected_item_id = Some(detail_row.id.clone());
                        this.last_taskmarket_selected_id = Some(detail_row.id.clone());
                        if detail_row.flagged_untrusted {
                            this.status_notice = None;
                            this.error_notice = out.error.or_else(|| {
                                Some(
                                    "Refusing isolated draft launch for flagged/untrusted task brief."
                                        .into(),
                                )
                            });
                        } else if intent == TaskDetailIntent::IsolatedChat {
                            this.launch_isolated_taskmarket_draft_ready(&detail_row, window, cx);
                        } else {
                            this.status_notice = out.notice;
                            this.error_notice = out.error;
                        }
                    } else {
                        let err_msg = out
                            .error
                            .unwrap_or_else(|| format!("Could not load full brief for {}.", row.id));
                        this.pending_detail_retry = Some(PendingTaskDetailRetry {
                            row: row.clone(),
                            intent,
                            error: err_msg.clone(),
                        });
                        this.status_notice = None;
                        this.error_notice = Some(err_msg);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn run_taskmarket_fetch(&mut self, op: TaskmarketFetchOp, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before querying live Taskmarket listings.", cx);
        }
        if snap.offline_session_enforced || snap.security_profile != SecurityProfile::PrivateCloud {
            return self.fail(
                "Taskmarket network requests are paused by your privacy mode. Switch to Cloud allowed in Settings.",
                cx,
            );
        }
        let require_tor = self.taskmarket_via_tor;
        let (tor_port, tor_unix) = self.live_managed_tor_endpoint();
        if require_tor && (!snap.tor_available || (tor_port.is_none() && tor_unix.is_none())) {
            return self.fail(
                "Managed Tor daemon is not running yet. Start Tor or switch Tor to Direct before retrying.",
                cx,
            );
        }
        let Some(data_dir) = self.service.db_path().parent().map(Path::to_path_buf) else {
            return self.fail("Profile data directory is unavailable.", cx);
        };

        let token = self.invalidate_in_flight();
        self.refresh_busy = true;
        self.error_notice = None;
        self.status_notice = Some("Loading live Taskmarket data…".into());
        let (captured_epoch, captured_gen, profile) = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
        );
        let (tx, rx) = smol::channel::bounded::<TaskmarketFetchOutcome>(1);
        let is_refresh_all = matches!(op, TaskmarketFetchOp::RefreshAll { .. });
        let handle = self.service.runtime_bridge().spawn(async move {
            let outcome =
                execute_taskmarket_op(op, data_dir, profile, tor_port, tor_unix, require_tor).await;
            let _ = tx.send(outcome).await;
        });
        self.in_flight_abort = Some(Box::new(move || handle.abort()));

        cx.spawn(async move |weak, cx| {
            let Ok(out) = rx.recv().await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.fetch_token != token || !this.is_visible {
                    return;
                }
                let Ok(live) = this.service.snapshot() else {
                    this.refresh_busy = false;
                    this.in_flight_abort = None;
                    if this.status_notice.as_deref() == Some("Loading live Taskmarket data…") {
                        this.status_notice = None;
                    }
                    cx.notify();
                    return;
                };
                if live.locked
                    || live.offline_session_enforced
                    || live.security_profile != SecurityProfile::PrivateCloud
                    || live.policy_epoch != captured_epoch
                    || live.service_generation != captured_gen
                {
                    this.refresh_busy = false;
                    this.in_flight_abort = None;
                    if this.status_notice.as_deref() == Some("Loading live Taskmarket data…") {
                        this.status_notice = None;
                    }
                    cx.notify();
                    return;
                }
                this.refresh_busy = false;
                this.in_flight_abort = None;
                if is_refresh_all && (out.rows.is_some() || out.highlighted.is_some()) {
                    this.resolved_taskmarket_details.clear();
                    this.pending_detail_retry = None;
                }
                if let Some(rows) = out.rows {
                    this.live_taskmarket_rows = rows;
                    if this.break_ui_mode == BreakUiMode::Normal {
                        this.rows_by_tab
                            .insert(WorkTabId::Taskmarket, this.live_taskmarket_rows.clone());
                    }
                }
                if let Some(detail) = out.resolved_detail {
                    this.cache_resolved_taskmarket_detail(&detail);
                    this.pending_detail_retry = None;
                }
                if let Some(hl) = out.highlighted {
                    this.highlighted_taskmarket_rows = hl;
                    this.highlighted_partial_error = out.highlighted_partial_error;
                } else if out.highlighted_partial_error.is_some() {
                    this.highlighted_partial_error = out.highlighted_partial_error;
                }
                if let Some(sel) = out.select_id {
                    this.selected_item_id = Some(sel.clone());
                    this.last_taskmarket_selected_id = Some(sel);
                }
                this.status_notice = out.notice;
                this.error_notice = out.error;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        if self.active_tab == WorkTabId::Taskmarket && self.break_ui_mode == BreakUiMode::Normal {
            let query = self.submitted_query.clone();
            self.run_taskmarket_fetch(TaskmarketFetchOp::RefreshAll { query }, cx);
            return;
        }
        match self.active_tab {
            WorkTabId::Darkbloom => return self.refresh_darkbloom_state(cx),
            WorkTabId::Arkhai => return self.load_arkhai_snapshot(cx),
            WorkTabId::Bio => return self.load_bio_state(cx),
            WorkTabId::Pearl => return self.load_pearl_state(cx),
            WorkTabId::Poidh => return self.load_poidh_state(cx),
            WorkTabId::Imd => return self.load_imd_state(cx),
            WorkTabId::Malibu => return self.load_malibu_state(cx),
            WorkTabId::Gray => return self.load_gray_work_state(cx),
            _ => {}
        }
        let spec = self.active_tab.spec();
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        let live_net_allowed = !snap.offline_session_enforced
            && snap.security_profile == SecurityProfile::PrivateCloud;
        if spec.requires_private_cloud_online && !live_net_allowed {
            return self.fail(
                format!(
                    "{} refresh paused: global privacy mode blocks direct network calls.",
                    spec.label
                ),
                cx,
            );
        }
        self.invalidate_in_flight();
        self.last_policy_epoch = snap.policy_epoch;
        self.last_service_generation = snap.service_generation;
        self.last_profile = snap.security_profile;
        self.last_offline = snap.offline_session_enforced;
        self.last_tor_available = snap.tor_available;
        let posture = self.posture_from_snap(&snap);
        if let Some(drawer) = self.proposal_drawer.as_mut() {
            drawer.revalidate(posture);
        }
        self.error_notice = None;
        self.status_notice = Some(format!(
            "{}: status synced against live service snapshot (gen {}, epoch {}).",
            spec.label, snap.service_generation, snap.policy_epoch
        ));
        cx.notify();
    }

    pub(crate) fn open_proposal_for_row(&mut self, row: &WorkItemRow, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before opening approval review.", cx);
        }
        if let Some(cid) = row.chain_id
            && row.tab == WorkTabId::Taskmarket
            && let Some(msg) =
                check_visa_tempo_collision(cid, &row.id, &self.visa_active_tempo_tasks)
        {
            return self.fail(msg, cx);
        }
        if row.flagged_untrusted {
            return self.fail(
                "Item is quarantined or flagged by disclosure/injection checks. Resolve locally first.",
                cx,
            );
        }
        let op_id = row
            .proposal_operation_id
            .clone()
            .unwrap_or_else(|| format!("{}.review.v3", row.tab.slug()));
        let mut clear_sign_lines = vec![
            ("Target".into(), row.title.clone()),
            ("Identifier".into(), row.identifier.clone()),
            (
                "Value".into(),
                row.formatted_value()
                    .unwrap_or_else(|| "Zero-fee / non-monetary".into()),
            ),
        ];
        if let Some(cid) = row.chain_id {
            clear_sign_lines.push(("Chain ID".into(), cid.to_string()));
        }
        clear_sign_lines.extend(row.detail_notes.iter().cloned());

        let effect_payload = serde_json::json!({
            "schema": "cloak.approval_binding.v3", "operationId": op_id, "tab": row.tab.slug(),
            "itemId": row.id, "identifier": row.identifier, "chainId": row.chain_id,
            "amountMicroUsd": row.amount_micro_usd, "policyEpoch": snap.policy_epoch,
            "serviceGeneration": snap.service_generation, "revision": self.fetch_token.revision,
        });
        let Ok(effect_digest) = cloak_core::jcs::sha256_prefixed_jcs(&effect_payload) else {
            return self.fail("Failed to compute JCS SHA-256 digest.", cx);
        };
        let prof = match snap.security_profile {
            SecurityProfile::LocalOnly => "localOnly",
            SecurityProfile::AnonCloud => "anonCloud",
            SecurityProfile::PrivateCloud => "privateCloud",
        };
        let posture_payload = serde_json::json!({
            "policyEpoch": snap.policy_epoch, "serviceGeneration": snap.service_generation,
            "offlineSessionEnforced": snap.offline_session_enforced, "torAvailable": snap.tor_available,
            "securityProfile": prof,
        });
        let Ok(posture_hash) = cloak_core::jcs::sha256_prefixed_jcs(&posture_payload) else {
            return self.fail("Failed to compute posture hash.", cx);
        };
        self.proposal_drawer = Some(WorkProposalDrawer {
            proposal_id: format!("prop-{}-{}", row.tab.slug(), row.id),
            row_id: row.id.clone(),
            tab: row.tab,
            chain_id: row.chain_id,
            operation_id: op_id,
            title: format!("{} · ApprovalBindingV3 Review", row.tab.spec().label),
            summary: row.subtitle.clone(),
            clear_sign_lines,
            required_ack_text: format!(
                "I reviewed the exact effect digest, chain, and disclosure scope for {}.",
                row.id
            ),
            ack_checked: false,
            bound_policy_epoch: snap.policy_epoch,
            bound_service_generation: snap.service_generation,
            bound_revision: self.fetch_token.revision,
            bound_profile: snap.security_profile,
            bound_offline: snap.offline_session_enforced,
            bound_tor_available: snap.tor_available,
            posture_hash,
            effect_digest_sha256: effect_digest,
            stale_reason: None,
            outcome_status: None,
        });
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn approve_staged_proposal(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        let live_sess = AppSession::from_snapshot(&snap);
        let posture = self.posture_from_snap(&snap);
        if let Some(drawer) = self.proposal_drawer.as_mut()
            && !drawer.revalidate(posture)
        {
            let msg = drawer.stale_reason.clone().unwrap_or_default();
            return self.fail(msg, cx);
        }
        let Some(drawer_snapshot) = self.proposal_drawer.clone() else {
            return;
        };
        if let Some(reason) = self.proposal_block_reason(&drawer_snapshot, &live_sess) {
            return self.fail(reason, cx);
        }
        let op_id = drawer_snapshot.operation_id.clone();
        if let Some(action_name) = op_id.strip_prefix("cloak_antseed_propose_action:") {
            let db = self.service.db_path();
            let Some(data_dir) = db.parent() else {
                return self.fail("Profile data directory unavailable.", cx);
            };
            let args = serde_json::json!({
                "action": action_name,
                "destination": "antseed://base/8453",
                "summary": drawer_snapshot.summary,
                "arguments": {
                    "proposalId": drawer_snapshot.proposal_id,
                    "effectDigestSha256": drawer_snapshot.effect_digest_sha256,
                },
                "maxCostMicroUsd": 0,
            });
            let ctx = self.antseed_mcp_ctx(&live_sess);
            match dispatch_antseed_mcp_tool(data_dir, "cloak_antseed_propose_action", &args, &ctx) {
                Ok(val) => {
                    let pid = val
                        .get("proposalId")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("staged");
                    let sha = val
                        .get("argsSha256")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    if let Some(drawer) = self.proposal_drawer.as_mut() {
                        drawer.outcome_status = Some(format!(
                            "Staged in Proposals Inbox ({pid} · {sha}) awaiting owner authorization."
                        ));
                    }
                    self.status_notice = Some(format!(
                        "Antseed proposal {pid} staged via cloak_antseed_propose_action ({action_name})."
                    ));
                    self.error_notice = None;
                    cx.notify();
                }
                Err((_, code, msg)) => {
                    self.fail(format!("Antseed proposal rejected ({code}): {msg}"), cx);
                }
            }
            return;
        }
        if matches!(
            op_id.as_str(),
            "arkhai.erc7730_lock.v3"
                | "arkhai.erc7730_reclaim.v3"
                | "arkhai.approve_agent_proposal.v3"
        ) {
            self.execute_arkhai_approved_drawer(&drawer_snapshot, cx);
            return;
        }
        if let Some(drawer) = self.proposal_drawer.as_mut() {
            drawer.outcome_status = Some(format!(
                "Preview staged with verified ApprovalBindingV3 JCS SHA-256 (epoch {}, gen {}).",
                snap.policy_epoch, snap.service_generation
            ));
        }
        self.status_notice = Some(format!("Preview staged for {op_id}."));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn batch_reconcile_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail(
                "Unlock Cloak before inspecting pending Work operations.",
                cx,
            );
        }
        if self.active_tab == WorkTabId::Darkbloom && self.break_ui_mode == BreakUiMode::Normal {
            let lease = self.live_darkbloom_lease_state();
            self.status_notice = Some(format!(
                "Darkbloom: {} — {}",
                lease.badge().0,
                lease.summary_detail()
            ));
            self.error_notice = None;
            cx.notify();
            return;
        }
        if self.active_tab == WorkTabId::Arkhai && self.break_ui_mode == BreakUiMode::Normal {
            match &self.arkhai_snapshot {
                LiveLoadState::NotLoaded => {
                    self.status_notice = Some(
                        "Arkhai SCM snapshot is not loaded yet — click Load Snapshot first to inspect pending escrows and agent proposals."
                            .into(),
                    );
                    self.error_notice = None;
                    cx.notify();
                }
                LiveLoadState::Error { reason } => {
                    let msg = format!("Arkhai SCM snapshot error: {reason}");
                    self.fail(msg, cx);
                }
                LiveLoadState::Loaded(s) => {
                    let g = &s.action_graph;
                    let total = g.in_flight_tx_count
                        + s.reclaimable_deal_count
                        + s.pending_proposal_count
                        + g.expired_demand_count;
                    self.status_notice = Some(if total == 0 {
                        format!(
                            "Arkhai SCM loaded ({} deals tracked): 0 in-flight, 0 reclaimable, 0 pending proposals.",
                            s.deals.len()
                        )
                    } else {
                        format!(
                            "Arkhai SCM: {} in-flight tx, {} reclaimable, {} pending proposals, {} expired demands.",
                            g.in_flight_tx_count,
                            s.reclaimable_deal_count,
                            s.pending_proposal_count,
                            g.expired_demand_count
                        )
                    });
                    self.error_notice = None;
                    cx.notify();
                }
            }
            return;
        }
        if self.break_ui_mode == BreakUiMode::Normal {
            let tab_state: Option<(bool, Option<&str>)> = match self.active_tab {
                WorkTabId::Bio => Some((self.bio_state.loaded().is_some(), self.bio_state.error())),
                WorkTabId::Pearl => Some((
                    self.pearl_state.loaded().is_some(),
                    self.pearl_state.error(),
                )),
                WorkTabId::Poidh => Some((
                    self.poidh_state.loaded().is_some(),
                    self.poidh_state.error(),
                )),
                WorkTabId::Imd => Some((self.imd_state.loaded().is_some(), self.imd_state.error())),
                WorkTabId::Malibu => Some((
                    self.malibu_state.loaded().is_some(),
                    self.malibu_state.error(),
                )),
                WorkTabId::Gray => Some((
                    self.gray.market_catalog.loaded().is_some(),
                    self.gray.market_catalog.error(),
                )),
                _ => None,
            };
            if let Some((loaded, err)) = tab_state {
                if let Some(reason) = err {
                    let msg = format!("{} snapshot error: {reason}", self.active_tab.spec().label);
                    return self.fail(msg, cx);
                }
                if !loaded {
                    self.status_notice = Some(format!(
                        "{} local state is not loaded yet — click Load Snapshot first.",
                        self.active_tab.spec().label
                    ));
                    self.error_notice = None;
                    cx.notify();
                    return;
                }
            }
        }
        let online = !snap.offline_session_enforced
            && snap.security_profile == SecurityProfile::PrivateCloud;
        if self.active_tab.spec().requires_private_cloud_online && !online {
            return self.fail(
                "Reconciliation paused while Offline Session or non-Cloud mode is active.",
                cx,
            );
        }
        let pending = self.pending_reconcile_count(self.active_tab);
        self.status_notice = Some(if pending == 0 {
            format!(
                "No pending operations awaiting reconciliation in {} (service gen {}).",
                self.active_tab.spec().label,
                snap.service_generation
            )
        } else {
            format!(
                "{} awaiting reconciliation in {}.",
                human_plural(pending, "operation", "operations"),
                self.active_tab.spec().label
            )
        });
        self.error_notice = None;
        cx.notify();
    }

    /// Launches a strictly isolated Local Chat thread via `workspace_open_isolated_work_thread`,
    /// preserving the prior Chat draft and Work search/results, and switching smoothly to Chat.
    /// Summary-only Taskmarket rows resolve full `RichTaskDetail` first (never truncated 220-char drafts).
    pub(crate) fn launch_isolated_taskmarket_draft(
        &mut self,
        row: &WorkItemRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_taskmarket_row(row.clone(), TaskDetailIntent::IsolatedChat, window, cx);
    }

    fn launch_isolated_taskmarket_draft_ready(
        &mut self,
        row: &WorkItemRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row.flagged_untrusted {
            return self.fail(
                "Refusing isolated draft launch for flagged/untrusted task brief.",
                cx,
            );
        }
        let draft = match IsolatedTaskmarketDraft::build(
            &row.id,
            &row.title,
            row.chain_id,
            row.public_brief.as_ref(),
            &row.subtitle,
        ) {
            Ok(d) => d,
            Err(err) => return self.fail(err, cx),
        };
        debug_assert!(draft.invariants_hold());
        let _ = self.service.workspace_open_isolated_work_thread(
            "taskmarket",
            &draft.task_id,
            &draft.prompt_body,
        );
        self.selected_item_id = Some(row.id.clone());
        self.last_taskmarket_selected_id = Some(row.id.clone());
        self.last_isolated_draft = Some(draft);
        self.pending_detail_retry = None;
        self.status_notice = Some(format!(
            "Opened isolated Local Chat thread for {} (personal AI Profile & Memory excluded; prior draft preserved).",
            row.id
        ));
        self.error_notice = None;
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| w.select_sphere(CloakSphere::Chat, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn run_pearl_zero_dollar_egress_preview(&mut self, cx: &mut Context<Self>) {
        let schema = serde_json::json!({
            "type": "object", "required": ["summary", "confidence"], "additionalProperties": false,
            "properties": {
                "summary": { "type": "string", "minLength": 1 },
                "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
            }
        });
        let sample = serde_json::json!({
            "summary": "Local JSON schema preview verified with $0 network egress.",
            "confidence": 0.98
        });
        let res = cloak_core::validate_json_against_schema(&sample, &schema);
        let gate =
            canonicalize_and_gate_tool_call("read_notes", &sample.to_string(), Some(&schema));
        let gate_ok = matches!(gate.decision, ToolApprovalDecision::AutoAllowedReadOnly);
        let residency_label = self
            .pearl_state
            .loaded()
            .map_or(PearlResidency::Global.label(), |p| {
                p.persisted.profile.residency.label()
            });
        self.status_notice = Some(if res.valid && gate_ok {
            format!(
                "$0 local egress preview passed ({} · tool gate OK · 0 bytes sent · residency {residency_label}).",
                res.validated_by
            )
        } else {
            "Local JSON schema or tool gate preview flagged validation issues (0 bytes sent)."
                .into()
        });
        self.error_notice = None;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Wave 5C Live Core Loaders & Mutations: Arkhai, Bio, Pearl, POIDH, IMD, Malibu
    // -----------------------------------------------------------------------

    pub(crate) fn set_arkhai_sub_tab(&mut self, tab: ArkhaiSubTab, cx: &mut Context<Self>) {
        self.arkhai_sub_tab = tab;
        self.arkhai_confirming_clear_deals = false;
        cx.notify();
    }

    /// Loads live `ArkhaiSnapshot` from `ArkhaiJournal::open(data_dir)?.snapshot(posture, now)`.
    /// Zero disk writes on blank profiles (`arkhai_deals.json` missing).
    pub(crate) fn load_arkhai_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.data_dir() else {
            self.arkhai_snapshot = LiveLoadState::Error {
                reason: "Profile data directory is unavailable.".into(),
            };
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = self.session.read(cx).clone();
        let posture = evaluate_arkhai_network_posture(
            sess.security_profile,
            sess.offline_session_enforced,
            sess.tor_available,
        );
        match ArkhaiJournal::open(&data_dir).and_then(|j| j.snapshot(posture, chrono::Utc::now())) {
            Ok(snap) => {
                let (deals, pending) = (snap.deals.len(), snap.pending_proposal_count);
                self.arkhai_snapshot = LiveLoadState::Loaded(snap);
                self.sync_tab_rows(WorkTabId::Arkhai);
                self.status_notice = Some(format!(
                    "Loaded Arkhai SCM snapshot ({}, {} pending approval).",
                    human_plural(deals, "deal", "deals"),
                    pending
                ));
                self.error_notice = None;
            }
            Err(err) => {
                let reason = err.to_string();
                self.arkhai_snapshot = LiveLoadState::Error {
                    reason: reason.clone(),
                };
                self.status_notice = None;
                self.error_notice = Some(format!("Arkhai snapshot failed: {reason}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn update_arkhai_config(
        &mut self,
        network: Option<ArkhaiNetwork>,
        live_mode: Option<bool>,
        registry_url: Option<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before changing Arkhai SCM settings.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match ArkhaiJournal::open(&data_dir)
            .and_then(|j| j.update_config(network, live_mode, registry_url, None))
        {
            Ok(_) => self.load_arkhai_snapshot(cx),
            Err(err) => self.fail(format!("Could not update Arkhai settings: {err}"), cx),
        }
    }

    /// Shared generation-token, PolicyEpoch, ServiceGeneration, and `in_flight_abort`
    /// wrapper for PrivateCloud async Work fetches.
    fn spawn_private_cloud_fetch<T, Fut, Apply, Teardown>(
        &mut self,
        snap: &ServiceSnapshot,
        loading_msg: String,
        work: Fut,
        on_teardown: Teardown,
        on_result: Apply,
        cx: &mut Context<Self>,
    ) where
        T: Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        Apply: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        Teardown: FnOnce(&mut Self) + 'static,
    {
        self.spawn_private_cloud_fetch_with_abort(
            PrivateCloudFetchMeta {
                snap,
                loading_msg,
                extra_abort: None,
            },
            work,
            on_teardown,
            on_result,
            cx,
        );
    }

    fn spawn_private_cloud_fetch_with_abort<T, Fut, Apply, Teardown>(
        &mut self,
        meta: PrivateCloudFetchMeta<'_>,
        work: Fut,
        on_teardown: Teardown,
        on_result: Apply,
        cx: &mut Context<Self>,
    ) where
        T: Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        Apply: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        Teardown: FnOnce(&mut Self) + 'static,
    {
        let PrivateCloudFetchMeta {
            snap,
            loading_msg,
            extra_abort,
        } = meta;
        let token = self.invalidate_in_flight();
        self.refresh_busy = true;
        self.error_notice = None;
        self.status_notice = Some(loading_msg);
        let (captured_epoch, captured_gen) = (snap.policy_epoch, snap.service_generation);
        let (tx, rx) = smol::channel::bounded(1);
        let handle = self.service.runtime_bridge().spawn(async move {
            let _ = tx.send(work.await).await;
        });
        self.in_flight_abort = Some(Box::new(move || {
            if let Some(cancel) = extra_abort {
                cancel();
            }
            handle.abort();
        }));
        cx.spawn(async move |weak, cx| {
            let Ok(out) = rx.recv().await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.fetch_token != token || !this.is_visible {
                    return;
                }
                let Ok(live) = this.service.snapshot() else {
                    this.refresh_busy = false;
                    this.in_flight_abort = None;
                    if this
                        .status_notice
                        .as_deref()
                        .is_some_and(|s| s.starts_with("Loading "))
                    {
                        this.status_notice = None;
                    }
                    cx.notify();
                    return;
                };
                if live.locked
                    || live.offline_session_enforced
                    || live.security_profile != SecurityProfile::PrivateCloud
                    || live.policy_epoch != captured_epoch
                    || live.service_generation != captured_gen
                {
                    this.refresh_busy = false;
                    this.in_flight_abort = None;
                    if this
                        .status_notice
                        .as_deref()
                        .is_some_and(|s| s.starts_with("Loading "))
                    {
                        this.status_notice = None;
                    }
                    on_teardown(this);
                    cx.notify();
                    return;
                }
                this.refresh_busy = false;
                this.in_flight_abort = None;
                on_result(this, out, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn fetch_arkhai_live_listings(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before fetching live Arkhai listings.", cx);
        }
        let posture = evaluate_arkhai_network_posture(
            snap.security_profile,
            snap.offline_session_enforced,
            snap.tor_available,
        );
        if !posture.allowed {
            return self.fail(
                posture
                    .block_reason
                    .unwrap_or_else(|| "Arkhai live listings paused by privacy posture.".into()),
                cx,
            );
        }
        let registry_url = self
            .arkhai_snapshot
            .loaded()
            .and_then(|s| s.config.registry_url.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ARKHAI_REGISTRY_URL.to_owned());
        let (profile, offline, hours) = (
            snap.security_profile,
            snap.offline_session_enforced,
            self.arkhai_router_hours.max(1),
        );
        let msg = format!("Loading live SCM orderbook from {registry_url}…");
        self.spawn_private_cloud_fetch(
            &snap,
            msg,
            async move {
                fetch_live_listings(
                    &registry_url,
                    None,
                    hours,
                    true,
                    profile,
                    offline,
                    chrono::Utc::now(),
                    false,
                )
                .await
                .map_err(|e| e.to_string())
            },
            |this| this.arkhai_orderbook = LiveLoadState::NotLoaded,
            |this, res, _| match res {
                Ok(book) => {
                    let count = book.listings.len();
                    this.arkhai_orderbook = LiveLoadState::Loaded(book);
                    this.status_notice = Some(format!(
                        "Fetched {} from Arkhai SCM registry.",
                        human_plural(count, "listing", "listings")
                    ));
                    this.error_notice = None;
                }
                Err(reason) => {
                    this.arkhai_orderbook = LiveLoadState::Error {
                        reason: reason.clone(),
                    };
                    this.status_notice = None;
                    this.error_notice = Some(format!("Arkhai orderbook fetch failed: {reason}"));
                }
            },
            cx,
        );
    }

    pub(crate) fn run_arkhai_route_intent(&mut self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let req = ComputeIntentRequest {
            workload_label: format!(
                "{} GB compute burst ({} h)",
                self.arkhai_router_vram_gb, self.arkhai_router_hours
            ),
            required_vram_gb: self.arkhai_router_vram_gb,
            hours: self.arkhai_router_hours,
            max_budget_cents: 0,
            prefer_private_weights: self.arkhai_router_private_weights,
            needs_dedicated_vm: self.arkhai_router_dedicated_vm,
            host_ram_gb_override: None,
            security_profile: sess.security_profile,
            offline_session_enforced: sess.offline_session_enforced,
            has_tor_socket: sess.tor_available,
        };
        let rec = route_compute_intent(&req);
        self.status_notice = Some(rec.headline.clone());
        self.arkhai_route = Some(rec);
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn run_arkhai_extract_quotes(
        &mut self,
        sample_fallback: bool,
        cx: &mut Context<Self>,
    ) {
        let raw = self.filter_query.trim();
        let input = if raw.is_empty() && sample_fallback {
            "seller-alpha: 1x H200 $3.10/hr 4h dedicated non-preemptible fees $0.50\nseller-beta: 1x H100 $2.35/hr 4h fixed-term"
        } else {
            raw
        };
        if input.is_empty() {
            return self.fail(
                "Paste a compute quote into the search bar above, or run the local sample scrub.",
                cx,
            );
        }
        match extract_and_scrub_quotes(
            input,
            ArkhaiGpu::H200,
            1,
            self.arkhai_router_hours.max(1),
            chrono::Utc::now(),
            &[],
            &[],
        ) {
            Ok(res) => {
                if res.injection_flagged || res.disclosure_blocked {
                    self.error_notice = Some(
                        "Quote input blocked by local prompt-injection or secret disclosure checks."
                            .into(),
                    );
                    self.status_notice = None;
                } else {
                    self.status_notice = Some(format!(
                        "Scrubbed & extracted {} locally (0 bytes sent).",
                        human_plural(res.rows.len(), "quote", "quotes")
                    ));
                    self.error_notice = None;
                }
                self.arkhai_extraction = Some(res);
                cx.notify();
            }
            Err(err) => self.fail(format!("Quote extraction failed: {err}"), cx),
        }
    }

    pub(crate) fn stage_arkhai_deal(
        &mut self,
        params: ArkhaiDealStageParams,
        cx: &mut Context<Self>,
    ) {
        let ArkhaiDealStageParams {
            reference,
            gpu,
            gpu_count,
            hours,
            hourly_vm_cents,
            fees_cents,
        } = params;
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before staging an Arkhai deal.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let (network, live_broadcast) =
            self.arkhai_snapshot
                .loaded()
                .map_or((ArkhaiNetwork::EthereumMainnet, false), |s| {
                    (
                        s.config.network,
                        s.config.live_mode && s.config.network.live_escrow_supported(),
                    )
                });
        let req = CreateDealRequest {
            reference,
            gpu,
            gpu_count: gpu_count.max(1),
            hours: hours.max(1),
            hourly_vm_cents: hourly_vm_cents.max(1),
            fees_cents,
            arbiter_kind: cloak_core::arkhai::ArbiterKind::HardwareTruthProbe,
            reclaim_deadline_utc: None,
            contract_address: live_broadcast
                .then(|| network.escrow_contract().map(str::to_string))
                .flatten(),
            chain_id: Some(network.chain_id()),
            live_broadcast,
            proposal_source: Some("Cloak Desktop Work".into()),
        };
        let ro_net_downgraded = self
            .arkhai_snapshot
            .loaded()
            .is_some_and(|s| s.config.live_mode && !s.config.network.live_escrow_supported());
        match ArkhaiJournal::open(&data_dir).and_then(|j| j.create_deal(req, chrono::Utc::now())) {
            Ok(deal) => {
                self.arkhai_sub_tab = ArkhaiSubTab::Deals;
                self.load_arkhai_snapshot(cx);
                self.status_notice = Some(if deal.live_broadcast {
                    format!(
                        "Staged {} (Live On-Chain on {}) — open Review & Lock to verify pins.",
                        deal.deal_id,
                        deal.network.label()
                    )
                } else if ro_net_downgraded {
                    format!(
                        "Staged {} (Local Simulation — {} is read-only for escrow) — open Review & Lock.",
                        deal.deal_id,
                        deal.network.label()
                    )
                } else {
                    format!(
                        "Staged {} (Local Simulation) — open Review & Lock to authorize.",
                        deal.deal_id
                    )
                });
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not stage Arkhai deal: {err}"), cx),
        }
    }

    pub(crate) fn open_arkhai_deal_drawer(
        &mut self,
        deal: &AlkahestDeal,
        op_id: &'static str,
        cx: &mut Context<Self>,
    ) {
        let mut row = WorkItemRow::from_arkhai_deal(deal);
        row.proposal_operation_id = Some(op_id.into());
        self.open_proposal_for_row(&row, cx);
    }

    pub(crate) fn open_arkhai_proposal_drawer(
        &mut self,
        prop: &AgentDealProposal,
        cx: &mut Context<Self>,
    ) {
        let row = WorkItemRow::from_arkhai_proposal(prop);
        self.open_proposal_for_row(&row, cx);
    }

    fn execute_arkhai_approved_drawer(
        &mut self,
        drawer_snap: &WorkProposalDrawer,
        cx: &mut Context<Self>,
    ) {
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let now = chrono::Utc::now();
        let Ok(journal) = ArkhaiJournal::open(&data_dir) else {
            return self.fail("Could not open Arkhai journal.", cx);
        };
        match drawer_snap.operation_id.as_str() {
            "arkhai.approve_agent_proposal.v3" => {
                match journal.resolve_proposal(&drawer_snap.row_id, true, now) {
                    Ok((_, deal)) => {
                        let deal_note = deal
                            .map(|d| {
                                format!("Staged deal {} as Demand (no funds locked).", d.deal_id)
                            })
                            .unwrap_or_else(|| "Proposal approved.".into());
                        if let Some(d) = self.proposal_drawer.as_mut() {
                            d.outcome_status = Some(deal_note.clone());
                        }
                        self.load_arkhai_snapshot(cx);
                        self.status_notice = Some(deal_note);
                        cx.notify();
                    }
                    Err(err) => self.fail(format!("Proposal approval failed: {err}"), cx),
                }
            }
            "arkhai.erc7730_lock.v3" => {
                let Ok(deal) = journal.get_deal(&drawer_snap.row_id) else {
                    return self.fail("Arkhai deal not found in local journal.", cx);
                };
                if deal.live_broadcast {
                    if is_arkhai_deal_in_flight(&deal) {
                        return self.fail(
                            "A live approval or escrow transaction is already in flight for this deal.",
                            cx,
                        );
                    }
                    if deal.stage != AlkahestStage::Demand {
                        return self.fail("Live escrow lock requires Demand stage.", cx);
                    }
                    if deal.approve_tx_hash.is_some()
                        || deal.escrow_tx_hash.is_some()
                        || deal.escrow_uid.is_some()
                    {
                        return self.fail(
                            "Live approval or escrow transaction is already recorded for this deal.",
                            cx,
                        );
                    }
                    let cid = deal.network.chain_id();
                    let addr = deal
                        .escrow_contract
                        .as_deref()
                        .or_else(|| deal.network.escrow_contract())
                        .unwrap_or("");
                    if let Err(err) = verify_arkhai_contract(cid, addr, true) {
                        return self.fail(format!("Live contract pin check refused: {err}"), cx);
                    }
                    let deadline_ok =
                        chrono::DateTime::parse_from_rfc3339(&deal.terms.reclaim_deadline_utc)
                            .ok()
                            .is_some_and(|dl| now < dl.with_timezone(&chrono::Utc));
                    if !deadline_ok {
                        return self.fail(
                            "Deal reclaim deadline has already passed; re-stage fresh terms.",
                            cx,
                        );
                    }
                    if deal.step_a_approved_at_utc.is_none()
                        && let Err(err) = journal.approve_step_a(
                            &deal.deal_id,
                            &deal.terms.approval_digest_a,
                            now,
                        )
                    {
                        return self.fail(format!("Step A binding failed: {err}"), cx);
                    }
                    let msg = format!(
                        "Verified ERC-7730 pin on {} & recorded Step A for {}. \
                         On-chain ERC-20 broadcast requires hardware/EOA signing.",
                        deal.network.label(),
                        deal.deal_id
                    );
                    if let Some(d) = self.proposal_drawer.as_mut() {
                        d.outcome_status = Some(msg.clone());
                    }
                    self.load_arkhai_snapshot(cx);
                    self.status_notice = Some(msg);
                    cx.notify();
                } else {
                    let step_a = if deal.step_a_approved_at_utc.is_none() {
                        journal.approve_step_a(&deal.deal_id, &deal.terms.approval_digest_a, now)
                    } else {
                        Ok(deal.clone())
                    };
                    match step_a.and_then(|d| {
                        journal.approve_step_b(
                            &d.deal_id,
                            &d.terms.approval_digest_b,
                            true,
                            false,
                            now,
                        )
                    }) {
                        Ok(locked) => {
                            let msg = format!(
                                "Locked simulation escrow {} ({} · {}).",
                                locked.deal_id,
                                format_usd_cents(locked.terms.total_cents),
                                arkhai_stage_label(locked.stage)
                            );
                            if let Some(d) = self.proposal_drawer.as_mut() {
                                d.outcome_status = Some(msg.clone());
                            }
                            self.load_arkhai_snapshot(cx);
                            self.status_notice = Some(msg);
                            cx.notify();
                        }
                        Err(err) => self.fail(format!("Escrow lock failed: {err}"), cx),
                    }
                }
            }
            "arkhai.erc7730_reclaim.v3" => {
                let Ok(deal) = journal.get_deal(&drawer_snap.row_id) else {
                    return self.fail("Arkhai deal not found in local journal.", cx);
                };
                if deal.live_broadcast {
                    if is_arkhai_deal_in_flight(&deal) {
                        return self.fail(
                            "A live reclaim transaction is already pending for this deal.",
                            cx,
                        );
                    }
                    if !matches!(
                        deal.stage,
                        AlkahestStage::Reclaimable | AlkahestStage::Disputed
                    ) {
                        return self
                            .fail("Live reclaim requires Reclaimable or Disputed stage.", cx);
                    }
                    let cid = deal.network.chain_id();
                    let addr = deal
                        .escrow_contract
                        .as_deref()
                        .or_else(|| deal.network.escrow_contract())
                        .unwrap_or("");
                    if let Err(err) = verify_arkhai_contract(cid, addr, true) {
                        return self.fail(
                            format!("Live reclaim contract pin check refused: {err}"),
                            cx,
                        );
                    }
                    let Ok(dl) =
                        chrono::DateTime::parse_from_rfc3339(&deal.terms.reclaim_deadline_utc)
                    else {
                        return self.fail("Invalid reclaimDeadlineUtc on live deal.", cx);
                    };
                    if now < dl.with_timezone(&chrono::Utc) {
                        return self.fail(
                            format!(
                                "On-chain reclaim unlocks after {} UTC (reclaiming early reverts on-chain).",
                                deal.terms.reclaim_deadline_utc
                            ),
                            cx,
                        );
                    }
                    if deal
                        .escrow_uid
                        .as_deref()
                        .is_none_or(|u| u.trim().is_empty())
                    {
                        return self.fail(
                            "Missing on-chain escrowUid. Confirm the escrow receipt first.",
                            cx,
                        );
                    }
                    let msg = format!(
                        "Live reclaim preconditions verified for {} on {}. Submit on-chain reclaim via dedicated EOA wallet signer.",
                        deal.deal_id,
                        deal.network.label()
                    );
                    if let Some(d) = self.proposal_drawer.as_mut() {
                        d.outcome_status = Some(msg.clone());
                    }
                    self.status_notice = Some(msg);
                    self.error_notice = None;
                    cx.notify();
                } else {
                    match journal.settle_or_reclaim(&deal.deal_id, "reclaim", now) {
                        Ok(reclaimed) => {
                            let msg = format!(
                                "Reclaimed simulation escrow {} (100% cap recovered).",
                                reclaimed.deal_id
                            );
                            if let Some(d) = self.proposal_drawer.as_mut() {
                                d.outcome_status = Some(msg.clone());
                            }
                            self.load_arkhai_snapshot(cx);
                            self.status_notice = Some(msg);
                            cx.notify();
                        }
                        Err(err) => self.fail(format!("Escrow reclaim failed: {err}"), cx),
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn verify_arkhai_deal_hardware(&mut self, deal_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before running hardware verification.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let Ok(journal) = ArkhaiJournal::open(&data_dir) else {
            return self.fail("Could not open Arkhai journal.", cx);
        };
        let Ok(deal) = journal.get_deal(deal_id) else {
            return self.fail("Deal not found.", cx);
        };
        let raw = self.filter_query.trim();
        if raw.is_empty() {
            let hint = if deal.terms.gpu_count > 1 {
                format!(
                    "Paste {} nvidia-smi GPU lines separated by ';' \
                     (e.g. 'NVIDIA {}, {} GiB, ECC Enabled; ...') in the bar above before verifying.",
                    deal.terms.gpu_count,
                    deal.terms.gpu.as_str(),
                    deal.terms.gpu.expected_min_vram_gb()
                )
            } else {
                format!(
                    "Paste nvidia-smi output (e.g. 'NVIDIA {}, {} GiB, ECC Enabled') in the bar above before verifying hardware.",
                    deal.terms.gpu.as_str(),
                    deal.terms.gpu.expected_min_vram_gb()
                )
            };
            return self.fail(hint, cx);
        }
        let normalized_raw = if !raw.contains('\n') && raw.contains(';') {
            raw.replace(';', "\n")
        } else {
            raw.to_owned()
        };
        let probe = HardwareProbeInput {
            raw_text: Some(normalized_raw),
            ..HardwareProbeInput::default()
        };
        match journal.record_hardware_probe(deal_id, &probe, chrono::Utc::now()) {
            Ok(updated) => {
                let passed = updated.hardware_report.as_ref().is_some_and(|r| r.passed);
                self.load_arkhai_snapshot(cx);
                self.status_notice = Some(format!(
                    "Hardware Truth for {}: {} ({}).",
                    updated.deal_id,
                    if passed { "PASS" } else { "DISPUTED" },
                    arkhai_stage_label(updated.stage)
                ));
                cx.notify();
            }
            Err(err) => self.fail(format!("Hardware probe failed: {err}"), cx),
        }
    }

    pub(crate) fn settle_arkhai_simulation_deal(&mut self, deal_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before settling an Arkhai deal.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match ArkhaiJournal::open(&data_dir)
            .and_then(|j| j.settle_or_reclaim(deal_id, "settle", chrono::Utc::now()))
        {
            Ok(done) => {
                self.load_arkhai_snapshot(cx);
                self.status_notice = Some(format!("Settled simulation deal {}.", done.deal_id));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not settle deal: {err}"), cx),
        }
    }

    pub(crate) fn inspect_arkhai_deal_plan(&mut self, deal: &AlkahestDeal, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let posture = evaluate_arkhai_network_posture(
            sess.security_profile,
            sess.offline_session_enforced,
            sess.tor_available,
        );
        let node = build_ephemeral_node_spec(deal, "Qwen/Qwen3-32B-FP8", "vllm", &posture);
        let plan_note = build_shielded_funding_plan(deal)
            .map(|p| format!("{} · {}", p.privacy_rail, p.ephemeral_buyer_note))
            .unwrap_or_else(|e| e.to_string());
        self.status_notice = Some(format!(
            "{}: {} ({}) · {}",
            deal.deal_id, node.engine, node.transport, plan_note
        ));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn dismiss_arkhai_deal(&mut self, deal_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before dismissing an Arkhai deal.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match ArkhaiJournal::open(&data_dir).and_then(|j| j.dismiss_deal(deal_id)) {
            Ok(_) => {
                self.load_arkhai_snapshot(cx);
                self.status_notice = Some(format!("Dismissed unstaged deal {deal_id}."));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not dismiss deal: {err}"), cx),
        }
    }

    pub(crate) fn arm_clear_arkhai_deals(&mut self, armed: bool, cx: &mut Context<Self>) {
        self.arkhai_confirming_clear_deals = armed;
        cx.notify();
    }

    pub(crate) fn confirm_clear_arkhai_deals(&mut self, cx: &mut Context<Self>) {
        if !self.arkhai_confirming_clear_deals {
            return;
        }
        if self.session.read(cx).locked {
            self.arkhai_confirming_clear_deals = false;
            return self.fail("Unlock Cloak before clearing the Arkhai journal.", cx);
        }
        if self
            .arkhai_snapshot
            .loaded()
            .is_some_and(|s| s.action_graph.in_flight_tx_count > 0)
        {
            self.arkhai_confirming_clear_deals = false;
            return self.fail(
                "Cannot clear Arkhai journal while on-chain transactions are in flight.",
                cx,
            );
        }
        let Some(data_dir) = self.data_dir() else {
            self.arkhai_confirming_clear_deals = false;
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = self.session.read(cx).clone();
        let posture = evaluate_arkhai_network_posture(
            sess.security_profile,
            sess.offline_session_enforced,
            sess.tor_available,
        );
        match ArkhaiJournal::open(&data_dir).and_then(|j| j.snapshot(posture, chrono::Utc::now())) {
            Ok(live) if live.action_graph.in_flight_tx_count > 0 => {
                self.arkhai_confirming_clear_deals = false;
                self.arkhai_snapshot = LiveLoadState::Loaded(live);
                self.sync_tab_rows(WorkTabId::Arkhai);
                return self.fail(
                    "Cannot clear Arkhai journal while on-chain transactions are in flight.",
                    cx,
                );
            }
            Err(err) => {
                self.arkhai_confirming_clear_deals = false;
                return self.fail(
                    format!("Could not verify Arkhai journal before clear: {err}"),
                    cx,
                );
            }
            Ok(_) => {}
        }
        self.arkhai_confirming_clear_deals = false;
        match ArkhaiJournal::open(&data_dir).and_then(|j| j.clear_journal()) {
            Ok(()) => {
                clear_live_orderbook_cache();
                self.arkhai_orderbook = LiveLoadState::NotLoaded;
                self.load_arkhai_snapshot(cx);
                self.status_notice = Some("Cleared local Arkhai deals and proposals.".into());
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not clear Arkhai journal: {err}"), cx),
        }
    }

    pub(crate) fn reject_arkhai_proposal(&mut self, proposal_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before rejecting an agent proposal.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match ArkhaiJournal::open(&data_dir)
            .and_then(|j| j.resolve_proposal(proposal_id, false, chrono::Utc::now()))
        {
            Ok((prop, _)) => {
                self.load_arkhai_snapshot(cx);
                self.status_notice = Some(format!("Rejected proposal {}.", prop.proposal_id));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not reject proposal: {err}"), cx),
        }
    }

    /// Strictly read-only Bio & Molecule + marimo Notebook loader (zero disk writes).
    pub(crate) fn load_bio_state(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.data_dir() else {
            self.bio_state = LiveLoadState::Error {
                reason: "Profile data directory is unavailable.".into(),
            };
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let load = || -> Result<BioLocalReadout, String> {
            let nb_svc = NotebookService::open_live(&data_dir).map_err(|e| e.to_string())?;
            let notebooks = nb_svc.list().to_vec();
            let hub_config = load_hub_config(&data_dir);
            let sci_dir = data_dir.join("science");
            let runtime_config: ScienceRuntimeConfig =
                read_bounded_json(&sci_dir.join("config.json"), 1024 * 1024)
                    .map_err(|e| format!("science/config.json: {e}"))?
                    .unwrap_or_default();
            let sci_ctrl = ScienceController::open(&data_dir).map_err(|e| e.to_string())?;
            let identities = sci_ctrl.identities();
            let ops = ScienceOpJournal::open_live(&data_dir)
                .map_err(|e| e.to_string())?
                .list()
                .to_vec();
            let local_labs: Vec<serde_json::Value> =
                read_bounded_json(&sci_dir.join("local-labs.json"), 2 * 1024 * 1024)
                    .map_err(|e| format!("science/local-labs.json: {e}"))?
                    .unwrap_or_default();
            let drafts: Vec<serde_json::Value> =
                read_bounded_json(&sci_dir.join("openlabs-drafts.json"), 2 * 1024 * 1024)
                    .map_err(|e| format!("science/openlabs-drafts.json: {e}"))?
                    .unwrap_or_default();
            let cached: Vec<serde_json::Value> =
                read_bounded_json(&sci_dir.join("research-cache.json"), 2 * 1024 * 1024)
                    .map_err(|e| format!("science/research-cache.json: {e}"))?
                    .unwrap_or_default();
            Ok(BioLocalReadout {
                notebooks,
                hub_config,
                identities,
                operations: ops,
                local_labs_count: local_labs.len(),
                openlabs_drafts_count: drafts.len(),
                cached_research_count: cached.len(),
                runtime_config,
            })
        };
        match load() {
            Ok(ro) => {
                let (nbs, ops) = (ro.notebooks.len(), ro.operations.len());
                self.bio_state = LiveLoadState::Loaded(ro);
                self.sync_tab_rows(WorkTabId::Bio);
                self.status_notice = Some(format!(
                    "Loaded Bio & Molecule local state ({}, {}).",
                    human_plural(nbs, "notebook", "notebooks"),
                    human_plural(ops, "science op", "science ops")
                ));
                self.error_notice = None;
            }
            Err(reason) => {
                self.bio_state = LiveLoadState::Error {
                    reason: reason.clone(),
                };
                self.status_notice = None;
                self.error_notice = Some(format!("Bio & Molecule load failed: {reason}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn evaluate_bio_gate(&self, sess: &AppSession) -> ScienceNetworkGate {
        let (tor_port, tor_unix) = self.live_managed_tor_endpoint();
        let (privacy_prof, require_tor, allow_anon) = match self.bio_state.loaded() {
            Some(b) => (
                b.runtime_config.privacy_profile,
                b.runtime_config.require_tor,
                b.runtime_config.allow_anon_public_reads,
            ),
            None => (SciencePrivacyProfile::LocalOnly, false, false),
        };
        ScienceNetworkGate::evaluate(
            sess.security_profile,
            sess.offline_session_enforced,
            privacy_prof,
            require_tor,
            sess.tor_available.then_some(tor_port).flatten(),
            sess.tor_available.then_some(tor_unix.as_deref()).flatten(),
            allow_anon,
        )
    }

    /// Pure in-memory template preview — zero disk writes.
    pub(crate) fn preview_bio_template(
        &mut self,
        kind: NotebookTemplateKind,
        cx: &mut Context<Self>,
    ) {
        let deps = kind.dependencies();
        let cells = build_template_cells(kind);
        let source = render_marimo_source(kind.default_title(), &deps, &cells);
        let wasm = check_wasm_compatibility(&deps, &source);
        let excerpt: String = source.lines().take(6).collect::<Vec<_>>().join(" | ");
        let wasm_note = if wasm.compatible {
            "Pure Python stdlib (WASM compatible)".into()
        } else {
            format!(
                "Native Python required ({})",
                wasm.incompatible_packages.join(", ")
            )
        };
        self.bio_template_preview = Some(BioTemplatePreview {
            title: kind.default_title().into(),
            cell_count: cells.len(),
            byte_len: source.len(),
            wasm_compatible: wasm.compatible,
            wasm_note,
            source_excerpt: excerpt,
        });
        self.status_notice = Some(format!(
            "Previewed {} in memory (0 bytes written to disk).",
            kind.default_title()
        ));
        self.error_notice = None;
        cx.notify();
    }

    /// Explicit click-only staging of a real `0600` marimo `.py` notebook via `NotebookService`.
    pub(crate) fn stage_bio_template_notebook(
        &mut self,
        kind: NotebookTemplateKind,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before staging a local notebook.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match NotebookService::open_live(&data_dir)
            .and_then(|mut svc| svc.create_from_template(kind, None))
        {
            Ok(doc) => {
                self.load_bio_state(cx);
                self.status_notice = Some(format!(
                    "Staged local marimo notebook '{}' ({}) with Network: Off.",
                    doc.title, doc.document_id
                ));
                self.error_notice = None;
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not stage notebook: {err}"), cx),
        }
    }

    /// Strictly side-effect-free Pearl loader (zero disk writes or quarantine mutations on read).
    pub(crate) fn load_pearl_state(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.data_dir() else {
            self.pearl_state = LiveLoadState::Error {
                reason: "Profile data directory is unavailable.".into(),
            };
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = self.session.read(cx).clone();
        let port = self.host_readonly.read(cx).host.door_port;
        let now = chrono::Utc::now();
        let path = pearl_state_path(&data_dir);
        let parsed = match read_bounded_json::<PearlPersistedState>(&path, 4 * 1024 * 1024) {
            Ok(v) => v,
            Err(err) => {
                let reason = format!("Could not parse pearl_state.json: {err}");
                self.pearl_state = LiveLoadState::Error {
                    reason: reason.clone(),
                };
                return self.fail(reason, cx);
            }
        };
        let state_file_exists = parsed.is_some();
        let (persisted, spend) = match parsed {
            Some(mut st) => {
                st.sync_daily_spend_for_day(now);
                let sp = pearl_active_spend_summary(&data_dir, now);
                (st, sp)
            }
            None => {
                let mut st = PearlPersistedState::default();
                st.sync_daily_spend_for_day(now);
                let sp = PearlSpendSummary {
                    utc_day: pearl_utc_day(now),
                    settled_today_micro_usd: 0,
                    in_flight_reserved_micro_usd: 0,
                    effective_today_micro_usd: 0,
                    active_turns: 0,
                    daily_spend: st.daily_spend.clone(),
                };
                (st, sp)
            }
        };
        let has_api_key = has_stored_pearl_api_key(&data_dir);
        let ctx = PearlMcpDispatchContext {
            data_dir: &data_dir,
            security_profile: sess.security_profile,
            has_api_key,
            is_remote_lease: false,
            offline_session_enforced: sess.offline_session_enforced,
            tor_running: sess.tor_available,
        };
        let ready_val = evaluate_pearl_readiness(&ctx, &persisted, now);
        let home_dir = self.user_home_dir(&data_dir);
        let door_base = format!("http://127.0.0.1:{port}");
        let openai_base = format!("{door_base}/v1");
        let detected_tools =
            LocalToolDetector::detect_installed(&home_dir, &door_base, &openai_base, None, true);
        let receipt_count = persisted.recent_receipts.len();
        let mut ro = PearlLocalReadout {
            persisted,
            spend,
            has_api_key,
            readiness_state: String::new(),
            readiness_summary: String::new(),
            readiness_next_step: String::new(),
            blocker_count: 0,
            detected_tools,
            state_file_exists,
        };
        apply_pearl_readiness_json(&mut ro, &ready_val);
        self.pearl_state = LiveLoadState::Loaded(ro);
        self.sync_tab_rows(WorkTabId::Pearl);
        self.status_notice = Some(format!(
            "Loaded Pearl durable spend & settings ({} on disk).",
            human_plural(receipt_count, "receipt", "receipts")
        ));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn set_pearl_residency(&mut self, res: PearlResidency, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before changing Pearl residency.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let validated_custom = if res == PearlResidency::EnterpriseCustom {
            let candidate = self.filter_query.trim();
            let raw = if !candidate.is_empty() {
                candidate.to_owned()
            } else {
                self.pearl_state
                    .loaded()
                    .and_then(|p| p.persisted.profile.custom_base_url.clone())
                    .unwrap_or_default()
            };
            match validate_custom_base_url(&raw) {
                Ok(clean) => Some(clean),
                Err(err) => {
                    return self.fail(
                        format!(
                            "Enterprise Custom URL rejected ({err}). Enter a public https:// endpoint in the input bar above first."
                        ),
                        cx,
                    );
                }
            }
        } else {
            None
        };
        match mutate_pearl_state(&data_dir, |st| {
            st.profile.residency = res;
            if let Some(url) = validated_custom.clone() {
                st.profile.custom_base_url = Some(url);
            }
            Ok(())
        }) {
            Ok(()) => {
                self.load_pearl_state(cx);
                self.status_notice = Some(format!("Persisted Pearl residency: {}.", res.label()));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not save Pearl residency: {err}"), cx),
        }
    }

    pub(crate) fn toggle_pearl_via_tor(&mut self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before changing Pearl routing.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match mutate_pearl_state(&data_dir, |st| {
            st.profile.via_tor = !st.profile.via_tor;
            Ok(st.profile.via_tor)
        }) {
            Ok(via_tor) => {
                self.load_pearl_state(cx);
                self.status_notice = Some(format!(
                    "Pearl transport saved: {}.",
                    if via_tor {
                        "Tor SOCKS5"
                    } else {
                        "Direct HTTPS"
                    }
                ));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not save Pearl Tor setting: {err}"), cx),
        }
    }

    pub(crate) fn clear_pearl_ui_receipts(&mut self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before clearing displayed Pearl receipts.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        match clear_pearl_receipts_preserving_spend(&data_dir, chrono::Utc::now()) {
            Ok((removed, _)) => {
                self.load_pearl_state(cx);
                self.status_notice = Some(format!(
                    "Cleared {} displayed Pearl receipt(s); durable UTC daily spend preserved on disk.",
                    removed
                ));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not clear Pearl receipts: {err}"), cx),
        }
    }

    #[cfg(any(debug_assertions, feature = "fixture-pilot"))]
    pub(crate) fn record_pearl_preview_usage(&mut self, micro_usd: u64, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before recording Pearl preview usage.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let profile = self
            .pearl_state
            .loaded()
            .map(|p| p.persisted.profile.clone())
            .unwrap_or_default();
        let host = profile
            .resolved_base_url()
            .unwrap_or_else(|_| cloak_core::pearl::PEARL_GLOBAL_BASE_URL.into());
        let receipt = PearlUsageReceipt::new_redacted(
            &profile,
            PearlReceiptInput {
                endpoint_host: &host,
                model_id: "pearl-dev-preview",
                estimated_micro_usd: Some(micro_usd),
                status: "preview_recorded",
                raw_summary: "Dev/fixture durable spend verification receipt",
                ..PearlReceiptInput::default()
            },
        );
        match record_pearl_receipt_durable(&data_dir, receipt, 0, chrono::Utc::now()) {
            Ok(_) => {
                self.load_pearl_state(cx);
                self.status_notice = Some(format!(
                    "Recorded {} into durable Pearl UTC daily spend ledger on disk.",
                    cloak_ui_kit::format_usd_micros(micro_usd)
                ));
                cx.notify();
            }
            Err(err) => self.fail(format!("Could not persist Pearl preview usage: {err}"), cx),
        }
    }

    /// Strictly read-only POIDH loader (zero disk writes on blank or corrupt profiles).
    pub(crate) fn load_poidh_state(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.data_dir() else {
            self.poidh_state = LiveLoadState::Error {
                reason: "Profile data directory is unavailable.".into(),
            };
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let load = || -> Result<PoidhLocalReadout, String> {
            let poidh_dir = data_dir.join("poidh");
            let pin_path = poidh_dir.join("pinning.seal");
            let pinning = if std::fs::symlink_metadata(&pin_path).is_ok() {
                reject_symlink_path(&pin_path).map_err(|e| format!("poidh/pinning.seal: {e}"))?;
                pin_path.is_file().then(|| poidh_pinning_status(&data_dir))
            } else {
                None
            };
            let wallet_path = poidh_dir.join("wallet.seal");
            let wallet = if std::fs::symlink_metadata(&wallet_path).is_ok() {
                reject_symlink_path(&wallet_path).map_err(|e| format!("poidh/wallet.seal: {e}"))?;
                wallet_path
                    .is_file()
                    .then(|| poidh_wallet_status(&data_dir))
            } else {
                None
            };
            let ops: Vec<PoidhOpRecord> =
                read_bounded_json(&poidh_dir.join("ops.json"), 4 * 1024 * 1024)
                    .map_err(|e| format!("poidh/ops.json: {e}"))?
                    .unwrap_or_default();
            let drafts: Vec<PoidhLocalDraft> =
                read_bounded_json(&poidh_dir.join("drafts.json"), 1024 * 1024)
                    .map_err(|e| format!("poidh/drafts.json: {e}"))?
                    .unwrap_or_default();
            Ok(PoidhLocalReadout {
                registry: poidh_v3_contract_registry(),
                pinning,
                wallet,
                ops,
                drafts,
            })
        };
        match load() {
            Ok(ro) => {
                let (ops, drafts) = (ro.ops.len(), ro.drafts.len());
                self.poidh_state = LiveLoadState::Loaded(ro);
                self.sync_tab_rows(WorkTabId::Poidh);
                self.status_notice = Some(format!(
                    "Loaded POIDH v3 local state ({}, {}).",
                    human_plural(ops, "op", "ops"),
                    human_plural(drafts, "draft", "drafts")
                ));
                self.error_notice = None;
            }
            Err(reason) => {
                self.poidh_state = LiveLoadState::Error {
                    reason: reason.clone(),
                };
                self.status_notice = None;
                self.error_notice = Some(format!("POIDH local state error: {reason}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn check_poidh_input(&mut self, cx: &mut Context<Self>) {
        let raw = self.filter_query.trim();
        if raw.is_empty() {
            return self.fail(
                "Enter a https://poidh.xyz/<net>/bounty/<id> link or https:///ipfs:// proof URL above.",
                cx,
            );
        }
        let lower = raw.to_ascii_lowercase();
        let is_poidh_link = lower.starts_with("https://poidh.xyz/")
            || lower.starts_with("http://poidh.xyz/")
            || lower.starts_with("poidh.xyz/");
        let msg = if is_poidh_link {
            let normalized = if let Some(rest) = raw
                .get(..18)
                .filter(|p| p.eq_ignore_ascii_case("https://poidh.xyz/"))
                .and_then(|_| raw.get(18..))
            {
                format!("https://poidh.xyz/{rest}")
            } else {
                raw.to_owned()
            };
            match PoidhCanonicalId::parse_link(&normalized) {
                Ok(id) => format!(
                    "Verified POIDH v3 link: {} #{} (contract ID {}, {}).",
                    id.network.display_name(),
                    id.number,
                    id.contract_id,
                    id.contract_address
                ),
                Err(err) => {
                    self.poidh_preflight_note = Some((false, format!("Rejected: {err}")));
                    return self.fail(err.to_string(), cx);
                }
            }
        } else {
            match validate_proof_url(raw) {
                Ok(rep) => format!(
                    "Proof URI valid ({}): {} {}",
                    rep.scheme,
                    rep.normalized_url,
                    rep.warnings.join(" ")
                ),
                Err(err) => {
                    self.poidh_preflight_note = Some((false, format!("Rejected: {err}")));
                    return self.fail(err.to_string(), cx);
                }
            }
        };
        self.poidh_preflight_note = Some((true, msg.clone()));
        self.status_notice = Some(msg);
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn fetch_poidh_feed(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before fetching live POIDH bounties.", cx);
        }
        let tor_proxy = self.live_tor_proxy_uri(snap.tor_available);
        let egress = evaluate_poidh_egress(
            snap.security_profile,
            snap.offline_session_enforced,
            self.poidh_via_tor,
            tor_proxy.as_deref(),
        );
        if !egress.allowed {
            return self.fail(
                egress
                    .reason
                    .unwrap_or_else(|| "POIDH feed blocked by privacy posture.".into()),
                cx,
            );
        }
        let filter = PoidhFeedFilter {
            query: (!self.filter_query.trim().is_empty()).then(|| self.filter_query.trim().into()),
            limit: Some(30),
            ..PoidhFeedFilter::default()
        };
        let policy = PoidhRpcPolicy {
            profile: snap.security_profile,
            offline: snap.offline_session_enforced,
            prefer_tor: self.poidh_via_tor,
            tor_socks_proxy: tor_proxy,
            rpc_url_override: None,
            allow_loopback_rpc_for_test: false,
        };
        self.spawn_private_cloud_fetch(
            &snap,
            "Loading live POIDH v3 bounties…".into(),
            async move {
                fetch_poidh_bounties_feed(&filter, &policy)
                    .await
                    .map_err(|e| e.to_string())
            },
            |this| {
                this.poidh_feed = LiveLoadState::NotLoaded;
                this.sync_tab_rows(WorkTabId::Poidh);
            },
            |this, res, _| match res {
                Ok(feed) => {
                    let count = feed.items.len();
                    this.poidh_feed = LiveLoadState::Loaded(feed);
                    this.sync_tab_rows(WorkTabId::Poidh);
                    this.status_notice = Some(format!(
                        "Loaded {} from poidh.xyz.",
                        human_plural(count, "v3 bounty", "v3 bounties")
                    ));
                    this.error_notice = None;
                }
                Err(reason) => {
                    this.poidh_feed = LiveLoadState::Error {
                        reason: reason.clone(),
                    };
                    this.status_notice = None;
                    this.error_notice = Some(format!("POIDH feed failed: {reason}"));
                }
            },
            cx,
        );
    }

    /// Strictly side-effect-free IMD disk cache, quarantine, watchlist & proposal loader
    /// (zero disk writes, lock files, or corrupt-file quarantining on read).
    pub(crate) fn load_imd_state(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.data_dir() else {
            self.imd_state = LiveLoadState::Error {
                reason: "Profile data directory is unavailable.".into(),
            };
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = self.session.read(cx).clone();
        let tor_proxy = self.live_tor_proxy_uri(sess.tor_available);
        let load = || -> Result<ImdLocalReadout, String> {
            let imd_dir = data_dir.join("imd");
            let watchlist: Vec<ImdWatchEntry> =
                read_bounded_json(&imd_dir.join("watchlist.json"), 1024 * 1024)
                    .map_err(|e| format!("imd/watchlist.json: {e}"))?
                    .unwrap_or_default();
            let cache: ImdCacheFile =
                read_bounded_json(&imd_dir.join("cache.json"), 4 * 1024 * 1024)
                    .map_err(|e| format!("imd/cache.json: {e}"))?
                    .unwrap_or_default();
            let journal: ImdJournalState =
                read_bounded_json(&imd_dir.join("journal.json"), 4 * 1024 * 1024)
                    .map_err(|e| format!("imd/journal.json: {e}"))?
                    .unwrap_or_default();
            let prop_file: ImdProposalsFile =
                read_bounded_json(&imd_dir.join("proposals.json"), 2 * 1024 * 1024)
                    .map_err(|e| format!("imd/proposals.json: {e}"))?
                    .unwrap_or_default();
            let wallet_path = imd_dir.join("wallet.seal");
            let wallet_seal_present = if std::fs::symlink_metadata(&wallet_path).is_ok() {
                reject_symlink_path(&wallet_path).map_err(|e| format!("imd/wallet.seal: {e}"))?;
                std::fs::symlink_metadata(&wallet_path).is_ok_and(|m| m.file_type().is_file())
            } else {
                false
            };
            let q_dir = imd_dir.join("quarantine");
            let mut quarantined_items: Vec<(String, u64)> = Vec::new();
            if std::fs::symlink_metadata(&q_dir).is_ok() {
                reject_symlink_path(&q_dir).map_err(|e| format!("imd/quarantine: {e}"))?;
                if q_dir.is_dir()
                    && let Ok(rd) = std::fs::read_dir(&q_dir)
                {
                    for entry in rd.flatten() {
                        if let Ok(meta) = std::fs::symlink_metadata(entry.path())
                            && (meta.file_type().is_file() || meta.file_type().is_dir())
                        {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            quarantined_items.push((name, meta.len()));
                        }
                    }
                    quarantined_items.sort_by(|a, b| a.0.cmp(&b.0));
                    quarantined_items.truncate(64);
                }
            }
            let policy = ImdPolicyInput {
                security_profile: sess.security_profile,
                offline_session_enforced: sess.offline_session_enforced,
                via_tor: self.imd_via_tor,
                tor_socks_proxy: tor_proxy.clone(),
            };
            let capabilities = policy.to_network_policy().capabilities(None, &[]);
            Ok(ImdLocalReadout {
                watchlist,
                cached_pages: cache.pages,
                journal,
                proposals: prop_file.proposals,
                wallet_seal_present,
                quarantined_items,
                capabilities,
            })
        };
        match load() {
            Ok(ro) => {
                let (cached, q_cnt) = (ro.cached_pages.len(), ro.quarantined_items.len());
                self.imd_state = LiveLoadState::Loaded(ro);
                self.sync_tab_rows(WorkTabId::Imd);
                self.status_notice = Some(format!(
                    "Loaded IMD local cache ({}, {} quarantined).",
                    human_plural(cached, "cached route", "cached routes"),
                    q_cnt
                ));
                self.error_notice = None;
            }
            Err(reason) => {
                self.imd_state = LiveLoadState::Error {
                    reason: reason.clone(),
                };
                self.status_notice = None;
                self.error_notice = Some(format!("IMD local state error: {reason}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn check_imd_draft_disclosure(&mut self, cx: &mut Context<Self>) {
        let brief = self.filter_query.trim();
        if brief.is_empty() {
            return self.fail(
                "Enter a short public IMD brief in the input bar above to run local disclosure scan.",
                cx,
            );
        }
        match ImdController::check_draft_disclosure("report", brief, None, &[], &[]) {
            Ok(rep) => {
                if rep.disclosure_scan.passed {
                    let verdict = format!(
                        "Disclosure check passed (token {}). {}",
                        end_truncate(&rep.draft_check_token, 12),
                        rep.boundary_notice
                    );
                    self.imd_draft_note = Some((true, verdict.clone()));
                    self.status_notice = Some(verdict);
                    self.error_notice = None;
                } else {
                    let verdict = format!(
                        "Disclosure check blocked {} finding(s) — nothing sent.",
                        rep.disclosure_scan.findings.len()
                    );
                    self.imd_draft_note = Some((false, verdict.clone()));
                    self.status_notice = None;
                    self.error_notice = Some(verdict);
                }
                cx.notify();
            }
            Err(err) => self.fail(err, cx),
        }
    }

    pub(crate) fn fetch_imd_public_route(&mut self, route: ImdRoute, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before fetching live IMD swarm status.", cx);
        }
        let Some(data_dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let tor_proxy = self.live_tor_proxy_uri(snap.tor_available);
        let policy = ImdPolicyInput {
            security_profile: snap.security_profile,
            offline_session_enforced: snap.offline_session_enforced,
            via_tor: self.imd_via_tor,
            tor_socks_proxy: tor_proxy,
        };
        if let Err(err) = policy.to_network_policy().check_allowed() {
            return self.fail(err.to_string(), cx);
        }
        let req_id = format!(
            "gpui-imd-{}-{}",
            self.fetch_token.generation.saturating_add(1),
            self.fetch_token.revision.saturating_add(1)
        );
        let cancel_id = req_id.clone();
        let msg = format!("Loading live IMD {} snapshot…", route.cache_key());
        self.spawn_private_cloud_fetch_with_abort(
            PrivateCloudFetchMeta {
                snap: &snap,
                loading_msg: msg,
                extra_abort: Some(Box::new(move || ImdController::cancel(&cancel_id))),
            },
            async move {
                ImdController::inspect_or_cached(&data_dir, &route, &policy, Some(&req_id))
                    .await
                    .map_err(|e| e.to_string())
            },
            |this| this.imd_live_inspect = LiveLoadState::NotLoaded,
            |this, res, cx| match res {
                Ok(reply) => {
                    let summary = reply.summary.clone();
                    this.imd_live_inspect = LiveLoadState::Loaded(reply);
                    this.load_imd_state(cx);
                    this.status_notice = Some(format!("IMD synced: {summary}"));
                    this.error_notice = None;
                }
                Err(reason) => {
                    this.imd_live_inspect = LiveLoadState::Error {
                        reason: reason.clone(),
                    };
                    this.status_notice = None;
                    this.error_notice = Some(format!("IMD live fetch failed: {reason}"));
                }
            },
            cx,
        );
    }

    /// Strictly read-only Malibu status via `cloak_core::app_platform` MCP dispatchers & journal
    /// (zero disk writes, zero shell execution).
    pub(crate) fn load_malibu_state(&mut self, cx: &mut Context<Self>) {
        let Some(data_dir) = self.data_dir() else {
            self.malibu_state = LiveLoadState::Error {
                reason: "Profile data directory is unavailable.".into(),
            };
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = self.session.read(cx).clone();
        let home_dir = self.user_home_dir(&data_dir);
        let ctx = self.domain_mcp_ctx(&sess, "cloak-desktop-work-malibu");
        let load = || -> Result<MalibuLocalReadout, String> {
            let desc = dispatch_domain_mcp_tool_sync(
                &data_dir,
                &home_dir,
                "cloak_malibu_describe",
                &serde_json::json!({}),
                &ctx,
            )
            .map_err(|(_, _, msg)| msg)?;
            let host = dispatch_domain_mcp_tool_sync(
                &data_dir,
                &home_dir,
                "cloak_malibu_host_status",
                &serde_json::json!({}),
                &ctx,
            )
            .map_err(|(_, _, msg)| msg)?;
            let journal: MalibuHostJournal = read_bounded_json(
                &data_dir.join("malibu").join("journal.json"),
                2 * 1024 * 1024,
            )
            .map_err(|e| format!("malibu/journal.json: {e}"))?
            .unwrap_or_default();
            let str_at = |v: &serde_json::Value, ptr: &str, fb: &str| {
                v.pointer(ptr)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(fb)
                    .to_owned()
            };
            let opt_str = |v: &serde_json::Value, ptr: &str| {
                v.pointer(ptr)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            };
            let bool_at = |v: &serde_json::Value, ptr: &str| {
                v.pointer(ptr)
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            };
            Ok(MalibuLocalReadout {
                api_base: str_at(&desc, "/apiBase", "https://api.malibu.tech/v1"),
                default_model: str_at(&desc, "/defaultModel", "glm-5.3-flash-uncensored"),
                egress_allowed: bool_at(&desc, "/egress/allowed"),
                egress_reason: opt_str(&desc, "/egress/reason"),
                plaintext_boundary: str_at(&desc, "/disclosures/plaintextBoundary", ""),
                verification_boundary: str_at(&desc, "/disclosures/verificationBoundary", ""),
                app_attest_boundary: str_at(&desc, "/disclosures/appAttestBoundary", ""),
                credits_notice: str_at(&desc, "/disclosures/creditsNotice", ""),
                cli_present: bool_at(&host, "/localHost/cliBinaryPresent"),
                launch_agent_present: bool_at(&host, "/localHost/launchAgentPresent"),
                config_present: bool_at(&host, "/localHost/configPresent"),
                install_manifest_present: bool_at(&host, "/localHost/installManifestPresent"),
                last_cli_version: opt_str(&host, "/localHost/lastCliVersion"),
                last_pool_status: opt_str(&host, "/localHost/lastPoolStatus"),
                last_observed_at: opt_str(&host, "/localHost/lastObservedAt"),
                proposals: journal.proposals,
            })
        };
        match load() {
            Ok(ro) => {
                let props = ro.proposals.len();
                self.malibu_state = LiveLoadState::Loaded(ro);
                self.sync_tab_rows(WorkTabId::Malibu);
                self.status_notice = Some(format!(
                    "Loaded Malibu client & local host status ({}).",
                    human_plural(props, "host proposal", "host proposals")
                ));
                self.error_notice = None;
            }
            Err(reason) => {
                self.malibu_state = LiveLoadState::Error {
                    reason: reason.clone(),
                };
                self.status_notice = None;
                self.error_notice = Some(format!("Malibu status error: {reason}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn antseed_project_key(&self) -> String {
        self.service
            .db_path()
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "default".into())
    }

    pub(crate) fn antseed_nav(&self) -> AntseedProjectNav {
        self.antseed_nav_by_project
            .get(&self.antseed_project_key())
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn antseed_nav_mut(&mut self) -> &mut AntseedProjectNav {
        let key = self.antseed_project_key();
        self.antseed_nav_by_project.entry(key).or_default()
    }

    pub(crate) fn set_antseed_sub_tab(
        &mut self,
        tab: AntseedSubTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restored_query = {
            let nav = self.antseed_nav_mut();
            nav.active_sub_tab = tab;
            (tab == AntseedSubTab::Network).then(|| nav.network_query.clone())
        };
        if let Some(q) = restored_query {
            self.filter_query = q.clone();
            if let Some(inp) = &self.search_input {
                inp.update(cx, |s, cx| s.set_value(q, window, cx));
            }
        }
        cx.notify();
    }

    pub(crate) fn select_antseed_offer_for_use(
        &mut self,
        offer: AntseedOfferSelection,
        cx: &mut Context<Self>,
    ) {
        let nav = self.antseed_nav_mut();
        nav.selected_offer = Some(offer);
        nav.active_sub_tab = AntseedSubTab::Use;
        cx.notify();
    }

    pub(crate) fn browse_free_antseed_offers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restored = {
            let nav = self.antseed_nav_mut();
            nav.free_only = true;
            nav.active_sub_tab = AntseedSubTab::Network;
            nav.network_query.clone()
        };
        self.filter_query = restored.clone();
        if let Some(inp) = &self.search_input {
            inp.update(cx, |s, cx| s.set_value(restored, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn open_local_models_from_antseed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| {
                w.open_local_models_with_return(
                    "Work → Antseed",
                    "cloak://work/antseed",
                    window,
                    cx,
                );
            });
        }
    }

    fn domain_mcp_ctx(&self, sess: &AppSession, caller_label: &str) -> DomainMcpCallContext {
        let (tor_socks_port, tor_socks_unix_path) = if sess.tor_available {
            self.live_managed_tor_endpoint()
        } else {
            (None, None)
        };
        DomainMcpCallContext {
            caller_label: Some(caller_label.into()),
            is_remote: false,
            security_profile: Some(sess.security_profile),
            offline_session_enforced: sess.offline_session_enforced,
            require_tor: Some(sess.security_profile == SecurityProfile::AnonCloud),
            tor_socks_port,
            tor_socks_unix_path,
            private_terms: Vec::new(),
            private_corpus: Vec::new(),
        }
    }

    fn antseed_mcp_ctx(&self, sess: &AppSession) -> DomainMcpCallContext {
        self.domain_mcp_ctx(sess, "cloak-desktop-work-antseed")
    }

    pub(crate) fn darkbloom_mcp_ctx(&self, sess: &AppSession) -> DomainMcpCallContext {
        self.domain_mcp_ctx(sess, "cloak-desktop-work-darkbloom")
    }

    /// Side-effect-free Plane-A operational health readout via `cloak_core::antseed_mcp`.
    pub(crate) fn read_only_antseed_health(&self, sess: &AppSession) -> AntseedHealthReadout {
        let db = self.service.db_path();
        let Some(data_dir) = db.parent() else {
            return AntseedHealthReadout {
                buyer_loopback_url: "http://127.0.0.1:8377/v1".into(),
                error: Some("Profile data directory unavailable.".into()),
                ..AntseedHealthReadout::default()
            };
        };
        let ctx = self.antseed_mcp_ctx(sess);
        match dispatch_antseed_mcp_tool(
            data_dir,
            "cloak_antseed_health",
            &serde_json::json!({}),
            &ctx,
        ) {
            Ok(val) => AntseedHealthReadout {
                health: val
                    .get("health")
                    .cloned()
                    .and_then(|h| serde_json::from_value(h).ok())
                    .unwrap_or_default(),
                pending_proposals: val
                    .get("pendingProposalCount")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize,
                buyer_loopback_url: val
                    .get("buyerLoopbackUrl")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("http://127.0.0.1:8377/v1")
                    .to_owned(),
                error: None,
            },
            Err((_, _, msg)) => AntseedHealthReadout {
                buyer_loopback_url: "http://127.0.0.1:8377/v1".into(),
                error: Some(msg),
                ..AntseedHealthReadout::default()
            },
        }
    }

    /// Side-effect-free Antseed offer list via `cloak_antseed_market_search` (and explicit BreakUI
    /// preview offers ONLY when `break_ui_mode != Normal`).
    pub(crate) fn read_only_antseed_offers(
        &self,
        sess: &AppSession,
        nav: &AntseedProjectNav,
    ) -> AntseedMarketReadout {
        let mut offers = if self.break_ui_mode != BreakUiMode::Normal {
            antseed_preview_offers(self.break_ui_mode)
        } else {
            let db = self.service.db_path();
            let Some(data_dir) = db.parent() else {
                return AntseedMarketReadout::default();
            };
            let ctx = self.antseed_mcp_ctx(sess);
            match dispatch_antseed_mcp_tool(
                data_dir,
                "cloak_antseed_market_search",
                &serde_json::json!({ "query": nav.network_query, "maxResults": 50 }),
                &ctx,
            ) {
                Ok(val) => {
                    let has_cache = val
                        .get("cached")
                        .or_else(|| val.get("hasMarketCache"))
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let parsed = val
                        .get("offers")
                        .and_then(serde_json::Value::as_array)
                        .map(|arr| arr.iter().enumerate().map(parse_antseed_offer).collect())
                        .unwrap_or_default();
                    let mut out = AntseedMarketReadout {
                        offers: parsed,
                        has_cache,
                        error: None,
                    };
                    filter_and_sort_antseed_offers(&mut out.offers, nav);
                    return out;
                }
                Err((_, _, msg)) => {
                    return AntseedMarketReadout {
                        offers: Vec::new(),
                        has_cache: false,
                        error: Some(msg),
                    };
                }
            }
        };
        filter_and_sort_antseed_offers(&mut offers, nav);
        AntseedMarketReadout {
            offers,
            has_cache: true,
            error: None,
        }
    }

    /// Stages an explicit owner-approval proposal (`cloak_antseed_propose_action`) instead of
    /// silently mutating Antseed service state from a single click.
    pub(crate) fn stage_antseed_owner_proposal(
        &mut self,
        action_name: &'static str,
        title: &'static str,
        summary: String,
        cx: &mut Context<Self>,
    ) {
        let row = WorkItemRow {
            id: format!("antseed-proposal-{action_name}"),
            tab: WorkTabId::Antseed,
            title: title.into(),
            subtitle: summary.clone(),
            identifier: format!("cloak_antseed_propose_action:{action_name}"),
            status_label: "Pending Owner Approval".into(),
            chain_id: Some(8453),
            amount_micro_usd: None,
            amount_display: None,
            facet: "All".into(),
            needs_reconcile: false,
            flagged_untrusted: false,
            supports_isolated_draft: false,
            proposal_operation_id: Some(format!("cloak_antseed_propose_action:{action_name}")),
            detail_notes: vec![
                ("MCP Tool".into(), "cloak_antseed_propose_action".into()),
                ("Action".into(), action_name.into()),
                ("Summary".into(), summary),
            ],
            public_brief: None,
        };
        self.open_proposal_for_row(&row, cx);
    }

    pub(crate) fn open_global_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| {
                w.select_sphere(CloakSphere::Settings, window, cx)
            });
        }
    }
}

fn apply_pearl_readiness_json(ro: &mut PearlLocalReadout, ready_val: &serde_json::Value) {
    ro.readiness_state = ready_val
        .get("state")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    ro.readiness_summary = ready_val
        .get("summary")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Pearl readiness evaluated.")
        .to_owned();
    ro.readiness_next_step = ready_val
        .get("nextStep")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_owned();
    ro.blocker_count = ready_val
        .get("blockers")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
}

fn usd_per_million_to_micros(val: &serde_json::Value, key: &str) -> Option<u64> {
    let f = val.get(key)?.as_f64()?;
    if !f.is_finite() || f < 0.0 {
        return None;
    }
    let scaled = (f * 1_000_000.0).round();
    if !scaled.is_finite() || scaled < 0.0 {
        return None;
    }
    format!("{scaled:.0}")
        .parse::<u64>()
        .ok()
        .or(Some(u64::MAX))
}

fn parse_antseed_offer((ix, val): (usize, &serde_json::Value)) -> AntseedOfferSelection {
    let s = |keys: &[&str], fallback: &str| {
        keys.iter()
            .find_map(|k| val.get(*k).and_then(serde_json::Value::as_str))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(fallback)
            .to_owned()
    };
    let in_usd = usd_per_million_to_micros(val, "inputUsdPerMillion");
    let out_usd = usd_per_million_to_micros(val, "outputUsdPerMillion");
    let (price_micro, is_free, price_label) = if in_usd.is_some() || out_usd.is_some() {
        let (im, om) = (in_usd.unwrap_or(0), out_usd.unwrap_or(0));
        let total = im.saturating_add(om);
        let has_priced = val
            .get("hasPricedUnits")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let free = val
            .get("isFree")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(total == 0);
        let lbl = if free {
            "Free ($0.00)".into()
        } else if !has_priced {
            "Unpriced".into()
        } else {
            format!(
                "{} / {} per 1M",
                cloak_ui_kit::format_usd_micros(im),
                cloak_ui_kit::format_usd_micros(om)
            )
        };
        (total, free, lbl)
    } else if let Some(micro) = val
        .get("priceMicroUsd")
        .or_else(|| val.get("inputPriceMicroUsd"))
        .and_then(serde_json::Value::as_u64)
    {
        let free = val
            .get("isFree")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(micro == 0);
        let lbl = if free {
            "Free ($0.00)".into()
        } else {
            cloak_ui_kit::format_usd_micros(micro)
        };
        (micro, free, lbl)
    } else if let Some(free) = val.get("isFree").and_then(serde_json::Value::as_bool) {
        let micro = if free { 0 } else { 100_000 };
        let lbl = if free {
            "Free ($0.00)".into()
        } else {
            cloak_ui_kit::format_usd_micros(micro)
        };
        (micro, free, lbl)
    } else {
        (0, false, "Price unavailable".into())
    };
    let latency_ms = val
        .get("latencyMs")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let provider_id = s(
        &[
            "sellerName",
            "peerId",
            "sellerAddress",
            "providerId",
            "provider",
        ],
        "antseed-peer",
    );
    let model_id = s(&["service", "modelId", "model"], "unknown-model");
    let offer_id = s(
        &["offerId", "id"],
        &format!("{provider_id}:{model_id}:{}", ix + 1),
    );
    let label = s(
        &["serviceDisplayName", "label", "name", "displayName"],
        &model_id,
    );
    AntseedOfferSelection {
        offer_id,
        provider_id,
        model_id,
        label,
        price_label,
        price_micro_usd: price_micro,
        latency_ms,
        is_free,
    }
}

fn antseed_preview_offers(mode: BreakUiMode) -> Vec<AntseedOfferSelection> {
    if mode == BreakUiMode::Empty {
        return Vec::new();
    }
    let base = vec![
        AntseedOfferSelection {
            offer_id: "ant-free-01".into(),
            provider_id: "peer12D3KooWFree@colony".into(),
            model_id: "qwen3-8b-q4".into(),
            label: "Community Free Relay".into(),
            price_label: "Free ($0.00)".into(),
            price_micro_usd: 0,
            latency_ms: 95,
            is_free: true,
        },
        AntseedOfferSelection {
            offer_id: "ant-paid-02".into(),
            provider_id: "peer12D3KooWFast@inference".into(),
            model_id: "deepseek-r1-70b".into(),
            label: "Low-Latency P2P Peer".into(),
            price_label: "$0.18".into(),
            price_micro_usd: 180_000,
            latency_ms: 42,
            is_free: false,
        },
    ];
    if mode == BreakUiMode::WorstCase {
        let mut w = base;
        w.push(AntseedOfferSelection {
            offer_id: "ant-worst-03".into(),
            provider_id: "peer12D3KooWVeryLongUnbreakableIdentifier0123456789@service".into(),
            model_id: "nemotron-ultra-253b-fp8".into(),
            label: "Oversized Preview Offer Label For Narrow Viewport Wrapping".into(),
            price_label: "$1.25".into(),
            price_micro_usd: 1_250_000,
            latency_ms: 210,
            is_free: false,
        });
        w
    } else {
        base
    }
}

fn filter_and_sort_antseed_offers(
    offers: &mut Vec<AntseedOfferSelection>,
    nav: &AntseedProjectNav,
) {
    let q = nav.network_query.trim().to_ascii_lowercase();
    offers.retain(|o| {
        (!nav.free_only || o.is_free)
            && (q.is_empty()
                || o.offer_id.to_ascii_lowercase().contains(&q)
                || o.provider_id.to_ascii_lowercase().contains(&q)
                || o.model_id.to_ascii_lowercase().contains(&q)
                || o.label.to_ascii_lowercase().contains(&q))
    });
    match nav.sort {
        AntseedOfferSort::Price => {
            offers.sort_by(|a, b| {
                a.price_micro_usd
                    .cmp(&b.price_micro_usd)
                    .then(a.offer_id.cmp(&b.offer_id))
            });
        }
        AntseedOfferSort::Latency => {
            offers.sort_by(|a, b| {
                a.latency_ms
                    .cmp(&b.latency_ms)
                    .then(a.offer_id.cmp(&b.offer_id))
            });
        }
        AntseedOfferSort::Name => {
            offers.sort_by(|a, b| a.label.cmp(&b.label).then(a.offer_id.cmp(&b.offer_id)));
        }
    }
}
