//! State machine for `WorkWorkbenchView` with monotonic `(generation, revision)` tokens,
//! explicit `is_visible` pause/resume lifecycle, synchronous deep-link routing, scroll reset,
//! unconditional `LocalOnly`/`Offline`/lock teardown, real `DesktopService::snapshot()` reads,
//! isolated Taskmarket chat drafts, link lookup validation, and Visa Tempo collision guard.

use super::schema::{
    ActionBlocker, ActionGraphInput, IsolatedTaskmarketDraft, LivePosture, PearlDurableSpendLedger,
    WorkItemRow, WorkProposalDrawer, WorkTabId, build_work_rows, check_visa_tempo_collision,
    evaluate_action_graph,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::pearl::PearlResidency;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::DesktopService;
use cloak_ui_kit::{BreakUiMode, human_plural};
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AsyncToken {
    pub generation: u64,
    pub revision: u64,
}

pub struct WorkWorkbenchView {
    pub(crate) workspace: WeakEntity<WorkspaceWindow>,
    pub(crate) workspace_entity_id: EntityId,
    pub(crate) service: DesktopService,
    pub(crate) session: Entity<AppSession>,
    pub(crate) host_readonly: Entity<HostReadOnlyStore>,
    pub(crate) active_tab: WorkTabId,
    pub(crate) is_visible: bool,
    pub(crate) filter_query: String,
    pub(crate) active_facet: String,
    pub(crate) break_ui_mode: BreakUiMode,
    pub(crate) rows_by_tab: BTreeMap<WorkTabId, Vec<WorkItemRow>>,
    pub(crate) selected_item_id: Option<String>,
    pub(crate) proposal_drawer: Option<WorkProposalDrawer>,
    pub(crate) last_isolated_draft: Option<IsolatedTaskmarketDraft>,
    pub(crate) visa_active_tempo_tasks: BTreeSet<String>,
    pub(crate) pearl_spend: PearlDurableSpendLedger,
    pub(crate) pearl_residency: PearlResidency,
    pub(crate) pearl_staged_agents: BTreeSet<String>,
    pub(crate) antseed_mode: &'static str,
    pub(crate) poidh_ipfs_configured: bool,
    pub(crate) bio_ip_xray_clean: bool,
    pub(crate) imd_cache_offline_ready: bool,
    pub(crate) taskmarket_link_result: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) refresh_busy: bool,
    pub(crate) fetch_token: AsyncToken,
    pub(crate) last_policy_epoch: u64,
    pub(crate) last_service_generation: u64,
    pub(crate) last_profile: SecurityProfile,
    pub(crate) last_offline: bool,
    pub(crate) last_tor_available: bool,
    pub(crate) last_consumed_deep_link: Option<String>,
    pub(crate) pending_clear_search: bool,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) task_link_input: Option<Entity<InputState>>,
    pub(crate) mounted_window_id: Option<WindowId>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl WorkWorkbenchView {
    pub fn new(
        workspace: Entity<WorkspaceWindow>,
        service: DesktopService,
        session: Entity<AppSession>,
        host_readonly: Entity<HostReadOnlyStore>,
        initial_sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut rows_by_tab = BTreeMap::new();
        for &tab in WorkTabId::ALL {
            rows_by_tab.insert(tab, build_work_rows(tab, BreakUiMode::Normal));
        }
        let mut visa_active_tempo_tasks = BTreeSet::new();
        visa_active_tempo_tasks.insert("tm-tempo-4217-01".into());

        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, sess_ent, cx| {
            let snap = sess_ent.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let host_sub = cx.observe(&host_readonly, |this, _host, cx| {
            this.sync_deep_link(cx);
            cx.notify();
        });
        let ws_sub = cx.observe(&workspace, |this, ws_ent, cx| {
            let ws = ws_ent.read(cx);
            let now_visible = ws.active_sphere == CloakSphere::Work && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_visible, &snap, cx);
        });

        let mut view = Self {
            workspace: workspace.downgrade(),
            workspace_entity_id: ws_id,
            service,
            session,
            host_readonly,
            active_tab: WorkTabId::Overview,
            is_visible: true,
            filter_query: String::new(),
            active_facet: "All".into(),
            break_ui_mode: BreakUiMode::Normal,
            rows_by_tab,
            selected_item_id: None,
            proposal_drawer: None,
            last_isolated_draft: None,
            visa_active_tempo_tasks,
            pearl_spend: PearlDurableSpendLedger::default(),
            pearl_residency: PearlResidency::EnterpriseEu,
            pearl_staged_agents: BTreeSet::new(),
            antseed_mode: "Balanced (Serve + Use)",
            poidh_ipfs_configured: false,
            bio_ip_xray_clean: true,
            imd_cache_offline_ready: true,
            taskmarket_link_result: None,
            status_notice: None,
            error_notice: None,
            refresh_busy: false,
            fetch_token: AsyncToken {
                generation: 1,
                revision: 1,
            },
            last_policy_epoch: initial_sess.policy_epoch,
            last_service_generation: initial_sess.service_generation,
            last_profile: initial_sess.security_profile,
            last_offline: initial_sess.offline_session_enforced,
            last_tor_available: initial_sess.tor_available,
            last_consumed_deep_link: None,
            pending_clear_search: false,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            task_link_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, host_sub, ws_sub],
        };
        view.sync_deep_link(cx);
        view
    }

    pub(crate) fn sync_deep_link(&mut self, cx: &App) -> bool {
        let Some(dl) = self.host_readonly.read(cx).last_deep_link.clone() else {
            return false;
        };
        if self.last_consumed_deep_link.as_deref() == Some(dl.as_str()) {
            return false;
        }
        let Some(sub) = dl
            .strip_prefix("Deep link routed to Local Work (")
            .and_then(|s| s.strip_suffix(')'))
        else {
            return false;
        };
        let target = WorkTabId::from_slug(sub);
        self.last_consumed_deep_link = Some(dl);
        self.invalidate_in_flight();
        self.active_tab = target;
        self.active_facet = "All".into();
        self.filter_query.clear();
        self.pending_clear_search = true;
        self.selected_item_id = None;
        self.proposal_drawer = None;
        self.status_notice = None;
        self.error_notice = None;
        self.reset_scroll();
        true
    }

    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder("Filter items, IDs, chains, or status...")
            });
            let sub = cx.subscribe_in(
                &input,
                window,
                |this, state, ev: &InputEvent, _window, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.filter_query = state.read(cx).value().to_string();
                        this.reset_scroll();
                        cx.notify();
                    }
                },
            );
            let link_in = cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://taskmarket.dev/tasks/<task-id>")
            });
            self.search_input = Some(input);
            self.task_link_input = Some(link_in);
            self._subscriptions.push(sub);
        }
        if self.pending_clear_search {
            self.pending_clear_search = false;
            if let Some(inp) = &self.search_input {
                inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
            }
        }
        if self.mounted_window_id.is_none() {
            let win_id = window.window_handle().window_id();
            let ws_id = self.workspace_entity_id;
            self.mounted_window_id = Some(win_id);
            let close_sub = cx.on_window_closed(move |cx, closed_id| {
                if closed_id == win_id {
                    super::remove_work_view(ws_id, cx);
                }
            });
            self._subscriptions.push(close_sub);
        }
    }

    pub(crate) fn invalidate_in_flight(&mut self) -> AsyncToken {
        self.fetch_token.generation = self.fetch_token.generation.saturating_add(1);
        self.fetch_token.revision = self.fetch_token.revision.saturating_add(1);
        self.refresh_busy = false;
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
        self.invalidate_in_flight();
        self.active_tab = tab;
        self.active_facet = "All".into();
        self.filter_query.clear();
        self.selected_item_id = None;
        self.proposal_drawer = None;
        self.status_notice = None;
        self.error_notice = None;
        self.reset_scroll();
        if let Some(inp) = &self.search_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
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
            self.rows_by_tab.insert(tab, build_work_rows(tab, mode));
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
        self.rows_by_tab
            .get(&self.active_tab)
            .map(|rows| {
                rows.iter()
                    .filter(|r| r.matches_filter(&self.filter_query, &self.active_facet))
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
        self.rows_by_tab
            .get(&self.active_tab)?
            .iter()
            .find(|r| r.id == id)
            .cloned()
    }

    pub(crate) fn pending_reconcile_count(&self, tab: WorkTabId) -> usize {
        self.rows_by_tab
            .get(&tab)
            .map(|rows| rows.iter().filter(|r| r.needs_reconcile).count())
            .unwrap_or(0)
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

    /// Single source of truth gating both the `Stage Preview (V3)` button and its handler.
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

    pub(crate) fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let spec = self.active_tab.spec();
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.error_notice = Some(format!("DesktopService snapshot failed: {err}"));
                cx.notify();
                return;
            }
        };
        let live_net_allowed = !snap.offline_session_enforced
            && snap.security_profile == SecurityProfile::PrivateCloud;
        if spec.requires_private_cloud_online && !live_net_allowed {
            self.error_notice = Some(format!(
                "{} refresh paused: global privacy mode blocks direct network calls.",
                spec.label
            ));
            cx.notify();
            return;
        }
        let _token = self.invalidate_in_flight();
        self.last_policy_epoch = snap.policy_epoch;
        self.last_service_generation = snap.service_generation;
        self.last_profile = snap.security_profile;
        self.last_offline = snap.offline_session_enforced;
        self.last_tor_available = snap.tor_available;
        if let Some(drawer) = self.proposal_drawer.as_mut() {
            drawer.revalidate(LivePosture {
                policy_epoch: snap.policy_epoch,
                service_generation: snap.service_generation,
                revision: self.fetch_token.revision,
                profile: snap.security_profile,
                offline: snap.offline_session_enforced,
                tor_available: snap.tor_available,
            });
        }
        self.error_notice = None;
        self.status_notice = Some(format!(
            "{}: local catalog view refreshed (service gen {}, epoch {}; live sync pending Wave 2 service hook).",
            spec.label, snap.service_generation, snap.policy_epoch
        ));
        cx.notify();
    }

    pub(crate) fn open_proposal_for_row(&mut self, row: &WorkItemRow, cx: &mut Context<Self>) {
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.error_notice = Some(format!("DesktopService snapshot failed: {err}"));
                cx.notify();
                return;
            }
        };
        if snap.locked {
            self.error_notice = Some("Unlock Cloak before opening approval review.".into());
            cx.notify();
            return;
        }
        if let Some(chain_id) = row.chain_id
            && row.tab == WorkTabId::Taskmarket
            && let Some(msg) =
                check_visa_tempo_collision(chain_id, &row.id, &self.visa_active_tempo_tasks)
        {
            self.error_notice = Some(msg);
            cx.notify();
            return;
        }
        if row.flagged_untrusted {
            self.error_notice = Some(
                "Item is quarantined or flagged by disclosure/injection checks. Resolve locally first."
                    .into(),
            );
            cx.notify();
            return;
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
        for (k, v) in &row.detail_notes {
            clear_sign_lines.push((k.clone(), v.clone()));
        }

        let effect_payload = serde_json::json!({
            "schema": "cloak.approval_binding.v3",
            "operationId": op_id,
            "tab": row.tab.slug(),
            "itemId": row.id,
            "identifier": row.identifier,
            "chainId": row.chain_id,
            "amountMicroUsd": row.amount_micro_usd,
            "policyEpoch": snap.policy_epoch,
            "serviceGeneration": snap.service_generation,
            "revision": self.fetch_token.revision,
        });
        let effect_digest = match cloak_core::jcs::sha256_prefixed_jcs(&effect_payload) {
            Ok(d) => d,
            Err(err) => {
                self.error_notice = Some(format!(
                    "Failed to compute canonical JCS SHA-256 digest: {err}"
                ));
                cx.notify();
                return;
            }
        };
        let posture_payload = serde_json::json!({
            "policyEpoch": snap.policy_epoch,
            "serviceGeneration": snap.service_generation,
            "offlineSessionEnforced": snap.offline_session_enforced,
            "torAvailable": snap.tor_available,
            "securityProfile": match snap.security_profile {
                SecurityProfile::LocalOnly => "localOnly",
                SecurityProfile::AnonCloud => "anonCloud",
                SecurityProfile::PrivateCloud => "privateCloud",
            },
        });
        let posture_hash = match cloak_core::jcs::sha256_prefixed_jcs(&posture_payload) {
            Ok(d) => d,
            Err(err) => {
                self.error_notice =
                    Some(format!("Failed to compute canonical posture hash: {err}"));
                cx.notify();
                return;
            }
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
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.error_notice = Some(format!("DesktopService snapshot failed: {err}"));
                cx.notify();
                return;
            }
        };
        let live_sess = AppSession::from_snapshot(&snap);
        let live_rev = self.fetch_token.revision;
        if let Some(drawer) = self.proposal_drawer.as_mut()
            && !drawer.revalidate(LivePosture {
                policy_epoch: snap.policy_epoch,
                service_generation: snap.service_generation,
                revision: live_rev,
                profile: snap.security_profile,
                offline: snap.offline_session_enforced,
                tor_available: snap.tor_available,
            })
        {
            self.error_notice = drawer.stale_reason.clone();
            cx.notify();
            return;
        }
        let Some(drawer_snapshot) = self.proposal_drawer.clone() else {
            return;
        };
        if let Some(reason) = self.proposal_block_reason(&drawer_snapshot, &live_sess) {
            self.error_notice = Some(reason);
            cx.notify();
            return;
        }
        let op_id = drawer_snapshot.operation_id;
        if let Some(drawer) = self.proposal_drawer.as_mut() {
            drawer.outcome_status = Some(format!(
                "Preview staged with verified ApprovalBindingV3 JCS SHA-256 (epoch {}, gen {}); live execution wires in Wave 2.",
                snap.policy_epoch, snap.service_generation
            ));
        }
        self.status_notice = Some(format!(
            "Preview staged for {op_id} (live execution wires in Wave 2)."
        ));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn batch_reconcile_active_tab(&mut self, cx: &mut Context<Self>) {
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.error_notice = Some(format!("DesktopService snapshot failed: {err}"));
                cx.notify();
                return;
            }
        };
        if snap.locked {
            self.error_notice =
                Some("Unlock Cloak before inspecting pending Work operations.".into());
            cx.notify();
            return;
        }
        let online = !snap.offline_session_enforced
            && snap.security_profile == SecurityProfile::PrivateCloud;
        if self.active_tab.spec().requires_private_cloud_online && !online {
            self.error_notice = Some(
                "Reconciliation paused while Offline Session or non-Cloud mode is active.".into(),
            );
            cx.notify();
            return;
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
                "{} awaiting reconciliation in {} (preview only; live batch reconcile wires in Wave 2).",
                human_plural(pending, "operation", "operations"),
                self.active_tab.spec().label
            )
        });
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn validate_taskmarket_link(&mut self, cx: &mut Context<Self>) {
        let raw = self
            .task_link_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if raw.is_empty() {
            self.error_notice =
                Some("Paste a https://taskmarket.dev/tasks/<id> link first.".into());
            cx.notify();
            return;
        }
        match cloak_core::taskmarket::task_link_target(&raw) {
            Some((api_base, task_id)) => {
                self.taskmarket_link_result = Some(format!(
                    "Parsed task {task_id} via {api_base} (live fetch wires in Wave 2)."
                ));
                self.status_notice = self.taskmarket_link_result.clone();
                self.error_notice = None;
            }
            None => {
                self.taskmarket_link_result = None;
                self.error_notice = Some(
                    "Invalid Taskmarket link. Expected https://taskmarket.dev/tasks/<task-id>."
                        .into(),
                );
            }
        }
        cx.notify();
    }

    /// Stages a strictly isolated Local Chat draft without ever mutating active `chat_input`.
    pub(crate) fn launch_isolated_taskmarket_draft(
        &mut self,
        row: &WorkItemRow,
        cx: &mut Context<Self>,
    ) {
        if row.flagged_untrusted {
            self.error_notice =
                Some("Refusing isolated draft launch for flagged/untrusted task brief.".into());
            cx.notify();
            return;
        }
        let draft =
            match IsolatedTaskmarketDraft::build(&row.id, &row.title, row.chain_id.unwrap_or(8453))
            {
                Ok(d) => d,
                Err(err) => {
                    self.error_notice = Some(err);
                    cx.notify();
                    return;
                }
            };
        debug_assert!(draft.invariants_hold());
        self.last_isolated_draft = Some(draft);
        self.status_notice = Some(format!(
            "Staged isolated draft for {} (personal AI Profile & Memory excluded; \
             active Chat thread untouched — isolated thread handoff wires in Wave 2).",
            row.id
        ));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn run_pearl_zero_dollar_egress_preview(&mut self, cx: &mut Context<Self>) {
        let schema: serde_json::Value = serde_json::json!({
            "type": "object",
            "required": ["summary", "confidence"],
            "properties": {
                "summary": { "type": "string", "minLength": 1 },
                "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
            },
            "additionalProperties": false
        });
        let sample_reply = serde_json::json!({
            "summary": "Local JSON schema preview verified with $0 network egress.",
            "confidence": 0.98
        });
        let res = cloak_core::validate_json_against_schema(&sample_reply, &schema);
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

    pub(crate) fn open_global_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| {
                w.select_sphere(CloakSphere::Settings, window, cx);
            });
        }
    }
}
