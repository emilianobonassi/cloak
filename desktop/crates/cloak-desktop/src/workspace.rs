//! Main GPUI Kit 1.0 workspace shell, Cloak sphere navigation, concurrent streaming chat,
//! and dedicated `WalletReviewView` (no `Dialog` Enter-to-confirm, no `NumberInput` f64).

use crate::state::{
    AppSession, ChatStore, CloakSphere, FundsStore, HostReadOnlyStore, InboxStore,
    LOCAL_WORK_INTEGRATIONS, PreferencesStore, ReviewSession, cloud_tabs_for_profile,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{
    DesktopService, DispatchFaultInjector, EventSubscriber, LifecycleEvent, PresenceEvidence,
    ServiceEventKind, SingleInstanceLock,
};
use cloak_preferences::{PreferenceStatus, ResolveRequest};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wallet_clear_sign_core::{
    DecisionRequest, DisplayLocale, OwnerChoice, ReviewSemantics, RiskSeverity, TxStatus, fixtures,
    format_exact_decimal,
};

pub struct WorkspaceWindow {
    pub(crate) service: DesktopService,
    window_id: String,
    window_focus: FocusHandle,
    review_heading_focus: FocusHandle,
    active_sphere: CloakSphere,
    pub(crate) session: Entity<AppSession>,
    inbox: Entity<InboxStore>,
    funds: Entity<FundsStore>,
    chat: Entity<ChatStore>,
    pub(crate) prefs: Entity<PreferencesStore>,
    pub(crate) host_readonly: Entity<HostReadOnlyStore>,
    active_review: Option<ReviewSession>,
    chat_input: Entity<InputState>,
    amount_input: Entity<InputState>,
    pub(crate) candidate_input: Entity<InputState>,
    pub(crate) active_candidate_id: Option<uuid::Uuid>,
    pub(crate) instance_lock: Option<Arc<SingleInstanceLock>>,
    subscriber: Arc<Mutex<EventSubscriber>>,
    first_frame_probe: Option<(Instant, Arc<Mutex<Option<f64>>>)>,
    frame_count: u64,
    _subscriptions: Vec<Subscription>,
    _stream_task: Option<Task<()>>,
}

impl WorkspaceWindow {
    pub fn new(
        service: DesktopService,
        window_id: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_first_frame_probe(service, window_id, None, None, window, cx)
    }

    pub fn new_with_first_frame_probe(
        service: DesktopService,
        window_id: impl Into<String>,
        first_frame_probe: Option<(Instant, Arc<Mutex<Option<f64>>>)>,
        instance_lock: Option<Arc<SingleInstanceLock>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = service.snapshot().expect("initial service snapshot");
        let subscriber = service.subscribe(64);
        let session = cx.new(|_| AppSession::from_snapshot(&snap));
        let inbox = cx.new(|_| {
            let mut s = InboxStore::default();
            s.apply_snapshot(&snap);
            s
        });
        let funds = cx.new(|_| FundsStore::from_snapshot(&snap));
        let chat = cx.new(|_| ChatStore::new(service.chat_state()));
        let pref_doc = service.preferences_snapshot();
        let pref_req = ResolveRequest::for_local_agent(pref_doc.active_agent_guide_id.clone());
        let pref_preview = service.preview_preferences_for(&pref_req).ok();
        let initial_candidate = pref_doc
            .items
            .iter()
            .find(|i| i.status == PreferenceStatus::Pending)
            .map(|i| (i.id, i.text.clone()));
        let active_candidate_id = initial_candidate.as_ref().map(|(id, _)| *id);
        let initial_candidate_text = initial_candidate.map(|(_, t)| t).unwrap_or_default();
        let prefs = cx.new(|_| PreferencesStore::new(pref_doc, pref_preview));
        let host_snap = service.readonly_host_snapshot();
        let tray_snap = service
            .tray_status_projection()
            .expect("initial tray projection");
        let host_readonly = cx.new(|_| HostReadOnlyStore::new(host_snap, tray_snap));

        let chat_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Draft a local chat message..."));
        let amount_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Verify exact decimal (e.g. 25.000001)")
        });
        let candidate_input = cx.new(|cx| {
            let mut st =
                InputState::new(window, cx).placeholder("Edit preference text before saving...");
            if !initial_candidate_text.is_empty() {
                st.set_value(initial_candidate_text, window, cx);
            }
            st
        });

        let amount_sub = cx.subscribe_in(
            &amount_input,
            window,
            |this, state, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let raw = state.read(cx).value().to_string();
                    if let Some(review) = this.active_review.as_mut() {
                        let decimals = match &review.projection.plan.semantics {
                            ReviewSemantics::EvmTransfer { amount, .. } => amount.decimals,
                            _ => 6,
                        };
                        review.update_checked_amount_input(&raw, decimals);
                    }
                    cx.notify();
                }
            },
        );

        let my_win_handle = window.window_handle();
        let my_win_id = my_win_handle.window_id();
        let weak_close = cx.weak_entity();
        let close_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id == my_win_id {
                let weak = weak_close.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, _| {
                        this._stream_task = None;
                    });
                });
            }
        });

        // Owned foreground ticker draining bounded service events, streaming chat replay,
        // and consuming any single-instance activation handoff signals on the live window.
        let stream_task = cx.spawn(async move |weak_self, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_going = cx.update_window(my_win_handle, |_, window, cx| {
                    weak_self.update(cx, |this, cx| {
                        this.poll_service_and_chat(cx);
                        let _ = this.poll_activation_signal(window, cx);
                    })
                });
                if !matches!(keep_going, Ok(Ok(()))) {
                    break;
                }
            }
        });

        let window_focus = cx.focus_handle();
        let review_heading_focus = cx.focus_handle();

        Self {
            service,
            window_id: window_id.into(),
            window_focus,
            review_heading_focus,
            active_sphere: CloakSphere::Apps,
            session,
            inbox,
            funds,
            chat,
            prefs,
            host_readonly,
            active_review: None,
            chat_input,
            amount_input,
            candidate_input,
            active_candidate_id,
            instance_lock,
            subscriber,
            first_frame_probe,
            frame_count: 0,
            _subscriptions: vec![amount_sub, close_sub],
            _stream_task: Some(stream_task),
        }
    }

    pub fn inbox_count(&self, cx: &App) -> usize {
        self.inbox.read(cx).items.len()
    }

    pub fn chat_chunks(&self, cx: &App) -> u64 {
        self.chat.read(cx).replay.total_chunks_emitted
    }

    pub fn active_sphere(&self) -> CloakSphere {
        self.active_sphere
    }

    pub fn active_review(&self) -> Option<&ReviewSession> {
        self.active_review.as_ref()
    }

    pub fn session_state(&self, cx: &App) -> AppSession {
        self.session.read(cx).clone()
    }

    pub fn inbox_items(&self, cx: &App) -> Vec<wallet_clear_sign_core::InboxProposalRef> {
        self.inbox.read(cx).items.clone()
    }

    pub fn chat_input_value(&self, cx: &App) -> String {
        self.chat_input.read(cx).value().to_string()
    }

    pub fn amount_input_entity(&self) -> Entity<InputState> {
        self.amount_input.clone()
    }

    pub fn set_amount_text_and_validate(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.amount_input.update(cx, |inp, cx| {
            inp.set_value(text.to_owned(), window, cx);
        });
        if let Some(review) = self.active_review.as_mut() {
            let decimals = match &review.projection.plan.semantics {
                ReviewSemantics::EvmTransfer { amount, .. } => amount.decimals,
                _ => 6,
            };
            review.update_checked_amount_input(text, decimals);
        }
        cx.notify();
    }

    pub fn chat_input_entity(&self) -> Entity<InputState> {
        self.chat_input.clone()
    }

    pub fn poll_service_and_chat(&mut self, cx: &mut Context<Self>) {
        let updated_chat = self.service.tick_chat_stream();
        self.chat.update(cx, |store, cx| {
            store.replay = updated_chat;
            cx.notify();
        });
        let svc = self.service.clone();
        let events = {
            if let Ok(mut sub) = self.subscriber.lock() {
                sub.drain(|| svc.snapshot().expect("resync snapshot"))
            } else {
                Vec::new()
            }
        };
        if !events.is_empty() {
            for ev in events {
                self.apply_service_event(ev, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn refresh_all_stores(&mut self, cx: &mut Context<Self>) {
        if let Ok(snap) = self.service.snapshot() {
            self.session.update(cx, |s, cx| {
                s.apply_snapshot(&snap);
                cx.notify();
            });
            self.inbox.update(cx, |i, cx| {
                i.apply_snapshot(&snap);
                cx.notify();
            });
            self.funds.update(cx, |f, cx| {
                f.apply_snapshot(&snap);
                cx.notify();
            });
        }
        self.refresh_host_readonly_store(cx);
    }

    fn apply_service_event(
        &mut self,
        event: cloak_desktop_service::ServiceEvent,
        cx: &mut Context<Self>,
    ) {
        let live_gen = event.service_generation;
        match event.kind {
            ServiceEventKind::SnapshotResync { snapshot } => {
                self.session.update(cx, |s, cx| {
                    s.apply_snapshot(&snapshot);
                    cx.notify();
                });
                self.inbox.update(cx, |i, cx| {
                    i.apply_snapshot(&snapshot);
                    cx.notify();
                });
                self.funds.update(cx, |f, cx| {
                    f.apply_snapshot(&snapshot);
                    cx.notify();
                });
                if snapshot.locked {
                    self.active_review = None;
                }
            }
            ServiceEventKind::InboxUpdated { .. } => {
                self.refresh_all_stores(cx);
            }
            ServiceEventKind::ProposalMutated {
                proposal_id,
                new_revision,
                announcement,
            } => {
                self.refresh_all_stores(cx);
                self.session.update(cx, |s, cx| {
                    s.last_announcement = announcement;
                    cx.notify();
                });
                if let Some(review) = self.active_review.as_mut()
                    && review.proposal_id == proposal_id
                    && let Ok(proj) = self.service.open_owner_review(&proposal_id)
                {
                    review.replace_on_update(
                        proj,
                        live_gen,
                        Some(format!(
                            "Proposal changed to rev {new_revision}. Prior review is invalid and acknowledgments were cleared."
                        )),
                    );
                }
            }
            ServiceEventKind::OperationUpdated {
                proposal_id,
                announcement,
                ..
            } => {
                self.refresh_all_stores(cx);
                self.session.update(cx, |s, cx| {
                    s.last_announcement = announcement;
                    cx.notify();
                });
                if let Some(review) = self.active_review.as_mut()
                    && review.proposal_id == proposal_id
                    && let Ok(proj) = self.service.open_owner_review(&proposal_id)
                {
                    review.replace_on_update(proj, live_gen, None);
                }
            }
            ServiceEventKind::LifecycleChanged {
                locked,
                reason,
                os_auth_in_progress,
            } => {
                self.refresh_all_stores(cx);
                if locked {
                    self.active_review = None;
                }
                self.session.update(cx, |s, cx| {
                    s.locked = locked;
                    s.lock_reason = reason;
                    s.os_auth_in_progress = os_auth_in_progress;
                    cx.notify();
                });
            }
            ServiceEventKind::ProgressCoalesced { .. } => {}
        }
    }

    pub fn select_sphere(
        &mut self,
        target: CloakSphere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_sphere == CloakSphere::PrivateFunds
            && target != CloakSphere::PrivateFunds
            && let Ok(ack) = self
                .service
                .handle_lifecycle_event(LifecycleEvent::LeavePrivateFunds)
        {
            self.funds.update(cx, |f, cx| {
                f.deactivated_message = Some(ack.message);
                cx.notify();
            });
            self.active_review = None;
            self.refresh_all_stores(cx);
        }
        self.active_sphere = target;
        if target == CloakSphere::Local {
            self.refresh_preferences_store(cx);
            self.sync_candidate_input(window, cx);
        }
        window.focus(&self.window_focus, cx);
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
                let default_qty = match &proj.plan.semantics {
                    ReviewSemantics::EvmTransfer { amount, .. } => {
                        amount.format_exact().unwrap_or_default()
                    }
                    _ => String::new(),
                };
                self.amount_input.update(cx, |inp, cx| {
                    inp.set_value(default_qty, window, cx);
                });
                self.active_review = Some(ReviewSession::new(proj, live_gen));
                self.active_sphere = CloakSphere::Apps;
                // Safe initial focus: heading/summary container, NEVER the confirm action!
                window.focus(&self.review_heading_focus, cx);
                cx.notify();
            }
            Err(err) => {
                self.session.update(cx, |s, cx| {
                    s.last_notice = Some(err.to_string());
                    cx.notify();
                });
                cx.notify();
            }
        }
    }

    pub fn close_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing a review NEVER implies approval or cancels a still-pending request.
        self.active_review = None;
        window.focus(&self.window_focus, cx);
        cx.notify();
    }

    pub fn decline_active_review(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.active_review.as_ref() else {
            return;
        };
        let req = DecisionRequest {
            proposal_id: review.proposal_id.clone(),
            expected_revision: review.revision,
            expected_generation: review.service_generation,
            plan_digest_sha256: review.projection.plan_digest_sha256.clone(),
            challenge_nonce: review.projection.challenge_nonce.clone(),
            choice: OwnerChoice::Decline,
            acknowledged_risk_ids: review.checked_acks.clone(),
        };
        let pres = PresenceEvidence::simulated_verified(review.service_generation);
        match self.service.submit_owner_decision(
            &req,
            &self.window_id,
            &pres,
            &DispatchFaultInjector::default(),
        ) {
            Ok(proj) => {
                let live_gen = self.session.read(cx).service_generation;
                if let Some(r) = self.active_review.as_mut() {
                    r.replace_on_update(proj, live_gen, None);
                }
                self.session.update(cx, |s, cx| {
                    s.last_notice = Some("Request declined safely with zero effect.".into());
                    cx.notify();
                });
                self.refresh_all_stores(cx);
            }
            Err(err) => {
                self.session.update(cx, |s, cx| {
                    s.last_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn confirm_active_review(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.active_review.as_ref() else {
            return;
        };
        if !review.projection.can_execute || !review.all_required_acks_checked() {
            return;
        }
        let req = DecisionRequest {
            proposal_id: review.proposal_id.clone(),
            expected_revision: review.revision,
            expected_generation: review.service_generation,
            plan_digest_sha256: review.projection.plan_digest_sha256.clone(),
            challenge_nonce: review.projection.challenge_nonce.clone(),
            choice: OwnerChoice::Confirm,
            acknowledged_risk_ids: review.checked_acks.clone(),
        };
        let pres = PresenceEvidence::simulated_verified(review.service_generation);
        match self.service.submit_owner_decision(
            &req,
            &self.window_id,
            &pres,
            &DispatchFaultInjector::default(),
        ) {
            Ok(proj) => {
                let live_gen = self.session.read(cx).service_generation;
                if let Some(r) = self.active_review.as_mut() {
                    r.replace_on_update(proj, live_gen, None);
                }
                self.session.update(cx, |s, cx| {
                    s.last_notice = Some(
                        "Simulated test transfer confirmed and recorded in local SQLite ledger."
                            .into(),
                    );
                    cx.notify();
                });
                self.refresh_all_stores(cx);
            }
            Err(err) => {
                self.session.update(cx, |s, cx| {
                    s.last_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn trigger_p1_mutation_amount(&mut self, cx: &mut Context<Self>) {
        if let Ok(proj) = self
            .service
            .mutate_proposal("p1", fixtures::fixture_p1_rev8_amount())
        {
            let live_gen = self.session.read(cx).service_generation;
            if let Some(r) = self.active_review.as_mut()
                && r.proposal_id == "p1"
            {
                r.replace_on_update(
                    proj,
                    live_gen,
                    Some("Amount changed to 25.000001 Demo USD (+1 atomic unit). Revision 7 is invalid.".into()),
                );
            }
            self.refresh_all_stores(cx);
            cx.notify();
        }
    }

    pub fn trigger_p1_mutation_recipient(&mut self, cx: &mut Context<Self>) {
        if let Ok(proj) = self
            .service
            .mutate_proposal("p1", fixtures::fixture_p1_rev8_recipient())
        {
            let live_gen = self.session.read(cx).service_generation;
            if let Some(r) = self.active_review.as_mut()
                && r.proposal_id == "p1"
            {
                r.replace_on_update(
                    proj,
                    live_gen,
                    Some("Recipient changed to Test account C. Revision 7 is invalid.".into()),
                );
            }
            self.refresh_all_stores(cx);
            cx.notify();
        }
    }

    pub fn trigger_stale_rev7_callback(&mut self, cx: &mut Context<Self>) {
        let stale = fixtures::fixture_p1_rev7();
        let stale_digest = stale.canonical_digest_sha256().unwrap_or_default();
        let req = DecisionRequest {
            proposal_id: "p1".into(),
            expected_revision: 7,
            expected_generation: 3,
            plan_digest_sha256: stale_digest,
            challenge_nonce: "chal-p1-r7".into(),
            choice: OwnerChoice::Decline,
            acknowledged_risk_ids: Default::default(),
        };
        let pres = PresenceEvidence::simulated_verified(3);
        let res = self.service.submit_owner_decision(
            &req,
            "stale-callback",
            &pres,
            &DispatchFaultInjector::default(),
        );
        self.session.update(cx, |s, cx| {
            s.last_notice = Some(match res {
                Err(err) => format!("Late rev-7 callback ignored safely: {err}"),
                Ok(_) => "Unexpected acceptance".into(),
            });
            cx.notify();
        });
        self.refresh_all_stores(cx);
        cx.notify();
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

    fn send_chat_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.chat_input.read(cx).value().to_string();
        if draft.trim().is_empty() {
            return;
        }
        let updated = self.service.append_chat_user_message(&draft);
        self.chat.update(cx, |store, cx| {
            store.replay = updated;
            cx.notify();
        });
        self.chat_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.inbox.read(cx).pending_count();
        let sess = self.session.read(cx).clone();
        let profile_label = if sess.offline_session_enforced {
            "Offline"
        } else {
            match sess.security_profile {
                SecurityProfile::LocalOnly => "Local",
                SecurityProfile::AnonCloud => "Anon",
                SecurityProfile::PrivateCloud => "All",
            }
        };

        v_flex()
            .id("cloak-sphere-rail")
            .w(px(196.))
            .h_full()
            .p_3()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(
                v_flex()
                    .pb_2()
                    .mb_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().text_sm().font_semibold().child("Regents Cloak"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Offline Fixture · {profile_label}")),
                    ),
            )
            .children(CloakSphere::ALL.iter().copied().map(|sphere| {
                let selected = self.active_sphere == sphere;
                let label = if sphere == CloakSphere::Apps && pending > 0 {
                    format!("{} ({pending})", sphere.rail_label())
                } else {
                    sphere.rail_label().to_owned()
                };
                let mut btn = Button::new(sphere.id())
                    .small()
                    .w_full()
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_sphere(sphere, window, cx);
                    }));
                btn = if selected { btn.primary() } else { btn.ghost() };
                btn
            }))
            .child(
                div()
                    .mt_auto()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Epoch {} · Gen {} · Rev {}",
                        sess.policy_epoch, sess.service_generation, sess.accounting_revision
                    )),
            )
    }

    fn render_top_status_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let chat_chunks = self.chat.read(cx).replay.total_chunks_emitted;
        h_flex()
            .id("cloak-top-status-bar")
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .child(self.active_sphere.full_title()),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Offline Fixture — No Live Keys or Network"),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Chat stream chunks: {chat_chunks}")),
                    )
                    .when(sess.locked, |el| {
                        el.child(
                            Button::new("topbar-unlock")
                                .xsmall()
                                .primary()
                                .label("Unlock")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.service.handle_lifecycle_event(
                                        LifecycleEvent::UnlockWithFreshPresence,
                                    );
                                    this.refresh_all_stores(cx);
                                    cx.notify();
                                })),
                        )
                    }),
            )
    }

    fn render_apps_and_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let items = self.inbox.read(cx).items.clone();
        h_flex()
            .id("apps-agent-home-surface")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                v_flex()
                    .id("agent-home-inbox-column")
                    .w(px(270.))
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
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
                            v_flex()
                                .id("wallet-locked-card")
                                .p_3()
                                .gap_2()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(div().text_sm().font_semibold().child("Wallet review locked"))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(
                                            sess.lock_reason.clone().unwrap_or_else(|| {
                                                "Locked. Re-authenticate to inspect details.".into()
                                            }),
                                        ),
                                )
                                .child(
                                    Button::new("wallet-unlock-btn")
                                        .small()
                                        .primary()
                                        .label("Re-authenticate (Fresh Snapshot)")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = this.service.handle_lifecycle_event(
                                                LifecycleEvent::UnlockWithFreshPresence,
                                            );
                                            this.refresh_all_stores(cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(
                        v_flex()
                            .id("agent-home-inbox-card")
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child("Agent Home Inbox"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Redacted references only; detail loads on open."),
                            )
                            .children(items.into_iter().map(|item| {
                                let pid = item.proposal_id.clone();
                                let pid_btn = format!("inbox-row-{}", item.proposal_id);
                                v_flex()
                                    .id(format!("inbox-item-{}", item.proposal_id))
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .child(format!(
                                                "{} · {}",
                                                item.proposal_id, item.summary_label
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "rev {} · {} · {}",
                                                item.revision, item.state, item.environment_badge
                                            )),
                                    )
                                    .child(
                                        Button::new(pid_btn)
                                            .xsmall()
                                            .label("Open review")
                                            .disabled(sess.locked)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_proposal_review(&pid, window, cx);
                                            })),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .map(|el| match self.active_review.clone() {
                        Some(review) => el.child(self.render_wallet_review(
                            &review,
                            sess.display_locale,
                            sess.os_auth_in_progress,
                            cx,
                        )),
                        None => el.child(
                            v_flex()
                                .id("apps-idle-right-pane")
                                .size_full()
                                .gap_3()
                                .overflow_y_scroll()
                                .child(
                                    v_flex()
                                        .p_4()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .child("Select a proposal from Agent Home"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("No sensitive financial details are mounted until you open an authorized review."),
                                        ),
                                )
                                .child(self.render_connected_apps_share_card(cx)),
                        ),
                    }),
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
        let all_acks = review.all_required_acks_checked();
        let confirm_enabled = proj.can_execute && all_acks && !os_auth_in_progress;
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
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            // 1. Safe initial focus heading (Enter here NEVER approves!)
            .child(
                h_flex()
                    .id("wallet-review-heading")
                    .track_focus(&self.review_heading_focus)
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_semibold().child(plan.headline.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · rev {} · {} · {}",
                                        plan.proposal_id,
                                        plan.revision,
                                        plan.chain_context.chain_name,
                                        plan.chain_context.network_class.persistent_badge()
                                    )),
                            ),
                    )
                    .child(
                        Button::new("wallet-review-close")
                            .xsmall()
                            .ghost()
                            .label("Close")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_review(window, cx);
                            })),
                    ),
            )
            // Scrollable detail sections (1–4 + collapsible diagnostics)
            .child(
                v_flex()
                    .id("wallet-review-details-scroll")
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .overflow_y_scroll()
                    // Mutation diff banner when proposal changed while open
                    .when(
                        !proj.diff_from_previous.is_empty() || review.stale_banner.is_some(),
                        |el| {
                            el.child(
                                v_flex()
                                    .id("wallet-review-diff-banner")
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(cx.theme().warning)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .child("Request changed — review updated fields carefully"),
                                    )
                                    .when_some(review.stale_banner.clone(), |el, msg| {
                                        el.child(div().text_xs().child(msg))
                                    })
                                    .children(proj.diff_from_previous.iter().map(|d| {
                                        div().text_xs().child(format!(
                                            "{}: {} -> {}",
                                            d.field, d.before, d.after
                                        ))
                                    })),
                            )
                        },
                    )
                    // Section 1: Request Identity (authenticated caller separated from untrusted note)
                    .child(
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .child(div().text_xs().font_semibold().child("1. Request Identity"))
                            .child(div().text_xs().child(format!(
                                "Authenticated caller: {} ({})",
                                plan.caller.authenticated_label, plan.caller.authenticated_id
                            )))
                            .child(div().text_xs().child(format!(
                                "Account & signer: {} · {}",
                                plan.account_role, plan.signer_route.signer_label
                            )))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                                format!(
                                    "Chain: {} · Instance: {}",
                                    plan.chain_context.caip2, plan.chain_context.instance_generation
                                ),
                            ))
                            .when_some(plan.caller.caller_note.as_ref(), |el, note| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "Untrusted caller text: {}",
                                            note.sanitized_display()
                                        )),
                                )
                            }),
                    )
                    // Section 2: Effects & Exact Amount + Checked Decimal Text Input (NO NumberInput!)
                    .child(
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .child(div().text_xs().font_semibold().child("2. Effects & Exact Amounts"))
                            .child(div().text_xs().font_medium().child(format!("Amount: {primary_qty}")))
                            .child(div().text_xs().child(format!("Maximum fee (separate asset): {fee_line}")))
                            .children(plan.effects.iter().map(|eff| {
                                v_flex()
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
                                        safe.safe_address,
                                        safe.threshold,
                                        safe.owner_count,
                                        safe.nonce,
                                        safe.executor_account,
                                        safe.fee_payer_account
                                    )))
                                },
                            )
                            .child(
                                h_flex()
                                    .pt_1()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Input::new(&self.amount_input)
                                            .id("wallet-amount-input")
                                            .flex_1(),
                                    )
                                    .child(
                                        div()
                                            .id("wallet-amount-parse-status")
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(amount_parse_status),
                                    ),
                            ),
                    )
                    // Section 3: Certainty & Simulation
                    .child(
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .child(div().text_xs().font_semibold().child("3. Certainty"))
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
                                div()
                                    .text_xs()
                                    .child(format!("[{sev}] {}: {}", r.title, r.detail))
                            })),
                    )
                    // Section 4: Disclosure ("Who can see this?")
                    .child(
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .child(div().text_xs().font_semibold().child("4. Who Can See This?"))
                            .child(div().text_xs().child(format!("Caller receives: {}", plan.disclosure.caller_receives)))
                            .child(div().text_xs().child(format!("Network services see: {}", plan.disclosure.network_services_see)))
                            .child(div().text_xs().child(format!("Public ledger: {}", plan.disclosure.becomes_public))),
                    )
                    // Collapsible technical diagnostics (digests kept out of headline, never hiding warnings)
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                Button::new("wallet-toggle-details")
                                    .xsmall()
                                    .ghost()
                                    .label(if review.show_technical_details {
                                        "Hide technical details"
                                    } else {
                                        "Show technical details"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(r) = this.active_review.as_mut() {
                                            r.show_technical_details = !r.show_technical_details;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .when(review.show_technical_details, |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "Plan JCS SHA-256: {} · Challenge: {}",
                                            proj.plan_digest_sha256, proj.challenge_nonce
                                        )),
                                )
                            }),
                    ),
            )
            // Pinned Footer: Section 5 (Deliberate Choice) + Section 6 (Result & Recovery)
            // Always reachable on screen without scrolling!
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
                        let checked = review.checked_acks.contains(&ack_id);
                        Checkbox::new(format!("wallet-ack-{}", ack.ack_id))
                            .label(ack.label.clone())
                            .checked(checked)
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
                                    el.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(rem),
                                    )
                                }),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("wallet-review-decline")
                                    .small()
                                    .danger()
                                    .label("Decline")
                                    .disabled(
                                        os_auth_in_progress || proj.review_state != "awaiting_review",
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.decline_active_review(cx);
                                    })),
                            )
                            // Only render Confirm button when execution is actually supported (absent on PreviewOnly p1!)
                            .when(proj.can_execute, |el| {
                                el.child(
                                    Button::new("wallet-review-confirm")
                                        .small()
                                        .primary()
                                        .label("Confirm test transfer")
                                        .disabled(!confirm_enabled)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_active_review(cx);
                                        })),
                                )
                            })
                            .when(plan.proposal_id == "p1", |el| {
                                el.child(
                                    Button::new("wallet-mutate-p1-amount")
                                        .xsmall()
                                        .ghost()
                                        .label("Simulate Rev 8 (+1 atomic unit)")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_p1_mutation_amount(cx);
                                        })),
                                )
                                .child(
                                    Button::new("wallet-mutate-p1-recipient")
                                        .xsmall()
                                        .ghost()
                                        .label("Simulate Rev 8 (Recipient)")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_p1_mutation_recipient(cx);
                                        })),
                                )
                                .child(
                                    Button::new("wallet-stale-rev7-callback")
                                        .xsmall()
                                        .ghost()
                                        .label("Simulate Late Rev 7 Callback")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_stale_rev7_callback(cx);
                                        })),
                                )
                            }),
                    ),
            )
            // Section 6: Result & Per-Transaction Recovery (NO generic Retry button!)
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
                            el.child(
                                Button::new("wallet-check-status")
                                    .xsmall()
                                    .label("Check status")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.check_active_attempt_status(cx);
                                    })),
                            )
                        }),
                )
            })
    }

    fn render_chat_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let replay = self.chat.read(cx).replay.clone();
        v_flex()
            .id("chat-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(self.render_chat_preferences_header(cx))
            .child(
                v_flex()
                    .id("chat-transcript-scroll")
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .overflow_y_scroll()
                    .children(replay.messages.into_iter().rev().take(24).rev().map(|m| {
                        v_flex()
                            .id(format!("chat-msg-{}", m.id))
                            .p_2()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if m.streaming {
                                        format!("{} (streaming...)", m.role)
                                    } else {
                                        m.role
                                    }),
                            )
                            .child(div().text_sm().child(m.content))
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.chat_input).id("chat-draft-input").flex_1())
                    .child(
                        Button::new("chat-send-btn")
                            .small()
                            .primary()
                            .label("Send")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_chat_draft(window, cx);
                            })),
                    ),
            )
    }

    fn render_cloud_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self.session.read(cx).security_profile;
        let tabs = cloud_tabs_for_profile(profile);
        v_flex()
            .id("cloud-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Profile-Gated Cloud & Credits Tabs"),
            )
            .when(tabs.is_empty(), |el| {
                el.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_sm()
                        .child("Local only mode is active: cloud providers and funding tabs are disabled."),
                )
            })
            .when(!tabs.is_empty(), |el| {
                el.child(h_flex().gap_2().flex_wrap().children(tabs.iter().map(|t| {
                    div()
                        .px_3()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .child(*t)
                })))
            })
            .child(self.render_cloud_catalog_summary(cx))
    }

    fn render_private_funds_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let funds = self.funds.read(cx).clone();
        let locale = self.session.read(cx).display_locale;
        v_flex()
            .id("private-funds-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Active rail: {}",
                        funds.selected_rail
                    )))
                    .child(
                        Button::new("private-switch-rail")
                            .xsmall()
                            .label("Switch to Zcash rail (triggers teardown)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::RailChanged {
                                        new_rail: "zcash-fixture".into(),
                                    },
                                );
                                this.funds.update(cx, |f, cx| {
                                    f.selected_rail = "zcash-fixture".into();
                                    f.deactivated_message = Some(
                                        "Previous rail deactivated and clipboard cleared on rail switch."
                                            .into(),
                                    );
                                    cx.notify();
                                });
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    ),
            )
            .when_some(funds.deactivated_message, |el, msg| {
                el.child(div().text_xs().text_color(cx.theme().muted_foreground).child(msg))
            })
            .children(funds.positions.into_iter().map(|pos| {
                let obs = pos
                    .observed
                    .format_with_unit(locale)
                    .unwrap_or_else(|_| pos.observed.atomic_decimal.clone());
                let holds = pos
                    .total_unresolved_holds()
                    .map(|h| format_exact_decimal(h, pos.observed.decimals, true))
                    .unwrap_or_else(|_| "0".into());
                div()
                    .p_3()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .child(format!(
                        "{} · Observed: {} · Unresolved holds: {}",
                        pos.account_id, obs, holds
                    ))
            }))
    }

    fn render_work_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("work-sphere-surface")
            .size_full()
            .p_4()
            .gap_2()
            .overflow_y_scroll()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Local Work Integrations (Overview + all 10 macOS integrations)"),
            )
            .children(LOCAL_WORK_INTEGRATIONS.iter().map(|item| {
                h_flex()
                    .p_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .child(format!("{} · {}", item.label, item.category)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(item.scope_note),
                    )
            }))
    }

    fn render_settings_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        v_flex()
            .id("settings-sphere-surface")
            .size_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Global Security Profile"),
            )
            .child(
                h_flex().gap_2().children(
                    [
                        (
                            SecurityProfile::LocalOnly,
                            "settings-prof-local",
                            "Local only",
                        ),
                        (
                            SecurityProfile::AnonCloud,
                            "settings-prof-anon",
                            "Anonymous cloud",
                        ),
                        (
                            SecurityProfile::PrivateCloud,
                            "settings-prof-private",
                            "Private cloud",
                        ),
                    ]
                    .into_iter()
                    .map(|(prof, id, label)| {
                        let mut b = Button::new(id).small().label(label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::SecurityProfileChanged(prof),
                                );
                                this.refresh_all_stores(cx);
                                cx.notify();
                            },
                        ));
                        b = if sess.security_profile == prof {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
                    }),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Display Locale (Presentation Only)"),
            )
            .child(
                h_flex().gap_2().children(
                    [
                        (DisplayLocale::EnUs, "settings-loc-en", "en-US (25.000001)"),
                        (DisplayLocale::DeDe, "settings-loc-de", "de-DE (25,000001)"),
                        (DisplayLocale::FrFr, "settings-loc-fr", "fr-FR (25,000001)"),
                    ]
                    .into_iter()
                    .map(|(loc, id, label)| {
                        let mut b = Button::new(id).small().label(label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.session.update(cx, |s, cx| {
                                    s.display_locale = loc;
                                    cx.notify();
                                });
                                cx.notify();
                            },
                        ));
                        b = if sess.display_locale == loc {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
                    }),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Lifecycle & Pause Controls"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("settings-toggle-pause")
                            .small()
                            .label(if sess.apps_paused {
                                "Resume Connected Apps"
                            } else {
                                "Pause Connected Apps"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.session.read(cx).apps_paused;
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::DoorPaused(next));
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-sim-sleep")
                            .small()
                            .danger()
                            .label("Simulate Sleep / Hard Lock")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::SystemSleep);
                                this.active_review = None;
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_settings_host_and_os_section(cx))
    }
}

impl Focusable for WorkspaceWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.window_focus.clone()
    }
}

impl Render for WorkspaceWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.active_sphere == CloakSphere::Local {
            self.sync_candidate_input(window, cx);
        }
        self.frame_count = self.frame_count.saturating_add(1);
        if self.frame_count == 1
            && let Some((start, slot)) = self.first_frame_probe.take()
        {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(ms);
            }
        }

        div()
            .id("cloak-desktop-root")
            .track_focus(&self.window_focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                // Esc dismisses an open review safely without ever approving.
                if ev.keystroke.key == "escape" && this.active_review.is_some() {
                    this.close_review(window, cx);
                    return;
                }
                let _ = this.try_handle_sphere_shortcut(ev, window, cx);
            }))
            .child(
                h_flex().size_full().child(self.render_sidebar(cx)).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.render_top_status_strip(cx))
                        .child(div().flex_1().overflow_hidden().map(
                            |el| match self.active_sphere {
                                CloakSphere::Chat => el.child(self.render_chat_sphere(cx)),
                                CloakSphere::Local => {
                                    el.child(self.render_local_sphere_with_tabs(cx))
                                }
                                CloakSphere::Cloud => el.child(self.render_cloud_sphere(cx)),
                                CloakSphere::Apps => el.child(self.render_apps_and_review(cx)),
                                CloakSphere::PrivateFunds => {
                                    el.child(self.render_private_funds_sphere(cx))
                                }
                                CloakSphere::Work => el.child(self.render_work_sphere(cx)),
                                CloakSphere::Regents => el.child(self.render_regents_sphere(cx)),
                                CloakSphere::Settings => el.child(self.render_settings_sphere(cx)),
                            },
                        )),
                ),
            )
    }
}
