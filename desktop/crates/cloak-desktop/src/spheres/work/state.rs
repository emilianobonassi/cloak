//! State machine for `WorkWorkbenchView` with monotonic `(generation, revision)` async tokens,
//! explicit `is_visible` pause/resume lifecycle, unconditional `LocalOnly`/`Offline` teardown,
//! field-scoped updates, isolated Taskmarket chat drafts, and Visa Tempo collision guard.

use super::schema::{
    ActionBlocker, ActionGraphInput, IsolatedTaskmarketDraft, PEARL_FLAGSHIP_AGENTS,
    PearlDurableSpendLedger, WorkItemRow, WorkProposalDrawer, WorkTabId, build_work_rows,
    check_visa_tempo_collision, evaluate_action_graph,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::DesktopService;
use cloak_ui_kit::{BreakUiMode, human_plural};
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};

/// Monotonic token pair guarding every async Work refresh/reconcile task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AsyncToken {
    pub generation: u64,
    pub revision: u64,
}

/// Interactive state for the single schema-driven `WorkWorkbenchView`.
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
    pub(crate) pearl_residency: &'static str,
    pub(crate) pearl_wired_agents: BTreeSet<String>,
    pub(crate) antseed_mode: &'static str,
    pub(crate) arkhai_registry_connected: bool,
    pub(crate) poidh_ipfs_configured: bool,
    pub(crate) bio_ip_xray_clean: bool,
    pub(crate) imd_cache_offline_ready: bool,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) refresh_busy: bool,
    pub(crate) fetch_token: AsyncToken,
    pub(crate) last_policy_epoch: u64,
    pub(crate) last_service_generation: u64,
    pub(crate) last_profile: SecurityProfile,
    pub(crate) last_offline: bool,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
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
        let mut pearl_wired_agents = BTreeSet::new();
        for &(agent_id, _, _) in PEARL_FLAGSHIP_AGENTS.iter().take(2) {
            pearl_wired_agents.insert(agent_id.to_owned());
        }

        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, sess_ent, cx| {
            let snap = sess_ent.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let host_sub = cx.observe(&host_readonly, |_this, _host, cx| {
            cx.notify();
        });
        let ws_sub = cx.observe(&workspace, |this, ws_ent, cx| {
            let ws = ws_ent.read(cx);
            let now_visible = ws.active_sphere == CloakSphere::Work && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_visible, &snap, cx);
        });

        Self {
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
            pearl_residency: "Enterprise EU",
            pearl_wired_agents,
            antseed_mode: "Balanced (Serve + Use)",
            arkhai_registry_connected: false,
            poidh_ipfs_configured: true,
            bio_ip_xray_clean: true,
            imd_cache_offline_ready: true,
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
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, host_sub, ws_sub],
        }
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
                        cx.notify();
                    }
                },
            );
            self.search_input = Some(input);
            self._subscriptions.push(sub);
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

    /// Monotonically invalidates all in-flight Work fetches and cancels active async tasks.
    pub(crate) fn invalidate_in_flight(&mut self) -> AsyncToken {
        self.fetch_token.generation = self.fetch_token.generation.saturating_add(1);
        self.fetch_token.revision = self.fetch_token.revision.saturating_add(1);
        self.refresh_busy = false;
        self.fetch_token
    }

    /// Explicit `isVisible` pause/resume lifecycle (prevents background churn when hidden).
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
            self.on_session_changed(sess, cx);
        }
        cx.notify();
    }

    /// Unconditional teardown on `LocalOnly` / `Offline` / lock / policy-epoch drift.
    pub(crate) fn on_session_changed(&mut self, sess: &AppSession, cx: &mut Context<Self>) {
        let downgraded = sess.offline_session_enforced
            || sess.security_profile != SecurityProfile::PrivateCloud
            || sess.locked;
        let epoch_drifted = sess.policy_epoch != self.last_policy_epoch
            || sess.service_generation != self.last_service_generation;
        let posture_changed = sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline;

        if downgraded || posture_changed {
            self.invalidate_in_flight();
            if downgraded {
                self.arkhai_registry_connected = false;
                if sess.locked {
                    self.proposal_drawer = None;
                }
            }
        }
        if let Some(drawer) = self.proposal_drawer.as_mut()
            && (epoch_drifted || posture_changed)
        {
            drawer.revalidate(
                sess.policy_epoch,
                sess.service_generation,
                self.fetch_token.revision,
                sess.security_profile,
                sess.offline_session_enforced,
            );
        }

        self.last_policy_epoch = sess.policy_epoch;
        self.last_service_generation = sess.service_generation;
        self.last_profile = sess.security_profile;
        self.last_offline = sess.offline_session_enforced;
        cx.notify();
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
        if let Some(inp) = &self.search_input {
            inp.update(cx, |s, cx| {
                s.set_value(String::new(), window, cx);
            });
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

    /// Refreshes the local catalog view against a real `DesktopService::snapshot()` read.
    /// Never fakes a live remote sync; live provider fetch hooks wire in Wave 2.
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
        if let Some(drawer) = self.proposal_drawer.as_mut() {
            drawer.revalidate(
                snap.policy_epoch,
                snap.service_generation,
                self.fetch_token.revision,
                snap.security_profile,
                snap.offline_session_enforced,
            );
        }
        self.error_notice = None;
        self.status_notice = Some(format!(
            "{}: local catalog view refreshed (service gen {}, epoch {}; live sync pending Wave 2 service hook).",
            spec.label, snap.service_generation, snap.policy_epoch
        ));
        cx.notify();
    }

    /// Opens an `ApprovalBindingV3` clear-sign / review drawer bound to live policy epoch & gen.
    pub(crate) fn open_proposal_for_row(&mut self, row: &WorkItemRow, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        if sess.locked {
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
            "policyEpoch": sess.policy_epoch,
            "serviceGeneration": sess.service_generation,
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
            "policyEpoch": sess.policy_epoch,
            "serviceGeneration": sess.service_generation,
            "offlineSessionEnforced": sess.offline_session_enforced,
            "torAvailable": sess.tor_available,
            "securityProfile": match sess.security_profile {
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
            tab: row.tab,
            operation_id: op_id,
            title: format!("{} · ApprovalBindingV3 Review", row.tab.spec().label),
            summary: row.subtitle.clone(),
            clear_sign_lines,
            required_ack_text: format!(
                "I reviewed the exact effect digest, chain, and disclosure scope for {}.",
                row.id
            ),
            ack_checked: false,
            bound_policy_epoch: sess.policy_epoch,
            bound_service_generation: sess.service_generation,
            bound_revision: self.fetch_token.revision,
            bound_profile: sess.security_profile,
            bound_offline: sess.offline_session_enforced,
            posture_hash,
            effect_digest_sha256: effect_digest,
            stale_reason: None,
            outcome_status: None,
        });
        self.error_notice = None;
        cx.notify();
    }

    /// Approves the staged `ApprovalBindingV3` proposal only after freshness & ack verification.
    pub(crate) fn approve_staged_proposal(&mut self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let network_allowed = self.is_network_allowed(&sess);
        let Some(drawer) = self.proposal_drawer.as_mut() else {
            return;
        };
        if sess.locked {
            self.error_notice = Some("Session locked — approval refused.".into());
            cx.notify();
            return;
        }
        if !drawer.revalidate(
            sess.policy_epoch,
            sess.service_generation,
            self.fetch_token.revision,
            sess.security_profile,
            sess.offline_session_enforced,
        ) {
            self.error_notice = drawer.stale_reason.clone();
            cx.notify();
            return;
        }
        if !drawer.ack_checked {
            self.error_notice = Some("Check the required risk acknowledgment first.".into());
            cx.notify();
            return;
        }
        if drawer.tab.spec().requires_private_cloud_online && !network_allowed {
            self.error_notice = Some(
                "Network execution blocked by global privacy profile. Switch to Cloud allowed in Settings."
                    .into(),
            );
            cx.notify();
            return;
        }
        if drawer.tab == WorkTabId::Poidh && !sess.tor_available {
            self.error_notice = Some(
                "POIDH Step-1 shielded transfer requires active Tor routing; clearnet fallback is blocked."
                    .into(),
            );
            cx.notify();
            return;
        }
        let op_id = drawer.operation_id.clone();
        drawer.outcome_status = Some(format!(
            "Preview staged with verified ApprovalBindingV3 JCS SHA-256 (epoch {}, gen {}); live execution wires in Wave 2.",
            sess.policy_epoch, sess.service_generation
        ));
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

    /// Stages a strictly isolated Local Chat draft for a Taskmarket task without ever touching
    /// or overwriting the active personal Chat thread's input buffer.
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
            concat!(
                "Staged isolated draft for {} (personal AI Profile & Memory excluded; ",
                "active Chat thread untouched — isolated thread handoff wires in Wave 2)."
            ),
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
                res.validated_by, self.pearl_residency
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
