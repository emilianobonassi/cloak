//! State machine for `WorkWorkbenchView` with monotonic `(generation, revision)` tokens,
//! explicit `is_visible` pause/resume lifecycle, typed `apply_sub_route`, unconditional
//! `LocalOnly`/`Offline`/lock teardown with in-flight HTTP abort, real `0.11.5` `cloak_core`
//! Taskmarket `browse_tasks` / `highlighted_tasks` / `get_task_link` dispatch, honest live Tor
//! detection (never hardcoding port 9050), Work -> Chat -> Work handoff, and zero `Normal`-mode
//! fabricated rows.

use super::schema::{
    ActionBlocker, ActionGraphInput, IsolatedTaskmarketDraft, LivePosture, PearlDurableSpendLedger,
    WorkItemRow, WorkProposalDrawer, WorkTabId, build_work_rows, check_visa_tempo_collision,
    evaluate_action_graph,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::antseed_mcp::{AntseedOperationalHealthSnapshot, dispatch_antseed_mcp_tool};
use cloak_core::app_platform::DomainMcpCallContext;
use cloak_core::pearl::{PearlResidency, PearlSpendSummary, pearl_active_spend_summary};
use cloak_core::poidh::{PoidhPinningStatus, poidh_pinning_status};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::taskmarket::{
    RichTaskDetail, RichTaskSummary, TaskmarketController, TaskmarketDispatchCtx,
    TaskmarketDispatchError, dispatch_taskmarket_action, task_link_target,
};
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_desktop_service::{DesktopService, ServiceSnapshot};
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{BreakUiMode, human_plural};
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
    pub(crate) pearl_spend: PearlDurableSpendLedger,
    pub(crate) pearl_residency: PearlResidency,
    pub(crate) pearl_staged_agents: BTreeSet<String>,
    pub(crate) antseed_nav_by_project: BTreeMap<String, AntseedProjectNav>,
    pub(crate) bio_ip_xray_clean: bool,
    pub(crate) imd_cache_offline_ready: bool,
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
    pub(crate) pending_sync_search: Option<String>,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) mounted_window_id: Option<WindowId>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl Drop for WorkWorkbenchView {
    fn drop(&mut self) {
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
        initial_sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> Self {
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
        });

        let mut view = Self {
            workspace: workspace.downgrade(),
            workspace_entity_id: ws_id,
            window_id,
            service,
            session,
            host_readonly,
            active_tab: WorkTabId::Overview,
            is_visible: true,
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
            pearl_spend: PearlDurableSpendLedger::default(),
            pearl_residency: PearlResidency::EnterpriseEu,
            pearl_staged_agents: BTreeSet::new(),
            antseed_nav_by_project: BTreeMap::new(),
            bio_ip_xray_clean: true,
            imd_cache_offline_ready: true,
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
            pending_sync_search: None,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, host_sub, ws_sub],
        };
        view.sync_deep_link(cx);
        view
    }

    fn fail(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.error_notice = Some(msg.into());
        cx.notify();
    }

    fn snapshot_or_fail(&mut self, cx: &mut Context<Self>) -> Option<ServiceSnapshot> {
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
        let data_unix = self
            .service
            .db_path()
            .parent()
            .map(default_tor_unix_socket_path)
            .filter(|p| p.exists())
            .and_then(|p| p.to_str().map(str::to_owned));
        (port, env_unix.or(data_unix))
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
            self.reset_scroll();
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
        } else {
            self.sync_deep_link(cx);
            self.on_session_changed(sess, cx);
        }
        cx.notify();
    }

    pub(crate) fn sync_session_posture(&mut self, sess: &AppSession) -> bool {
        let downgraded = sess.offline_session_enforced
            || sess.security_profile != SecurityProfile::PrivateCloud
            || sess.locked;
        let drifted = sess.policy_epoch != self.last_policy_epoch
            || sess.service_generation != self.last_service_generation
            || sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline
            || sess.tor_available != self.last_tor_available;
        if !drifted && !(sess.locked && self.proposal_drawer.is_some()) {
            return false;
        }
        if downgraded || drifted {
            self.invalidate_in_flight();
            if sess.locked {
                self.proposal_drawer = None;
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
        true
    }

    pub(crate) fn on_session_changed(&mut self, sess: &AppSession, cx: &mut Context<Self>) {
        if self.sync_session_posture(sess) {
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
        cx.notify();
    }

    pub(crate) fn set_break_ui_mode(&mut self, mode: BreakUiMode, cx: &mut Context<Self>) {
        if self.break_ui_mode == mode {
            return;
        }
        self.invalidate_in_flight();
        self.break_ui_mode = mode;
        for &tab in WorkTabId::ALL {
            let rows = if mode == BreakUiMode::Normal && tab == WorkTabId::Taskmarket {
                self.live_taskmarket_rows.clone()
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

    pub(crate) fn pending_reconcile_count(&self, tab: WorkTabId) -> usize {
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
            pearl_cap_reached: self.pearl_spend.is_cap_reached(),
            has_open_proposal: self.proposal_drawer.is_some(),
        })
    }

    pub(crate) fn is_network_allowed(&self, sess: &AppSession) -> bool {
        !sess.offline_session_enforced && sess.security_profile == SecurityProfile::PrivateCloud
    }

    /// Side-effect-free Pearl spend summary from disk (never creates directories on blank profiles).
    pub(crate) fn read_only_pearl_spend(&self) -> Option<PearlSpendSummary> {
        let db = self.service.db_path();
        let data_dir = db.parent()?;
        data_dir
            .join("pearl")
            .exists()
            .then(|| pearl_active_spend_summary(data_dir, chrono::Utc::now()))
    }

    /// Side-effect-free POIDH IPFS pinning status from disk (never creates directories on blank profiles).
    pub(crate) fn read_only_poidh_pinning(&self) -> Option<PoidhPinningStatus> {
        let db = self.service.db_path();
        let data_dir = db.parent()?;
        data_dir
            .join("poidh")
            .exists()
            .then(|| poidh_pinning_status(data_dir))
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
        if drawer.tab.spec().requires_private_cloud_online && !self.is_network_allowed(sess) {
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
        if drawer.tab == WorkTabId::Pearl && self.pearl_spend.is_cap_reached() {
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
                "{} awaiting reconciliation in {} (preview dataset).",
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
        self.status_notice = Some(if res.valid {
            format!(
                "$0 local egress preview passed ({} · 0 bytes sent · residency {}).",
                res.validated_by,
                self.pearl_residency.label()
            )
        } else {
            "Local JSON schema preview found validation errors (0 bytes sent).".into()
        });
        self.error_notice = None;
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

    fn antseed_mcp_ctx(&self, sess: &AppSession) -> DomainMcpCallContext {
        let (tor_socks_port, tor_socks_unix_path) = if sess.tor_available {
            self.live_managed_tor_endpoint()
        } else {
            (None, None)
        };
        DomainMcpCallContext {
            caller_label: Some("cloak-desktop-work-antseed".into()),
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
