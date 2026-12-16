//! ONE shared schema-driven `PrivateRailShell` + reusable Apple Settings UI combinators
//! (`grouped_rows`, `pf_row`, `choice_bar`, `input_strip`, shared `uniform_list`, Terms Gate, Toolbar).

use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    PrivateFundsPostureDecision, PrivateFundsRailId, PrivateTransportPolicy,
};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, PrivacyBadgeTone, end_truncate, human_plural, notice_banner,
    privacy_pill, quiet_value, row_divider, section_header, settings_group,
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

/// Builds a grouped Apple Settings card automatically interleaving hairline `row_divider`s.
pub(super) fn grouped_rows(
    id: impl Into<ElementId>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let mut g = settings_group(id, cx);
    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            g = g.child(row_divider(cx));
        }
        g = g.child(row);
    }
    g
}

/// 320px-safe Apple Settings row: wraps its trailing control cleanly instead of clipping off-screen.
pub(super) fn pf_row(
    title: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &App,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_2()
        .flex_wrap()
        .items_start()
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .min_w(px(140.))
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(sub.into()),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(right),
        )
        .into_any_element()
}

/// Renders a wrap-safe segmented choice strip updating a field in per-window `PrivateFundsUiState`.
pub(super) fn choice_bar<T: Copy + PartialEq + 'static>(
    prefix: &'static str,
    active: T,
    options: &[(T, &'static str)],
    win_id: &str,
    apply: fn(&mut PrivateFundsUiState, T),
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    let wid = win_id.to_owned();
    h_flex()
        .gap_1p5()
        .flex_wrap()
        .children(options.iter().enumerate().map(|(i, &(val, lbl))| {
            let w = wid.clone();
            let mut b = Button::new(format!("{prefix}-{i}"))
                .xsmall()
                .label(lbl)
                .on_click(cx.listener(move |_, _, _, cx| {
                    update_window_state(cx, &w, |s| apply(s, val));
                    cx.notify();
                }));
            b = if active == val {
                b.primary()
            } else {
                b.ghost()
            };
            b
        }))
}

/// Full-width wrap-safe input strip placed as its own row inside `grouped_rows` (320px safe).
pub(super) fn input_strip(content: impl IntoElement) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2()
        .gap_2()
        .flex_wrap()
        .items_center()
        .child(content)
        .into_any_element()
}

impl WorkspaceWindow {
    pub(super) fn render_terms_gate(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = self.window_id.clone();
        v_flex()
            .id("private-funds-terms-gate")
            .size_full()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(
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
                    .child(grouped_rows(
                        "private-terms-items",
                        vec![
                            pf_row(
                                "11 Unified Rails Across macOS, Windows & Linux",
                                concat!(
                                    "Privacy Pools v2, RAILGUN, Zcash, PQAI, Tacit, SEAL, ",
                                    "Aztec/zkTLS, Zama, Monerium, Gnosis VPN, Signer & DeFi."
                                ),
                                quiet_value("Self-custodial", cx),
                                cx,
                            ),
                            pf_row(
                                "Preview & Mainnet Guards",
                                "PQAI, SEAL, Aztec, Zama, and Zcash stay locked off mainnet; Monerium defaults to Sandbox.",
                                quiet_value("Enforced", cx),
                                cx,
                            ),
                            pf_row(
                                "Honest Plan vs Execute Separation",
                                "Every transfer, revoke, or Safe batch binds an RFC 8785 JCS digest and ApprovalBindingV3.",
                                quiet_value("ERC-7730", cx),
                                cx,
                            ),
                        ],
                        cx,
                    ))
                    .child(
                        Button::new("private-terms-accept")
                            .small()
                            .primary()
                            .label("Accept & Open Private Funds")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                update_window_state(cx, &win_id, |s| s.terms_accepted = true);
                                ensure_window_inputs(window, cx, &win_id);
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
        const GROUPS: &[(&str, &[PrivateFundsRailId])] = &[
            ("Summary", &[PrivateFundsRailId::Overview]),
            (
                "Shielded Core",
                &[
                    PrivateFundsRailId::PrivacyPoolsV2,
                    PrivateFundsRailId::Railgun,
                    PrivateFundsRailId::Zcash,
                ],
            ),
            (
                "Post-Quantum & Preview",
                &[
                    PrivateFundsRailId::PqaiEthereum,
                    PrivateFundsRailId::Tacit,
                    PrivateFundsRailId::Seal,
                    PrivateFundsRailId::Aztec,
                    PrivateFundsRailId::Zama,
                ],
            ),
            (
                "Fiat & Mixnet",
                &[PrivateFundsRailId::Monerium, PrivateFundsRailId::GnosisVpn],
            ),
            ("Signer & DeFi", &[PrivateFundsRailId::NativeSignerDefi]),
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
                let mut els: Vec<AnyElement> = Vec::with_capacity(rails.len() + 1);
                els.push(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_0p5()
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground)
                        .child(*grp)
                        .into_any_element(),
                );
                for &rail in *rails {
                    let mut b = Button::new(format!("private-rail-nav-{}", rail.key()))
                        .xsmall()
                        .w_full()
                        .label(rail.spec().short_label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.switch_private_rail(rail, window, cx);
                        }));
                    b = if active == rail {
                        b.primary()
                    } else {
                        b.ghost()
                    };
                    els.push(b.into_any_element());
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
        let win_id = self.window_id.clone();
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
        let modal_btn =
            |id: &'static str, lbl: &'static str, m: ActivePrivateModal, cx: &mut Context<Self>| {
                let wid = win_id.clone();
                Button::new(id)
                    .xsmall()
                    .ghost()
                    .label(lbl)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        update_window_state(cx, &wid, |s| s.active_modal = m);
                        if m == ActivePrivateModal::ClearSign {
                            ensure_window_inputs(window, cx, &wid);
                        }
                        cx.notify();
                    }))
            };
        let wid_side = win_id.clone();
        let wid_sh = win_id.clone();

        v_flex()
            .id("private-shared-toolbar")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Button::new("private-toggle-sidebar")
                                    .xsmall()
                                    .ghost()
                                    .label(if st.rail_sidebar_open {
                                        "Hide Rails"
                                    } else {
                                        "Rails (11)"
                                    })
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        update_window_state(cx, &wid_side, |s| {
                                            s.rail_sidebar_open = !s.rail_sidebar_open;
                                        });
                                        ensure_window_inputs(window, cx, &wid_side);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(st.active_rail.spec().title),
                            )
                            .child(privacy_pill(pill_text, pill_tone, cx)),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Button::new("private-toggle-shield")
                                    .xsmall()
                                    .ghost()
                                    .label(if st.privacy_shield_hidden {
                                        "Show Balances"
                                    } else {
                                        "Hide Balances"
                                    })
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        update_window_state(cx, &wid_sh, |s| {
                                            s.privacy_shield_hidden = !s.privacy_shield_hidden;
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(modal_btn(
                                "private-open-clearsign",
                                "Clear-Sign",
                                ActivePrivateModal::ClearSign,
                                cx,
                            ))
                            .child(modal_btn(
                                "private-open-hardware",
                                "Hardware",
                                ActivePrivateModal::HardwareSigner,
                                cx,
                            ))
                            .child(modal_btn(
                                "private-open-allowances",
                                "Allowances",
                                ActivePrivateModal::AllowanceManager,
                                cx,
                            ))
                            .child(modal_btn(
                                "private-open-audit",
                                "Audit",
                                ActivePrivateModal::PrivacyAudit,
                                cx,
                            ))
                            .child(
                                Button::new("private-lock-wipe")
                                    .xsmall()
                                    .danger()
                                    .label("Lock & Wipe")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.lock_and_wipe_private_funds(cx);
                                    })),
                            ),
                    ),
            )
            .when(!st.rail_sidebar_open, |el| {
                el.child(h_flex().w_full().gap_1().flex_wrap().children(
                    PrivateFundsRailId::ALL.iter().copied().map(|r| {
                        let mut b = Button::new(format!("private-compact-{}", r.key()))
                            .xsmall()
                            .label(r.spec().short_label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.switch_private_rail(r, window, cx);
                            }));
                        b = if r == st.active_rail {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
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
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            Button::new("private-unlock-fresh")
                                .xsmall()
                                .primary()
                                .label("Unlock with Fresh Owner Presence")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.service.handle_lifecycle_event(
                                        LifecycleEvent::UnlockWithFreshPresence,
                                    );
                                    this.refresh_all_stores(cx);
                                    cx.notify();
                                })),
                        )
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
                    el.child(
                        Button::new("private-start-tor")
                            .xsmall()
                            .primary()
                            .label("Start Private Funds Tor Circuit")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.service.handle_lifecycle_event(
                                    LifecycleEvent::TorAvailabilityChanged(true),
                                );
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                    )
                },
            )
    }

    /// ONE virtualized `uniform_list` shared across all 11 rails (zero pagination footers).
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
        let rows_arc = Arc::new(rows);
        let weak_self = cx.weak_entity();
        let win_id = self.window_id.clone();
        let active_rail = st.active_rail;

        let list_body: AnyElement = if total == 0 {
            notice_banner(
                NoticeTone::Neutral,
                empty_message,
                Some(if st.filter_query.is_empty() {
                    "Attach verified custody sidecar or switch Dev /break-ui mode to inspect stress rows."
                        .into()
                } else {
                    format!("No entries match \"{}\".", st.filter_query).into()
                }),
                cx,
            )
            .into_any_element()
        } else {
            let list_rows = Arc::clone(&rows_arc);
            div()
                .w_full()
                .rounded(px(10.))
                .bg(cx.theme().secondary)
                .border_1()
                .border_color(cx.theme().border)
                .overflow_hidden()
                .child(
                    uniform_list(
                        format!("private-vlist-{}", active_rail.key()),
                        total,
                        move |range, _, cx| {
                            range
                                .map(|idx| {
                                    let row = &list_rows[idx];
                                    let payload = row.action_payload.clone();
                                    let action_lbl = row.action_label;
                                    let weak = weak_self.clone();
                                    h_flex()
                                        .id(format!("pf-vrow-{}-{idx}", row.id))
                                        .w_full()
                                        .min_w_0()
                                        .h(px(66.))
                                        .px_2p5()
                                        .gap_1p5()
                                        .items_center()
                                        .justify_between()
                                        .border_b_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_semibold()
                                                        .whitespace_nowrap()
                                                        .overflow_hidden()
                                                        .child(end_truncate(&row.primary, 36)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .whitespace_nowrap()
                                                        .overflow_hidden()
                                                        .child(end_truncate(&row.secondary, 58)),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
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
                                                                .child(end_truncate(
                                                                    &row.trailing_value,
                                                                    20,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .whitespace_nowrap()
                                                                .text_color(rgb(row
                                                                    .status_tone
                                                                    .border_hex(
                                                                        cx.theme().is_dark(),
                                                                    )))
                                                                .child(row.status_label.clone()),
                                                        ),
                                                )
                                                .when_some(action_lbl, |el, lbl| {
                                                    let pay = payload.unwrap_or_default();
                                                    el.child(
                                                        Button::new(format!(
                                                            "pf-vrow-act-{}-{idx}",
                                                            active_rail.key()
                                                        ))
                                                        .xsmall()
                                                        .ghost()
                                                        .label(lbl)
                                                        .on_click(move |_, window, cx| {
                                                            let p = pay.clone();
                                                            let _ = weak.update(cx, |this, cx| {
                                                                this.handle_rail_row_action(
                                                                    active_rail,
                                                                    lbl,
                                                                    &p,
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                    )
                                                }),
                                        )
                                })
                                .collect()
                        },
                    )
                    .track_scroll(&st.rail_list_scroll)
                    .h(px(264.))
                    .w_full(),
                )
                .into_any_element()
        };

        let wid_init = win_id.clone();
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .child(section_header(
                        format!("{heading} ({})", human_plural(total, "entry", "entries")),
                        None,
                        cx,
                    ))
                    .when(show_filter, |el| {
                        el.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .flex_wrap()
                                .child(if let Some(ref inp) = st.inputs {
                                    div()
                                        .w(px(196.))
                                        .child(Input::new(&inp.filter).id("pf-row-filter-input"))
                                        .into_any_element()
                                } else {
                                    Button::new("pf-init-filter")
                                        .xsmall()
                                        .ghost()
                                        .label("Filter…")
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            ensure_window_inputs(window, cx, &wid_init);
                                            cx.notify();
                                        }))
                                        .into_any_element()
                                })
                                .when(!st.filter_query.is_empty(), |r| {
                                    r.child(
                                        Button::new("pf-clear-filter")
                                            .xsmall()
                                            .ghost()
                                            .label("Clear")
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let ent = with_window_state(cx, &win_id, |s| {
                                                    s.filter_query.clear();
                                                    s.inputs.as_ref().map(|i| i.filter.clone())
                                                });
                                                if let Some(e) = ent {
                                                    e.update(cx, |i, cx| {
                                                        i.set_value(String::new(), window, cx)
                                                    });
                                                }
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                    }),
            )
            .child(list_body)
    }

    #[cfg(any(debug_assertions, test, feature = "fixture-pilot"))]
    pub(super) fn render_break_ui_bar(
        &self,
        active: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let win_id = self.window_id.clone();
        h_flex()
            .id("private-break-ui-bar")
            .w_full()
            .px_3()
            .py_1p5()
            .gap_1p5()
            .items_center()
            .justify_between()
            .flex_wrap()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(quiet_value("Dev /break-ui data boundary", cx))
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(BreakUiMode::ALL.iter().copied().map(|mode| {
                        let wid = win_id.clone();
                        let mut b = Button::new(format!("pf-{}", mode.id()))
                            .xsmall()
                            .label(mode.label())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                update_window_state(cx, &wid, |s| s.break_ui_mode = mode);
                                cx.notify();
                            }));
                        b = if active == mode {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
                    })),
            )
    }
}
