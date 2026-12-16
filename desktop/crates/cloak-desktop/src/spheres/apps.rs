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

use self::state::{AppsPostureStamp, AppsSphereGlobal, AppsSubTab};
use crate::state::{CloakSphere, ReviewSession};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{DispatchFaultInjector, LifecycleEvent, PresenceEvidence};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, middle_truncate, notice_banner, quiet_value,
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
use wallet_clear_sign_core::{
    DecisionRequest, DisplayLocale, OwnerChoice, ReviewSemantics, RiskSeverity, TxStatus, fixtures,
    format_exact_decimal,
};

impl WorkspaceWindow {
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
                    Some(
                        "Amount changed to 25.000001 Demo USD (+1 atomic unit). Revision 7 is invalid."
                            .into(),
                    ),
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

    pub(crate) fn render_apps_and_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let items = self.inbox.read(cx).items.clone();
        let offline = sess.offline_session_enforced;
        let effective_profile = if offline {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };
        let stamp = AppsPostureStamp {
            policy_epoch: sess.policy_epoch,
            service_generation: sess.service_generation,
            effective_profile,
            offline,
        };

        // Read via side-effect-free `try_global` on steady frames; only mutate `default_global`
        // when a downgrade transition actually needs persistent teardown.
        let needs_write = cx
            .try_global::<AppsSphereGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
            .is_some_and(|st| st.needs_reconcile(stamp));
        let ui = if needs_write {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .entry_mut(&self.window_id);
            st.reconcile_posture_persistent(stamp);
            st.clone()
        } else {
            cx.try_global::<AppsSphereGlobal>()
                .and_then(|g| g.windows.get(&self.window_id))
                .cloned()
                .unwrap_or_default()
        };

        v_flex()
            .id("apps-agent-home-surface")
            .size_full()
            .min_w_0()
            .child(self.render_apps_subtab_bar(&ui, items.len(), host.door_port, cx))
            .when(ui.break_ui_mode != BreakUiMode::Normal, |el| {
                el.child(div().px_3().pt_2().child(notice_banner(
                    NoticeTone::InfoBlue,
                    format!("Dev Preview Mode: {}", ui.break_ui_mode.label()),
                    Some("Synthetic preview fixture data is displayed (not live leases, grants, or activity).".into()),
                    cx,
                )))
            })
            .when_some(ui.status_notice.clone(), |el, msg| {
                el.child(div().px_3().pt_2().child(notice_banner(
                    NoticeTone::InfoBlue,
                    msg,
                    None,
                    cx,
                )))
            })
            // Responsive split workspace: side-by-side on desktop (`>= 560px`), wraps cleanly
            // to full-width stacked panes on narrow (`320px`) panes with zero horizontal clipping!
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
                                        host.door_port,
                                        cx,
                                    )),
                                    AppsSubTab::AgentHome => {
                                        el.child(self.render_agent_home_tab(&ui, stamp, cx))
                                    }
                                    AppsSubTab::LiveActivity => {
                                        el.child(self.render_live_activity_tab(&ui, cx))
                                    }
                                    AppsSubTab::Permissions => {
                                        el.child(self.render_permissions_tab(&ui, cx))
                                    }
                                },
                            }),
                    ),
            )
    }

    fn render_apps_subtab_bar(
        &self,
        ui: &state::AppsUiState,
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
                    .gap_1()
                    .flex_wrap()
                    .children(
                        [
                            (AppsSubTab::AppsAndRules, "apps-tab-rules", "Apps & Rules"),
                            (AppsSubTab::AgentHome, "apps-tab-agent-home", "Agent Home"),
                            (
                                AppsSubTab::LiveActivity,
                                "apps-tab-activity",
                                "Live Activity",
                            ),
                            (
                                AppsSubTab::Permissions,
                                "apps-tab-permissions",
                                "Permissions",
                            ),
                        ]
                        .into_iter()
                        .map(|(tab, id, label)| {
                            let active = ui.active_tab == tab && self.active_review.is_none();
                            let b = Button::new(id).xsmall().label(label).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    if this.active_review.is_some() {
                                        this.close_review(window, cx);
                                    }
                                    let st = cx
                                        .default_global::<AppsSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    st.active_tab = tab;
                                    st.status_notice = None;
                                    cx.notify();
                                },
                            ));
                            if active { b.primary() } else { b.ghost() }
                        }),
                    )
                    .child(
                        Button::new("apps-toggle-inbox-rail")
                            .xsmall()
                            .ghost()
                            .label(if ui.inbox_rail_collapsed {
                                format!("Show Inbox ({inbox_count})")
                            } else {
                                "Hide Inbox".to_owned()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.inbox_rail_collapsed = !st.inbox_rail_collapsed;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(quiet_value(format!("127.0.0.1:{door_port}"), cx))
                    .child(self.render_apps_break_ui_toggle(ui.break_ui_mode, cx)),
            )
    }

    #[cfg(any(debug_assertions, test, feature = "fixture-pilot"))]
    fn render_apps_break_ui_toggle(
        &self,
        current: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .id("apps-break-ui-bar")
            .gap_1()
            .flex_wrap()
            .items_center()
            .child(quiet_value("Data:", cx))
            .children(BreakUiMode::ALL.iter().copied().map(|mode| {
                let active = current == mode;
                let b = Button::new(format!("apps-{}", mode.id()))
                    .xsmall()
                    .label(mode.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.default_global::<AppsSphereGlobal>()
                            .entry_mut(&this.window_id)
                            .break_ui_mode = mode;
                        cx.notify();
                    }));
                if active { b.primary() } else { b.ghost() }
            }))
    }

    #[cfg(not(any(debug_assertions, test, feature = "fixture-pilot")))]
    fn render_apps_break_ui_toggle(
        &self,
        _current: BreakUiMode,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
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
                    v_flex()
                        .id("wallet-locked-card")
                        .p_3()
                        .gap_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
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
                    .rounded(px(10.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(div().text_sm().font_semibold().child("Agent Home Inbox"))
                    .child(quiet_value(
                        "Redacted references only; detail loads on open.",
                        cx,
                    ))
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
            .child(
                v_flex()
                    .id("wallet-review-details-scroll")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap_2()
                    .overflow_y_scroll()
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
                            .child(quiet_value(
                                format!(
                                    "Chain: {} · Instance: {}",
                                    plan.chain_context.caip2,
                                    plan.chain_context.instance_generation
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
                                div().text_xs().child(format!("[{sev}] {}: {}", r.title, r.detail))
                            })),
                    )
                    .child(
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .child(div().text_xs().font_semibold().child("4. Who Can See This?"))
                            .child(div().text_xs().child(format!("Caller receives: {}", plan.disclosure.caller_receives)))
                            .child(div().text_xs().child(format!(
                                "Network services see: {}",
                                plan.disclosure.network_services_see
                            )))
                            .child(div().text_xs().child(format!(
                                "Public ledger: {}",
                                plan.disclosure.becomes_public
                            ))),
                    )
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
                                    el.child(quiet_value(rem, cx))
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
}
