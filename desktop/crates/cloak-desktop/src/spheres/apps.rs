//! Connected Apps sphere: Apps & Rules, Agent Home (19 MCP domains), Live Activity,
//! Permissions, and dedicated `WalletReviewView` (`WP-2E` ownership seam).
//!
//! Boundary rules:
//! - Never uses `Dialog` Enter-to-confirm.
//! - Never uses `NumberInput` f64 for financial quantities.
//! - Safe initial focus lands on the heading container, never on Confirm.

mod activity;
mod agent_home;
mod break_ui;
mod rules;
mod state;

use self::agent_home::load_agent_home_disk_snapshot;
use self::state::{
    AppsSphereGlobal, AppsSubTab, AppsUiState, effective_door_port, inspect_neural_pii_readonly,
    load_firewall_policy_readonly, load_permission_grants_readonly, load_remote_leases_readonly,
    probe_lease_clipboard_if_needed, scan_installed_tools_blocking, stamp_from_session,
};
use crate::state::{CloakSphere, ReviewSession};
use crate::workspace::WorkspaceWindow;
use cloak_core::storage;
use cloak_desktop_service::{DispatchFaultInjector, PresenceEvidence};
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{
    BreakUiMode, Btn, LucideIcon, act_btn, break_ui_toolbar, btn, card_box, dev_preview_banner,
    end_truncate, icon_choice_btn, middle_truncate, notice_banner, quiet_value, window_mount_hook,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
#[cfg(any(test, feature = "fixture-pilot"))]
use wallet_clear_sign_core::fixtures;
use wallet_clear_sign_core::{
    DecisionRequest, DisplayLocale, OwnerChoice, ReviewSemantics, RiskSeverity, TxStatus,
    format_exact_decimal,
};

fn review_card(title: &'static str, cx: &App) -> Div {
    v_flex()
        .p_2()
        .gap_0p5()
        .rounded_sm()
        .bg(cx.theme().secondary)
        .child(div().text_xs().font_semibold().child(title))
}

impl WorkspaceWindow {
    pub(super) fn update_apps_ui(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppsUiState)) {
        f(cx.default_global::<AppsSphereGlobal>()
            .0
            .entry_mut(&self.window_id));
        cx.notify();
    }

    pub fn open_proposal_review(
        &mut self,
        proposal_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live_gen = self.session.read(cx).service_generation;
        match self.service.open_owner_review(proposal_id) {
            Ok(proj) => {
                self.cancel_pending_presence_task(Some(cx));
                let pgen = self.presence_request_gen;
                self.update_apps_ui(cx, |st| st.clear_stale_agent_home_presence(pgen, false));
                let default_qty = match &proj.plan.semantics {
                    ReviewSemantics::EvmTransfer { amount, .. } => {
                        amount.format_exact().unwrap_or_default()
                    }
                    _ => String::new(),
                };
                self.amount_input
                    .update(cx, |inp, cx| inp.set_value(default_qty, window, cx));
                self.active_review = Some(ReviewSession::new(proj, live_gen));
                self.active_sphere = CloakSphere::Apps;
                window.focus(&self.review_heading_focus, cx);
                cx.notify();
            }
            Err(err) => self.set_session_notice(err.to_string(), cx),
        }
    }

    fn set_session_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| {
            s.last_notice = Some(msg);
            cx.notify();
        });
        cx.notify();
    }

    pub fn close_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing a review NEVER implies approval or cancels a still-pending request.
        self.cancel_pending_presence_task(Some(cx));
        let pgen = self.presence_request_gen;
        self.update_apps_ui(cx, |st| st.clear_stale_agent_home_presence(pgen, false));
        self.active_review = None;
        window.focus(&self.window_focus, cx);
        cx.notify();
    }

    fn apply_decision_result(
        &mut self,
        res: Result<
            wallet_clear_sign_core::OwnerReviewProjection,
            cloak_desktop_service::ServiceError,
        >,
        success_notice: &'static str,
        cx: &mut Context<Self>,
    ) {
        match res {
            Ok(proj) => {
                let live_gen = self.session.read(cx).service_generation;
                if let Some(r) = self.active_review.as_mut() {
                    r.replace_on_update(proj, live_gen, None);
                }
                self.set_session_notice(success_notice.into(), cx);
                self.refresh_all_stores(cx);
            }
            Err(err) => {
                self.set_session_notice(err.to_string(), cx);
                self.refresh_all_stores(cx);
            }
        }
    }

    fn submit_review_choice(
        &mut self,
        choice: OwnerChoice,
        success_notice: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = self.active_review.as_ref() else {
            return;
        };
        if matches!(choice, OwnerChoice::Confirm)
            && (!review.projection.can_execute || !review.all_required_acks_checked())
        {
            return;
        }
        let req = DecisionRequest {
            proposal_id: review.proposal_id.clone(),
            expected_revision: review.revision,
            expected_generation: review.service_generation,
            plan_digest_sha256: review.projection.plan_digest_sha256.clone(),
            challenge_nonce: review.projection.challenge_nonce.clone(),
            choice,
            acknowledged_risk_ids: review.checked_acks.clone(),
        };
        if matches!(choice, OwnerChoice::Decline) {
            if self.session.read(cx).os_auth_in_progress {
                return;
            }
            let pres = PresenceEvidence::unverified(
                review.service_generation,
                "decline does not require owner presence",
            );
            let res = self.service.submit_owner_decision(
                &req,
                &self.window_id,
                &pres,
                &DispatchFaultInjector::default(),
            );
            self.apply_decision_result(res, success_notice, cx);
            return;
        }

        #[cfg(any(test, feature = "fixture-pilot"))]
        if self.service.is_fixture_mode() {
            let pres = PresenceEvidence::simulated_verified(review.service_generation);
            let res = self.service.submit_owner_decision(
                &req,
                &self.window_id,
                &pres,
                &DispatchFaultInjector::default(),
            );
            self.apply_decision_result(res, success_notice, cx);
            return;
        }

        if self.session.read(cx).os_auth_in_progress {
            return;
        }
        if let Err(err) = self.service.ensure_custody_ready() {
            self.set_session_notice(err.to_string(), cx);
            return;
        }
        let expected_proposal = review.proposal_id.clone();
        let expected_rev = review.revision;
        let expected_gen = review.service_generation;
        let expected_digest = review.projection.plan_digest_sha256.clone();
        let prompt = format!(
            "Confirm it is you to authorize {}",
            review.projection.plan.headline
        );
        self.presence_request_gen = self.presence_request_gen.saturating_add(1);
        let my_gen = self.presence_request_gen;
        self.session.update(cx, |s, cx| {
            s.os_auth_in_progress = true;
            s.last_notice = Some("Confirm your identity to authorize this wallet action…".into());
            cx.notify();
        });
        cx.notify();

        let rx = self
            .service
            .request_owner_presence_async(prompt, expected_gen);
        self.pending_presence_task = Some(cx.spawn(async move |weak_self, cx| {
            let auth_res = rx.recv().await;
            let _ = weak_self.update(cx, |this, cx| {
                if this.presence_request_gen != my_gen {
                    return;
                }
                this.pending_presence_task = None;
                let still_matches = this.active_review.as_ref().is_some_and(|r| {
                    r.proposal_id == expected_proposal
                        && r.revision == expected_rev
                        && r.service_generation == expected_gen
                        && r.projection.plan_digest_sha256 == expected_digest
                        && r.projection.challenge_nonce == req.challenge_nonce
                        && r.all_required_acks_checked()
                        && r.checked_acks == req.acknowledged_risk_ids
                });
                if !still_matches {
                    this.set_session_notice(
                        "Review changed or closed during authentication; action was not submitted."
                            .into(),
                        cx,
                    );
                    this.refresh_all_stores(cx);
                    return;
                }
                match auth_res {
                    Ok(Ok(presence)) => {
                        let res = this.service.submit_owner_decision(
                            &req,
                            &this.window_id,
                            &presence,
                            &DispatchFaultInjector::default(),
                        );
                        this.apply_decision_result(res, success_notice, cx);
                    }
                    Ok(Err(err)) => {
                        this.set_session_notice(err.to_string(), cx);
                        this.refresh_all_stores(cx);
                    }
                    Err(_) => {
                        this.set_session_notice(
                            "Owner authentication did not complete.".into(),
                            cx,
                        );
                        this.refresh_all_stores(cx);
                    }
                }
            });
        }));
    }

    pub fn decline_active_review(&mut self, cx: &mut Context<Self>) {
        self.submit_review_choice(
            OwnerChoice::Decline,
            "Request declined safely with zero effect.",
            cx,
        );
    }

    pub fn confirm_active_review(&mut self, cx: &mut Context<Self>) {
        let notice = if self.service.is_fixture_mode() {
            "Simulated test transfer confirmed and recorded in local SQLite ledger."
        } else {
            "Transfer confirmed and recorded in local SQLite ledger."
        };
        self.submit_review_choice(OwnerChoice::Confirm, notice, cx);
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
    fn apply_p1_mutation(
        &mut self,
        proj: wallet_clear_sign_core::OwnerReviewProjection,
        banner: &'static str,
        cx: &mut Context<Self>,
    ) {
        let live_gen = self.session.read(cx).service_generation;
        if let Some(r) = self.active_review.as_mut()
            && r.proposal_id == "p1"
        {
            r.replace_on_update(proj, live_gen, Some(banner.into()));
        }
        self.refresh_all_stores(cx);
        cx.notify();
    }

    pub fn trigger_p1_mutation_amount(&mut self, cx: &mut Context<Self>) {
        #[cfg(any(test, feature = "fixture-pilot"))]
        if self.service.is_fixture_mode()
            && let Ok(proj) = self
                .service
                .mutate_proposal("p1", fixtures::fixture_p1_rev8_amount())
        {
            self.apply_p1_mutation(
                proj,
                "Amount changed to 25.000001 Demo USD (+1 atomic unit). Revision 7 is invalid.",
                cx,
            );
        }
        #[cfg(not(any(test, feature = "fixture-pilot")))]
        let _ = cx;
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fn trigger_p1_mutation_recipient(&mut self, cx: &mut Context<Self>) {
        if self.service.is_fixture_mode()
            && let Ok(proj) = self
                .service
                .mutate_proposal("p1", fixtures::fixture_p1_rev8_recipient())
        {
            self.apply_p1_mutation(
                proj,
                "Recipient changed to Test account C. Revision 7 is invalid.",
                cx,
            );
        }
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fn trigger_stale_rev7_callback(&mut self, cx: &mut Context<Self>) {
        if !self.service.is_fixture_mode() {
            return;
        }
        let stale = fixtures::fixture_p1_rev7();
        let req = DecisionRequest {
            proposal_id: "p1".into(),
            expected_revision: 7,
            expected_generation: 3,
            plan_digest_sha256: stale.canonical_digest_sha256().unwrap_or_default(),
            challenge_nonce: "chal-p1-r7".into(),
            choice: OwnerChoice::Decline,
            acknowledged_risk_ids: Default::default(),
        };
        let res = self.service.submit_owner_decision(
            &req,
            "stale-callback",
            &PresenceEvidence::simulated_verified(3),
            &DispatchFaultInjector::default(),
        );
        self.set_session_notice(
            match res {
                Err(err) => format!("Late rev-7 callback ignored safely: {err}"),
                Ok(_) => "Unexpected acceptance".into(),
            },
            cx,
        );
        self.refresh_all_stores(cx);
    }

    pub fn check_active_attempt_status(&mut self, _cx: &mut Context<Self>) {
        let Some(_att_id) = self
            .active_review
            .as_ref()
            .and_then(|r| r.projection.operation.as_ref())
            .and_then(|op| op.attempt_id.clone())
        else {
            return;
        };
        #[cfg(any(test, feature = "fixture-pilot"))]
        if let Ok(proj) = self.service.check_attempt_status(&_att_id) {
            let live_gen = self.session.read(_cx).service_generation;
            if let Some(r) = self.active_review.as_mut() {
                r.replace_on_update(proj, live_gen, None);
            }
            self.refresh_all_stores(_cx);
            _cx.notify();
        }
    }

    pub fn apply_apps_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.update_apps_ui(cx, |st| st.apply_sub_route(sub, item_id));
        if cx
            .try_global::<AppsSphereGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .is_some_and(|st| st.initial_disk_load_started)
        {
            self.refresh_apps_disk_state(false, cx);
        }
    }

    pub(crate) fn sync_apps_from_router(&self, cx: &mut Context<Self>) -> bool {
        let Some(CloakDestination::Apps { sub }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::Apps { .. })
            })
        else {
            return false;
        };
        self.update_apps_ui(cx, |st| {
            st.apply_sub_route(Some(sub.canonical_slug()), None)
        });
        if cx
            .try_global::<AppsSphereGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .is_some_and(|st| st.initial_disk_load_started)
        {
            self.refresh_apps_disk_state(false, cx);
        }
        true
    }

    pub(super) fn refresh_apps_disk_state(&self, show_tool_notice: bool, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let stamp = stamp_from_session(&sess);
        let apps_paused = sess.apps_paused;
        let door_port = effective_door_port(self.host_readonly.read(cx).host.door_port);
        let data_dir = self.service.data_dir();
        let (scan_gen, lease_gen, fw_gen, neural_gen, perm_gen, ah_gen, profile) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            st.initial_disk_load_started = true;
            st.last_door_port = door_port;
            let scan_g = if !st.scan_in_flight && st.wire_in_flight.is_none() {
                st.scan_in_flight = true;
                Some(st.next_scan_gen())
            } else {
                None
            };
            let lease_g = (!st.lease_busy).then(|| st.next_lease_gen());
            let fw_g = (!st.firewall_busy).then(|| st.next_firewall_gen());
            let neural_g = (!st.neural_pii_busy).then(|| st.next_neural_pii_gen());
            let perm_g = (!st.perm_busy).then(|| st.next_perm_gen());
            let ah_g = st
                .agent_home_busy
                .is_none()
                .then(|| st.next_agent_home_gen());
            (
                scan_g,
                lease_g,
                fw_g,
                neural_g,
                perm_g,
                ah_g,
                st.hermes_profile.clone(),
            )
        };
        if scan_gen.is_none()
            && lease_gen.is_none()
            && fw_gen.is_none()
            && neural_gen.is_none()
            && perm_gen.is_none()
            && ah_gen.is_none()
        {
            return;
        }
        cx.spawn(async move |weak, cx| {
            let (tool_scan, policy, neural, leases, perms, ah) = cx
                .background_executor()
                .spawn(async move {
                    let tool_scan = scan_gen.and_then(|_| {
                        storage::user_home_dir().map(|home| {
                            scan_installed_tools_blocking(
                                &home,
                                &data_dir,
                                door_port,
                                Some(&profile),
                            )
                        })
                    });
                    let policy = fw_gen.map(|_| load_firewall_policy_readonly(&data_dir));
                    let neural = neural_gen.map(|_| inspect_neural_pii_readonly(&data_dir));
                    let leases = lease_gen.map(|_| {
                        load_remote_leases_readonly(
                            &data_dir,
                            stamp.effective_profile,
                            stamp.offline,
                        )
                    });
                    let perms = perm_gen.map(|_| load_permission_grants_readonly(&data_dir));
                    let ah = ah_gen
                        .map(|_| load_agent_home_disk_snapshot(&data_dir, stamp, apps_paused));
                    (tool_scan, policy, neural, leases, perms, ah)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.update_apps_ui(cx, |st| {
                    if let Some(g) = scan_gen
                        && st.scan_gen == g
                    {
                        if let Some(scan) = tool_scan {
                            st.apply_tool_scan(scan, show_tool_notice);
                        } else {
                            st.scan_in_flight = false;
                        }
                    }
                    let mut neural_err: Option<String> = None;
                    if let (Some(g), Some(n_res)) = (neural_gen, neural)
                        && st.neural_pii_gen == g
                        && !st.neural_pii_busy
                    {
                        match n_res {
                            Ok(n) => st.apply_firewall_policy(None, Some(n)),
                            Err(e) => {
                                st.neural_pii_installed = false;
                                st.neural_pii_enabled = false;
                                neural_err = Some(e);
                            }
                        }
                    }
                    if let (Some(g), Some(p_res)) = (fw_gen, policy)
                        && st.firewall_gen == g
                        && !st.firewall_busy
                    {
                        match p_res {
                            Ok(p) => {
                                st.firewall_policy_error = neural_err.take();
                                st.apply_firewall_policy(Some(p.unwrap_or_default()), None);
                            }
                            Err(e) => {
                                st.firewall_policy_error = Some(match neural_err.take() {
                                    Some(ne) => format!("{e} | {ne}"),
                                    None => e,
                                });
                            }
                        }
                    } else if let Some(e) = neural_err {
                        st.firewall_policy_error = Some(e);
                    }
                    if let (Some(g), Some(l_res)) = (lease_gen, leases)
                        && st.lease_gen == g
                        && !st.lease_busy
                    {
                        st.remote_leases = l_res.0;
                        st.lease_meta = l_res.1;
                        st.remote_leases_error = l_res.2;
                    }
                    if let (Some(g), Some(pm_res)) = (perm_gen, perms)
                        && st.perm_gen == g
                        && !st.perm_busy
                    {
                        st.perm_grants = pm_res.0;
                        st.perm_grants_error = pm_res.1;
                    }
                    if let (Some(g), Some(ah_snap)) = (ah_gen, ah)
                        && st.agent_home_gen == g
                    {
                        st.agent_home = ah_snap;
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn render_apps_and_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let door_port = effective_door_port(host.door_port);
        let items = self.inbox.read(cx).items.clone();
        let stamp = stamp_from_session(&sess);

        let pending_sub = crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
            matches!(d, CloakDestination::Apps { .. })
        })
        .and_then(|d| match d {
            CloakDestination::Apps { sub } => Some(sub.canonical_slug()),
            _ => None,
        });
        let pgen = self.presence_request_gen;
        let has_pending_presence = self.pending_presence_task.is_some();
        let needs_write = pending_sub.is_some()
            || cx
                .try_global::<AppsSphereGlobal>()
                .and_then(|g| g.0.windows.get(&self.window_id))
                .is_some_and(|st| {
                    st.needs_reconcile(stamp)
                        || st
                            .agent_home_presence_gen
                            .is_some_and(|w| !has_pending_presence || w != pgen)
                });
        let ui = if needs_write {
            let clip_now = probe_lease_clipboard_if_needed(&self.window_id, cx);
            let (snapshot, clear_clip) = {
                let st = cx
                    .default_global::<AppsSphereGlobal>()
                    .0
                    .entry_mut(&self.window_id);
                st.clear_stale_agent_home_presence(pgen, has_pending_presence);
                if let Some(sub) = pending_sub {
                    st.apply_sub_route(Some(sub), None);
                }
                let clip_matched = st.one_time_lease_copied
                    && clip_now.as_deref().is_some_and(|c| {
                        st.one_time_lease
                            .as_ref()
                            .is_some_and(|b| b.matches_clipboard(c))
                    });
                let wiped_copied = st.reconcile_posture_persistent(stamp);
                (st.clone(), wiped_copied && clip_matched)
            };
            if clear_clip {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                let _ = self.service.set_owned_clipboard_secret(None);
            }
            snapshot
        } else {
            cx.try_global::<AppsSphereGlobal>()
                .and_then(|g| g.0.windows.get(&self.window_id))
                .cloned()
                .unwrap_or_default()
        };
        let ws_weak = cx.weak_entity();

        v_flex()
            .id("apps-agent-home-surface")
            .size_full()
            .min_w_0()
            .child(window_mount_hook(move |window, cx| {
                let _ = ws_weak.update(cx, |this, cx| {
                    let (wid, sess_ent, svc) = (
                        this.window_id.clone(),
                        this.session.clone(),
                        this.service.clone(),
                    );
                    AppsSphereGlobal::bind_window_lifecycle(&wid, &sess_ent, &svc, window, cx);
                    let cur_port = effective_door_port(this.host_readonly.read(cx).host.door_port);
                    let needs_refresh = cx
                        .try_global::<AppsSphereGlobal>()
                        .and_then(|g| g.0.windows.get(&wid))
                        .is_none_or(|st| {
                            !st.initial_disk_load_started || st.last_door_port != cur_port
                        });
                    if needs_refresh {
                        this.refresh_apps_disk_state(false, cx);
                    }
                });
            }))
            .child(self.render_apps_subtab_bar(&ui, items.len(), door_port, cx))
            .when(ui.break_ui_mode != BreakUiMode::Normal, |el| {
                el.child(div().px_3().pt_2().child(dev_preview_banner(
                    ui.break_ui_mode,
                    "Synthetic preview fixture data is displayed (not live leases, grants, or activity).",
                    cx,
                )))
            })
            .when_some(ui.status_notice.clone(), |el, msg| {
                el.child(
                    div()
                        .px_3()
                        .pt_2()
                        .child(notice_banner(ui.status_notice_tone, msg, None, cx)),
                )
            })
            .child(
                h_flex()
                    .id("apps-split-container")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .gap_3()
                    .items_start()
                    .flex_wrap()
                    .overflow_y_scroll()
                    .when(!ui.inbox_rail_collapsed, |el| {
                        el.child(self.render_apps_inbox_rail(&sess, items, cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(280.))
                            .max_w_full()
                            .h_full()
                            .map(|el| match self.active_review.clone() {
                                Some(review) => el.child(self.render_wallet_review(
                                    &review,
                                    sess.display_locale,
                                    sess.os_auth_in_progress,
                                    cx,
                                )),
                                None => match ui.active_tab {
                                    AppsSubTab::AppsAndRules => el.child(self.render_apps_rules_tab(
                                        &ui,
                                        stamp,
                                        sess.apps_paused,
                                        door_port,
                                        cx,
                                    )),
                                    AppsSubTab::AgentHome => {
                                        el.child(self.render_agent_home_tab(
                                            &ui,
                                            stamp,
                                            sess.os_auth_in_progress,
                                            cx,
                                        ))
                                    }
                                    AppsSubTab::LiveActivity => {
                                        el.child(self.render_live_activity_tab(&ui, door_port, cx))
                                    }
                                    AppsSubTab::Permissions => {
                                        el.child(self.render_permissions_tab(&ui, stamp, cx))
                                    }
                                },
                            }),
                    ),
            )
    }

    fn render_apps_subtab_bar(
        &self,
        ui: &AppsUiState,
        inbox_count: usize,
        door_port: u16,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .id("apps-subtab-bar")
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .justify_between()
            .flex_wrap()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .p(px(2.))
                            .rounded(px(8.))
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .flex_wrap()
                            .children(AppsSubTab::ALL.into_iter().map(|(tab, id, label)| {
                                let active = ui.active_tab == tab && self.active_review.is_none();
                                let icon = match tab {
                                    AppsSubTab::AppsAndRules => LucideIcon::Cable,
                                    AppsSubTab::AgentHome => LucideIcon::Bot,
                                    AppsSubTab::LiveActivity => LucideIcon::Activity,
                                    AppsSubTab::Permissions => LucideIcon::KeyRound,
                                };
                                icon_choice_btn(
                                    id,
                                    icon,
                                    label,
                                    active,
                                    cx.listener(move |this, _, window, cx| {
                                        if this.active_review.is_some() {
                                            this.close_review(window, cx);
                                        }
                                        this.update_apps_ui(cx, |st| {
                                            st.active_tab = tab;
                                            st.clear_notice();
                                        });
                                        match tab {
                                            AppsSubTab::AppsAndRules => {
                                                this.refresh_apps_disk_state(false, cx);
                                            }
                                            AppsSubTab::AgentHome => {
                                                this.trigger_agent_home_refresh(cx);
                                            }
                                            AppsSubTab::Permissions => {
                                                this.trigger_permissions_refresh(cx);
                                            }
                                            AppsSubTab::LiveActivity => {}
                                        }
                                    }),
                                )
                            })),
                    )
                    .child(act_btn(
                        "apps-toggle-inbox-rail",
                        if ui.inbox_rail_collapsed {
                            format!("Show Inbox ({inbox_count})")
                        } else {
                            "Hide Inbox".to_owned()
                        },
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_apps_ui(cx, |st| {
                                st.inbox_rail_collapsed = !st.inbox_rail_collapsed;
                            });
                        }),
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(quiet_value(format!("127.0.0.1:{door_port}"), cx))
                    .when(
                        cfg!(any(debug_assertions, test, feature = "fixture-pilot")),
                        |row| {
                            row.child(break_ui_toolbar(
                                "apps",
                                ui.break_ui_mode,
                                cx.listener(|this, mode: &BreakUiMode, _, cx| {
                                    let next_mode = *mode;
                                    let changed = cx
                                        .try_global::<AppsSphereGlobal>()
                                        .and_then(|g| g.0.windows.get(&this.window_id))
                                        .map_or(next_mode != BreakUiMode::Normal, |st| {
                                            st.break_ui_mode != next_mode
                                        });
                                    if !changed {
                                        return;
                                    }
                                    this.cancel_pending_presence_task(Some(cx));
                                    let clip_now =
                                        probe_lease_clipboard_if_needed(&this.window_id, cx);
                                    let mut clear_clip = false;
                                    this.update_apps_ui(cx, |st| {
                                        clear_clip = st.should_probe_lease_clipboard()
                                            && clip_now.as_deref().is_some_and(|c| {
                                                st.one_time_lease
                                                    .as_ref()
                                                    .is_some_and(|b| b.matches_clipboard(c))
                                            });
                                        st.break_ui_mode = next_mode;
                                        st.wipe_sensitive_state();
                                        st.clear_notice();
                                    });
                                    if clear_clip {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            String::new(),
                                        ));
                                        let _ = this.service.set_owned_clipboard_secret(None);
                                    }
                                    if next_mode == BreakUiMode::Normal {
                                        this.refresh_apps_disk_state(false, cx);
                                    }
                                }),
                                cx,
                            ))
                        },
                    ),
            )
    }

    fn render_apps_inbox_rail(
        &self,
        sess: &crate::state::AppSession,
        items: Vec<wallet_clear_sign_core::InboxProposalRef>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("agent-home-inbox-column")
            .w(px(210.))
            .max_w_full()
            .flex_shrink_0()
            .gap_2()
            .when_some(sess.last_notice.clone(), |el, notice| {
                el.child(
                    div()
                        .id("pilot-notice-banner")
                        .p_2()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .text_xs()
                        .child(notice),
                )
            })
            .when(sess.locked, |el| {
                el.child(
                    card_box("wallet-locked-card", cx)
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .child("Wallet review locked"),
                        )
                        .child(quiet_value(
                            sess.lock_reason.clone().unwrap_or_else(|| {
                                "Locked. Re-authenticate to inspect details.".into()
                            }),
                            cx,
                        ))
                        .child(
                            Button::new("wallet-unlock-btn")
                                .small()
                                .primary()
                                .disabled(sess.os_auth_in_progress)
                                .label(if sess.os_auth_in_progress {
                                    "Authenticating…"
                                } else {
                                    "Re-authenticate (Fresh Snapshot)"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_verified_unlock(cx);
                                })),
                        ),
                )
            })
            .child(
                card_box("agent-home-inbox-card", cx)
                    .child(div().text_sm().font_semibold().child("Agent Home Inbox"))
                    .child(quiet_value(
                        "Redacted references only; detail loads on open.",
                        cx,
                    ))
                    .children(items.into_iter().map(|item| {
                        let pid = item.proposal_id.clone();
                        v_flex()
                            .id(format!("inbox-item-{}", item.proposal_id))
                            .p_2()
                            .gap_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_medium().child(format!(
                                "{} · {}",
                                item.proposal_id,
                                end_truncate(&item.summary_label, 34)
                            )))
                            .child(quiet_value(
                                format!(
                                    "rev {} · {} · {}",
                                    item.revision, item.state, item.environment_badge
                                ),
                                cx,
                            ))
                            .child(btn(
                                format!("inbox-row-{}", item.proposal_id),
                                "Open review",
                                Btn::Ghost,
                                sess.locked || sess.os_auth_in_progress,
                                cx.listener(move |this, _, window, cx| {
                                    this.open_proposal_review(&pid, window, cx);
                                }),
                            ))
                    })),
            )
    }

    fn render_wallet_review(
        &self,
        review: &ReviewSession,
        locale: DisplayLocale,
        os_auth_in_progress: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let proj = &review.projection;
        let plan = &proj.plan;
        let confirm_enabled =
            proj.can_execute && review.all_required_acks_checked() && !os_auth_in_progress;
        let primary_qty = plan
            .formatted_primary_amount(locale)
            .unwrap_or_else(|| "See ordered effects below".into());
        let fee_line = plan
            .max_fees
            .iter()
            .filter_map(|f| f.format_with_unit(locale).ok())
            .collect::<Vec<_>>()
            .join(", ");
        let amount_parse_status = match &review.amount_check_result {
            Ok(val) => {
                let dec = match &plan.semantics {
                    ReviewSemantics::EvmTransfer { amount, .. } => amount.decimals,
                    _ => 6,
                };
                format!(
                    "Exact U256 valid: {} (atomic {})",
                    format_exact_decimal(*val, dec, true),
                    val.to_dec_string()
                )
            }
            Err(err) => format!("Input check: {err}"),
        };

        v_flex()
            .id("wallet-review-surface")
            .size_full()
            .min_w_0()
            .p_3()
            .gap_2()
            .rounded(px(10.))
            .border_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .id("wallet-review-heading")
                    .track_focus(&self.review_heading_focus)
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_semibold().child(plan.headline.clone()))
                            .child(quiet_value(
                                format!(
                                    "{} · rev {} · {} · {}",
                                    plan.proposal_id,
                                    plan.revision,
                                    plan.chain_context.chain_name,
                                    plan.chain_context.network_class.persistent_badge()
                                ),
                                cx,
                            )),
                    )
                    .child(act_btn(
                        "wallet-review-close",
                        "Close",
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| this.close_review(window, cx)),
                    )),
            )
            .child(
                v_flex()
                    .id("wallet-review-details-scroll")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap_2()
                    .overflow_y_scroll()
                    .when(!proj.diff_from_previous.is_empty() || review.stale_banner.is_some(), |el| {
                        el.child(
                            v_flex()
                                .id("wallet-review-diff-banner")
                                .p_2()
                                .gap_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(cx.theme().warning)
                                .child(div().text_xs().font_semibold().child(
                                    "Request changed — review updated fields carefully",
                                ))
                                .when_some(review.stale_banner.clone(), |el, msg| {
                                    el.child(div().text_xs().child(msg))
                                })
                                .children(proj.diff_from_previous.iter().map(|d| {
                                    div()
                                        .text_xs()
                                        .child(format!("{}: {} -> {}", d.field, d.before, d.after))
                                })),
                        )
                    })
                    .child(
                        review_card("1. Request Identity", cx)
                            .child(div().text_xs().child(format!(
                                "Authenticated caller: {} ({})",
                                plan.caller.authenticated_label, plan.caller.authenticated_id
                            )))
                            .child(div().text_xs().child(format!(
                                "Account & signer: {} · {}",
                                plan.account_role, plan.signer_route.signer_label
                            )))
                            .child(quiet_value(
                                format!(
                                    "Chain: {} · Instance: {}",
                                    plan.chain_context.caip2, plan.chain_context.instance_generation
                                ),
                                cx,
                            ))
                            .when_some(plan.caller.caller_note.as_ref(), |el, note| {
                                el.child(quiet_value(
                                    format!("Untrusted caller text: {}", note.sanitized_display()),
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        review_card("2. Effects & Exact Amounts", cx)
                            .child(div().text_xs().font_medium().child(format!("Amount: {primary_qty}")))
                            .child(div().text_xs().child(format!("Maximum fee (separate asset): {fee_line}")))
                            .children(plan.effects.iter().map(|eff| {
                                v_flex()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(div().text_xs().font_medium().child(format!(
                                        "#{}: {} — {}",
                                        eff.index + 1,
                                        eff.action,
                                        eff.counterparty_label
                                    )))
                                    .child(div().text_xs().child(format!(
                                        "Full address: {}",
                                        eff.counterparty_address
                                    )))
                            }))
                            .when_some(
                                match &plan.semantics {
                                    ReviewSemantics::SafeBatchV141(s) => Some(s.clone()),
                                    _ => None,
                                },
                                |el, safe| {
                                    el.child(div().text_xs().child(format!(
                                        "Safe v1.4.1 {} · threshold {}/{} · nonce {} · executor {} · fee payer {}",
                                        middle_truncate(&safe.safe_address, 26),
                                        safe.threshold,
                                        safe.owner_count,
                                        safe.nonce,
                                        middle_truncate(&safe.executor_account, 22),
                                        middle_truncate(&safe.fee_payer_account, 22),
                                    )))
                                },
                            )
                            .child(
                                h_flex()
                                    .pt_1()
                                    .gap_2()
                                    .items_center()
                                    .flex_wrap()
                                    .child(Input::new(&self.amount_input).id("wallet-amount-input").flex_1())
                                    .child(
                                        div()
                                            .id("wallet-amount-parse-status")
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(amount_parse_status),
                                    ),
                            ),
                    )
                    .child(
                        review_card("3. Certainty", cx)
                            .child(div().text_xs().child(format!(
                                "Decode: {} · Simulation: {}",
                                plan.descriptor_provenance.source, plan.simulation.label
                            )))
                            .children(plan.risks.iter().map(|r| {
                                let sev = match r.severity {
                                    RiskSeverity::Critical => "Critical",
                                    RiskSeverity::High => "High",
                                    RiskSeverity::Warning => "Notice",
                                    RiskSeverity::Info => "Info",
                                };
                                div().text_xs().child(format!("[{sev}] {}: {}", r.title, r.detail))
                            })),
                    )
                    .child(
                        review_card("4. Who Can See This?", cx)
                            .child(div().text_xs().child(format!("Caller receives: {}", plan.disclosure.caller_receives)))
                            .child(div().text_xs().child(format!("Network services see: {}", plan.disclosure.network_services_see)))
                            .child(div().text_xs().child(format!("Public ledger: {}", plan.disclosure.becomes_public))),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(act_btn(
                                "wallet-toggle-details",
                                if review.show_technical_details {
                                    "Hide technical details"
                                } else {
                                    "Show technical details"
                                },
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(r) = this.active_review.as_mut() {
                                        r.show_technical_details = !r.show_technical_details;
                                        cx.notify();
                                    }
                                }),
                            ))
                            .when(review.show_technical_details, |el| {
                                el.child(quiet_value(
                                    format!(
                                        "Plan JCS SHA-256: {} · Challenge: {}",
                                        proj.plan_digest_sha256, proj.challenge_nonce
                                    ),
                                    cx,
                                ))
                            }),
                    ),
            )
            .child(
                v_flex()
                    .p_2()
                    .gap_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_xs().font_semibold().child("5. Deliberate Choice"))
                    .children(plan.required_acknowledgments.iter().map(|ack| {
                        let ack_id = ack.ack_id.clone();
                        Checkbox::new(format!("wallet-ack-{}", ack.ack_id))
                            .label(ack.label.clone())
                            .checked(review.checked_acks.contains(&ack_id))
                            .disabled(os_auth_in_progress)
                            .on_change(cx.listener(move |this, is_checked, _, cx| {
                                if let Some(r) = this.active_review.as_mut() {
                                    if *is_checked {
                                        r.checked_acks.insert(ack_id.clone());
                                    } else {
                                        r.checked_acks.remove(&ack_id);
                                    }
                                    cx.notify();
                                }
                            }))
                    }))
                    .when_some(proj.blocked_reason.clone(), |el, reason| {
                        el.child(
                            v_flex()
                                .gap_0p5()
                                .child(div().text_xs().font_medium().child(reason))
                                .when_some(proj.blocked_remedy.clone(), |el, rem| {
                                    el.child(quiet_value(rem, cx))
                                }),
                        )
                    })
                    .child({
                        let action_row = h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("wallet-review-decline")
                                    .small()
                                    .danger()
                                    .label("Decline")
                                    .disabled(
                                        os_auth_in_progress
                                            || proj.review_state != "awaiting_review",
                                    )
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.decline_active_review(cx)
                                        }),
                                    ),
                            )
                            .when(proj.can_execute, |el| {
                                let confirm_label = if self.service.is_fixture_mode() {
                                    "Confirm test transfer"
                                } else {
                                    "Confirm transfer"
                                };
                                el.child(
                                    Button::new("wallet-review-confirm")
                                        .small()
                                        .primary()
                                        .label(confirm_label)
                                        .disabled(!confirm_enabled)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_active_review(cx)
                                        })),
                                )
                            });
                        #[cfg(any(test, feature = "fixture-pilot"))]
                        let action_row = action_row.when(
                            self.service.is_fixture_mode() && plan.proposal_id == "p1",
                            |el| {
                                el.child(act_btn(
                                    "wallet-mutate-p1-amount",
                                    "Simulate Rev 8 (+1 atomic unit)",
                                    Btn::Ghost,
                                    cx.listener(|this, _, _, cx| {
                                        this.trigger_p1_mutation_amount(cx)
                                    }),
                                ))
                                .child(act_btn(
                                    "wallet-mutate-p1-recipient",
                                    "Simulate Rev 8 (Recipient)",
                                    Btn::Ghost,
                                    cx.listener(|this, _, _, cx| {
                                        this.trigger_p1_mutation_recipient(cx)
                                    }),
                                ))
                                .child(act_btn(
                                    "wallet-stale-rev7-callback",
                                    "Simulate Late Rev 7 Callback",
                                    Btn::Ghost,
                                    cx.listener(|this, _, _, cx| {
                                        this.trigger_stale_rev7_callback(cx)
                                    }),
                                ))
                            },
                        );
                        action_row
                    }),
            )
            .when_some(proj.operation.clone(), |el, op| {
                el.child(
                    v_flex()
                        .id("wallet-operation-result")
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(div().text_xs().font_semibold().child("6. Operation Result & Recovery"))
                        .child(div().text_xs().font_medium().child(op.status_summary.clone()))
                        .children(op.transactions.iter().map(|t| {
                            let tag = match t.status {
                                TxStatus::Confirmed => "Confirmed",
                                TxStatus::Submitted => "Submitted",
                                TxStatus::AwaitingConfirmation => "Awaiting confirmation",
                                TxStatus::RevertedWithFees => "Reverted (fees charged)",
                                TxStatus::ReorgedMissing => "Receipt disappeared (reorg)",
                                TxStatus::OutcomeUnknown => "Status unknown",
                                TxStatus::PreparedNotSent => "Prepared (not sent)",
                            };
                            div()
                                .text_xs()
                                .child(format!("{} [{}]: {}", t.tx_ref, tag, t.status_message))
                        }))
                        .when(op.has_uncertain_or_in_flight_tx(), |el| {
                            el.child(act_btn(
                                "wallet-check-status",
                                "Check status",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.check_active_attempt_status(cx)),
                            ))
                        }),
                )
            })
    }
}
