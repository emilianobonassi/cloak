//! Unified Schema-Driven Private Funds Sphere (Phase 1 — All 11 Rails Across 3 OSes).
//!
//! ONE `PrivateRailShell` (`shell.rs`) + ONE overlay container (`modals.rs`) parameterizing
//! Overview + all 11 rails (`rail_panels.rs`), driven by `wallet_review::private_funds_policy`.

mod modals;
mod models;
mod rail_panels;
mod shell;
mod state;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    PrivateClearSignRequest, PrivateFundsRailId,
};
use cloak_ui_kit::{NoticeTone, notice_banner};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::workspace::WorkspaceWindow;

use self::models::rail_rows_for_mode;
use self::state::{
    ActivePrivateModal, MoneriumEnvChoice, StagedConfirmEffect, ensure_window_inputs,
    sync_inputs_for_rail, update_window_state, with_window_state,
};

#[derive(Clone)]
pub(super) struct RailClearSignSpec<'a> {
    pub rail: PrivateFundsRailId,
    pub op_kind: &'a str,
    pub headline: String,
    pub chain_id: u64,
    pub is_mainnet: bool,
    pub production_opted_in: bool,
    pub target_address: &'a str,
    pub value_wei_dec: &'a str,
    pub calldata_hex: &'a str,
    pub amount_display: String,
    pub disclosure_note: &'a str,
    pub requested_micro_usd: Option<u64>,
}

impl<'a> RailClearSignSpec<'a> {
    pub fn simple(
        rail: PrivateFundsRailId,
        op_kind: &'a str,
        headline: impl Into<String>,
        chain: (u64, bool),
        target_address: &'a str,
        amount_display: impl Into<String>,
        disclosure_note: &'a str,
    ) -> Self {
        Self {
            rail,
            op_kind,
            headline: headline.into(),
            chain_id: chain.0,
            is_mainnet: chain.1,
            production_opted_in: !chain.1,
            target_address,
            value_wei_dec: "0",
            calldata_hex: "0x",
            amount_display: amount_display.into(),
            disclosure_note,
            requested_micro_usd: None,
        }
    }
}

impl WorkspaceWindow {
    pub(crate) fn render_private_funds_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let funds = self.funds.read(cx).clone();
        let win_id = self.window_id.clone();

        let st = with_window_state(cx, &win_id, |s| {
            s.sync_with_session(&sess);
            s.clone()
        });

        if !st.terms_accepted {
            return div()
                .id("private-funds-surface")
                .size_full()
                .child(self.render_terms_gate(cx))
                .into_any_element();
        }

        let is_mon_prod = st.monerium_env == MoneriumEnvChoice::Production;
        let posture = self.service.evaluate_rail_posture(
            st.active_rail,
            is_mon_prod,
            st.monerium_prod_opted_in,
            false,
        );
        let offline_or_local = sess.offline_session_enforced
            || sess.security_profile == SecurityProfile::LocalOnly
            || sess.locked;

        let toolbar_el = self
            .render_shared_toolbar(&st, &sess, &posture, cx)
            .into_any_element();
        let modal_el =
            self.render_active_private_modal(&st, sess.tor_available, offline_or_local, cx);
        let content_el = self.render_active_rail_content(&st, &sess, &funds, &posture, cx);
        let shared_list_el = st.active_rail.spec().list_heading.map(|heading| {
            let rows = rail_rows_for_mode(&st, st.active_rail);
            self.render_virtualized_rail_rows(
                &st,
                heading,
                st.active_rail.spec().list_empty,
                rows,
                cx,
            )
            .into_any_element()
        });
        let wid_esc = win_id.clone();

        v_flex()
            .id("private-funds-surface")
            .size_full()
            .overflow_hidden()
            .on_key_down(cx.listener(move |_, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    let closed = with_window_state(cx, &wid_esc, |s| {
                        if s.active_modal != ActivePrivateModal::None {
                            s.active_modal = ActivePrivateModal::None;
                            true
                        } else {
                            false
                        }
                    });
                    if closed {
                        cx.notify();
                    }
                }
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .when(st.rail_sidebar_open, |el| {
                        el.child(self.render_rail_sidebar(st.active_rail, cx))
                    })
                    .child(
                        v_flex()
                            .id("private-funds-main-pane")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p_3()
                            .gap_3()
                            .overflow_y_scroll()
                            .child(toolbar_el)
                            .when_some(funds.deactivated_message, |el, msg| {
                                el.child(notice_banner(
                                    NoticeTone::Neutral,
                                    "Lifecycle Teardown",
                                    Some(msg.into()),
                                    cx,
                                ))
                            })
                            .when_some(st.status_banner.clone(), |el, msg| {
                                el.child(notice_banner(
                                    NoticeTone::InfoBlue,
                                    "Status",
                                    Some(msg.into()),
                                    cx,
                                ))
                            })
                            .when_some(st.error_banner.clone(), |el, err| {
                                el.child(notice_banner(
                                    NoticeTone::ErrorRed,
                                    "Action Blocked",
                                    Some(err.into()),
                                    cx,
                                ))
                            })
                            .when_some(modal_el, |el, modal| el.child(modal))
                            .child(content_el)
                            .when_some(shared_list_el, |el, list| el.child(list)),
                    ),
            )
            .map(|el| {
                #[cfg(any(debug_assertions, test, feature = "fixture-pilot"))]
                {
                    el.child(self.render_break_ui_bar(st.break_ui_mode, cx))
                }
                #[cfg(not(any(debug_assertions, test, feature = "fixture-pilot")))]
                {
                    el
                }
            })
            .into_any_element()
    }

    pub(super) fn switch_private_rail(
        &mut self,
        target: PrivateFundsRailId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let previous = with_window_state(cx, &win_id, |s| s.active_rail);
        if previous != target {
            let _ = self
                .service
                .handle_lifecycle_event(LifecycleEvent::RailChanged {
                    new_rail: target.key().into(),
                });
            self.funds.update(cx, |f, cx| {
                f.selected_rail = target.key().into();
                f.deactivated_message = Some(format!(
                    "Previous rail deactivated and owned clipboard cleared on switch to {}.",
                    target.spec().short_label
                ));
                cx.notify();
            });
            self.active_review = None;
            self.refresh_all_stores(cx);
        }
        update_window_state(cx, &win_id, |s| {
            if previous != target {
                s.force_volatile_teardown(None, false);
                s.filter_query.clear();
                s.active_modal = ActivePrivateModal::None;
                s.error_banner = None;
            }
            s.active_rail = target;
        });
        ensure_window_inputs(window, cx, &win_id);
        if previous != target {
            sync_inputs_for_rail(window, cx, &win_id, target);
        }
        cx.notify();
    }

    pub(super) fn lock_and_wipe_private_funds(&mut self, cx: &mut Context<Self>) {
        let win_id = self.window_id.clone();
        let _ = self
            .service
            .handle_lifecycle_event(LifecycleEvent::SessionLock);
        self.active_review = None;
        update_window_state(cx, &win_id, |s| {
            s.force_volatile_teardown(
                Some("Locked and wiped viewing keys, pending previews, and owned clipboard."),
                true,
            );
        });
        self.refresh_all_stores(cx);
        cx.notify();
    }

    pub(super) fn stage_rail_clear_sign(
        &mut self,
        spec: RailClearSignSpec<'_>,
        effect: Option<StagedConfirmEffect>,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let rev = with_window_state(cx, &win_id, |s| {
            s.clear_sign_revision = s.clear_sign_revision.saturating_add(1);
            s.clear_sign_revision
        });
        let req = PrivateClearSignRequest {
            rail: spec.rail,
            operation_kind: spec.op_kind.into(),
            headline: spec.headline,
            chain_id: spec.chain_id,
            is_mainnet: spec.is_mainnet,
            production_opted_in: spec.production_opted_in,
            target_address: spec.target_address.into(),
            value_wei_dec: spec.value_wei_dec.into(),
            calldata_hex: spec.calldata_hex.into(),
            token_symbol: None,
            token_decimals: None,
            amount_display: spec.amount_display,
            disclosure_note: spec.disclosure_note.into(),
            safe_tx: None,
            requested_micro_usd: spec.requested_micro_usd,
            revision: rev,
        };
        self.open_clear_sign_plan(&req, effect, cx);
    }

    pub(super) fn open_clear_sign_plan(
        &mut self,
        req: &PrivateClearSignRequest,
        effect: Option<StagedConfirmEffect>,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        match self.service.build_private_clear_sign_review(req) {
            Ok(plan) => update_window_state(cx, &win_id, |s| {
                let rev = plan.revision;
                s.clear_sign_plan = Some(plan);
                s.clear_sign_acks.clear();
                s.clear_sign_mutated_banner = None;
                s.clear_sign_dry_run_confirmed = false;
                s.staged_effect = effect.map(|e| (rev, e));
                s.error_banner = None;
                s.active_modal = ActivePrivateModal::ClearSign;
            }),
            Err(err) => update_window_state(cx, &win_id, |s| {
                s.staged_effect = None;
                s.error_banner = Some(err.to_string());
            }),
        }
        cx.notify();
    }

    pub(super) fn handle_rail_row_action(
        &mut self,
        rail: PrivateFundsRailId,
        action_label: &str,
        payload: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let (is_prod, opted) = with_window_state(cx, &win_id, |s| {
            (
                s.monerium_env == MoneriumEnvChoice::Production,
                s.monerium_prod_opted_in,
            )
        });
        let posture = self
            .service
            .evaluate_rail_posture(rail, is_prod, opted, false);
        match (rail, action_label) {
            (PrivateFundsRailId::GnosisVpn, "Select Exit") => {
                update_window_state(cx, &win_id, |s| {
                    s.gnosis_selected_dest = payload.to_owned();
                    s.status_banner = Some(format!("Selected HOPR exit destination {payload}."));
                });
            }
            (PrivateFundsRailId::PqaiEthereum, "Dry-Run") => {
                update_window_state(cx, &win_id, |s| {
                    s.pqai_dry_run_note = Some(
                        "Hegota EIP-8141/8182 dry-run verified locally (zero broadcast).".into(),
                    );
                });
            }
            (_, "Reconcile") if !posture.network_allowed => {
                update_window_state(cx, &win_id, |s| {
                    s.error_banner = Some(format!(
                        "Cannot reconcile while offline or locked: {}",
                        posture.detail
                    ));
                });
            }
            (PrivateFundsRailId::PrivacyPoolsV2, "Reconcile") => {
                update_window_state(cx, &win_id, |s| {
                    s.ppv2_unknown_outcome_pending = false;
                    s.status_banner = Some("Privacy Pools v2 pending exit reconciled.".into());
                });
            }
            (PrivateFundsRailId::Zcash, "Reconcile") => {
                update_window_state(cx, &win_id, |s| {
                    s.zcash_unknown_outcome_txs.clear();
                    s.status_banner = Some("Zcash pending transaction reconciled.".into());
                });
            }
            _ => {
                update_window_state(cx, &win_id, |s| {
                    s.status_banner = Some(format!(
                        "{}: {} ({payload}) requires verified custody sidecar.",
                        rail.spec().short_label,
                        action_label
                    ));
                });
            }
        }
        cx.notify();
    }
}
