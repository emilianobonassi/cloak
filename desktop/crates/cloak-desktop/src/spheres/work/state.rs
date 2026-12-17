//! State machine for `WorkWorkbenchView` with monotonic `(generation, revision)` tokens,
//! explicit `is_visible` pause/resume lifecycle, typed `apply_sub_route`, unconditional
//! `LocalOnly`/`Offline`/lock teardown with in-flight HTTP abort, real `0.11.5` `cloak_core`
//! Taskmarket `browse_tasks` / `highlighted_tasks` / `get_task_link` dispatch, honest live Tor
//! detection (never hardcoding port 9050), Work -> Chat -> Work handoff, and zero `Normal`-mode
//! fabricated rows.

use super::bio_viewer::BioViewerState;
use super::darkbloom::{
    DarkbloomState, DarkbloomUiSettings, LeaseKind, PendingSlot, darkbloom_model_to_work_row,
    is_apple_silicon_host, posture_eq, probe_darkbloom_running_blocking, vb, vs, vu,
};
use super::pick;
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
    PearlMcpDispatchContext, PearlPersistedState, PearlResidency, PearlSpendSummary,
    ToolApprovalDecision, canonicalize_and_gate_tool_call, clear_pearl_receipts_preserving_spend,
    evaluate_pearl_readiness, has_stored_pearl_api_key, mutate_pearl_state,
    pearl_active_spend_summary, pearl_state_path, pearl_utc_day, validate_custom_base_url,
};
#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
use cloak_core::pearl::{PearlReceiptInput, PearlUsageReceipt, record_pearl_receipt_durable};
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
use cloak_desktop_service::{DesktopService, ServiceSnapshot};
use cloak_platform::chrome::CloakDestination;
#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
use cloak_ui_kit::format_usd_micros as fmt_u_dev;
#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
use cloak_ui_kit::pipe_parse;
use cloak_ui_kit::{BreakUiMode, capped_input, end_truncate, format_usd_micros, human_plural};
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(crate) type Cx<'a> = Context<'a, WorkWorkbenchView>;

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

struct FetchSpec<'a> {
    snap: &'a ServiceSnapshot,
    msg: String,
    abort: Option<Box<dyn FnOnce() + Send>>,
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

#[derive(Clone)]
pub(crate) struct ArkhaiDealStageParams {
    pub reference: String,
    pub gpu: ArkhaiGpu,
    pub gpu_count: u32,
    pub hours: u32,
    pub hourly_vm_cents: u64,
    pub fees_cents: u64,
}

pub(crate) struct ArkhaiUiState {
    pub sub_tab: ArkhaiSubTab,
    pub snapshot: LiveLoadState<ArkhaiSnapshot>,
    pub orderbook: LiveLoadState<LiveOrderbookSnapshot>,
    pub route: Option<ComputeRouteRecommendation>,
    pub router_vram_gb: u32,
    pub router_hours: u32,
    pub router_private_weights: bool,
    pub router_dedicated_vm: bool,
    pub extraction: Option<QuoteExtractionResult>,
    pub sell_gpu: ArkhaiGpu,
    pub sell_hours: u32,
    pub sell_bounty_cents: u64,
    pub confirming_clear_deals: bool,
}
impl Default for ArkhaiUiState {
    fn default() -> Self {
        Self {
            sub_tab: ArkhaiSubTab::Market,
            snapshot: LiveLoadState::NotLoaded,
            orderbook: LiveLoadState::NotLoaded,
            route: None,
            router_vram_gb: 80,
            router_hours: 4,
            router_private_weights: false,
            router_dedicated_vm: false,
            extraction: None,
            sell_gpu: ArkhaiGpu::H200,
            sell_hours: 4,
            sell_bounty_cents: 4_000,
            confirming_clear_deals: false,
        }
    }
}

#[derive(Default)]
pub(crate) struct TaskmarketUiState {
    pub live_rows: Vec<WorkItemRow>,
    pub highlighted_rows: Vec<WorkItemRow>,
    pub resolved_details: BTreeMap<(String, Option<u64>), WorkItemRow>,
    pub pending_detail_retry: Option<PendingTaskDetailRetry>,
    pub highlighted_partial_error: Option<String>,
    pub last_selected_id: Option<String>,
    pub last_isolated_draft: Option<IsolatedTaskmarketDraft>,
}

pub(crate) struct LocalPanelsState {
    pub bio: LiveLoadState<BioLocalReadout>,
    pub bio_preview: Option<BioTemplatePreview>,
    pub bio_viewer: BioViewerState,
    pub pearl: LiveLoadState<PearlLocalReadout>,
    pub poidh: LiveLoadState<PoidhLocalReadout>,
    pub poidh_feed: LiveLoadState<PoidhFeedResult>,
    pub poidh_via_tor: bool,
    pub poidh_note: Option<(bool, String)>,
    pub imd: LiveLoadState<ImdLocalReadout>,
    pub imd_live: LiveLoadState<ImdInspectReply>,
    pub imd_via_tor: bool,
    pub imd_note: Option<(bool, String)>,
    pub malibu: LiveLoadState<MalibuLocalReadout>,
}
impl Default for LocalPanelsState {
    fn default() -> Self {
        Self {
            bio: LiveLoadState::NotLoaded,
            bio_preview: None,
            bio_viewer: BioViewerState::default(),
            pearl: LiveLoadState::NotLoaded,
            poidh: LiveLoadState::NotLoaded,
            poidh_feed: LiveLoadState::NotLoaded,
            poidh_via_tor: true,
            poidh_note: None,
            imd: LiveLoadState::NotLoaded,
            imd_live: LiveLoadState::NotLoaded,
            imd_via_tor: true,
            imd_note: None,
            malibu: LiveLoadState::NotLoaded,
        }
    }
}

#[derive(Clone, Copy)]
struct PostureCache {
    policy_epoch: u64,
    service_generation: u64,
    profile: SecurityProfile,
    offline: bool,
    tor_available: bool,
    locked: bool,
}
impl PostureCache {
    fn from_session(s: &AppSession) -> Self {
        Self {
            policy_epoch: s.policy_epoch,
            service_generation: s.service_generation,
            profile: s.security_profile,
            offline: s.offline_session_enforced,
            tor_available: s.tor_available,
            locked: s.locked,
        }
    }
}

#[derive(Default)]
pub(crate) struct WorkLiveDots {
    pub darkbloom_running: bool,
    pub antseed_running: bool,
    pub malibu_running: bool,
    pub checked_at: Option<std::time::Instant>,
    pub slot: PendingSlot,
}
impl WorkLiveDots {
    pub fn clear(&mut self) {
        self.slot.cancel();
        self.darkbloom_running = false;
        self.antseed_running = false;
        self.malibu_running = false;
        self.checked_at = None;
    }
}

fn antseed_is_running(h: &AntseedOperationalHealthSnapshot) -> bool {
    let on = |v: &str| matches!(v, "on" | "outside" | "running" | "starting");
    let colony_active = matches!(
        h.colony_phase.as_str(),
        "sharing" | "starting" | "connecting" | "waiting" | "retrying"
    );
    on(&h.buyer_state) || on(&h.seller_state) || h.external_colony_running || colony_active
}

fn is_verified_malibu_owner_socket() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
        let dir = std::env::temp_dir().join("macprovider-cli");
        let sock = dir.join("ctl.sock");
        let Ok(dm) = std::fs::symlink_metadata(&dir) else {
            return false;
        };
        if !dm.file_type().is_dir()
            || !cloak_core::storage::unix_socket_owned_by_self(&dir)
            || (dm.mode() & 0o022) != 0
        {
            return false;
        }
        let Ok(sm) = std::fs::symlink_metadata(&sock) else {
            return false;
        };
        if !sm.file_type().is_socket()
            || !cloak_core::storage::unix_socket_owned_by_self(&sock)
            || (sm.mode() & 0o077) != 0
        {
            return false;
        }
        std::os::unix::net::UnixStream::connect(&sock).is_ok()
    }
    #[cfg(not(unix))]
    {
        false
    }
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
    pub(crate) rows_by_tab: BTreeMap<WorkTabId, Vec<WorkItemRow>>,
    pub(crate) tm: TaskmarketUiState,
    pub(crate) selected_item_id: Option<String>,
    pub(crate) proposal_drawer: Option<WorkProposalDrawer>,
    pub(crate) visa_active_tempo_tasks: BTreeSet<String>,
    pub(crate) darkbloom: DarkbloomState,
    pub(crate) live_dots: WorkLiveDots,
    pub(crate) antseed_nav_by_project: BTreeMap<String, AntseedProjectNav>,
    pub(crate) arkhai: ArkhaiUiState,
    pub(crate) local: LocalPanelsState,
    pub(crate) taskmarket_via_tor: bool,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) refresh_busy: bool,
    pub(crate) fetch_token: AsyncToken,
    pub(crate) in_flight_abort: Option<Box<dyn FnOnce() + Send>>,
    last_posture: PostureCache,
    pub(crate) pending_sync_search: Option<String>,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) mounted_window_id: Option<WindowId>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl Drop for WorkWorkbenchView {
    fn drop(&mut self) {
        self.live_dots.slot.cancel();
        self.darkbloom.cancel_in_flight();
        self.local.bio_viewer.clear_and_cancel();
        if let Some(abort) = self.in_flight_abort.take() {
            abort();
        }
    }
}

fn read_json_or_default<T: DeserializeOwned + Default>(
    p: &Path,
    mb: u64,
    lbl: &str,
) -> Result<T, String> {
    read_bounded_json(p, mb * 1024 * 1024)
        .map_err(|e| format!("{lbl}: {e}"))
        .map(Option::unwrap_or_default)
}

fn check_non_symlink_file(p: &Path, lbl: &str) -> Result<bool, String> {
    if std::fs::symlink_metadata(p).is_err() {
        return Ok(false);
    }
    reject_symlink_path(p).map_err(|e| format!("{lbl}: {e}"))?;
    Ok(std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file()))
}

fn parse_tasks_val(val: &Value, src: &str) -> Vec<WorkItemRow> {
    let tasks: Vec<RichTaskSummary> = val
        .get("tasks")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    tasks
        .iter()
        .map(|s| WorkItemRow::from_taskmarket_summary(s, "", src))
        .collect()
}

async fn dispatch_tm(
    ctrl: &mut TaskmarketController,
    dir: &Path,
    act: &str,
    params: Value,
) -> Result<Value, String> {
    let ctx = TaskmarketDispatchCtx::default();
    dispatch_taskmarket_action(ctrl, dir, act, params, &ctx)
        .await
        .map_err(|e| match e {
            TaskmarketDispatchError::InvalidParams(m) => m,
            TaskmarketDispatchError::Core(err) => err.to_string(),
        })?
        .ok_or_else(|| format!("Taskmarket action '{act}' returned no result."))
}

async fn fetch_tm_detail(
    ctrl: &mut TaskmarketController,
    dir: &Path,
    act: &str,
    params: Value,
    src: &str,
) -> Result<WorkItemRow, String> {
    let val = dispatch_tm(ctrl, dir, act, params).await?;
    let detail: RichTaskDetail =
        serde_json::from_value(val).map_err(|e| format!("Invalid task response: {e}"))?;
    Ok(WorkItemRow::from_taskmarket_detail(&detail, src))
}

async fn fetch_tm_browse(
    ctrl: &mut TaskmarketController,
    dir: &Path,
    q: &str,
) -> Result<Vec<WorkItemRow>, String> {
    let mut f = serde_json::Map::new();
    if !q.trim().is_empty() {
        f.insert("q".into(), json!(q.trim()));
    }
    f.insert("limit".into(), json!(50));
    let val = dispatch_tm(
        ctrl,
        dir,
        "browse_tasks",
        json!({ "filter": f, "bypassCache": true }),
    )
    .await?;
    Ok(parse_tasks_val(&val, "Taskmarket Search"))
}

async fn fetch_tm_highlighted(
    ctrl: &mut TaskmarketController,
    dir: &Path,
) -> Result<(Vec<WorkItemRow>, Option<String>), String> {
    let val = dispatch_tm(ctrl, dir, "highlighted_tasks", json!({})).await?;
    Ok((
        parse_tasks_val(&val, "Highlighted Taskmarket"),
        vs(&val, &["error"]),
    ))
}

fn tm_flagged_msg(id: &str) -> String {
    format!(
        "Loaded {id}, but safety checks flagged prompt-injection or secret patterns. Chat handoff blocked."
    )
}

fn tm_detail_outcome(row: WorkItemRow, ok: String, with_rows: bool) -> TaskmarketFetchOutcome {
    let (rid, flagged) = (row.id.clone(), row.flagged_untrusted);
    let (notice, error) = if flagged {
        (None, Some(tm_flagged_msg(&rid)))
    } else {
        (Some(ok), None)
    };
    TaskmarketFetchOutcome {
        rows: with_rows.then(|| vec![row.clone()]),
        resolved_detail: Some(row),
        select_id: Some(rid),
        notice,
        error,
        ..TaskmarketFetchOutcome::default()
    }
}

async fn execute_taskmarket_op(
    op: TaskmarketFetchOp,
    dir: PathBuf,
    profile: SecurityProfile,
    tor_port: Option<u16>,
    tor_unix: Option<String>,
    require_tor: bool,
) -> TaskmarketFetchOutcome {
    let mut ctrl = match TaskmarketController::open_readonly(dir.clone()) {
        Ok(c) => c,
        Err(e) => return TaskmarketFetchOutcome::err(format!("Taskmarket unavailable: {e}")),
    };
    ctrl.config.security_profile = profile;
    ctrl.config.require_tor = require_tor;
    ctrl.config.tor_socks_port = tor_port;
    ctrl.config.tor_socks_unix_path = tor_unix;
    match op {
        TaskmarketFetchOp::Link { raw, api_base } => {
            match fetch_tm_detail(
                &mut ctrl,
                &dir,
                "get_task_link",
                json!({ "link": raw }),
                api_base,
            )
            .await
            {
                Ok(r) => {
                    let ok = format!("Loaded task {} via {api_base} (safety scan clean).", r.id);
                    tm_detail_outcome(r, ok, true)
                }
                Err(e) => {
                    TaskmarketFetchOutcome::err(format!("Could not load Taskmarket link: {e}"))
                }
            }
        }
        TaskmarketFetchOp::Detail {
            task_id,
            link,
            expected_chain_id,
        } => {
            let res = if let Some((base, _)) = task_link_target(&link) {
                fetch_tm_detail(
                    &mut ctrl,
                    &dir,
                    "get_task_link",
                    json!({ "link": link }),
                    base,
                )
                .await
            } else {
                if let Some(cid) = expected_chain_id {
                    ctrl.config.chain_id = cid;
                }
                fetch_tm_detail(
                    &mut ctrl,
                    &dir,
                    "get_task",
                    json!({ "taskId": task_id }),
                    "Taskmarket Detail",
                )
                .await
            };
            match res {
                Ok(r) if r.id != task_id => TaskmarketFetchOutcome::err(format!(
                    "Task detail mismatch: expected {task_id}, received {}.",
                    r.id
                )),
                Ok(r) if expected_chain_id.is_some_and(|exp| r.chain_id != Some(exp)) => {
                    let exp = expected_chain_id.unwrap_or(0);
                    let got = r
                        .chain_id
                        .map_or_else(|| "none".into(), |c| format!("chain {c}"));
                    TaskmarketFetchOutcome::err(format!(
                        "Task network mismatch for {task_id}: expected chain {exp}, received {got}.",
                    ))
                }
                Ok(r) => {
                    let ok = format!(
                        "Resolved full Taskmarket brief for {} (safety scan clean).",
                        r.id
                    );
                    tm_detail_outcome(r, ok, false)
                }
                Err(e) => TaskmarketFetchOutcome::err(format!(
                    "Could not load full task brief for {task_id}: {e}"
                )),
            }
        }
        TaskmarketFetchOp::Search { query } => match fetch_tm_browse(&mut ctrl, &dir, &query).await
        {
            Ok(rows) => {
                let notice = if !rows.is_empty() {
                    format!(
                        "Loaded {} from Taskmarket.",
                        human_plural(rows.len(), "task", "tasks")
                    )
                } else if query.is_empty() {
                    "No live Taskmarket listings available right now.".into()
                } else {
                    format!("No tasks matched \"{query}\".")
                };
                TaskmarketFetchOutcome {
                    rows: Some(rows),
                    notice: Some(notice),
                    ..Default::default()
                }
            }
            Err(e) => TaskmarketFetchOutcome::err(format!("Could not search Taskmarket: {e}")),
        },
        TaskmarketFetchOp::HighlightedOnly => match fetch_tm_highlighted(&mut ctrl, &dir).await {
            Ok((hl, partial)) => {
                let msg = format!("Loaded {} highlighted Taskmarket listing(s).", hl.len());
                TaskmarketFetchOutcome {
                    highlighted: Some(hl),
                    highlighted_partial_error: partial,
                    notice: Some(msg),
                    ..Default::default()
                }
            }
            Err(e) => TaskmarketFetchOutcome {
                highlighted_partial_error: Some(e.clone()),
                error: Some(format!("Could not load highlighted tasks: {e}")),
                ..Default::default()
            },
        },
        TaskmarketFetchOp::RefreshAll { query } => {
            let main = if let Some((base, _)) = task_link_target(&query) {
                fetch_tm_detail(
                    &mut ctrl,
                    &dir,
                    "get_task_link",
                    json!({ "link": query }),
                    base,
                )
                .await
                .map(|r| {
                    let w = r.flagged_untrusted.then(|| tm_flagged_msg(&r.id));
                    (vec![r.clone()], Some(r.clone()), Some(r.id), w)
                })
            } else {
                fetch_tm_browse(&mut ctrl, &dir, &query)
                    .await
                    .map(|r| (r, None, None, None))
            };
            let hl_res = fetch_tm_highlighted(&mut ctrl, &dir).await;
            let (rows, resolved_detail, select_id, mut errs) = match main {
                Ok((r, d, s, w)) => (Some(r), d, s, w.into_iter().collect()),
                Err(e) => (None, None, None, vec![format!("Browse failed: {e}")]),
            };
            let (highlighted, partial) = match hl_res {
                Ok((hl, p)) => (Some(hl), p),
                Err(e) => {
                    errs.push(format!("Highlighted failed: {e}"));
                    (None, Some(e))
                }
            };
            let notice = rows.as_ref().map(|r| {
                let n = human_plural(r.len(), "task", "tasks");
                pick(
                    r.is_empty(),
                    "Taskmarket synced: no open listings matched.".into(),
                    format!("Taskmarket synced: {n} loaded."),
                )
            });
            TaskmarketFetchOutcome {
                rows,
                resolved_detail,
                highlighted,
                highlighted_partial_error: partial,
                select_id,
                notice,
                error: (!errs.is_empty()).then(|| errs.join(" · ")),
            }
        }
    }
}

fn verify_arkhai_live_pin(deal: &AlkahestDeal, lbl: &str) -> Result<(), String> {
    let addr = deal
        .escrow_contract
        .as_deref()
        .or_else(|| deal.network.escrow_contract())
        .unwrap_or("");
    verify_arkhai_contract(deal.network.chain_id(), addr, true)
        .map(|_| ())
        .map_err(|e| format!("{lbl} contract pin check refused: {e}"))
}

fn deadline_passed(raw: &str, now: chrono::DateTime<chrono::Utc>) -> Option<bool> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dl| now >= dl.with_timezone(&chrono::Utc))
}

impl WorkWorkbenchView {
    pub fn new(
        workspace: Entity<WorkspaceWindow>,
        window_id: String,
        service: DesktopService,
        session: Entity<AppSession>,
        host_readonly: Entity<HostReadOnlyStore>,
        initial_visible: bool,
        cx: &mut Cx,
    ) -> Self {
        let init_sess = session.read(cx).clone();
        let init_mode = cloak_ui_kit::break_ui_mode_for(&window_id, cx);
        let rows_by_tab = WorkTabId::ALL
            .iter()
            .map(|&t| (t, build_work_rows(t, init_mode)))
            .collect();
        let mut visa_active_tempo_tasks = BTreeSet::new();
        if matches!(
            init_mode,
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge
        ) {
            visa_active_tempo_tasks.insert("tm-tempo-4217-01".into());
        }
        let ws_id = workspace.entity_id();
        let s1 = cx.observe(&session, |this, s, cx| {
            let snap = s.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let s2 = cx.observe(&host_readonly, |this, _, cx| {
            this.sync_deep_link(cx);
            cx.notify();
        });
        let s3 = cx.observe(&workspace, |this, w, cx| {
            let ws = w.read(cx);
            let vis = ws.active_sphere == CloakSphere::Work && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(vis, &snap, cx);
            if vis && this.active_tab == WorkTabId::Darkbloom {
                cx.notify();
            }
        });
        let local_ui = local_ui_entity(&window_id, cx);
        let init_bench = local_ui
            .read(cx)
            .active_benchmark
            .as_ref()
            .map(|b| format!("{} on {}", b.suite.id(), b.endpoint));
        let s4 = cx.observe(&local_ui, |this, ui, cx| {
            this.darkbloom.active_local_benchmark = ui
                .read(cx)
                .active_benchmark
                .as_ref()
                .map(|b| format!("{} on {}", b.suite.id(), b.endpoint));
            if this.is_visible && this.active_tab == WorkTabId::Darkbloom {
                cx.notify();
            }
        });
        let settings = service
            .db_path()
            .parent()
            .map(DarkbloomUiSettings::load_readonly)
            .unwrap_or_default();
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
            rows_by_tab,
            tm: TaskmarketUiState::default(),
            selected_item_id: None,
            proposal_drawer: None,
            visa_active_tempo_tasks,
            darkbloom: DarkbloomState::from_loaded_settings(settings, init_bench),
            live_dots: WorkLiveDots::default(),
            antseed_nav_by_project: BTreeMap::new(),
            arkhai: ArkhaiUiState::default(),
            local: LocalPanelsState::default(),
            taskmarket_via_tor: false,
            status_notice: None,
            error_notice: None,
            refresh_busy: false,
            fetch_token: AsyncToken {
                generation: 1,
                revision: 1,
            },
            in_flight_abort: None,
            last_posture: PostureCache::from_session(&init_sess),
            pending_sync_search: None,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            mounted_window_id: None,
            _subscriptions: vec![s1, s2, s3, s4],
        };
        if !init_sess.locked && init_mode != BreakUiMode::Normal {
            view.local.bio_viewer.on_break_ui_change(init_mode);
        }
        view.sync_deep_link(cx);
        view
    }

    pub(crate) fn succeed(&mut self, msg: impl Into<String>, cx: &mut Cx) {
        self.status_notice = Some(msg.into());
        self.error_notice = None;
        cx.notify();
    }
    pub(crate) fn fail(&mut self, msg: impl Into<String>, cx: &mut Cx) {
        self.status_notice = None;
        self.error_notice = Some(msg.into());
        cx.notify();
    }
    pub(crate) fn snapshot_or_fail(&mut self, cx: &mut Cx) -> Option<ServiceSnapshot> {
        self.service
            .snapshot()
            .map_err(|e| self.fail(format!("DesktopService snapshot failed: {e}"), cx))
            .ok()
    }
    fn unlocked_visible_snap(&mut self, msg: &str, cx: &mut Cx) -> Option<ServiceSnapshot> {
        if !self.is_visible {
            return None;
        }
        let snap = self.snapshot_or_fail(cx)?;
        if snap.locked {
            self.fail(msg, cx);
            return None;
        }
        Some(snap)
    }
    fn unlocked_data_dir(&mut self, msg: &str, cx: &mut Cx) -> Option<PathBuf> {
        if self.session.read(cx).locked {
            self.fail(msg, cx);
            return None;
        }
        self.data_dir().or_else(|| {
            self.fail("Profile data directory is unavailable.", cx);
            None
        })
    }

    fn arkhai_posture_sess(s: &AppSession) -> cloak_core::arkhai::ArkhaiNetworkPosture {
        evaluate_arkhai_network_posture(
            s.security_profile,
            s.offline_session_enforced,
            s.tor_available,
        )
    }
    fn imd_policy(&self, p: SecurityProfile, off: bool, tor_ok: bool) -> ImdPolicyInput {
        ImdPolicyInput {
            security_profile: p,
            offline_session_enforced: off,
            via_tor: self.local.imd_via_tor,
            tor_socks_proxy: self.live_tor_proxy_uri(tor_ok),
        }
    }

    fn run_local_load<T>(
        &mut self,
        tab: WorkTabId,
        err_pfx: &str,
        build: impl FnOnce(&Path, &Path) -> Result<(T, String), String>,
        assign: impl FnOnce(&mut Self, LiveLoadState<T>),
        cx: &mut Cx,
    ) {
        let res = self
            .data_dir()
            .ok_or_else(|| "Profile data directory is unavailable.".to_owned())
            .and_then(|dir| {
                let home = self.user_home_dir(&dir);
                build(&dir, &home)
            });
        match res {
            Ok((val, ok)) => {
                assign(self, LiveLoadState::Loaded(val));
                self.sync_tab_rows(tab, cx);
                self.succeed(ok, cx);
            }
            Err(r) => {
                assign(self, LiveLoadState::Error { reason: r.clone() });
                self.fail(format!("{err_pfx}: {r}"), cx);
            }
        }
    }

    fn mutate_arkhai_journal<R, E: std::fmt::Display>(
        &mut self,
        lk: &str,
        err_pfx: &str,
        f: impl FnOnce(&ArkhaiJournal) -> Result<R, E>,
        ok_msg: impl FnOnce(R) -> Option<String>,
        cx: &mut Cx,
    ) {
        let Some(dir) = self.unlocked_data_dir(lk, cx) else {
            return;
        };
        let res = ArkhaiJournal::open(&dir)
            .map_err(|e| e.to_string())
            .and_then(|j| f(&j).map_err(|e| e.to_string()));
        match res {
            Ok(v) => {
                self.load_arkhai_snapshot(cx);
                if let Some(m) = ok_msg(v) {
                    self.succeed(m, cx);
                }
            }
            Err(e) => self.fail(format!("{err_pfx}: {e}"), cx),
        }
    }

    fn mutate_pearl_and_reload(
        &mut self,
        lk: &str,
        err_pfx: &str,
        f: impl FnOnce(&Path) -> Result<String, String>,
        cx: &mut Cx,
    ) {
        let Some(dir) = self.unlocked_data_dir(lk, cx) else {
            return;
        };
        match f(&dir) {
            Ok(m) => {
                self.load_pearl_state(cx);
                self.succeed(m, cx);
            }
            Err(e) => self.fail(format!("{err_pfx}: {e}"), cx),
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
        let Some(uri) = self.service.discover_managed_tor_endpoint(true) else {
            return (None, None);
        };
        if let Some(p) = uri
            .strip_prefix("socks5h://127.0.0.1:")
            .or_else(|| uri.strip_prefix("socks5://127.0.0.1:"))
            .and_then(|s| s.parse::<u16>().ok())
        {
            (Some(p), None)
        } else {
            (None, Some(uri))
        }
    }

    pub(crate) fn live_tor_proxy_uri(&self, tor_ok: bool) -> Option<String> {
        self.service.discover_managed_tor_endpoint(tor_ok)
    }

    pub(crate) fn data_dir(&self) -> Option<PathBuf> {
        self.service.db_path().parent().map(Path::to_path_buf)
    }
    pub(crate) fn user_home_dir(&self, fb: &Path) -> PathBuf {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| fb.to_path_buf())
    }

    pub(crate) fn break_ui_mode(&self, cx: &App) -> BreakUiMode {
        cloak_ui_kit::break_ui_mode_for(&self.window_id, cx)
    }

    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>, cx: &App) {
        let target = sub.map(WorkTabId::from_slug).unwrap_or(self.active_tab);
        let changed = self.active_tab != target;
        if changed && self.active_tab == WorkTabId::Taskmarket {
            self.tm.last_selected_id = self.selected_item_id.clone();
        }
        self.invalidate_in_flight();
        self.active_tab = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_item_id = Some(id.to_owned());
            if target == WorkTabId::Taskmarket {
                self.tm.last_selected_id = Some(id.to_owned());
            }
        } else if changed {
            self.selected_item_id = (target == WorkTabId::Taskmarket)
                .then(|| self.tm.last_selected_id.clone())
                .flatten();
        }
        if changed {
            self.active_facet = "All".into();
            let q = match target {
                WorkTabId::Taskmarket => {
                    if self.break_ui_mode(cx) == BreakUiMode::Normal {
                        self.rows_by_tab
                            .insert(WorkTabId::Taskmarket, self.tm.live_rows.clone());
                    }
                    self.submitted_query.clone()
                }
                WorkTabId::Antseed => self.antseed_nav().network_query,
                _ => String::new(),
            };
            self.filter_query = q.clone();
            self.pending_sync_search = Some(q);
            self.status_notice = None;
            self.error_notice = None;
            self.tm.pending_detail_retry = None;
            self.arkhai.confirming_clear_deals = false;
            self.darkbloom.clear_pending_confirmations();
            self.reset_scroll();
        }
        if target == WorkTabId::Darkbloom {
            self.darkbloom.auto_refresh_done = false;
        }
        self.proposal_drawer = None;
    }

    pub(crate) fn sync_deep_link(&mut self, cx: &mut Cx) -> bool {
        let is_w = |d: &CloakDestination| matches!(d, CloakDestination::Work { .. });
        let Some(CloakDestination::Work { sub, item_id }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, is_w)
        else {
            return false;
        };
        self.apply_sub_route(Some(sub.canonical_slug()), item_id.as_deref(), cx);
        self.maybe_auto_refresh_darkbloom_from_session(cx);
        let sess = self.session.read(cx).clone();
        self.refresh_live_daemon_dots(&sess, true, false, cx);
        true
    }

    pub(crate) fn select_row_id(&mut self, id: String, cx: &mut Cx) {
        self.selected_item_id = Some(id.clone());
        if self.active_tab == WorkTabId::Taskmarket {
            self.tm.last_selected_id = Some(id);
        }
        cx.notify();
    }
    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.search_input.is_none() {
            let ph = "Search tasks, IDs, or paste taskmarket.dev/tasks/<id>...";
            let inp = cx.new(|cx| capped_input(w, cx, ph, 512));
            let sub = cx.subscribe_in(&inp, w, |this, state, ev: &InputEvent, _, cx| match ev {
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
            });
            self.search_input = Some(inp);
            self._subscriptions.push(sub);
        }
        if let Some(v) = self.pending_sync_search.take()
            && let Some(inp) = &self.search_input
        {
            inp.update(cx, |s, cx| s.set_value(v, w, cx));
        }
        if self.mounted_window_id.is_none() {
            let (win_id, ws_id) = (w.window_handle().window_id(), self.workspace_entity_id);
            self.mounted_window_id = Some(win_id);
            self._subscriptions.push(cx.on_window_closed(move |cx, id| {
                if id == win_id {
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

    pub(crate) fn on_visibility_changed(&mut self, vis: bool, s: &AppSession, cx: &mut Cx) {
        if self.is_visible == vis {
            return;
        }
        self.is_visible = vis;
        if !vis {
            self.live_dots.slot.cancel();
            self.invalidate_in_flight();
            self.darkbloom.clear_pending_confirmations();
            self.local.bio_viewer.cancel_in_flight();
        } else {
            self.sync_deep_link(cx);
            self.on_session_changed(s, cx);
            self.refresh_live_daemon_dots(s, true, false, cx);
            if self.active_tab == WorkTabId::Darkbloom {
                self.darkbloom.auto_refresh_done = false;
                self.maybe_auto_refresh_darkbloom(s, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_session_posture(&mut self, s: &AppSession, cx: &App) -> bool {
        let lp = self.last_posture;
        let down = s.offline_session_enforced
            || s.security_profile != SecurityProfile::PrivateCloud
            || s.locked;
        let p_chg = s.security_profile != lp.profile
            || s.offline_session_enforced != lp.offline
            || s.tor_available != lp.tor_available;
        let drift = s.policy_epoch != lp.policy_epoch
            || s.service_generation != lp.service_generation
            || p_chg
            || s.locked != lp.locked;
        if !drift
            && !(s.locked
                && (self.proposal_drawer.is_some() || self.local.bio_viewer.has_active_data()))
        {
            return false;
        }
        if down || drift {
            self.invalidate_in_flight();
            self.darkbloom.on_posture_change(s, down, drift);
            if s.service_generation != lp.service_generation {
                self.local.bio_viewer.cancel_in_flight();
            }
            if s.locked {
                self.live_dots.clear();
            } else {
                self.live_dots.slot.cancel();
                if down {
                    self.live_dots.darkbloom_running = false;
                }
                self.live_dots.checked_at = None;
            }
            self.sync_tab_rows(WorkTabId::Darkbloom, cx);
            if down {
                self.arkhai.orderbook = LiveLoadState::NotLoaded;
                clear_live_orderbook_cache();
                self.arkhai.confirming_clear_deals = false;
                self.arkhai.route = None;
                self.local.poidh_feed = LiveLoadState::NotLoaded;
                self.local.imd_live = LiveLoadState::NotLoaded;
                self.sync_tab_rows(WorkTabId::Poidh, cx);
                if s.locked {
                    self.proposal_drawer = None;
                    self.local.bio_preview = None;
                    self.local.bio_viewer.on_lock();
                }
            } else if p_chg {
                self.arkhai.route = None;
            }
            let now = chrono::Utc::now();
            if let LiveLoadState::Loaded(snap) = &mut self.arkhai.snapshot {
                let pos = Self::arkhai_posture_sess(s);
                let exp = snap.deals.iter().any(|d| {
                    let live_ok = !d.live_broadcast
                        || d.broadcast_status.as_deref() == Some("confirmed")
                        || d.escrow_uid.is_some();
                    let st_ok = matches!(
                        d.stage,
                        AlkahestStage::EscrowLocked | AlkahestStage::ArbiterCheck
                    );
                    live_ok
                        && st_ok
                        && deadline_passed(&d.terms.reclaim_deadline_utc, now) == Some(true)
                });
                if !exp
                    && let Some(dir) = self.service.db_path().parent()
                    && let Ok(fresh) =
                        ArkhaiJournal::open(dir).and_then(|j| j.snapshot_readonly(pos.clone(), now))
                {
                    *snap = fresh;
                } else {
                    snap.posture = pos;
                }
            }
            let pol = self.imd_policy(
                s.security_profile,
                s.offline_session_enforced,
                s.tor_available,
            );
            if let LiveLoadState::Loaded(imd) = &mut self.local.imd {
                imd.capabilities = pol.to_network_policy().capabilities(None, &[]);
            }
            if let LiveLoadState::Loaded(m) = &mut self.local.malibu {
                let eg = evaluate_egress_policy(
                    s.security_profile,
                    s.offline_session_enforced,
                    false,
                    false,
                    EgressTransport::DirectPrivateCloudOnly,
                );
                m.egress_allowed = eg.allowed;
                m.egress_reason = eg.reason;
            }
            if let LiveLoadState::Loaded(p) = &mut self.local.pearl
                && let Some(dir) = self.service.db_path().parent()
                && read_bounded_json::<PearlPersistedState>(&pearl_state_path(dir), 4 * 1024 * 1024)
                    .is_ok()
            {
                let ctx = PearlMcpDispatchContext {
                    data_dir: dir,
                    security_profile: s.security_profile,
                    has_api_key: p.has_api_key,
                    is_remote_lease: false,
                    offline_session_enforced: s.offline_session_enforced,
                    tor_running: s.tor_available,
                };
                apply_pearl_readiness_json(p, &evaluate_pearl_readiness(&ctx, &p.persisted, now));
            }
        }
        if let Some(d) = self.proposal_drawer.as_mut()
            && drift
        {
            d.revalidate(LivePosture {
                policy_epoch: s.policy_epoch,
                service_generation: s.service_generation,
                revision: self.fetch_token.revision,
                profile: s.security_profile,
                offline: s.offline_session_enforced,
                tor_available: s.tor_available,
            });
        }
        self.last_posture = PostureCache::from_session(s);
        true
    }

    pub(crate) fn on_session_changed(&mut self, s: &AppSession, cx: &mut Cx) {
        let changed = self.sync_session_posture(s, cx);
        self.maybe_auto_refresh_darkbloom(s, cx);
        if changed {
            self.refresh_live_daemon_dots(s, false, false, cx);
            cx.notify();
        }
    }

    pub(crate) fn select_tab(&mut self, tab: WorkTabId, w: &mut Window, cx: &mut Cx) {
        if self.active_tab == tab {
            return;
        }
        self.apply_sub_route(Some(tab.slug()), None, cx);
        if let Some(v) = self.pending_sync_search.take()
            && let Some(inp) = &self.search_input
        {
            inp.update(cx, |s, cx| s.set_value(v, w, cx));
        }
        self.maybe_auto_refresh_darkbloom_from_session(cx);
        let sess = self.session.read(cx).clone();
        self.refresh_live_daemon_dots(&sess, true, false, cx);
        cx.notify();
    }

    pub(crate) fn on_break_ui_mode_changed(&mut self, mode: BreakUiMode, cx: &mut Cx) {
        self.invalidate_in_flight();
        self.darkbloom.clear_pending_confirmations();
        super::yukon::on_yukon_break_ui_changed(&self.window_id, mode, cx);
        let locked = self.session.read(cx).locked;
        if locked {
            self.local.bio_viewer.on_lock();
        } else {
            self.local.bio_viewer.on_break_ui_change(mode);
        }
        if mode == BreakUiMode::Normal
            && !locked
            && let Some(dir) = self.data_dir()
        {
            self.darkbloom
                .reset_draft_from_disk(DarkbloomUiSettings::load_readonly(&dir));
        }
        let sess = self.session.read(cx).clone();
        if mode == BreakUiMode::Normal {
            self.refresh_live_daemon_dots(&sess, true, false, cx);
        } else {
            self.live_dots.clear();
        }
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
        let m = format!(
            "BreakUI mode switched to {} (data boundary swap only).",
            mode.label()
        );
        self.succeed(m, cx);
    }

    pub(crate) fn filtered_rows(&self, cx: &App) -> Vec<WorkItemRow> {
        let srv = self.active_tab == WorkTabId::Taskmarket
            && self.break_ui_mode(cx) == BreakUiMode::Normal
            && !self.submitted_query.is_empty()
            && self.filter_query.trim() == self.submitted_query.trim();
        let q = pick(srv, "", self.filter_query.as_str());
        self.rows_by_tab
            .get(&self.active_tab)
            .map(|rs| {
                rs.iter()
                    .filter(|r| r.matches_filter(q, &self.active_facet))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
    pub(crate) fn total_tab_row_count(&self) -> usize {
        self.rows_by_tab.get(&self.active_tab).map_or(0, Vec::len)
    }

    pub(crate) fn selected_row(&self, cx: &App) -> Option<WorkItemRow> {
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
                        self.tm
                            .highlighted_rows
                            .iter()
                            .find(|r| r.id == id)
                            .cloned()
                    })
                    .flatten()
            })?;
        let norm_tm =
            row.tab == WorkTabId::Taskmarket && self.break_ui_mode(cx) == BreakUiMode::Normal;
        Some(if norm_tm {
            self.cached_taskmarket_detail(&row).unwrap_or(row)
        } else {
            row
        })
    }

    pub(crate) fn live_rows_for_tab(&self, tab: WorkTabId) -> Vec<WorkItemRow> {
        match tab {
            WorkTabId::Darkbloom => {
                let host = is_apple_silicon_host(self.service.platform_capabilities());
                if host && self.darkbloom.is_live_connected() {
                    self.darkbloom
                        .telemetry
                        .models
                        .iter()
                        .map(darkbloom_model_to_work_row)
                        .collect()
                } else {
                    Vec::new()
                }
            }
            WorkTabId::Taskmarket => self.tm.live_rows.clone(),
            WorkTabId::Arkhai => self.arkhai.snapshot.loaded().map_or_else(Vec::new, |s| {
                let d = s.deals.iter().map(WorkItemRow::from_arkhai_deal);
                d.chain(s.proposals.iter().map(WorkItemRow::from_arkhai_proposal))
                    .collect()
            }),
            WorkTabId::Bio => self.local.bio.loaded().map_or_else(Vec::new, |b| {
                let nb = b.notebooks.iter().map(WorkItemRow::from_bio_notebook);
                nb.chain(b.operations.iter().map(WorkItemRow::from_bio_science_op))
                    .collect()
            }),
            WorkTabId::Pearl => self.local.pearl.loaded().map_or_else(Vec::new, |p| {
                p.persisted
                    .recent_receipts
                    .iter()
                    .map(WorkItemRow::from_pearl_receipt)
                    .collect()
            }),
            WorkTabId::Poidh => {
                let mut r: Vec<WorkItemRow> =
                    self.local.poidh.loaded().map_or_else(Vec::new, |p| {
                        p.ops.iter().map(WorkItemRow::from_poidh_op).collect()
                    });
                if let Some(f) = self.local.poidh_feed.loaded() {
                    r.extend(f.items.iter().map(WorkItemRow::from_poidh_feed_item));
                }
                r
            }
            WorkTabId::Imd => self.local.imd.loaded().map_or_else(Vec::new, |i| {
                let pr = i.proposals.iter().map(WorkItemRow::from_imd_proposal);
                let cp = i
                    .cached_pages
                    .iter()
                    .map(|(k, v)| WorkItemRow::from_imd_cached(k, v));
                let qr = i
                    .quarantined_items
                    .iter()
                    .map(|(n, b)| WorkItemRow::from_imd_quarantined(n, *b));
                pr.chain(cp).chain(qr).collect()
            }),
            WorkTabId::Malibu => self.local.malibu.loaded().map_or_else(Vec::new, |m| {
                m.proposals
                    .iter()
                    .map(WorkItemRow::from_malibu_proposal)
                    .collect()
            }),
            _ => Vec::new(),
        }
    }

    pub(crate) fn sync_tab_rows(&mut self, tab: WorkTabId, cx: &App) {
        if self.break_ui_mode(cx) == BreakUiMode::Normal {
            let rows = self.live_rows_for_tab(tab);
            self.rows_by_tab.insert(tab, rows);
        }
    }

    fn local_load_status(&self, tab: WorkTabId) -> Option<(bool, Option<&str>)> {
        fn st<T>(s: &LiveLoadState<T>) -> (bool, Option<&str>) {
            (s.loaded().is_some(), s.error())
        }
        Some(match tab {
            WorkTabId::Arkhai => st(&self.arkhai.snapshot),
            WorkTabId::Bio => st(&self.local.bio),
            WorkTabId::Pearl => st(&self.local.pearl),
            WorkTabId::Poidh => st(&self.local.poidh),
            WorkTabId::Imd => st(&self.local.imd),
            WorkTabId::Malibu => st(&self.local.malibu),
            _ => return None,
        })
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
            let lease = self.live_darkbloom_lease_state();
            return self
                .darkbloom
                .empty_copy(self.service.platform_capabilities(), &lease);
        }
        if self.active_tab == WorkTabId::Taskmarket {
            let d = "Search or paste taskmarket.dev/tasks/<id> above, or click Refresh when Cloud is allowed.";
            return ("No live records yet", d.into());
        }
        if let Some((loaded, err)) = self.local_load_status(self.active_tab) {
            if let Some(r) = err {
                return ("Local snapshot error", r.to_owned());
            }
            if !loaded {
                let d = format!(
                    "{} not inspected yet. Click Load Snapshot or Refresh.",
                    spec.label
                );
                return ("Snapshot not loaded yet", d);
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
            format!("No live {} loaded for this profile yet.", spec.item_nouns.1),
        )
    }

    pub(crate) fn pending_reconcile_count(&self, tab: WorkTabId, cx: &App) -> usize {
        if self.break_ui_mode(cx) == BreakUiMode::Normal && tab == WorkTabId::Arkhai {
            return self.arkhai.snapshot.loaded().map_or(0, |s| {
                s.action_graph.in_flight_tx_count
                    + s.reclaimable_deal_count
                    + s.pending_proposal_count
            });
        }
        self.rows_by_tab
            .get(&tab)
            .map_or(0, |rs| rs.iter().filter(|r| r.needs_reconcile).count())
    }

    pub(crate) fn active_blockers(&self, s: &AppSession, cx: &App) -> Vec<ActionBlocker> {
        evaluate_action_graph(ActionGraphInput {
            tab: self.active_tab,
            profile: s.security_profile,
            offline: s.offline_session_enforced,
            tor_available: s.tor_available,
            locked: s.locked,
            caps: self.service.platform_capabilities(),
            pending_reconcile_count: self.pending_reconcile_count(self.active_tab, cx),
            has_tempo_collision: !self.visa_active_tempo_tasks.is_empty(),
            pearl_cap_reached: self.active_tab == WorkTabId::Pearl && self.is_pearl_cap_reached(),
            has_open_proposal: self.proposal_drawer.is_some(),
        })
    }

    pub(crate) fn is_network_allowed(&self, s: &AppSession) -> bool {
        !s.offline_session_enforced && s.security_profile == SecurityProfile::PrivateCloud
    }

    pub(crate) fn read_only_pearl_spend(&self) -> Option<(PearlSpendSummary, u64)> {
        match &self.local.pearl {
            LiveLoadState::Loaded(ro) => {
                return Some((
                    ro.spend.clone(),
                    ro.persisted.profile.daily_spend_cap_micro_usd,
                ));
            }
            LiveLoadState::Error { .. } => return None,
            LiveLoadState::NotLoaded => {}
        }
        let dir = self.data_dir()?;
        let p = read_bounded_json::<PearlPersistedState>(&pearl_state_path(&dir), 4 * 1024 * 1024)
            .ok()??;
        Some((
            pearl_active_spend_summary(&dir, chrono::Utc::now()),
            p.profile.daily_spend_cap_micro_usd,
        ))
    }
    pub(crate) fn is_pearl_cap_reached(&self) -> bool {
        self.read_only_pearl_spend()
            .is_some_and(|(s, cap)| cap > 0 && s.effective_today_micro_usd >= cap)
    }

    pub(crate) fn proposal_block_reason(
        &self,
        d: &WorkProposalDrawer,
        s: &AppSession,
    ) -> Option<String> {
        if s.locked {
            return Some("Session locked — approval refused.".into());
        }
        if let Some(sr) = &d.stale_reason {
            return Some(sr.clone());
        }
        if d.outcome_status.is_some() {
            return Some("Preview already staged for this revision.".into());
        }
        if !d.ack_checked {
            return Some("Check the required risk acknowledgment first.".into());
        }
        let is_sim = d.tab == WorkTabId::Arkhai
            && (d.operation_id == "arkhai.approve_agent_proposal.v3"
                || d.clear_sign_lines
                    .iter()
                    .any(|(k, v)| k == "Mode" && v == "Local Simulation"));
        if d.tab.spec().requires_private_cloud_online && !is_sim && !self.is_network_allowed(s) {
            return Some("Network execution blocked by global privacy profile. Switch to Cloud allowed in Settings.".into());
        }
        if d.tab == WorkTabId::Poidh && !s.tor_available {
            return Some("POIDH Step-1 shielded transfer requires active Tor routing; clearnet fallback is blocked.".into());
        }
        if d.tab == WorkTabId::Pearl && self.is_pearl_cap_reached() {
            return Some("Pearl durable UTC spend cap reached.".into());
        }
        if d.tab == WorkTabId::Taskmarket
            && let Some(cid) = d.chain_id
        {
            return check_visa_tempo_collision(cid, &d.row_id, &self.visa_active_tempo_tasks);
        }
        None
    }

    pub(crate) fn submit_taskmarket_search(&mut self, cx: &mut Cx) {
        let query = self.filter_query.trim().to_owned();
        self.submitted_query = query.clone();
        let op = match task_link_target(&query) {
            Some((api_base, _)) => TaskmarketFetchOp::Link {
                raw: query,
                api_base,
            },
            None => TaskmarketFetchOp::Search { query },
        };
        self.run_taskmarket_fetch(op, cx);
    }
    pub(crate) fn load_highlighted_tasks(&mut self, cx: &mut Cx) {
        self.run_taskmarket_fetch(TaskmarketFetchOp::HighlightedOnly, cx);
    }

    pub(crate) fn cache_resolved_taskmarket_detail(&mut self, d: &WorkItemRow, cx: &App) {
        if d.tab != WorkTabId::Taskmarket || !d.has_full_taskmarket_detail() {
            return;
        }
        self.tm
            .resolved_details
            .insert((d.id.clone(), d.chain_id), d.clone());
        let hit = |r: &WorkItemRow| {
            let link_eq = r.identifier == d.identifier
                || task_link_target(&r.identifier) == task_link_target(&d.identifier);
            r.id == d.id && (r.chain_id == d.chain_id || (r.chain_id.is_none() && link_eq))
        };
        let mut updated = false;
        for row in &mut self.tm.live_rows {
            if hit(row) {
                *row = d.clone();
                updated = true;
            }
        }
        if !updated {
            self.tm.live_rows.insert(0, d.clone());
        }
        for row in &mut self.tm.highlighted_rows {
            if hit(row) {
                *row = d.clone();
            }
        }
        if self.break_ui_mode(cx) == BreakUiMode::Normal {
            self.rows_by_tab
                .insert(WorkTabId::Taskmarket, self.tm.live_rows.clone());
        }
    }

    pub(crate) fn cached_taskmarket_detail(&self, r: &WorkItemRow) -> Option<WorkItemRow> {
        if r.has_full_taskmarket_detail() {
            return Some(r.clone());
        }
        if let Some(h) = self.tm.resolved_details.get(&(r.id.clone(), r.chain_id))
            && h.id == r.id
            && h.chain_id == r.chain_id
        {
            return Some(h.clone());
        }
        if r.chain_id.is_none()
            && let Some(tgt) = task_link_target(&r.identifier)
        {
            return self
                .tm
                .resolved_details
                .values()
                .find(|h| h.id == r.id && task_link_target(&h.identifier).as_ref() == Some(&tgt))
                .cloned();
        }
        None
    }

    pub(crate) fn open_taskmarket_row(
        &mut self,
        row: WorkItemRow,
        intent: TaskDetailIntent,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let is_locked = self.session.read(cx).locked;
        if row.tab != WorkTabId::Taskmarket || self.break_ui_mode(cx) != BreakUiMode::Normal {
            self.select_row_id(row.id.clone(), cx);
            if intent == TaskDetailIntent::IsolatedChat
                && !is_locked
                && self.break_ui_mode(cx) == BreakUiMode::Normal
            {
                self.launch_isolated_taskmarket_draft_ready(&row, w, cx);
            }
            return;
        }
        self.tm.pending_detail_retry = None;
        if let Some(res) = self.cached_taskmarket_detail(&row) {
            self.cache_resolved_taskmarket_detail(&res, cx);
            self.selected_item_id = Some(res.id.clone());
            self.tm.last_selected_id = Some(res.id.clone());
            if intent == TaskDetailIntent::IsolatedChat && !is_locked {
                self.launch_isolated_taskmarket_draft_ready(&res, w, cx);
            } else {
                self.error_notice = None;
                cx.notify();
            }
            return;
        }
        if !self
            .tm
            .live_rows
            .iter()
            .any(|r| r.id == row.id && r.chain_id == row.chain_id)
        {
            self.tm.live_rows.insert(0, row.clone());
            self.rows_by_tab
                .insert(WorkTabId::Taskmarket, self.tm.live_rows.clone());
        }
        self.selected_item_id = Some(row.id.clone());
        self.tm.last_selected_id = Some(row.id.clone());
        self.fetch_taskmarket_detail_for_row(row, intent, w, cx);
    }

    pub(crate) fn retry_pending_taskmarket_detail(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(p) = self.tm.pending_detail_retry.clone() {
            self.open_taskmarket_row(p.row, p.intent, w, cx);
        }
    }

    fn taskmarket_preflight(
        &self,
        s: &ServiceSnapshot,
        lm: &str,
        nm: &str,
        tm: &str,
    ) -> Result<(PathBuf, Option<u16>, Option<String>), String> {
        if s.locked {
            return Err(lm.into());
        }
        if s.offline_session_enforced || s.security_profile != SecurityProfile::PrivateCloud {
            return Err(nm.into());
        }
        let (tp, tu) = self.live_managed_tor_endpoint();
        if self.taskmarket_via_tor && (!s.tor_available || (tp.is_none() && tu.is_none())) {
            return Err(tm.into());
        }
        let dir = self
            .data_dir()
            .ok_or_else(|| "Profile data directory is unavailable.".to_owned())?;
        Ok((dir, tp, tu))
    }

    fn finish_if_live_private_cloud(
        &mut self,
        tok: AsyncToken,
        ce: u64,
        cg: u64,
        on_td: impl FnOnce(&mut Self, &App),
        cx: &mut Cx,
    ) -> bool {
        if self.fetch_token != tok || !self.is_visible {
            return false;
        }
        let ok = self.service.snapshot().ok().is_some_and(|l| {
            !l.locked
                && !l.offline_session_enforced
                && l.security_profile == SecurityProfile::PrivateCloud
                && l.policy_epoch == ce
                && l.service_generation == cg
        });
        self.refresh_busy = false;
        self.in_flight_abort = None;
        if !ok {
            if self
                .status_notice
                .as_deref()
                .is_some_and(|s| s.starts_with("Loading "))
            {
                self.status_notice = None;
            }
            on_td(self, cx);
            cx.notify();
            return false;
        }
        true
    }

    fn spawn_cloud_raw<T, Fut>(
        &mut self,
        spec: FetchSpec<'_>,
        work: Fut,
    ) -> (AsyncToken, u64, u64, smol::channel::Receiver<T>)
    where
        T: Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
    {
        let token = self.invalidate_in_flight();
        self.refresh_busy = true;
        self.error_notice = None;
        self.status_notice = Some(spec.msg);
        let (ce, cg, extra) = (
            spec.snap.policy_epoch,
            spec.snap.service_generation,
            spec.abort,
        );
        let (tx, rx) = smol::channel::bounded(1);
        let h = self.service.runtime_bridge().spawn(async move {
            let _ = tx.send(work.await).await;
        });
        self.in_flight_abort = Some(Box::new(move || {
            if let Some(c) = extra {
                c();
            }
            h.abort();
        }));
        (token, ce, cg, rx)
    }

    fn spawn_private_cloud_fetch<T, Fut, Apply, Teardown>(
        &mut self,
        spec: FetchSpec<'_>,
        work: Fut,
        on_td: Teardown,
        on_res: Apply,
        cx: &mut Cx,
    ) where
        T: Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        Apply: FnOnce(&mut Self, T, &mut Cx) + 'static,
        Teardown: FnOnce(&mut Self, &App) + 'static,
    {
        let (token, ce, cg, rx) = self.spawn_cloud_raw(spec, work);
        cx.spawn(async move |weak, cx| {
            let Ok(out) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if !this.finish_if_live_private_cloud(token, ce, cg, on_td, cx) {
                    return;
                }
                on_res(this, out, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn fetch_taskmarket_detail_for_row(
        &mut self,
        row: WorkItemRow,
        intent: TaskDetailIntent,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        let lm = "Unlock Cloak to load the full task brief before opening Isolated Chat.";
        let nm = "Full task brief unavailable while privacy mode blocks network calls. Switch to Cloud allowed and click Retry.";
        let tm = "Managed Tor daemon is not running yet. Start Tor or switch Tor to Direct, then click Retry.";
        let (dir, tp, tu) = match self.taskmarket_preflight(&snap, lm, nm, tm) {
            Ok(v) => v,
            Err(msg) => {
                self.tm.pending_detail_retry = Some(PendingTaskDetailRetry {
                    row,
                    intent,
                    error: msg.clone(),
                });
                return self.fail(msg, cx);
            }
        };
        self.tm.pending_detail_retry = None;
        let op = TaskmarketFetchOp::Detail {
            task_id: row.id.clone(),
            link: row.identifier.clone(),
            expected_chain_id: row.chain_id,
        };
        let spec = FetchSpec {
            snap: &snap,
            msg: format!("Loading full brief for {}…", row.id),
            abort: None,
        };
        let work = execute_taskmarket_op(
            op,
            dir,
            snap.security_profile,
            tp,
            tu,
            self.taskmarket_via_tor,
        );
        let (token, ce, cg, rx) = self.spawn_cloud_raw(spec, work);
        let win_h = w.window_handle();
        cx.spawn(async move |weak, cx| {
            let Ok(out) = rx.recv().await else {
                return;
            };
            let _ = cx.update_window(win_h, |_, w, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.finish_if_live_private_cloud(token, ce, cg, |_, _| {}, cx) {
                        return;
                    }
                    if let Some(d) = out.resolved_detail {
                        this.tm.pending_detail_retry = None;
                        this.cache_resolved_taskmarket_detail(&d, cx);
                        this.selected_item_id = Some(d.id.clone());
                        this.tm.last_selected_id = Some(d.id.clone());
                        if d.flagged_untrusted {
                            let fb =
                                "Refusing isolated draft launch for flagged/untrusted task brief."
                                    .into();
                            this.fail(out.error.unwrap_or(fb), cx);
                        } else if intent == TaskDetailIntent::IsolatedChat {
                            this.launch_isolated_taskmarket_draft_ready(&d, w, cx);
                        } else {
                            this.status_notice = out.notice;
                            this.error_notice = out.error;
                            cx.notify();
                        }
                    } else {
                        let e = out.error.unwrap_or_else(|| {
                            format!("Could not load full brief for {}.", row.id)
                        });
                        this.tm.pending_detail_retry = Some(PendingTaskDetailRetry {
                            row: row.clone(),
                            intent,
                            error: e.clone(),
                        });
                        this.fail(e, cx);
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn run_taskmarket_fetch(&mut self, op: TaskmarketFetchOp, cx: &mut Cx) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        let lm = "Unlock Cloak before querying live Taskmarket listings.";
        let nm = "Taskmarket network requests are paused by your privacy mode. Switch to Cloud allowed in Settings.";
        let tm = "Managed Tor daemon is not running yet. Start Tor or switch Tor to Direct before retrying.";
        let (dir, tp, tu) = match self.taskmarket_preflight(&snap, lm, nm, tm) {
            Ok(v) => v,
            Err(m) => return self.fail(m, cx),
        };
        let is_all = matches!(op, TaskmarketFetchOp::RefreshAll { .. });
        let spec = FetchSpec {
            snap: &snap,
            msg: "Loading live Taskmarket data…".into(),
            abort: None,
        };
        let work = execute_taskmarket_op(
            op,
            dir,
            snap.security_profile,
            tp,
            tu,
            self.taskmarket_via_tor,
        );
        self.spawn_private_cloud_fetch(
            spec,
            work,
            |_, _| {},
            move |this, out, cx| {
                if is_all && (out.rows.is_some() || out.highlighted.is_some()) {
                    this.tm.resolved_details.clear();
                    this.tm.pending_detail_retry = None;
                }
                if let Some(rows) = out.rows {
                    this.tm.live_rows = rows;
                    if this.break_ui_mode(cx) == BreakUiMode::Normal {
                        this.rows_by_tab
                            .insert(WorkTabId::Taskmarket, this.tm.live_rows.clone());
                    }
                }
                if let Some(d) = out.resolved_detail {
                    this.cache_resolved_taskmarket_detail(&d, cx);
                    this.tm.pending_detail_retry = None;
                }
                if let Some(hl) = out.highlighted {
                    this.tm.highlighted_rows = hl;
                    this.tm.highlighted_partial_error = out.highlighted_partial_error;
                } else if out.highlighted_partial_error.is_some() {
                    this.tm.highlighted_partial_error = out.highlighted_partial_error;
                }
                if let Some(sel) = out.select_id {
                    this.selected_item_id = Some(sel.clone());
                    this.tm.last_selected_id = Some(sel);
                }
                this.status_notice = out.notice;
                this.error_notice = out.error;
            },
            cx,
        );
    }

    pub(crate) fn refresh_live_daemon_dots(
        &mut self,
        s: &AppSession,
        force: bool,
        allow_local_darkbloom: bool,
        cx: &mut Cx,
    ) {
        let in_break = self.break_ui_mode(cx) != BreakUiMode::Normal;
        if !self.is_visible || in_break || s.locked {
            if in_break || s.locked {
                self.live_dots.clear();
            } else {
                self.live_dots.slot.cancel();
            }
            return;
        }
        if !force
            && (self.live_dots.slot.busy
                || self
                    .live_dots
                    .checked_at
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(10)))
        {
            return;
        }
        let mac_si = is_apple_silicon_host(self.service.platform_capabilities());
        let is_fixture = self.service.is_fixture_mode();
        let data_dir = self.data_dir();
        let home_dir = data_dir.as_deref().map(|d| self.user_home_dir(d));
        let ant_ctx = self.antseed_mcp_ctx(s);
        let db_ctx = self.darkbloom_mcp_ctx(s);
        let check_malibu = mac_si && !is_fixture;
        let check_darkbloom = mac_si
            && !is_fixture
            && self.active_tab != WorkTabId::Darkbloom
            && (self.is_network_allowed(s) || allow_local_darkbloom);
        let cap = (
            s.policy_epoch,
            s.service_generation,
            s.security_profile,
            s.offline_session_enforced,
        );
        let gen_id = self.live_dots.slot.cancel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_bg = std::sync::Arc::clone(&cancel);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let join = self
            .service
            .runtime_bridge()
            .handle()
            .spawn_blocking(move || {
                use std::sync::atomic::Ordering;
                if cancel_bg.load(Ordering::Acquire) {
                    return;
                }
                let ant = data_dir.as_deref().is_some_and(|dir| {
                    dispatch_antseed_mcp_tool(dir, "cloak_antseed_health", &json!({}), &ant_ctx)
                        .ok()
                        .and_then(|v| v.get("health").cloned())
                        .and_then(|h| serde_json::from_value(h).ok())
                        .is_some_and(|h| antseed_is_running(&h))
                });
                if cancel_bg.load(Ordering::Acquire) {
                    return;
                }
                let mal = check_malibu && is_verified_malibu_owner_socket();
                if cancel_bg.load(Ordering::Acquire) {
                    return;
                }
                let db = if check_darkbloom
                    && let (Some(dir), Some(home)) = (data_dir.as_deref(), home_dir.as_deref())
                {
                    Some(probe_darkbloom_running_blocking(dir, home, &db_ctx))
                } else {
                    None
                };
                if !cancel_bg.load(Ordering::Acquire) {
                    let _ = tx.send((db, ant, mal));
                }
            });
        let task = cx.spawn(async move |weak, cx| {
            let out = loop {
                match rx.try_recv() {
                    Ok(v) => break Some(v),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break None,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        let t = std::time::Duration::from_millis(12);
                        cx.background_executor().timer(t).await;
                    }
                }
            };
            let _ = weak.update(cx, |this, cx| {
                if this.live_dots.slot.gen_id != gen_id {
                    return;
                }
                this.live_dots.slot.finish();
                let live_ok = this
                    .service
                    .snapshot()
                    .ok()
                    .is_some_and(|l| posture_eq(&l, cap));
                if !this.is_visible || this.break_ui_mode(cx) != BreakUiMode::Normal || !live_ok {
                    return;
                }
                let Some((db, ant, mal)) = out else {
                    return;
                };
                let next_db = db.unwrap_or(this.live_dots.darkbloom_running);
                let changed = this.live_dots.darkbloom_running != next_db
                    || this.live_dots.antseed_running != ant
                    || this.live_dots.malibu_running != mal;
                this.live_dots.darkbloom_running = next_db;
                this.live_dots.antseed_running = ant;
                this.live_dots.malibu_running = mal;
                this.live_dots.checked_at = Some(std::time::Instant::now());
                if changed {
                    cx.notify();
                }
            });
        });
        self.live_dots.slot.busy = true;
        self.live_dots.slot.cancel = Some(cancel);
        self.live_dots.slot.abort = Some(Box::new(move || join.abort()));
        self.live_dots.slot.task = Some(task);
    }

    pub(crate) fn is_work_tab_live_running(
        &self,
        tab: WorkTabId,
        s: &AppSession,
        cx: &App,
    ) -> bool {
        if self.break_ui_mode(cx) != BreakUiMode::Normal || s.locked {
            return false;
        }
        let caps = self.service.platform_capabilities();
        match tab {
            WorkTabId::Darkbloom => {
                if !is_apple_silicon_host(caps) {
                    return false;
                }
                let have_panel_state = self.darkbloom.has_completed_probe
                    || self.darkbloom.telemetry.status.is_some()
                    || self.darkbloom.stale_reason.is_some()
                    || self.darkbloom.connection_error.is_some();
                if self.service.is_fixture_mode()
                    || (self.active_tab == WorkTabId::Darkbloom && have_panel_state)
                {
                    matches!(
                        self.live_darkbloom_lease_state().kind,
                        LeaseKind::Running(_)
                    )
                } else {
                    self.live_dots.darkbloom_running && self.detect_fg_preemption().is_none()
                }
            }
            WorkTabId::Antseed => self.live_dots.antseed_running,
            WorkTabId::Malibu => is_apple_silicon_host(caps) && self.live_dots.malibu_running,
            _ => false,
        }
    }

    pub(crate) fn trigger_refresh(&mut self, cx: &mut Cx) {
        if !self.is_visible {
            return;
        }
        let sess = self.session.read(cx).clone();
        self.refresh_live_daemon_dots(&sess, true, true, cx);
        if self.active_tab == WorkTabId::Taskmarket && self.break_ui_mode(cx) == BreakUiMode::Normal
        {
            let op = TaskmarketFetchOp::RefreshAll {
                query: self.submitted_query.clone(),
            };
            return self.run_taskmarket_fetch(op, cx);
        }
        match self.active_tab {
            WorkTabId::Darkbloom => return self.refresh_darkbloom_state(cx),
            WorkTabId::Arkhai => return self.load_arkhai_snapshot(cx),
            WorkTabId::Bio => return self.load_bio_state(cx),
            WorkTabId::Pearl => return self.load_pearl_state(cx),
            WorkTabId::Poidh => return self.load_poidh_state(cx),
            WorkTabId::Imd => return self.load_imd_state(cx),
            WorkTabId::Malibu => return self.load_malibu_state(cx),
            _ => {}
        }
        let spec = self.active_tab.spec();
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            self.sync_session_posture(&AppSession::from_snapshot(&snap), cx);
            return;
        }
        let online = !snap.offline_session_enforced
            && snap.security_profile == SecurityProfile::PrivateCloud;
        if spec.requires_private_cloud_online && !online {
            let m = format!(
                "{} refresh paused: global privacy mode blocks direct network calls.",
                spec.label
            );
            return self.fail(m, cx);
        }
        self.sync_session_posture(&AppSession::from_snapshot(&snap), cx);
        self.invalidate_in_flight();
        let pos = self.posture_from_snap(&snap);
        if let Some(d) = self.proposal_drawer.as_mut() {
            d.revalidate(pos);
        }
        let m = format!(
            "{}: status synced (gen {}, epoch {}).",
            spec.label, snap.service_generation, snap.policy_epoch
        );
        self.succeed(m, cx);
    }

    pub(crate) fn open_proposal_for_row(&mut self, row: &WorkItemRow, cx: &mut Cx) {
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before opening approval review.", cx);
        }
        if let Some(cid) = row.chain_id
            && row.tab == WorkTabId::Taskmarket
            && let Some(m) = check_visa_tempo_collision(cid, &row.id, &self.visa_active_tempo_tasks)
        {
            return self.fail(m, cx);
        }
        if row.flagged_untrusted {
            return self.fail("Item is quarantined or flagged. Resolve locally first.", cx);
        }
        let op_id = row
            .proposal_operation_id
            .clone()
            .unwrap_or_else(|| format!("{}.review.v3", row.tab.slug()));
        let val = row
            .formatted_value()
            .unwrap_or_else(|| "Zero-fee / non-monetary".into());
        let mut lines = vec![
            ("Target".into(), row.title.clone()),
            ("Identifier".into(), row.identifier.clone()),
            ("Value".into(), val),
        ];
        if let Some(cid) = row.chain_id {
            lines.push(("Chain ID".into(), cid.to_string()));
        }
        lines.extend(row.detail_notes.iter().cloned());
        let eff_p = json!({
            "schema": "cloak.approval_binding.v3", "operationId": op_id, "tab": row.tab.slug(),
            "itemId": row.id, "identifier": row.identifier, "chainId": row.chain_id,
            "amountMicroUsd": row.amount_micro_usd, "policyEpoch": snap.policy_epoch,
            "serviceGeneration": snap.service_generation, "revision": self.fetch_token.revision,
        });
        let Ok(effect_digest_sha256) = cloak_core::jcs::sha256_prefixed_jcs(&eff_p) else {
            return self.fail("Failed to compute JCS digest.", cx);
        };
        let prof = match snap.security_profile {
            SecurityProfile::LocalOnly => "localOnly",
            SecurityProfile::AnonCloud => "anonCloud",
            SecurityProfile::PrivateCloud => "privateCloud",
        };
        let pos_p = json!({
            "policyEpoch": snap.policy_epoch, "serviceGeneration": snap.service_generation,
            "offlineSessionEnforced": snap.offline_session_enforced, "torAvailable": snap.tor_available,
            "securityProfile": prof,
        });
        let Ok(posture_hash) = cloak_core::jcs::sha256_prefixed_jcs(&pos_p) else {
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
            clear_sign_lines: lines,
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
            effect_digest_sha256,
            stale_reason: None,
            outcome_status: None,
        });
        self.error_notice = None;
        cx.notify();
    }

    fn finish_drawer_ok(&mut self, dm: String, notice: String, reload_arkhai: bool, cx: &mut Cx) {
        if let Some(d) = self.proposal_drawer.as_mut() {
            d.outcome_status = Some(dm);
        }
        if reload_arkhai {
            self.load_arkhai_snapshot(cx);
        }
        self.succeed(notice, cx);
    }

    pub(crate) fn approve_staged_proposal(&mut self, cx: &mut Cx) {
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        let (live_sess, posture) = (
            AppSession::from_snapshot(&snap),
            self.posture_from_snap(&snap),
        );
        if let Some(d) = self.proposal_drawer.as_mut()
            && !d.revalidate(posture)
        {
            let m = d.stale_reason.clone().unwrap_or_default();
            return self.fail(m, cx);
        }
        let Some(ds) = self.proposal_drawer.clone() else {
            return;
        };
        if let Some(r) = self.proposal_block_reason(&ds, &live_sess) {
            return self.fail(r, cx);
        }
        let op = ds.operation_id.as_str();
        if let Some(act) = op.strip_prefix("cloak_antseed_propose_action:") {
            let Some(dir) = self.data_dir() else {
                return self.fail("Profile data directory unavailable.", cx);
            };
            let args = json!({
                "action": act, "destination": "antseed://base/8453", "summary": ds.summary,
                "arguments": { "proposalId": ds.proposal_id, "effectDigestSha256": ds.effect_digest_sha256 },
                "maxCostMicroUsd": 0,
            });
            let ctx = self.antseed_mcp_ctx(&live_sess);
            return match dispatch_antseed_mcp_tool(
                &dir,
                "cloak_antseed_propose_action",
                &args,
                &ctx,
            ) {
                Ok(v) => {
                    let pid = vs(&v, &["proposalId"]).unwrap_or_else(|| "staged".into());
                    let sha = vs(&v, &["argsSha256"]).unwrap_or_default();
                    let dm = format!(
                        "Staged in Proposals Inbox ({pid} · {sha}) awaiting owner authorization."
                    );
                    let nm = format!(
                        "Antseed proposal {pid} staged via cloak_antseed_propose_action ({act})."
                    );
                    self.finish_drawer_ok(dm, nm, false, cx);
                }
                Err((_, c, m)) => self.fail(format!("Antseed proposal rejected ({c}): {m}"), cx),
            };
        }
        let is_ark = matches!(
            op,
            "arkhai.erc7730_lock.v3"
                | "arkhai.erc7730_reclaim.v3"
                | "arkhai.approve_agent_proposal.v3"
        );
        if is_ark {
            return self.execute_arkhai_approved_drawer(&ds, cx);
        }
        let dm = format!(
            "Local preview only — not queued in Proposals Inbox or broadcast (ApprovalBindingV3 JCS SHA-256, epoch {}, gen {}).",
            snap.policy_epoch, snap.service_generation
        );
        self.finish_drawer_ok(
            dm,
            format!("Local preview staged for {op} (not queued)."),
            false,
            cx,
        );
    }

    pub(crate) fn decline_staged_proposal(&mut self, cx: &mut Cx) {
        let Some(ds) = self.proposal_drawer.clone() else {
            return;
        };
        if ds.operation_id == "arkhai.approve_agent_proposal.v3"
            && self.break_ui_mode(cx) == BreakUiMode::Normal
        {
            let Some(snap) = self.snapshot_or_fail(cx) else {
                return;
            };
            if snap.locked {
                return self.fail("Unlock Cloak before declining an Arkhai proposal.", cx);
            }
            let Some(dir) = self.data_dir() else {
                return self.fail("Profile data directory is unavailable.", cx);
            };
            let Ok(j) = ArkhaiJournal::open(&dir) else {
                return self.fail("Could not open Arkhai journal.", cx);
            };
            if let Err(e) = j.resolve_proposal(&ds.row_id, false, chrono::Utc::now()) {
                return self.fail(format!("Proposal decline failed: {e}"), cx);
            }
            self.proposal_drawer = None;
            self.load_arkhai_snapshot(cx);
            self.succeed(format!("Declined Arkhai proposal {}.", ds.row_id), cx);
            return;
        }
        self.proposal_drawer = None;
        self.status_notice = Some("Local preview dismissed with zero effect.".into());
        cx.notify();
    }

    pub(crate) fn batch_reconcile_active_tab(&mut self, cx: &mut Cx) {
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail(
                "Unlock Cloak before inspecting pending Work operations.",
                cx,
            );
        }
        let normal = self.break_ui_mode(cx) == BreakUiMode::Normal;
        if normal && self.active_tab == WorkTabId::Darkbloom {
            let l = self.live_darkbloom_lease_state();
            return self.succeed(format!("Darkbloom: {} — {}", l.badge, l.detail), cx);
        }
        if normal && self.active_tab == WorkTabId::Arkhai {
            return match &self.arkhai.snapshot {
                LiveLoadState::NotLoaded => self.succeed(
                    "Arkhai SCM snapshot not loaded yet — click Load Snapshot first.",
                    cx,
                ),
                LiveLoadState::Error { reason } => {
                    self.fail(format!("Arkhai SCM snapshot error: {reason}"), cx)
                }
                LiveLoadState::Loaded(s) => {
                    let g = &s.action_graph;
                    let tot = g.in_flight_tx_count
                        + s.reclaimable_deal_count
                        + s.pending_proposal_count
                        + g.expired_demand_count;
                    let m = if tot == 0 {
                        format!(
                            "Arkhai SCM loaded ({} deals): 0 in-flight, 0 reclaimable, 0 pending proposals.",
                            s.deals.len()
                        )
                    } else {
                        format!(
                            "Arkhai SCM: {} in-flight, {} reclaimable, {} pending proposals, {} expired.",
                            g.in_flight_tx_count,
                            s.reclaimable_deal_count,
                            s.pending_proposal_count,
                            g.expired_demand_count
                        )
                    };
                    self.succeed(m, cx);
                }
            };
        }
        let lbl = self.active_tab.spec().label;
        if normal && let Some((loaded, err)) = self.local_load_status(self.active_tab) {
            if let Some(r) = err {
                return self.fail(format!("{lbl} snapshot error: {r}"), cx);
            }
            if !loaded {
                return self.succeed(
                    format!("{lbl} local state not loaded yet — click Load Snapshot first."),
                    cx,
                );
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
        let p = self.pending_reconcile_count(self.active_tab, cx);
        let msg = if p == 0 {
            format!(
                "No pending operations awaiting reconciliation in {lbl} (service gen {}).",
                snap.service_generation
            )
        } else {
            format!(
                "{} awaiting reconciliation in {lbl}.",
                human_plural(p, "operation", "operations")
            )
        };
        self.succeed(msg, cx);
    }

    pub(crate) fn launch_isolated_taskmarket_draft(
        &mut self,
        row: &WorkItemRow,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.open_taskmarket_row(row.clone(), TaskDetailIntent::IsolatedChat, w, cx);
    }

    pub(super) fn launch_isolated_taskmarket_draft_in_window(
        &mut self,
        row: &WorkItemRow,
        cx: &mut Cx,
    ) -> Option<bool> {
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            return None;
        }
        let snap = self.snapshot_or_fail(cx)?;
        if snap.locked {
            self.fail(
                "Unlock Cloak before opening an isolated Taskmarket draft.",
                cx,
            );
            return None;
        }
        if row.flagged_untrusted {
            self.fail(
                "Refusing isolated draft launch for flagged/untrusted task brief.",
                cx,
            );
            return None;
        }
        let draft = match IsolatedTaskmarketDraft::build(
            &row.id,
            &row.title,
            row.chain_id,
            row.public_brief.as_ref(),
            &row.subtitle,
        ) {
            Ok(d) => d,
            Err(e) => {
                self.fail(e, cx);
                return None;
            }
        };
        debug_assert!(draft.invariants_hold());
        let _ = self.service.workspace_open_isolated_work_thread(
            "taskmarket",
            &draft.task_id,
            &draft.prompt_body,
        );
        self.selected_item_id = Some(row.id.clone());
        self.tm.last_selected_id = Some(row.id.clone());
        self.tm.last_isolated_draft = Some(draft);
        self.tm.pending_detail_retry = None;
        Some(self.active_tab == WorkTabId::Taskmarket)
    }

    pub(super) fn finish_isolated_taskmarket_draft_notice(
        &mut self,
        row_id: &str,
        activated: bool,
        cx: &mut Cx,
    ) {
        let m = if activated {
            format!(
                "Opened isolated Local Chat thread for {row_id} (personal AI Profile & Memory excluded)."
            )
        } else {
            format!("Taskmarket draft prepared in Chat for {row_id}.")
        };
        self.succeed(m, cx);
    }

    fn launch_isolated_taskmarket_draft_ready(
        &mut self,
        row: &WorkItemRow,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(on_tm_tab) = self.launch_isolated_taskmarket_draft_in_window(row, cx) else {
            return;
        };
        let mut activated = false;
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |ws, cx| {
                if on_tm_tab && ws.should_activate_taskmarket_draft(cx) {
                    ws.select_sphere(CloakSphere::Chat, w, cx);
                    activated = true;
                }
            });
        }
        self.finish_isolated_taskmarket_draft_notice(&row.id, activated, cx);
    }

    pub(crate) fn run_pearl_zero_dollar_egress_preview(&mut self, cx: &mut Cx) {
        let schema = json!({
            "type": "object", "required": ["summary", "confidence"], "additionalProperties": false,
            "properties": {
                "summary": { "type": "string", "minLength": 1 },
                "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
            }
        });
        let sample = json!({ "summary": "Local JSON schema preview verified with $0 network egress.", "confidence": 0.98 });
        let res = cloak_core::validate_json_against_schema(&sample, &schema);
        let gate =
            canonicalize_and_gate_tool_call("read_notes", &sample.to_string(), Some(&schema));
        let lbl = self
            .local
            .pearl
            .loaded()
            .map_or(PearlResidency::Global.label(), |p| {
                p.persisted.profile.residency.label()
            });
        let ok = res.valid && matches!(gate.decision, ToolApprovalDecision::AutoAllowedReadOnly);
        let msg = if ok {
            format!(
                "$0 local egress preview passed ({} · tool gate OK · 0 bytes sent · residency {lbl}).",
                res.validated_by
            )
        } else {
            "Local JSON schema or tool gate preview flagged validation issues (0 bytes sent)."
                .into()
        };
        self.succeed(msg, cx);
    }

    pub(crate) fn set_arkhai_sub_tab(&mut self, tab: ArkhaiSubTab, cx: &mut Cx) {
        self.arkhai.sub_tab = tab;
        self.arkhai.confirming_clear_deals = false;
        cx.notify();
    }

    pub(crate) fn load_arkhai_snapshot(&mut self, cx: &mut Cx) {
        if self.session.read(cx).locked {
            return;
        }
        let pos = Self::arkhai_posture_sess(&self.session.read(cx).clone());
        let build = move |dir: &Path, _: &Path| {
            let snap = ArkhaiJournal::open(dir)
                .and_then(|j| j.snapshot_readonly(pos, chrono::Utc::now()))
                .map_err(|e| e.to_string())?;
            let n = human_plural(snap.deals.len(), "deal", "deals");
            let m = format!(
                "Loaded Arkhai SCM snapshot ({n}, {} pending approval).",
                snap.pending_proposal_count
            );
            Ok((snap, m))
        };
        self.run_local_load(
            WorkTabId::Arkhai,
            "Arkhai snapshot failed",
            build,
            |t, st| t.arkhai.snapshot = st,
            cx,
        );
    }

    pub(crate) fn update_arkhai_config(
        &mut self,
        net: Option<ArkhaiNetwork>,
        live: Option<bool>,
        reg: Option<Option<String>>,
        cx: &mut Cx,
    ) {
        let lk = "Unlock Cloak before changing Arkhai SCM settings.";
        self.mutate_arkhai_journal(
            lk,
            "Could not update Arkhai settings",
            |j| j.update_config(net, live, reg, None),
            |_| None,
            cx,
        );
    }

    pub(crate) fn fetch_arkhai_live_listings(&mut self, cx: &mut Cx) {
        let lk = "Unlock Cloak before fetching live Arkhai listings.";
        let Some(snap) = self.unlocked_visible_snap(lk, cx) else {
            return;
        };
        let pos = evaluate_arkhai_network_posture(
            snap.security_profile,
            snap.offline_session_enforced,
            snap.tor_available,
        );
        if !pos.allowed {
            let e = pos
                .block_reason
                .unwrap_or_else(|| "Arkhai live listings paused.".into());
            return self.fail(e, cx);
        }
        let url = self
            .arkhai
            .snapshot
            .loaded()
            .and_then(|s| s.config.registry_url.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ARKHAI_REGISTRY_URL.to_owned());
        let (prof, off, hrs) = (
            snap.security_profile,
            snap.offline_session_enforced,
            self.arkhai.router_hours.max(1),
        );
        let spec = FetchSpec {
            snap: &snap,
            msg: format!("Loading live SCM orderbook from {url}…"),
            abort: None,
        };
        let work = async move {
            fetch_live_listings(&url, None, hrs, true, prof, off, chrono::Utc::now(), false)
                .await
                .map_err(|e| e.to_string())
        };
        self.spawn_private_cloud_fetch(
            spec,
            work,
            |t, _| t.arkhai.orderbook = LiveLoadState::NotLoaded,
            |this, res, cx| match res {
                Ok(b) => {
                    let n = human_plural(b.listings.len(), "listing", "listings");
                    this.arkhai.orderbook = LiveLoadState::Loaded(b);
                    this.succeed(format!("Fetched {n} from Arkhai SCM registry."), cx);
                }
                Err(r) => {
                    this.arkhai.orderbook = LiveLoadState::Error { reason: r.clone() };
                    this.fail(format!("Arkhai orderbook fetch failed: {r}"), cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn run_arkhai_route_intent(&mut self, cx: &mut Cx) {
        let s = self.session.read(cx).clone();
        let req = ComputeIntentRequest {
            workload_label: format!(
                "{} GB compute burst ({} h)",
                self.arkhai.router_vram_gb, self.arkhai.router_hours
            ),
            required_vram_gb: self.arkhai.router_vram_gb,
            hours: self.arkhai.router_hours,
            max_budget_cents: 0,
            prefer_private_weights: self.arkhai.router_private_weights,
            needs_dedicated_vm: self.arkhai.router_dedicated_vm,
            host_ram_gb_override: None,
            security_profile: s.security_profile,
            offline_session_enforced: s.offline_session_enforced,
            has_tor_socket: s.tor_available,
        };
        let rec = route_compute_intent(&req);
        let h = rec.headline.clone();
        self.arkhai.route = Some(rec);
        self.succeed(h, cx);
    }

    pub(crate) fn run_arkhai_extract_quotes(&mut self, sample_fb: bool, cx: &mut Cx) {
        let raw = self.filter_query.trim();
        let sample = "seller-alpha: 1x H200 $3.10/hr 4h dedicated non-preemptible fees $0.50\nseller-beta: 1x H100 $2.35/hr 4h fixed-term";
        let input = pick(raw.is_empty() && sample_fb, sample, raw);
        if input.is_empty() {
            return self.fail(
                "Paste a compute quote above, or run the local sample scrub.",
                cx,
            );
        }
        let hrs = self.arkhai.router_hours.max(1);
        match extract_and_scrub_quotes(input, ArkhaiGpu::H200, 1, hrs, chrono::Utc::now(), &[], &[])
        {
            Ok(res) => {
                let (bad, n) = (
                    res.injection_flagged || res.disclosure_blocked,
                    res.rows.len(),
                );
                self.arkhai.extraction = Some(res);
                if bad {
                    self.fail("Quote input blocked by local prompt-injection or secret disclosure checks.", cx);
                } else {
                    let q = human_plural(n, "quote", "quotes");
                    self.succeed(
                        format!("Scrubbed & extracted {q} locally (0 bytes sent)."),
                        cx,
                    );
                }
            }
            Err(e) => self.fail(format!("Quote extraction failed: {e}"), cx),
        }
    }

    pub(crate) fn stage_arkhai_deal(&mut self, p: ArkhaiDealStageParams, cx: &mut Cx) {
        let (net, live) =
            self.arkhai
                .snapshot
                .loaded()
                .map_or((ArkhaiNetwork::EthereumMainnet, false), |s| {
                    (
                        s.config.network,
                        s.config.live_mode && s.config.network.live_escrow_supported(),
                    )
                });
        let ro_down = self
            .arkhai
            .snapshot
            .loaded()
            .is_some_and(|s| s.config.live_mode && !s.config.network.live_escrow_supported());
        let req = CreateDealRequest {
            reference: p.reference,
            gpu: p.gpu,
            gpu_count: p.gpu_count.max(1),
            hours: p.hours.max(1),
            hourly_vm_cents: p.hourly_vm_cents.max(1),
            fees_cents: p.fees_cents,
            arbiter_kind: cloak_core::arkhai::ArbiterKind::HardwareTruthProbe,
            reclaim_deadline_utc: None,
            contract_address: live
                .then(|| net.escrow_contract().map(str::to_string))
                .flatten(),
            chain_id: Some(net.chain_id()),
            live_broadcast: live,
            proposal_source: Some("Cloak Desktop Work".into()),
        };
        let ok = move |d: AlkahestDeal| {
            let id = d.deal_id;
            let nl = d.network.label();
            let m = if d.live_broadcast {
                format!("Staged {id} (Live On-Chain on {nl}) — open Review & Lock to verify pins.")
            } else if ro_down {
                format!("Staged {id} (Local Simulation — {nl} is read-only) — open Review & Lock.")
            } else {
                format!("Staged {id} (Local Simulation) — open Review & Lock to authorize.")
            };
            Some(m)
        };
        let lk = "Unlock Cloak before staging an Arkhai deal.";
        self.mutate_arkhai_journal(
            lk,
            "Could not stage Arkhai deal",
            |j| j.create_deal(req, chrono::Utc::now()),
            ok,
            cx,
        );
        if self.error_notice.is_none() {
            self.arkhai.sub_tab = ArkhaiSubTab::Deals;
            cx.notify();
        }
    }

    pub(crate) fn open_arkhai_deal_drawer(
        &mut self,
        deal: &AlkahestDeal,
        op_id: &'static str,
        cx: &mut Cx,
    ) {
        let mut row = WorkItemRow::from_arkhai_deal(deal);
        row.proposal_operation_id = Some(op_id.into());
        self.open_proposal_for_row(&row, cx);
    }
    pub(crate) fn open_arkhai_proposal_drawer(&mut self, prop: &AgentDealProposal, cx: &mut Cx) {
        self.open_proposal_for_row(&WorkItemRow::from_arkhai_proposal(prop), cx);
    }

    fn execute_arkhai_approved_drawer(&mut self, ds: &WorkProposalDrawer, cx: &mut Cx) {
        let Some(dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let Ok(j) = ArkhaiJournal::open(&dir) else {
            return self.fail("Could not open Arkhai journal.", cx);
        };
        let now = chrono::Utc::now();
        let res: Result<(String, bool), String> = match ds.operation_id.as_str() {
            "arkhai.approve_agent_proposal.v3" => j
                .resolve_proposal(&ds.row_id, true, now)
                .map(|(_, d)| {
                    let m = d.map_or_else(
                        || "Proposal approved.".into(),
                        |d| format!("Staged deal {} as Demand (no funds locked).", d.deal_id),
                    );
                    (m, true)
                })
                .map_err(|e| format!("Proposal approval failed: {e}")),
            "arkhai.erc7730_lock.v3" => (|| {
                let d = j
                    .get_deal(&ds.row_id)
                    .map_err(|_| "Arkhai deal not found.".to_owned())?;
                if d.live_broadcast {
                    if is_arkhai_deal_in_flight(&d) {
                        return Err("A live tx is already in flight for this deal.".into());
                    }
                    if d.stage != AlkahestStage::Demand {
                        return Err("Live escrow lock requires Demand stage.".into());
                    }
                    if d.approve_tx_hash.is_some()
                        || d.escrow_tx_hash.is_some()
                        || d.escrow_uid.is_some()
                    {
                        return Err("Live approval or escrow tx already recorded.".into());
                    }
                    verify_arkhai_live_pin(&d, "Live")?;
                    if deadline_passed(&d.terms.reclaim_deadline_utc, now) != Some(false) {
                        return Err("Deal reclaim deadline passed; re-stage fresh terms.".into());
                    }
                    if d.step_a_approved_at_utc.is_none() {
                        j.approve_step_a(&d.deal_id, &d.terms.approval_digest_a, now)
                            .map_err(|e| format!("Step A binding failed: {e}"))?;
                    }
                    let nl = d.network.label();
                    let m = format!(
                        "Verified ERC-7730 pin on {nl} & recorded Step A for {}. On-chain broadcast requires hardware/EOA signing.",
                        d.deal_id
                    );
                    Ok((m, true))
                } else {
                    let sa = if d.step_a_approved_at_utc.is_none() {
                        j.approve_step_a(&d.deal_id, &d.terms.approval_digest_a, now)
                    } else {
                        Ok(d.clone())
                    };
                    let l = sa
                        .and_then(|x| {
                            j.approve_step_b(
                                &x.deal_id,
                                &x.terms.approval_digest_b,
                                true,
                                false,
                                now,
                            )
                        })
                        .map_err(|e| format!("Escrow lock failed: {e}"))?;
                    let (a, st) = (
                        format_usd_cents(l.terms.total_cents),
                        arkhai_stage_label(l.stage),
                    );
                    Ok((
                        format!("Locked simulation escrow {} ({a} · {st}).", l.deal_id),
                        true,
                    ))
                }
            })(),
            "arkhai.erc7730_reclaim.v3" => (|| {
                let d = j
                    .get_deal(&ds.row_id)
                    .map_err(|_| "Arkhai deal not found.".to_owned())?;
                if d.live_broadcast {
                    if is_arkhai_deal_in_flight(&d) {
                        return Err("A live reclaim tx is already pending.".into());
                    }
                    if !matches!(
                        d.stage,
                        AlkahestStage::Reclaimable | AlkahestStage::Disputed
                    ) {
                        return Err("Live reclaim requires Reclaimable or Disputed stage.".into());
                    }
                    verify_arkhai_live_pin(&d, "Live reclaim")?;
                    match deadline_passed(&d.terms.reclaim_deadline_utc, now) {
                        None => return Err("Invalid reclaimDeadlineUtc.".into()),
                        Some(false) => {
                            return Err(format!(
                                "On-chain reclaim unlocks after {} UTC.",
                                d.terms.reclaim_deadline_utc
                            ));
                        }
                        Some(true) => {}
                    }
                    if d.escrow_uid.as_deref().is_none_or(|u| u.trim().is_empty()) {
                        return Err("Missing on-chain escrowUid.".into());
                    }
                    let nl = d.network.label();
                    let m = format!(
                        "Live reclaim preconditions verified for {} on {nl}. Submit via dedicated EOA wallet signer.",
                        d.deal_id
                    );
                    Ok((m, false))
                } else {
                    let r = j
                        .settle_or_reclaim(&d.deal_id, "reclaim", now)
                        .map_err(|e| format!("Escrow reclaim failed: {e}"))?;
                    Ok((
                        format!(
                            "Reclaimed simulation escrow {} (100% cap recovered).",
                            r.deal_id
                        ),
                        true,
                    ))
                }
            })(),
            _ => return,
        };
        match res {
            Ok((m, rl)) => self.finish_drawer_ok(m.clone(), m, rl, cx),
            Err(e) => self.fail(e, cx),
        }
    }

    pub(crate) fn verify_arkhai_deal_hardware(&mut self, id: &str, cx: &mut Cx) {
        let Some(dir) =
            self.unlocked_data_dir("Unlock Cloak before running hardware verification.", cx)
        else {
            return;
        };
        let Ok(j) = ArkhaiJournal::open(&dir) else {
            return self.fail("Could not open Arkhai journal.", cx);
        };
        let Ok(deal) = j.get_deal(id) else {
            return self.fail("Deal not found.", cx);
        };
        let raw = self.filter_query.trim();
        if raw.is_empty() {
            let (gpu, vram) = (
                deal.terms.gpu.as_str(),
                deal.terms.gpu.expected_min_vram_gb(),
            );
            let hint = if deal.terms.gpu_count > 1 {
                let n = deal.terms.gpu_count;
                format!(
                    "Paste {n} nvidia-smi lines separated by ';' (e.g. 'NVIDIA {gpu}, {vram} GiB, ECC Enabled; ...') above."
                )
            } else {
                format!(
                    "Paste nvidia-smi output (e.g. 'NVIDIA {gpu}, {vram} GiB, ECC Enabled') above."
                )
            };
            return self.fail(hint, cx);
        }
        let norm = if !raw.contains('\n') && raw.contains(';') {
            raw.replace(';', "\n")
        } else {
            raw.to_owned()
        };
        let probe = HardwareProbeInput {
            raw_text: Some(norm),
            ..Default::default()
        };
        match j.record_hardware_probe(id, &probe, chrono::Utc::now()) {
            Ok(up) => {
                let ok = up.hardware_report.as_ref().is_some_and(|r| r.passed);
                self.load_arkhai_snapshot(cx);
                let (r, st) = (pick(ok, "PASS", "DISPUTED"), arkhai_stage_label(up.stage));
                self.succeed(
                    format!("Hardware Truth for {}: {r} ({st}).", up.deal_id),
                    cx,
                );
            }
            Err(e) => self.fail(format!("Hardware probe failed: {e}"), cx),
        }
    }

    pub(crate) fn settle_arkhai_simulation_deal(&mut self, id: &str, cx: &mut Cx) {
        let lk = "Unlock Cloak before settling an Arkhai deal.";
        let f = |j: &ArkhaiJournal| j.settle_or_reclaim(id, "settle", chrono::Utc::now());
        let ok = |d: AlkahestDeal| Some(format!("Settled simulation deal {}.", d.deal_id));
        self.mutate_arkhai_journal(lk, "Could not settle deal", f, ok, cx);
    }

    pub(crate) fn inspect_arkhai_deal_plan(&mut self, deal: &AlkahestDeal, cx: &mut Cx) {
        let pos = Self::arkhai_posture_sess(&self.session.read(cx).clone());
        let node = build_ephemeral_node_spec(deal, "Qwen/Qwen3-32B-FP8", "vllm", &pos);
        let note = build_shielded_funding_plan(deal)
            .map(|p| format!("{} · {}", p.privacy_rail, p.ephemeral_buyer_note))
            .unwrap_or_else(|e| e.to_string());
        self.succeed(
            format!(
                "{}: {} ({}) · {note}",
                deal.deal_id, node.engine, node.transport
            ),
            cx,
        );
    }

    pub(crate) fn dismiss_arkhai_deal(&mut self, id: &str, cx: &mut Cx) {
        let lk = "Unlock Cloak before dismissing an Arkhai deal.";
        self.mutate_arkhai_journal(
            lk,
            "Could not dismiss deal",
            |j| j.dismiss_deal(id),
            |_| Some(format!("Dismissed unstaged deal {id}.")),
            cx,
        );
    }
    pub(crate) fn arm_clear_arkhai_deals(&mut self, armed: bool, cx: &mut Cx) {
        self.arkhai.confirming_clear_deals = armed;
        cx.notify();
    }

    pub(crate) fn confirm_clear_arkhai_deals(&mut self, cx: &mut Cx) {
        if !self.arkhai.confirming_clear_deals {
            return;
        }
        self.arkhai.confirming_clear_deals = false;
        let Some(dir) =
            self.unlocked_data_dir("Unlock Cloak before clearing the Arkhai journal.", cx)
        else {
            return;
        };
        let blk = "Cannot clear Arkhai journal while on-chain transactions are in flight.";
        if self
            .arkhai
            .snapshot
            .loaded()
            .is_some_and(|s| s.action_graph.in_flight_tx_count > 0)
        {
            return self.fail(blk, cx);
        }
        let pos = Self::arkhai_posture_sess(&self.session.read(cx).clone());
        match ArkhaiJournal::open(&dir).and_then(|j| j.snapshot_readonly(pos, chrono::Utc::now())) {
            Ok(live) if live.action_graph.in_flight_tx_count > 0 => {
                self.arkhai.snapshot = LiveLoadState::Loaded(live);
                self.sync_tab_rows(WorkTabId::Arkhai, cx);
                return self.fail(blk, cx);
            }
            Err(e) => {
                return self.fail(
                    format!("Could not verify Arkhai journal before clear: {e}"),
                    cx,
                );
            }
            Ok(_) => {}
        }
        match ArkhaiJournal::open(&dir).and_then(|j| j.clear_journal()) {
            Ok(()) => {
                clear_live_orderbook_cache();
                self.arkhai.orderbook = LiveLoadState::NotLoaded;
                self.load_arkhai_snapshot(cx);
                self.succeed("Cleared local Arkhai deals and proposals.", cx);
            }
            Err(e) => self.fail(format!("Could not clear Arkhai journal: {e}"), cx),
        }
    }

    pub(crate) fn reject_arkhai_proposal(&mut self, id: &str, cx: &mut Cx) {
        let lk = "Unlock Cloak before rejecting an agent proposal.";
        let f = |j: &ArkhaiJournal| j.resolve_proposal(id, false, chrono::Utc::now());
        let ok =
            |(p, _): (AgentDealProposal, _)| Some(format!("Rejected proposal {}.", p.proposal_id));
        self.mutate_arkhai_journal(lk, "Could not reject proposal", f, ok, cx);
    }

    pub(crate) fn load_bio_state(&mut self, cx: &mut Cx) {
        let build = |dir: &Path, _: &Path| {
            let notebooks = NotebookService::open_live(dir)
                .map_err(|e| e.to_string())?
                .list()
                .to_vec();
            let hub_config = load_hub_config(dir);
            let sci = dir.join("science");
            let runtime_config =
                read_json_or_default(&sci.join("config.json"), 1, "science/config.json")?;
            let identities = ScienceController::open(dir)
                .map_err(|e| e.to_string())?
                .identities();
            let operations = ScienceOpJournal::open_live(dir)
                .map_err(|e| e.to_string())?
                .list()
                .to_vec();
            let labs: Vec<Value> =
                read_json_or_default(&sci.join("local-labs.json"), 2, "science/local-labs.json")?;
            let drafts: Vec<Value> = read_json_or_default(
                &sci.join("openlabs-drafts.json"),
                2,
                "science/openlabs-drafts.json",
            )?;
            let cached: Vec<Value> = read_json_or_default(
                &sci.join("research-cache.json"),
                2,
                "science/research-cache.json",
            )?;
            let nb_n = human_plural(notebooks.len(), "notebook", "notebooks");
            let op_n = human_plural(operations.len(), "science op", "science ops");
            let ro = BioLocalReadout {
                notebooks,
                hub_config,
                identities,
                operations,
                local_labs_count: labs.len(),
                openlabs_drafts_count: drafts.len(),
                cached_research_count: cached.len(),
                runtime_config,
            };
            Ok((
                ro,
                format!("Loaded Bio & Molecule local state ({nb_n}, {op_n})."),
            ))
        };
        self.run_local_load(
            WorkTabId::Bio,
            "Bio & Molecule load failed",
            build,
            |t, s| t.local.bio = s,
            cx,
        );
    }

    pub(crate) fn evaluate_bio_gate(&self, s: &AppSession) -> ScienceNetworkGate {
        let (tp, tu) = self.live_managed_tor_endpoint();
        let (prof, req_t, anon) =
            self.local
                .bio
                .loaded()
                .map_or((SciencePrivacyProfile::LocalOnly, false, false), |b| {
                    (
                        b.runtime_config.privacy_profile,
                        b.runtime_config.require_tor,
                        b.runtime_config.allow_anon_public_reads,
                    )
                });
        let p = s.tor_available.then_some(tp).flatten();
        let u = s.tor_available.then_some(tu.as_deref()).flatten();
        ScienceNetworkGate::evaluate(
            s.security_profile,
            s.offline_session_enforced,
            prof,
            req_t,
            p,
            u,
            anon,
        )
    }

    pub(crate) fn preview_bio_template(&mut self, kind: NotebookTemplateKind, cx: &mut Cx) {
        let (deps, cells) = (kind.dependencies(), build_template_cells(kind));
        let src = render_marimo_source(kind.default_title(), &deps, &cells);
        let wasm = check_wasm_compatibility(&deps, &src);
        let note = if wasm.compatible {
            "Pure Python stdlib (WASM compatible)".into()
        } else {
            format!(
                "Native Python required ({})",
                wasm.incompatible_packages.join(", ")
            )
        };
        self.local.bio_preview = Some(BioTemplatePreview {
            title: kind.default_title().into(),
            cell_count: cells.len(),
            byte_len: src.len(),
            wasm_compatible: wasm.compatible,
            wasm_note: note,
            source_excerpt: src.lines().take(6).collect::<Vec<_>>().join(" | "),
        });
        let m = format!(
            "Previewed {} in memory (0 bytes written to disk).",
            kind.default_title()
        );
        self.succeed(m, cx);
    }

    pub(crate) fn stage_bio_template_notebook(&mut self, kind: NotebookTemplateKind, cx: &mut Cx) {
        let Some(dir) = self.unlocked_data_dir("Unlock Cloak before staging a local notebook.", cx)
        else {
            return;
        };
        match NotebookService::open_live(&dir).and_then(|mut s| s.create_from_template(kind, None))
        {
            Ok(doc) => {
                self.load_bio_state(cx);
                let m = format!(
                    "Staged local marimo notebook '{}' ({}) with Network: Off.",
                    doc.title, doc.document_id
                );
                self.succeed(m, cx);
            }
            Err(e) => self.fail(format!("Could not stage notebook: {e}"), cx),
        }
    }

    pub(crate) fn load_pearl_state(&mut self, cx: &mut Cx) {
        let (sess, port) = (
            self.session.read(cx).clone(),
            self.host_readonly.read(cx).host.door_port,
        );
        let build = move |dir: &Path, home: &Path| {
            let now = chrono::Utc::now();
            let parsed =
                read_bounded_json::<PearlPersistedState>(&pearl_state_path(dir), 4 * 1024 * 1024)
                    .map_err(|e| format!("Could not parse pearl_state.json: {e}"))?;
            let exists = parsed.is_some();
            let (persisted, spend) = match parsed {
                Some(mut st) => {
                    st.sync_daily_spend_for_day(now);
                    (st, pearl_active_spend_summary(dir, now))
                }
                None => {
                    let mut st = PearlPersistedState::default();
                    st.sync_daily_spend_for_day(now);
                    let sp = PearlSpendSummary {
                        utc_day: pearl_utc_day(now),
                        settled_today_micro_usd: 0,
                        in_flight_reserved_micro_usd: 0,
                        effective_today_micro_usd: 0,
                        session_settled_micro_usd: 0,
                        session_effective_micro_usd: 0,
                        active_turns: 0,
                        daily_spend: st.daily_spend.clone(),
                    };
                    (st, sp)
                }
            };
            let has_key = has_stored_pearl_api_key(dir);
            let ctx = PearlMcpDispatchContext {
                data_dir: dir,
                security_profile: sess.security_profile,
                has_api_key: has_key,
                is_remote_lease: false,
                offline_session_enforced: sess.offline_session_enforced,
                tor_running: sess.tor_available,
            };
            let ready = evaluate_pearl_readiness(&ctx, &persisted, now);
            let door = format!("http://127.0.0.1:{port}");
            let tools =
                LocalToolDetector::detect_installed(home, &door, &format!("{door}/v1"), None, true);
            let n = human_plural(persisted.recent_receipts.len(), "receipt", "receipts");
            let mut ro = PearlLocalReadout {
                persisted,
                spend,
                has_api_key: has_key,
                readiness_state: String::new(),
                readiness_summary: String::new(),
                readiness_next_step: String::new(),
                blocker_count: 0,
                detected_tools: tools,
                state_file_exists: exists,
            };
            apply_pearl_readiness_json(&mut ro, &ready);
            Ok((
                ro,
                format!("Loaded Pearl durable spend & settings ({n} on disk)."),
            ))
        };
        self.run_local_load(
            WorkTabId::Pearl,
            "Pearl load failed",
            build,
            |t, s| t.local.pearl = s,
            cx,
        );
    }

    pub(crate) fn set_pearl_residency(&mut self, res: PearlResidency, cx: &mut Cx) {
        let custom = if res == PearlResidency::EnterpriseCustom {
            let cand = self.filter_query.trim();
            let raw = if !cand.is_empty() {
                cand.to_owned()
            } else {
                self.local
                    .pearl
                    .loaded()
                    .and_then(|p| p.persisted.profile.custom_base_url.clone())
                    .unwrap_or_default()
            };
            match validate_custom_base_url(&raw) {
                Ok(u) => Some(u),
                Err(e) => {
                    let m = format!(
                        "Enterprise Custom URL rejected ({e}). Enter a public https:// endpoint above first."
                    );
                    return self.fail(m, cx);
                }
            }
        } else {
            None
        };
        let f = |dir: &Path| {
            mutate_pearl_state(dir, |st| {
                st.profile.residency = res;
                if let Some(u) = custom.clone() {
                    st.profile.custom_base_url = Some(u);
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            Ok(format!("Persisted Pearl residency: {}.", res.label()))
        };
        self.mutate_pearl_and_reload(
            "Unlock Cloak before changing Pearl residency.",
            "Could not save Pearl residency",
            f,
            cx,
        );
    }

    pub(crate) fn toggle_pearl_via_tor(&mut self, cx: &mut Cx) {
        let f = |dir: &Path| {
            let v = mutate_pearl_state(dir, |st| {
                st.profile.via_tor = !st.profile.via_tor;
                Ok(st.profile.via_tor)
            })
            .map_err(|e| e.to_string())?;
            Ok(format!(
                "Pearl transport saved: {}.",
                pick(v, "Tor SOCKS5", "Direct HTTPS")
            ))
        };
        self.mutate_pearl_and_reload(
            "Unlock Cloak before changing Pearl routing.",
            "Could not save Pearl Tor setting",
            f,
            cx,
        );
    }

    pub(crate) fn clear_pearl_ui_receipts(&mut self, cx: &mut Cx) {
        let f = |dir: &Path| {
            let (n, _) = clear_pearl_receipts_preserving_spend(dir, chrono::Utc::now())
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "Cleared {n} displayed Pearl receipt(s); durable UTC daily spend preserved."
            ))
        };
        self.mutate_pearl_and_reload(
            "Unlock Cloak before clearing displayed Pearl receipts.",
            "Could not clear Pearl receipts",
            f,
            cx,
        );
    }

    #[cfg(any(debug_assertions, feature = "fixture-pilot"))]
    pub(crate) fn record_pearl_preview_usage(&mut self, micro_usd: u64, cx: &mut Cx) {
        let prof = self
            .local
            .pearl
            .loaded()
            .map(|p| p.persisted.profile.clone())
            .unwrap_or_default();
        let host = prof
            .resolved_base_url()
            .unwrap_or_else(|_| cloak_core::pearl::PEARL_GLOBAL_BASE_URL.into());
        let f = |dir: &Path| {
            let inp = PearlReceiptInput {
                endpoint_host: &host,
                model_id: "pearl-dev-preview",
                estimated_micro_usd: Some(micro_usd),
                status: "preview_recorded",
                raw_summary: "Dev/fixture durable spend verification receipt",
                ..Default::default()
            };
            let rcpt = PearlUsageReceipt::new_redacted(&prof, inp);
            record_pearl_receipt_durable(dir, rcpt, 0, chrono::Utc::now())
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "Recorded {} into durable Pearl UTC daily spend ledger.",
                fmt_u_dev(micro_usd)
            ))
        };
        let lk = "Unlock Cloak before recording Pearl preview usage.";
        self.mutate_pearl_and_reload(lk, "Could not persist Pearl preview usage", f, cx);
    }

    pub(crate) fn load_poidh_state(&mut self, cx: &mut Cx) {
        let build = |dir: &Path, _: &Path| {
            let pd = dir.join("poidh");
            let pinning = check_non_symlink_file(&pd.join("pinning.seal"), "poidh/pinning.seal")?
                .then(|| poidh_pinning_status(dir));
            let wallet = check_non_symlink_file(&pd.join("wallet.seal"), "poidh/wallet.seal")?
                .then(|| poidh_wallet_status(dir));
            let ops: Vec<PoidhOpRecord> =
                read_json_or_default(&pd.join("ops.json"), 4, "poidh/ops.json")?;
            let drafts: Vec<PoidhLocalDraft> =
                read_json_or_default(&pd.join("drafts.json"), 1, "poidh/drafts.json")?;
            let on = human_plural(ops.len(), "op", "ops");
            let dn = human_plural(drafts.len(), "draft", "drafts");
            let ro = PoidhLocalReadout {
                registry: poidh_v3_contract_registry(),
                pinning,
                wallet,
                ops,
                drafts,
            };
            Ok((ro, format!("Loaded POIDH v3 local state ({on}, {dn}).")))
        };
        self.run_local_load(
            WorkTabId::Poidh,
            "POIDH local state error",
            build,
            |t, s| t.local.poidh = s,
            cx,
        );
    }

    pub(crate) fn check_poidh_input(&mut self, cx: &mut Cx) {
        let raw = self.filter_query.trim();
        if raw.is_empty() {
            return self.fail(
                "Enter a https://poidh.xyz/<net>/bounty/<id> link or proof URL above.",
                cx,
            );
        }
        let low = raw.to_ascii_lowercase();
        let is_link = ["https://poidh.xyz/", "http://poidh.xyz/", "poidh.xyz/"]
            .iter()
            .any(|p| low.starts_with(p));
        let parsed = if is_link {
            let norm = raw
                .get(..18)
                .filter(|p| p.eq_ignore_ascii_case("https://poidh.xyz/"))
                .and_then(|_| raw.get(18..))
                .map_or_else(|| raw.to_owned(), |r| format!("https://poidh.xyz/{r}"));
            PoidhCanonicalId::parse_link(&norm)
                .map(|id| {
                    let net = id.network.display_name();
                    format!(
                        "Verified POIDH v3 link: {net} #{} (contract ID {}, {}).",
                        id.number, id.contract_id, id.contract_address
                    )
                })
                .map_err(|e| e.to_string())
        } else {
            validate_proof_url(raw)
                .map(|r| {
                    format!(
                        "Proof URI valid ({}): {} {}",
                        r.scheme,
                        r.normalized_url,
                        r.warnings.join(" ")
                    )
                })
                .map_err(|e| e.to_string())
        };
        match parsed {
            Ok(m) => {
                self.local.poidh_note = Some((true, m.clone()));
                self.succeed(m, cx);
            }
            Err(e) => {
                self.local.poidh_note = Some((false, format!("Rejected: {e}")));
                self.fail(e, cx);
            }
        }
    }

    pub(crate) fn fetch_poidh_feed(&mut self, cx: &mut Cx) {
        let lk = "Unlock Cloak before fetching live POIDH bounties.";
        let Some(snap) = self.unlocked_visible_snap(lk, cx) else {
            return;
        };
        let tor = self.live_tor_proxy_uri(snap.tor_available);
        let eg = evaluate_poidh_egress(
            snap.security_profile,
            snap.offline_session_enforced,
            self.local.poidh_via_tor,
            tor.as_deref(),
        );
        if !eg.allowed {
            let e = eg
                .reason
                .unwrap_or_else(|| "POIDH feed blocked by privacy posture.".into());
            return self.fail(e, cx);
        }
        let q = self.filter_query.trim();
        let filter = PoidhFeedFilter {
            query: (!q.is_empty()).then(|| q.into()),
            limit: Some(30),
            ..Default::default()
        };
        let policy = PoidhRpcPolicy {
            profile: snap.security_profile,
            offline: snap.offline_session_enforced,
            prefer_tor: self.local.poidh_via_tor,
            tor_socks_proxy: tor,
            rpc_url_override: None,
            allow_loopback_rpc_for_test: false,
        };
        let spec = FetchSpec {
            snap: &snap,
            msg: "Loading live POIDH v3 bounties…".into(),
            abort: None,
        };
        let work = async move {
            fetch_poidh_bounties_feed(&filter, &policy)
                .await
                .map_err(|e| e.to_string())
        };
        let td = |t: &mut Self, cx: &App| {
            t.local.poidh_feed = LiveLoadState::NotLoaded;
            t.sync_tab_rows(WorkTabId::Poidh, cx);
        };
        self.spawn_private_cloud_fetch(
            spec,
            work,
            td,
            |this, res, cx| match res {
                Ok(f) => {
                    let n = human_plural(f.items.len(), "v3 bounty", "v3 bounties");
                    this.local.poidh_feed = LiveLoadState::Loaded(f);
                    this.sync_tab_rows(WorkTabId::Poidh, cx);
                    this.succeed(format!("Loaded {n} from poidh.xyz."), cx);
                }
                Err(r) => {
                    this.local.poidh_feed = LiveLoadState::Error { reason: r.clone() };
                    this.fail(format!("POIDH feed failed: {r}"), cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn load_imd_state(&mut self, cx: &mut Cx) {
        let s = self.session.read(cx).clone();
        let pol = self.imd_policy(
            s.security_profile,
            s.offline_session_enforced,
            s.tor_available,
        );
        let build = move |dir: &Path, _: &Path| {
            let imd = dir.join("imd");
            let watchlist =
                read_json_or_default(&imd.join("watchlist.json"), 1, "imd/watchlist.json")?;
            let cache: ImdCacheFile =
                read_json_or_default(&imd.join("cache.json"), 4, "imd/cache.json")?;
            let journal = read_json_or_default(&imd.join("journal.json"), 4, "imd/journal.json")?;
            let props: ImdProposalsFile =
                read_json_or_default(&imd.join("proposals.json"), 2, "imd/proposals.json")?;
            let wallet_seal_present =
                check_non_symlink_file(&imd.join("wallet.seal"), "imd/wallet.seal")?;
            let q_dir = imd.join("quarantine");
            let mut quarantined = Vec::new();
            if std::fs::symlink_metadata(&q_dir).is_ok() {
                reject_symlink_path(&q_dir).map_err(|e| format!("imd/quarantine: {e}"))?;
                if q_dir.is_dir()
                    && let Ok(rd) = std::fs::read_dir(&q_dir)
                {
                    for e in rd.flatten() {
                        if let Ok(m) = std::fs::symlink_metadata(e.path())
                            && (m.file_type().is_file() || m.file_type().is_dir())
                        {
                            quarantined
                                .push((e.file_name().to_string_lossy().into_owned(), m.len()));
                        }
                    }
                    quarantined.sort_by(|a, b| a.0.cmp(&b.0));
                    quarantined.truncate(64);
                }
            }
            let capabilities = pol.to_network_policy().capabilities(None, &[]);
            let cn = human_plural(cache.pages.len(), "cached route", "cached routes");
            let qn = quarantined.len();
            let ro = ImdLocalReadout {
                watchlist,
                cached_pages: cache.pages,
                journal,
                proposals: props.proposals,
                wallet_seal_present,
                quarantined_items: quarantined,
                capabilities,
            };
            Ok((
                ro,
                format!("Loaded IMD local cache ({cn}, {qn} quarantined)."),
            ))
        };
        self.run_local_load(
            WorkTabId::Imd,
            "IMD local state error",
            build,
            |t, st| t.local.imd = st,
            cx,
        );
    }

    pub(crate) fn check_imd_draft_disclosure(&mut self, cx: &mut Cx) {
        let brief = self.filter_query.trim();
        if brief.is_empty() {
            return self.fail(
                "Enter a short public IMD brief above to run local disclosure scan.",
                cx,
            );
        }
        match ImdController::check_draft_disclosure("report", brief, None, &[], &[]) {
            Ok(r) if r.disclosure_scan.passed => {
                let tok = end_truncate(&r.draft_check_token, 12);
                let v = format!(
                    "Disclosure check passed (token {tok}). {}",
                    r.boundary_notice
                );
                self.local.imd_note = Some((true, v.clone()));
                self.succeed(v, cx);
            }
            Ok(r) => {
                let n = r.disclosure_scan.findings.len();
                let v = format!("Disclosure check blocked {n} finding(s) — nothing sent.");
                self.local.imd_note = Some((false, v.clone()));
                self.fail(v, cx);
            }
            Err(e) => self.fail(e, cx),
        }
    }

    pub(crate) fn fetch_imd_public_route(&mut self, route: ImdRoute, cx: &mut Cx) {
        let lk = "Unlock Cloak before fetching live IMD swarm status.";
        let Some(snap) = self.unlocked_visible_snap(lk, cx) else {
            return;
        };
        let Some(dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let pol = self.imd_policy(
            snap.security_profile,
            snap.offline_session_enforced,
            snap.tor_available,
        );
        if let Err(e) = pol.to_network_policy().check_allowed() {
            return self.fail(e.to_string(), cx);
        }
        let g = self.fetch_token.generation.saturating_add(1);
        let r = self.fetch_token.revision.saturating_add(1);
        let req_id = format!("gpui-imd-{g}-{r}");
        let cid = req_id.clone();
        let spec = FetchSpec {
            snap: &snap,
            msg: format!("Loading live IMD {} snapshot…", route.cache_key()),
            abort: Some(Box::new(move || ImdController::cancel(&cid))),
        };
        let work = async move {
            ImdController::inspect_or_cached(&dir, &route, &pol, Some(&req_id))
                .await
                .map_err(|e| e.to_string())
        };
        self.spawn_private_cloud_fetch(
            spec,
            work,
            |t, _| t.local.imd_live = LiveLoadState::NotLoaded,
            |this, res, cx| match res {
                Ok(rep) => {
                    let s = rep.summary.clone();
                    this.local.imd_live = LiveLoadState::Loaded(rep);
                    this.load_imd_state(cx);
                    this.succeed(format!("IMD synced: {s}"), cx);
                }
                Err(r) => {
                    this.local.imd_live = LiveLoadState::Error { reason: r.clone() };
                    this.fail(format!("IMD live fetch failed: {r}"), cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn load_malibu_state(&mut self, cx: &mut Cx) {
        let ctx = self.domain_mcp_ctx(&self.session.read(cx).clone(), "cloak-desktop-work-malibu");
        let build = move |dir: &Path, home: &Path| {
            let desc =
                dispatch_domain_mcp_tool_sync(dir, home, "cloak_malibu_describe", &json!({}), &ctx)
                    .map_err(|(_, _, m)| m)?;
            let host = dispatch_domain_mcp_tool_sync(
                dir,
                home,
                "cloak_malibu_host_status",
                &json!({}),
                &ctx,
            )
            .map_err(|(_, _, m)| m)?;
            let j: MalibuHostJournal = read_json_or_default(
                &dir.join("malibu").join("journal.json"),
                2,
                "malibu/journal.json",
            )?;
            let ps = |v: &Value, p: &str, fb: &str| {
                v.pointer(p)
                    .and_then(Value::as_str)
                    .unwrap_or(fb)
                    .to_owned()
            };
            let os = |v: &Value, p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_owned);
            let pb = |v: &Value, p: &str| v.pointer(p).and_then(Value::as_bool).unwrap_or(false);
            let n = human_plural(j.proposals.len(), "host proposal", "host proposals");
            let ro = MalibuLocalReadout {
                api_base: ps(&desc, "/apiBase", "https://api.malibu.tech/v1"),
                default_model: ps(&desc, "/defaultModel", "glm-5.3-flash-uncensored"),
                egress_allowed: pb(&desc, "/egress/allowed"),
                egress_reason: os(&desc, "/egress/reason"),
                plaintext_boundary: ps(&desc, "/disclosures/plaintextBoundary", ""),
                verification_boundary: ps(&desc, "/disclosures/verificationBoundary", ""),
                app_attest_boundary: ps(&desc, "/disclosures/appAttestBoundary", ""),
                credits_notice: ps(&desc, "/disclosures/creditsNotice", ""),
                cli_present: pb(&host, "/localHost/cliBinaryPresent"),
                launch_agent_present: pb(&host, "/localHost/launchAgentPresent"),
                config_present: pb(&host, "/localHost/configPresent"),
                install_manifest_present: pb(&host, "/localHost/installManifestPresent"),
                last_cli_version: os(&host, "/localHost/lastCliVersion"),
                last_pool_status: os(&host, "/localHost/lastPoolStatus"),
                last_observed_at: os(&host, "/localHost/lastObservedAt"),
                proposals: j.proposals,
            };
            Ok((
                ro,
                format!("Loaded Malibu client & local host status ({n})."),
            ))
        };
        self.run_local_load(
            WorkTabId::Malibu,
            "Malibu status error",
            build,
            |t, s| t.local.malibu = s,
            cx,
        );
        if !self.live_dots.slot.busy {
            let sess = self.session.read(cx).clone();
            self.refresh_live_daemon_dots(&sess, true, false, cx);
        }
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
        let k = self.antseed_project_key();
        self.antseed_nav_by_project.entry(k).or_default()
    }
    pub(crate) fn set_antseed_sub_tab(&mut self, tab: AntseedSubTab, w: &mut Window, cx: &mut Cx) {
        let q = {
            let n = self.antseed_nav_mut();
            n.active_sub_tab = tab;
            (tab == AntseedSubTab::Network).then(|| n.network_query.clone())
        };
        if let Some(q) = q {
            self.filter_query = q.clone();
            if let Some(inp) = &self.search_input {
                inp.update(cx, |s, cx| s.set_value(q, w, cx));
            }
        }
        cx.notify();
    }
    pub(crate) fn select_antseed_offer_for_use(
        &mut self,
        offer: AntseedOfferSelection,
        cx: &mut Cx,
    ) {
        let n = self.antseed_nav_mut();
        n.selected_offer = Some(offer);
        n.active_sub_tab = AntseedSubTab::Use;
        cx.notify();
    }
    pub(crate) fn browse_free_antseed_offers(&mut self, w: &mut Window, cx: &mut Cx) {
        self.antseed_nav_mut().free_only = true;
        self.set_antseed_sub_tab(AntseedSubTab::Network, w, cx);
    }
    pub(crate) fn open_local_models_from_antseed(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |ws, cx| {
                ws.open_local_models_with_return("Work → Antseed", "cloak://work/antseed", w, cx)
            });
        }
    }

    fn domain_mcp_ctx(&self, s: &AppSession, caller: &str) -> DomainMcpCallContext {
        let (tp, tu) = if s.tor_available {
            self.live_managed_tor_endpoint()
        } else {
            (None, None)
        };
        DomainMcpCallContext {
            caller_label: Some(caller.into()),
            is_remote: false,
            security_profile: Some(s.security_profile),
            offline_session_enforced: s.offline_session_enforced,
            require_tor: Some(s.security_profile == SecurityProfile::AnonCloud),
            tor_socks_port: tp,
            tor_socks_unix_path: tu,
            private_terms: Vec::new(),
            private_corpus: Vec::new(),
        }
    }
    fn antseed_mcp_ctx(&self, s: &AppSession) -> DomainMcpCallContext {
        self.domain_mcp_ctx(s, "cloak-desktop-work-antseed")
    }
    pub(crate) fn darkbloom_mcp_ctx(&self, s: &AppSession) -> DomainMcpCallContext {
        self.domain_mcp_ctx(s, "cloak-desktop-work-darkbloom")
    }

    pub(crate) fn read_only_antseed_health(&self, s: &AppSession) -> AntseedHealthReadout {
        let fb = "http://127.0.0.1:8377/v1";
        let Some(dir) = self.data_dir() else {
            return AntseedHealthReadout {
                buyer_loopback_url: fb.into(),
                error: Some("Profile data directory unavailable.".into()),
                ..Default::default()
            };
        };
        match dispatch_antseed_mcp_tool(
            &dir,
            "cloak_antseed_health",
            &json!({}),
            &self.antseed_mcp_ctx(s),
        ) {
            Ok(v) => AntseedHealthReadout {
                health: v
                    .get("health")
                    .cloned()
                    .and_then(|h| serde_json::from_value(h).ok())
                    .unwrap_or_default(),
                pending_proposals: vu(&v, &["pendingProposalCount"]).unwrap_or(0) as usize,
                buyer_loopback_url: vs(&v, &["buyerLoopbackUrl"]).unwrap_or_else(|| fb.into()),
                error: None,
            },
            Err((_, _, m)) => AntseedHealthReadout {
                buyer_loopback_url: fb.into(),
                error: Some(m),
                ..Default::default()
            },
        }
    }

    pub(crate) fn read_only_antseed_offers(
        &self,
        s: &AppSession,
        nav: &AntseedProjectNav,
        cx: &App,
    ) -> AntseedMarketReadout {
        let mode = self.break_ui_mode(cx);
        let mut out = if mode != BreakUiMode::Normal {
            AntseedMarketReadout {
                offers: antseed_preview_offers(mode),
                has_cache: true,
                error: None,
            }
        } else {
            let Some(dir) = self.data_dir() else {
                return AntseedMarketReadout::default();
            };
            let args = json!({ "query": nav.network_query, "maxResults": 50 });
            match dispatch_antseed_mcp_tool(
                &dir,
                "cloak_antseed_market_search",
                &args,
                &self.antseed_mcp_ctx(s),
            ) {
                Ok(v) => AntseedMarketReadout {
                    has_cache: vb(&v, &["cached", "hasMarketCache"]).unwrap_or(false),
                    offers: v
                        .get("offers")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().enumerate().map(parse_antseed_offer).collect())
                        .unwrap_or_default(),
                    error: None,
                },
                Err((_, _, m)) => {
                    return AntseedMarketReadout {
                        offers: Vec::new(),
                        has_cache: false,
                        error: Some(m),
                    };
                }
            }
        };
        filter_and_sort_antseed_offers(&mut out.offers, nav);
        out
    }

    pub(crate) fn stage_antseed_owner_proposal(
        &mut self,
        act: &'static str,
        title: &'static str,
        summary: String,
        cx: &mut Cx,
    ) {
        let id = format!("cloak_antseed_propose_action:{act}");
        let row = WorkItemRow {
            id: format!("antseed-proposal-{act}"),
            tab: WorkTabId::Antseed,
            title: title.into(),
            subtitle: summary.clone(),
            identifier: id.clone(),
            status_label: "Pending Owner Approval".into(),
            chain_id: Some(8453),
            amount_micro_usd: None,
            amount_display: None,
            facet: "All".into(),
            needs_reconcile: false,
            flagged_untrusted: false,
            supports_isolated_draft: false,
            proposal_operation_id: Some(id),
            public_brief: None,
            detail_notes: vec![
                ("MCP Tool".into(), "cloak_antseed_propose_action".into()),
                ("Action".into(), act.into()),
                ("Summary".into(), summary),
            ],
        };
        self.open_proposal_for_row(&row, cx);
    }

    pub(crate) fn open_global_settings(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |ws, cx| ws.select_sphere(CloakSphere::Settings, w, cx));
        }
    }
}

fn apply_pearl_readiness_json(ro: &mut PearlLocalReadout, v: &Value) {
    ro.readiness_state = vs(v, &["state"]).unwrap_or_else(|| "unknown".into());
    ro.readiness_summary =
        vs(v, &["summary"]).unwrap_or_else(|| "Pearl readiness evaluated.".into());
    ro.readiness_next_step = vs(v, &["nextStep"]).unwrap_or_default();
    ro.blocker_count = v
        .get("blockers")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
}

fn usd_per_million_to_micros(val: &Value, key: &str) -> Option<u64> {
    let f = val
        .get(key)?
        .as_f64()
        .filter(|f| f.is_finite() && *f >= 0.0)?;
    let scaled = (f * 1_000_000.0).round();
    if !scaled.is_finite() || scaled < 0.0 {
        return None;
    }
    format!("{scaled:.0}")
        .parse::<u64>()
        .ok()
        .or(Some(u64::MAX))
}

fn parse_antseed_offer((ix, val): (usize, &Value)) -> AntseedOfferSelection {
    let in_u = usd_per_million_to_micros(val, "inputUsdPerMillion");
    let out_u = usd_per_million_to_micros(val, "outputUsdPerMillion");
    let f_free = vb(val, &["isFree"]);
    let (price_micro_usd, is_free, price_label) = if in_u.is_some() || out_u.is_some() {
        let (im, om) = (in_u.unwrap_or(0), out_u.unwrap_or(0));
        let (tot, free, priced) = (
            im.saturating_add(om),
            f_free.unwrap_or(im == 0 && om == 0),
            vb(val, &["hasPricedUnits"]).unwrap_or(true),
        );
        let lbl = if free {
            "Free ($0.00)".into()
        } else if !priced {
            "Unpriced".into()
        } else {
            format!(
                "{} / {} per 1M",
                format_usd_micros(im),
                format_usd_micros(om)
            )
        };
        (tot, free, lbl)
    } else if let Some(m) = vu(val, &["priceMicroUsd", "inputPriceMicroUsd"]) {
        let free = f_free.unwrap_or(m == 0);
        (
            m,
            free,
            pick(free, "Free ($0.00)".into(), format_usd_micros(m)),
        )
    } else if let Some(free) = f_free {
        let m = pick(free, 0, 100_000);
        (
            m,
            free,
            pick(free, "Free ($0.00)".into(), format_usd_micros(m)),
        )
    } else {
        (0, false, "Price unavailable".into())
    };
    let pks = &[
        "sellerName",
        "peerId",
        "sellerAddress",
        "providerId",
        "provider",
    ];
    let provider_id = vs(val, pks).unwrap_or_else(|| "antseed-peer".into());
    let model_id =
        vs(val, &["service", "modelId", "model"]).unwrap_or_else(|| "unknown-model".into());
    let offer_id = vs(val, &["offerId", "id"])
        .unwrap_or_else(|| format!("{provider_id}:{model_id}:{}", ix + 1));
    let label = vs(val, &["serviceDisplayName", "label", "name", "displayName"])
        .unwrap_or_else(|| model_id.clone());
    let latency_ms = vu(val, &["latencyMs"])
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    AntseedOfferSelection {
        offer_id,
        provider_id,
        model_id,
        label,
        price_label,
        price_micro_usd,
        latency_ms,
        is_free,
    }
}

#[cfg(not(any(debug_assertions, feature = "fixture-pilot")))]
fn antseed_preview_offers(_: BreakUiMode) -> Vec<AntseedOfferSelection> {
    Vec::new()
}

#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
fn antseed_preview_offers(mode: BreakUiMode) -> Vec<AntseedOfferSelection> {
    if mode == BreakUiMode::Empty {
        return Vec::new();
    }
    const BASE: &[&str] = &[
        "ant-free-01|peer12D3KooWFree@colony|qwen3-8b-q4|Community Free Relay|Free ($0.00)|0|95|1",
        "ant-paid-02|peer12D3KooWFast@inference|deepseek-r1-70b|Low-Latency P2P Peer|$0.18|180000|42|0",
    ];
    const WORST: &[&str] = &[concat!(
        "ant-worst-03|peer12D3KooWVeryLongUnbreakableIdentifier0123456789@service|",
        "nemotron-ultra-253b-fp8|Oversized Preview Offer Label For Narrow Viewport Wrapping|$1.25|1250000|210|0"
    )];
    let mk = |p: &[&str]| AntseedOfferSelection {
        offer_id: p[0].into(),
        provider_id: p[1].into(),
        model_id: p[2].into(),
        label: p[3].into(),
        price_label: p[4].into(),
        price_micro_usd: p[5].parse().unwrap_or(0),
        latency_ms: p[6].parse().unwrap_or(0),
        is_free: p[7] == "1",
    };
    let mut out = pipe_parse(BASE, 8, mk);
    if mode == BreakUiMode::WorstCase {
        out.extend(pipe_parse(WORST, 8, mk));
    }
    out
}

fn filter_and_sort_antseed_offers(
    offers: &mut Vec<AntseedOfferSelection>,
    nav: &AntseedProjectNav,
) {
    let q = nav.network_query.trim().to_ascii_lowercase();
    offers.retain(|o| {
        let fields = [o.offer_id.as_str(), &o.provider_id, &o.model_id, &o.label];
        (!nav.free_only || o.is_free)
            && (q.is_empty() || fields.iter().any(|f| f.to_ascii_lowercase().contains(&q)))
    });
    match nav.sort {
        AntseedOfferSort::Price => offers.sort_by(|a, b| {
            a.price_micro_usd
                .cmp(&b.price_micro_usd)
                .then(a.offer_id.cmp(&b.offer_id))
        }),
        AntseedOfferSort::Latency => offers.sort_by(|a, b| {
            a.latency_ms
                .cmp(&b.latency_ms)
                .then(a.offer_id.cmp(&b.offer_id))
        }),
        AntseedOfferSort::Name => {
            offers.sort_by(|a, b| a.label.cmp(&b.label).then(a.offer_id.cmp(&b.offer_id)))
        }
    }
}
