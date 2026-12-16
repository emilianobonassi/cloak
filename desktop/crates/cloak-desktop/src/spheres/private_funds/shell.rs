//! ONE shared schema-driven `PrivateRailShell` powered by `cloak-ui-kit` primitives.

use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    PrivateFundsPostureDecision, PrivateFundsRailId, PrivateTransportPolicy,
};
use cloak_ui_kit::{
    Btn, NoticeTone, PrivacyBadgeTone, act_btn, adaptive_row, choice_btn, choice_strip, col,
    end_truncate, header_bar, human_plural, kv_group, notice_banner, pick, privacy_pill,
    quiet_value, row_wrap, scroll_pane, virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;

use super::models::PrivateListRow;
use super::state::{
    ActivePrivateModal, PrivateFundsUiState, ensure_window_inputs, update_window_state,
    with_window_state,
};

pub(super) fn pf_row(
    title: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &App,
) -> AnyElement {
    adaptive_row(title, Some(sub.into()), right, cx).into_any_element()
}

pub(super) fn choice_bar<T: Copy + PartialEq + 'static>(
    prefix: &'static str,
    active: T,
    options: &[(T, &'static str)],
    win_id: &str,
    apply: fn(&mut PrivateFundsUiState, T),
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    let (wid, weak) = (win_id.to_owned(), cx.weak_entity());
    choice_strip(prefix, options, active, move |val, _, cx| {
        update_window_state(cx, &wid, |s| apply(s, val));
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
}

pub(super) fn input_strip(content: impl IntoElement) -> AnyElement {
    wrap_bar().px_3().py_2().child(content).into_any_element()
}

impl WorkspaceWindow {
    pub(super) fn render_terms_gate(&self, cx: &mut Context<Self>) -> impl IntoElement {
        scroll_pane("private-funds-terms-gate").child(
            v_flex()
                .max_w(px(640.))
                .gap_3()
                .child(
                    div()
                        .text_lg()
                        .font_semibold()
                        .child("Cloak Private Funds — Self-Custody & Privacy Boundary"),
                )
                .child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Independent Private Funds Tor Policy & Hard Teardown",
                    Some(
                        concat!(
                            "Private Funds enforces its own Tor policy separate from Cloud AI ",
                            "tokens, locks on leave or rail switch, and clears clipboard secrets."
                        )
                        .into(),
                    ),
                    cx,
                ))
                .child(kv_group(
                    "private-terms-items",
                    [
                        (
                            "11 Unified Rails Across macOS, Windows & Linux",
                            concat!(
                                "Privacy Pools v2, RAILGUN, Zcash, PQAI, Tacit, SEAL, Aztec/zkTLS, ",
                                "Zama, Monerium, Gnosis VPN, Signer & DeFi."
                            ),
                            "Self-custodial",
                        ),
                        (
                            "Preview & Mainnet Guards",
                            "PQAI, SEAL, Aztec, Zama, and Zcash stay locked off mainnet; Monerium defaults to Sandbox.",
                            "Enforced",
                        ),
                        (
                            "Honest Plan vs Execute Separation",
                            "Every transfer, revoke, or Safe batch binds an RFC 8785 JCS digest and ApprovalBindingV3.",
                            "ERC-7730",
                        ),
                    ],
                    cx,
                ))
                .child(
                    Button::new("private-terms-accept")
                        .small()
                        .primary()
                        .label("Accept & Open Private Funds")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let wid = this.window_id.clone();
                            update_window_state(cx, &wid, |s| s.terms_accepted = true);
                            ensure_window_inputs(window, cx, &wid);
                            this.refresh_all_stores(cx);
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn render_rail_sidebar(
        &self,
        active: PrivateFundsRailId,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use PrivateFundsRailId as R;
        const GROUPS: &[(&str, &[R])] = &[
            ("Summary", &[R::Overview]),
            ("Shielded Core", &[R::PrivacyPoolsV2, R::Railgun, R::Zcash]),
            (
                "Post-Quantum & Preview",
                &[R::PqaiEthereum, R::Tacit, R::Seal, R::Aztec, R::Zama],
            ),
            ("Fiat & Mixnet", &[R::Monerium, R::GnosisVpn]),
            ("Signer & DeFi", &[R::NativeSignerDefi]),
        ];
        v_flex()
            .id("private-rail-sidebar")
            .w(px(164.))
            .flex_shrink_0()
            .h_full()
            .p_2()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .overflow_y_scroll()
            .children(GROUPS.iter().flat_map(|(grp, rails)| {
                let mut els: Vec<AnyElement> = vec![
                    div()
                        .px_2()
                        .pt_2()
                        .pb_0p5()
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground)
                        .child(*grp)
                        .into_any_element(),
                ];
                for &rail in *rails {
                    els.push(
                        choice_btn(
                            format!("private-rail-nav-{}", rail.key()),
                            rail.spec().short_label,
                            active == rail,
                            cx.listener(move |this, _, window, cx| {
                                this.switch_private_rail(rail, window, cx);
                            }),
                        )
                        .w_full()
                        .into_any_element(),
                    );
                }
                els
            }))
    }

    pub(super) fn render_shared_toolbar(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        posture: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (pill_text, pill_tone) = if sess.offline_session_enforced {
            ("Offline Session", PrivacyBadgeTone::LocalOnly)
        } else if sess.security_profile == SecurityProfile::LocalOnly {
            ("Local Only · Teardown", PrivacyBadgeTone::LocalOnly)
        } else if sess.locked {
            ("Locked", PrivacyBadgeTone::Caution)
        } else {
            match st.active_rail.spec().transport_policy {
                PrivateTransportPolicy::MandatoryTor if sess.tor_available => {
                    ("Private Funds Tor", PrivacyBadgeTone::AnonymousTor)
                }
                PrivateTransportPolicy::MandatoryTor => ("Tor Required", PrivacyBadgeTone::Caution),
                PrivateTransportPolicy::HoprMixnetIndependent => {
                    if sess.security_profile == SecurityProfile::PrivateCloud {
                        ("HOPR Mixnet", PrivacyBadgeTone::PrivateCloud)
                    } else {
                        ("All Modes Required", PrivacyBadgeTone::Caution)
                    }
                }
                PrivateTransportPolicy::AllModesOnly => {
                    ("All Modes Policy", PrivacyBadgeTone::PrivateCloud)
                }
                PrivateTransportPolicy::OfflineDevnetPreview => {
                    ("Offline Devnet", PrivacyBadgeTone::Neutral)
                }
            }
        };
        let modal_btns = [
            (
                "private-open-clearsign",
                "Clear-Sign",
                ActivePrivateModal::ClearSign,
            ),
            (
                "private-open-hardware",
                "Hardware",
                ActivePrivateModal::HardwareSigner,
            ),
            (
                "private-open-allowances",
                "Allowances",
                ActivePrivateModal::AllowanceManager,
            ),
            (
                "private-open-audit",
                "Audit",
                ActivePrivateModal::PrivacyAudit,
            ),
        ]
        .into_iter()
        .map(|(id, lbl, m)| {
            act_btn(
                id,
                lbl,
                Btn::Ghost,
                cx.listener(move |this, _, window, cx| {
                    let wid = this.window_id.clone();
                    update_window_state(cx, &wid, |s| s.active_modal = m);
                    if m == ActivePrivateModal::ClearSign {
                        ensure_window_inputs(window, cx, &wid);
                    }
                    cx.notify();
                }),
            )
        });

        col()
            .id("private-shared-toolbar")
            .child(
                wrap_bar()
                    .justify_between()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(act_btn(
                                "private-toggle-sidebar",
                                pick(st.rail_sidebar_open, "Hide Rails", "Rails (11)"),
                                Btn::Ghost,
                                cx.listener(|this, _, window, cx| {
                                    let wid = this.window_id.clone();
                                    update_window_state(cx, &wid, |s| {
                                        s.rail_sidebar_open = !s.rail_sidebar_open;
                                    });
                                    ensure_window_inputs(window, cx, &wid);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(st.active_rail.spec().title),
                            )
                            .child(privacy_pill(pill_text, pill_tone, cx)),
                    )
                    .child(
                        row_wrap()
                            .flex_shrink_0()
                            .child(act_btn(
                                "private-toggle-shield",
                                pick(st.privacy_shield_hidden, "Show Balances", "Hide Balances"),
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.pf_update(cx, |s| {
                                        s.privacy_shield_hidden = !s.privacy_shield_hidden
                                    });
                                }),
                            ))
                            .children(modal_btns)
                            .child(act_btn(
                                "private-lock-wipe",
                                "Lock & Wipe",
                                Btn::Danger,
                                cx.listener(|this, _, _, cx| this.lock_and_wipe_private_funds(cx)),
                            )),
                    ),
            )
            .when(!st.rail_sidebar_open, |el| {
                el.child(h_flex().w_full().gap_1().flex_wrap().children(
                    PrivateFundsRailId::ALL.iter().copied().map(|r| {
                        choice_btn(
                            format!("private-compact-{}", r.key()),
                            r.spec().short_label,
                            r == st.active_rail,
                            cx.listener(move |this, _, window, cx| {
                                this.switch_private_rail(r, window, cx);
                            }),
                        )
                    }),
                ))
            })
            .child(self.render_posture_banner(sess, posture, cx))
    }

    fn render_posture_banner(
        &self,
        sess: &AppSession,
        posture: &PrivateFundsPostureDecision,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tone = if posture.requires_hard_teardown {
            NoticeTone::ErrorRed
        } else if sess.locked || !posture.network_allowed {
            NoticeTone::SecurityOrange
        } else if posture.uses_private_funds_tor {
            NoticeTone::LiveGreen
        } else {
            NoticeTone::InfoBlue
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .child(notice_banner(
                tone,
                posture.headline.clone(),
                Some(posture.detail.clone().into()),
                cx,
            ))
            .when(sess.locked, |el| {
                el.child(
                    wrap_bar()
                        .child(act_btn(
                            "private-unlock-fresh",
                            "Unlock with Fresh Owner Presence",
                            Btn::Primary,
                            cx.listener(|this, _, _, cx| {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::UnlockWithFreshPresence,
                                );
                                this.refresh_all_stores(cx);
                                cx.notify();
                            }),
                        ))
                        .child(quiet_value(
                            "Read-only specs stay visible while keys remain sealed.",
                            cx,
                        )),
                )
            })
            .when(
                !sess.locked
                    && !sess.offline_session_enforced
                    && sess.security_profile != SecurityProfile::LocalOnly
                    && !sess.tor_available,
                |el| {
                    el.child(act_btn(
                        "private-start-tor",
                        "Start Private Funds Tor Circuit",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| {
                            let _ = this.service.handle_lifecycle_event(
                                LifecycleEvent::TorAvailabilityChanged(true),
                            );
                            this.refresh_all_stores(cx);
                            cx.notify();
                        }),
                    ))
                },
            )
    }

    pub(super) fn render_virtualized_rail_rows(
        &self,
        st: &PrivateFundsUiState,
        heading: &'static str,
        empty_message: &'static str,
        rows: Vec<PrivateListRow>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total = rows.len();
        let show_filter = total > 5 || !st.filter_query.is_empty();
        let list_rows = Arc::new(rows);
        let weak_self = cx.weak_entity();
        let active_rail = st.active_rail;

        let list_body: AnyElement = if total == 0 {
            let sub: SharedString = if st.filter_query.is_empty() {
                "Attach verified custody sidecar or switch Dev /break-ui mode to inspect stress rows."
                    .into()
            } else {
                format!("No entries match \"{}\".", st.filter_query).into()
            };
            notice_banner(NoticeTone::Neutral, empty_message, Some(sub), cx).into_any_element()
        } else {
            virtual_list_frame(
                format!("private-vframe-{}", active_rail.key()),
                264.0,
                uniform_list(
                    format!("private-vlist-{}", active_rail.key()),
                    total,
                    move |range, _, cx| {
                        range
                            .map(|idx| {
                                let row = &list_rows[idx];
                                let (pay, weak) = (row.action_payload.clone(), weak_self.clone());
                                let right = h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .max_w(px(124.))
                                            .overflow_hidden()
                                            .items_end()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .whitespace_nowrap()
                                                    .child(end_truncate(&row.trailing_value, 20)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .whitespace_nowrap()
                                                    .text_color(rgb(row
                                                        .status_tone
                                                        .border_hex(cx.theme().is_dark())))
                                                    .child(row.status_label.clone()),
                                            ),
                                    )
                                    .when_some(row.action_label, |el, lbl| {
                                        let p = pay.unwrap_or_default();
                                        el.child(act_btn(
                                            format!("pf-vrow-act-{}-{idx}", active_rail.key()),
                                            lbl,
                                            Btn::Ghost,
                                            move |_, window, cx| {
                                                let p_c = p.clone();
                                                let _ = weak.update(cx, |this, cx| {
                                                    this.handle_rail_row_action(
                                                        active_rail,
                                                        lbl,
                                                        &p_c,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            },
                                        ))
                                    });
                                vlist_row(
                                    format!("pf-vrow-{}-{idx}", row.id),
                                    66.0,
                                    cx.theme().border,
                                    end_truncate(&row.primary, 36),
                                    Some(end_truncate(&row.secondary, 58).into()),
                                    right,
                                    cx,
                                )
                            })
                            .collect()
                    },
                )
                .track_scroll(&st.rail_list_scroll)
                .size_full(),
                cx,
            )
            .into_any_element()
        };

        let filter_ctrl = show_filter.then(|| {
            row_wrap()
                .child(if let Some(ref inp) = st.inputs {
                    div()
                        .w(px(196.))
                        .child(Input::new(&inp.filter).id("pf-row-filter-input"))
                        .into_any_element()
                } else {
                    act_btn(
                        "pf-init-filter",
                        "Filter…",
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            let wid = this.window_id.clone();
                            ensure_window_inputs(window, cx, &wid);
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                })
                .when(!st.filter_query.is_empty(), |r| {
                    r.child(act_btn(
                        "pf-clear-filter",
                        "Clear",
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            let ent = with_window_state(cx, &this.window_id, |s| {
                                s.filter_query.clear();
                                s.inputs.as_ref().map(|i| i.filter.clone())
                            });
                            if let Some(e) = ent {
                                e.update(cx, |i, cx| i.set_value(String::new(), window, cx));
                            }
                            cx.notify();
                        }),
                    ))
                })
                .into_any_element()
        });

        col()
            .child(header_bar(
                format!("{heading} ({})", human_plural(total, "entry", "entries")),
                None,
                filter_ctrl,
                cx,
            ))
            .child(list_body)
    }
}
