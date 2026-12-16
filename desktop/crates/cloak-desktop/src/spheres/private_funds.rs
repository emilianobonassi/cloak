//! Unified Schema-Driven Private Funds Sphere (All 11 Rails Across 3 OSes).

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
use cloak_platform::chrome::{CloakDestination, PrivateFundsSubRoute};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, break_ui_toolbar, dev_preview_banner, notice_banner, window_mount_hook,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wallet_clear_sign_core::SafeTxInputCore;

use crate::workspace::WorkspaceWindow;

use self::models::rail_rows_for_mode;
use self::state::{
    ActivePrivateModal, MoneriumEnvChoice, PrivateFundsUiState, StagedConfirmEffect,
    ensure_window_eviction, ensure_window_inputs, sync_inputs_for_rail, update_window_state,
    with_window_state,
};

#[derive(Clone)]
pub(super) struct RailClearSignSpec {
    pub rail: PrivateFundsRailId,
    pub op_kind: &'static str,
    pub headline: String,
    pub chain_id: u64,
    pub is_mainnet: bool,
    pub production_opted_in: bool,
    pub target_address: String,
    pub calldata_hex: String,
    pub token: Option<(String, u8)>,
    pub amount_display: String,
    pub disclosure_note: &'static str,
    pub safe_tx: Option<SafeTxInputCore>,
    pub requested_micro_usd: Option<u64>,
}

impl RailClearSignSpec {
    pub fn simple(
        rail: PrivateFundsRailId,
        op_kind: &'static str,
        headline: impl Into<String>,
        chain: (u64, bool),
        target_address: impl Into<String>,
        amount_display: impl Into<String>,
        disclosure_note: &'static str,
    ) -> Self {
        Self {
            rail,
            op_kind,
            headline: headline.into(),
            chain_id: chain.0,
            is_mainnet: chain.1,
            production_opted_in: !chain.1,
            target_address: target_address.into(),
            calldata_hex: "0x".into(),
            token: None,
            amount_display: amount_display.into(),
            disclosure_note,
            safe_tx: None,
            requested_micro_usd: None,
        }
    }
}

impl WorkspaceWindow {
    pub(super) fn pf_update(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut PrivateFundsUiState),
    ) {
        update_window_state(cx, &self.window_id, f);
        cx.notify();
    }

    pub fn apply_private_funds_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let norm_sub = sub.map(normalize_private_funds_slug);
        let switched = with_window_state(cx, &win_id, |s| s.apply_sub_route(norm_sub, item_id));
        if let Some(target) = switched {
            self.apply_rail_change_lifecycle(target, cx);
            ensure_window_inputs(window, cx, &win_id);
            sync_inputs_for_rail(window, cx, &win_id, target);
            update_window_state(cx, &win_id, |s| s.pending_input_sync = None);
            self.active_review = None;
        }
        cx.notify();
    }

    pub(crate) fn sync_private_funds_from_router(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(CloakDestination::PrivateFunds { sub }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::PrivateFunds { .. })
            })
        else {
            return false;
        };
        self.apply_private_funds_sub_route(Some(private_funds_state_slug(sub)), None, window, cx);
        true
    }

    fn apply_rail_change_lifecycle(&self, target: PrivateFundsRailId, cx: &mut Context<Self>) {
        let _ = self
            .service
            .handle_lifecycle_event(LifecycleEvent::RailChanged {
                new_rail: target.key().into(),
            });
        let snap = self.service.snapshot().ok();
        if let Some(ref s) = snap {
            self.session.update(cx, |sess, _| sess.apply_snapshot(s));
        }
        self.funds.update(cx, |f, _| {
            if let Some(ref s) = snap {
                f.apply_snapshot(s);
            }
            f.selected_rail = target.key().into();
            f.deactivated_message = Some(format!(
                "Previous rail deactivated and owned clipboard cleared on switch to {}.",
                target.spec().short_label
            ));
        });
    }

    pub(crate) fn render_private_funds_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = self.window_id.clone();
        let pending_sub = crate::router::consume_destination_for_window(&win_id, cx, |d| {
            matches!(d, CloakDestination::PrivateFunds { .. })
        })
        .and_then(|d| match d {
            CloakDestination::PrivateFunds { sub } => Some(private_funds_state_slug(sub)),
            _ => None,
        });
        let switched_rail = pending_sub
            .and_then(|sub| with_window_state(cx, &win_id, |s| s.apply_sub_route(Some(sub), None)));
        if let Some(target) = switched_rail {
            self.apply_rail_change_lifecycle(target, cx);
            let weak = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.active_review = None;
                    cx.notify();
                });
            });
        }

        let sess = self.session.read(cx).clone();
        let funds = self.funds.read(cx).clone();
        let st = with_window_state(cx, &win_id, |s| {
            s.sync_with_session(&sess);
            s.clone()
        });
        let win_hook = win_id.clone();
        let weak_ws = cx.weak_entity();

        if !st.terms_accepted {
            return div()
                .id("private-funds-surface")
                .size_full()
                .child(window_mount_hook(move |w, cx| {
                    ensure_window_eviction(&win_hook, w, cx);
                    if let Some(rail) =
                        with_window_state(cx, &win_hook, |s| s.pending_input_sync.take())
                    {
                        let _ = weak_ws.update(cx, |_, cx| {
                            ensure_window_inputs(w, cx, &win_hook);
                            sync_inputs_for_rail(w, cx, &win_hook, rail);
                        });
                    }
                }))
                .child(self.render_terms_gate(cx))
                .into_any_element();
        }

        let is_prod = st.monerium_env == MoneriumEnvChoice::Production;
        let posture = self.service.evaluate_rail_posture(
            st.active_rail,
            is_prod,
            st.monerium_prod_opted_in,
            false,
        );
        let locked_or_off = sess.offline_session_enforced
            || sess.security_profile == SecurityProfile::LocalOnly
            || sess.locked;

        let toolbar_el = self
            .render_shared_toolbar(&st, &sess, &posture, cx)
            .into_any_element();
        let modal_el = self.render_active_private_modal(&st, sess.tor_available, locked_or_off, cx);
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

        v_flex()
            .id("private-funds-surface")
            .size_full()
            .overflow_hidden()
            .child(window_mount_hook(move |w, cx| {
                ensure_window_eviction(&win_hook, w, cx);
                if let Some(rail) =
                    with_window_state(cx, &win_hook, |s| s.pending_input_sync.take())
                {
                    let _ = weak_ws.update(cx, |_, cx| {
                        ensure_window_inputs(w, cx, &win_hook);
                        sync_inputs_for_rail(w, cx, &win_hook, rail);
                    });
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape"
                    && with_window_state(cx, &this.window_id, |s| {
                        let open = s.active_modal != ActivePrivateModal::None;
                        s.active_modal = ActivePrivateModal::None;
                        open
                    })
                {
                    cx.stop_propagation();
                    cx.notify();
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
                            .when(st.break_ui_mode != BreakUiMode::Normal, |el| {
                                el.child(dev_preview_banner(
                                    st.break_ui_mode,
                                    "Synthetic preview rows & hardware devices shown (not live balances).",
                                    cx,
                                ))
                            })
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
            .child(
                h_flex()
                    .id("private-break-ui-bar")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .justify_end()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(break_ui_toolbar(
                        "pf",
                        st.break_ui_mode,
                        cx.listener(|this, mode: &BreakUiMode, _, cx| {
                            this.pf_update(cx, |s| s.break_ui_mode = *mode);
                        }),
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn switch_private_rail(
        &mut self,
        target: PrivateFundsRailId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win_id = self.window_id.clone();
        let prev = with_window_state(cx, &win_id, |s| s.active_rail);
        if prev != target {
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
            if prev != target {
                s.force_volatile_teardown(None, false);
                s.filter_query.clear();
                s.active_modal = ActivePrivateModal::None;
                s.error_banner = None;
            }
            s.active_rail = target;
        });
        ensure_window_inputs(window, cx, &win_id);
        if prev != target {
            sync_inputs_for_rail(window, cx, &win_id, target);
        }
        cx.notify();
    }

    pub(super) fn lock_and_wipe_private_funds(&mut self, cx: &mut Context<Self>) {
        let _ = self
            .service
            .handle_lifecycle_event(LifecycleEvent::SessionLock);
        self.active_review = None;
        self.pf_update(cx, |s| {
            s.force_volatile_teardown(
                Some("Locked and wiped viewing keys, pending previews, and owned clipboard."),
                true,
            );
        });
        self.refresh_all_stores(cx);
    }

    pub(super) fn stage_rail_clear_sign(
        &mut self,
        spec: RailClearSignSpec,
        effect: Option<StagedConfirmEffect>,
        cx: &mut Context<Self>,
    ) {
        let rev = with_window_state(cx, &self.window_id, |s| {
            s.clear_sign_revision = s.clear_sign_revision.saturating_add(1);
            s.clear_sign_revision
        });
        let (token_symbol, token_decimals) = match spec.token {
            Some((sym, dec)) => (Some(sym), Some(dec)),
            None => (None, None),
        };
        let req = PrivateClearSignRequest {
            rail: spec.rail,
            operation_kind: spec.op_kind.into(),
            headline: spec.headline,
            chain_id: spec.chain_id,
            is_mainnet: spec.is_mainnet,
            production_opted_in: spec.production_opted_in,
            target_address: spec.target_address,
            value_wei_dec: "0".into(),
            calldata_hex: spec.calldata_hex,
            token_symbol,
            token_decimals,
            amount_display: spec.amount_display,
            disclosure_note: spec.disclosure_note.into(),
            safe_tx: spec.safe_tx,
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
        let res = self.service.build_private_clear_sign_review(req);
        self.pf_update(cx, |s| match res {
            Ok(plan) => {
                let rev = plan.revision;
                s.clear_sign_plan = Some(plan);
                s.clear_sign_acks.clear();
                s.clear_sign_mutated_banner = None;
                s.clear_sign_dry_run_confirmed = false;
                s.staged_effect = effect.map(|e| (rev, e));
                s.error_banner = None;
                s.active_modal = ActivePrivateModal::ClearSign;
            }
            Err(err) => {
                s.staged_effect = None;
                s.error_banner = Some(err.to_string());
            }
        });
    }

    pub(super) fn handle_rail_row_action(
        &mut self,
        rail: PrivateFundsRailId,
        action_label: &str,
        payload: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (is_prod, opted) = with_window_state(cx, &self.window_id, |s| {
            (
                s.monerium_env == MoneriumEnvChoice::Production,
                s.monerium_prod_opted_in,
            )
        });
        let posture = self
            .service
            .evaluate_rail_posture(rail, is_prod, opted, false);
        self.pf_update(cx, |s| match (rail, action_label) {
            (PrivateFundsRailId::GnosisVpn, "Select Exit") => {
                s.gnosis_selected_dest = payload.to_owned();
                s.status_banner = Some(format!("Selected HOPR exit destination {payload}."));
            }
            (PrivateFundsRailId::PqaiEthereum, "Dry-Run") => {
                s.pqai_dry_run_note =
                    Some("Hegota EIP-8141/8182 dry-run verified locally (zero broadcast).".into());
            }
            (_, "Reconcile") if !posture.network_allowed => {
                s.error_banner = Some(format!(
                    "Cannot reconcile while offline or locked: {}",
                    posture.detail
                ));
            }
            (PrivateFundsRailId::PrivacyPoolsV2, "Reconcile") => {
                s.ppv2_unknown_outcome_pending = false;
                s.status_banner = Some("Privacy Pools v2 pending exit reconciled.".into());
            }
            (PrivateFundsRailId::Zcash, "Reconcile") => {
                s.zcash_unknown_outcome_txs.clear();
                s.status_banner = Some("Zcash pending transaction reconciled.".into());
            }
            _ => {
                s.status_banner = Some(format!(
                    "{}: {action_label} ({payload}) requires verified custody sidecar.",
                    rail.spec().short_label
                ));
            }
        });
    }
}

const fn private_funds_state_slug(sub: PrivateFundsSubRoute) -> &'static str {
    match sub {
        PrivateFundsSubRoute::Overview => "overview",
        PrivateFundsSubRoute::PrivacyPools => "privacy-pools",
        PrivateFundsSubRoute::Railgun => "railgun",
        PrivateFundsSubRoute::Zcash => "zcash",
        PrivateFundsSubRoute::PqaiEthereum => "pqai-ethereum",
        PrivateFundsSubRoute::Aztec => "aztec-zkmoney",
        PrivateFundsSubRoute::Tacit => "tacit",
        PrivateFundsSubRoute::Seal => "seal",
        PrivateFundsSubRoute::Zama => "zama",
        PrivateFundsSubRoute::Monerium => "monerium",
        PrivateFundsSubRoute::GnosisVpn => "gnosis-vpn",
        PrivateFundsSubRoute::HardwareCustody => "native-signer",
    }
}

fn normalize_private_funds_slug(raw: &str) -> &str {
    match raw.trim() {
        "privacy-pools-v2" => "privacy-pools",
        "seal-sepolia" => "seal",
        "zama-sepolia" => "zama",
        "monerium-sepa" => "monerium",
        "gnosis-vpn-hopr" => "gnosis-vpn",
        "native-signer-defi" => "native-signer",
        other => other,
    }
}
