//! Connected Apps sphere: Agent Home inbox + dedicated `WalletReviewView` (`WP-2E` seam).
//!
//! Boundary rules:
//! - Never uses `Dialog` Enter-to-confirm.
//! - Never uses `NumberInput` f64 for financial quantities.
//! - Safe initial focus lands on the heading container, never on Confirm.

use crate::state::{CloakSphere, ReviewSession};
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::{DispatchFaultInjector, LifecycleEvent, PresenceEvidence};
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

    pub(crate) fn render_apps_and_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .child(
                v_flex()
                    .id("wallet-review-details-scroll")
                    .flex_1()
                    .min_h_0()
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
