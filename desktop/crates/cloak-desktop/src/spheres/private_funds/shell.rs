//! ONE shared schema-driven `PrivateRailShell` powered by `cloak-ui-kit` primitives.

use std::sync::Arc;

use cloak_core::security_profile::SecurityProfile;
use cloak_core::tor::locate_tor_binary;
use cloak_desktop_service::LifecycleEvent;
use cloak_desktop_service::domains::wallet_review::custody_bridge::probe_private_funds_tor_socks;
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    PrivateFundsPostureDecision, PrivateFundsRailId, PrivateTransportPolicy,
};
use cloak_ui_kit::{
    BrandLogo, Btn, LucideIcon, NoticeTone, PrivacyBadgeTone, act_btn, banner, brand_logo, btn,
    choice_btn, choice_strip, col, end_truncate, header_bar, human_plural, kv_group,
    list_or_notice, lucide_icon, pick, privacy_pill, quiet_value, row_sub, row_wrap, scroll_pane,
    section_heading_sm, section_heading_xs, sidebar_rail, virtual_list_frame, vlist_row, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn private_rail_mark(rail: PrivateFundsRailId, size_px: f32, cx: &App) -> AnyElement {
    let is_dark = cx.theme().is_dark();
    use PrivateFundsRailId as R;
    match rail {
        R::Overview => lucide_icon(LucideIcon::LayoutGrid, size_px).into_any_element(),
        R::PrivacyPoolsV2 => brand_logo(BrandLogo::PrivacyPools, size_px, is_dark),
        R::Railgun => brand_logo(BrandLogo::Railgun, size_px, is_dark),
        R::Zcash => brand_logo(BrandLogo::Zcash, size_px, is_dark),
        R::PqaiEthereum => lucide_icon(LucideIcon::Atom, size_px).into_any_element(),
        R::Tacit => brand_logo(BrandLogo::Tacit, size_px, is_dark),
        R::Seal => brand_logo(BrandLogo::Seal, size_px, is_dark),
        R::Aztec => brand_logo(BrandLogo::Aztec, size_px, is_dark),
        R::Zama => lucide_icon(LucideIcon::FileLock, size_px).into_any_element(),
        R::Monerium => lucide_icon(LucideIcon::Landmark, size_px).into_any_element(),
        R::GnosisVpn => lucide_icon(LucideIcon::ShieldCheck, size_px).into_any_element(),
        R::NativeSignerDefi => lucide_icon(LucideIcon::KeyRound, size_px).into_any_element(),
    }
}

fn private_rail_is_pinned(
    rail: PrivateFundsRailId,
    pinned: &std::collections::BTreeSet<String>,
) -> bool {
    let key = rail.key();
    pinned.iter().any(|p| {
        let low = p.to_ascii_lowercase();
        low == key
            || low.ends_with(&format!(".{key}"))
            || low.ends_with(&format!(":{key}"))
            || low.ends_with(&format!("/{key}"))
    })
}

use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;

use super::models::PrivateListRow;
use super::state::{
    ActivePrivateModal, PrivateFundsUiState, ensure_window_inputs,
    scrub_owned_clipboard_if_matching, update_window_state, with_window_state,
};

pub(super) fn pf_row(
    title: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &App,
) -> AnyElement {
    row_sub(title, sub, right, cx)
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
    /// Navigates back to `PrivateFundsRailId::Overview` when viewing an individual rail (`⌘[`).
    pub(crate) fn private_funds_back_to_overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let on_rail = with_window_state(cx, &self.window_id, |s| {
            s.terms_accepted && s.active_rail != PrivateFundsRailId::Overview
        });
        if !on_rail {
            return false;
        }
        self.evict_private_funds_qr_slot(cx);
        let wid = self.window_id.clone();
        scrub_owned_clipboard_if_matching(cx, &wid, None, &self.service);
        self.service
            .teardown_custody_sidecars("Returned to Private Funds Overview");
        self.switch_private_rail(PrivateFundsRailId::Overview, window, cx);
        true
    }

    /// Refreshes sidecar, daemon, and balance status across all 11 rails off the UI thread
    /// with strict generation and policy-epoch fencing.
    pub(super) fn pf_posture_stale(&self, sgen: u64, epoch: u64) -> bool {
        self.service.snapshot().map_or(true, |now| {
            now.locked
                || now.offline_session_enforced
                || now.security_profile == SecurityProfile::LocalOnly
                || now.service_generation != sgen
                || now.policy_epoch != epoch
        })
    }

    pub(super) fn refresh_private_rails_runtime_status(&self, cx: &mut Context<Self>) {
        let Ok(live) = self.service.snapshot() else {
            return;
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
        {
            let win_id = self.window_id.clone();
            with_window_state(cx, &win_id, |s| s.rails_status_gen = None);
            cx.notify();
            return;
        }
        let win_id = self.window_id.clone();
        let (ui_gen, seq) = with_window_state(cx, &win_id, |s| {
            let seq = s.next_async_seq();
            s.rails_status_gen = Some(seq);
            (s.ui_generation, seq)
        });
        let svc = self.service.clone();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        cx.spawn(async move |weak, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { svc.probe_all_private_rails_status() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.pf_posture_stale(sgen, epoch) {
                    with_window_state(cx, &win_id, |s| {
                        if s.rails_status_gen == Some(seq) {
                            s.rails_status_gen = None;
                        }
                    });
                    cx.notify();
                    return;
                }
                let applied = with_window_state(cx, &win_id, |s| {
                    if s.ui_generation != ui_gen || s.rails_status_gen != Some(seq) {
                        return false;
                    }
                    s.rails_status_gen = None;
                    s.apply_rails_runtime_status(status);
                    true
                });
                if applied {
                    cx.notify();
                }
            });
        })
        .detach();
    }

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
                .child(banner(
                    NoticeTone::SecurityOrange,
                    "Independent Private Funds Tor Policy & Hard Teardown",
                    "Private Funds enforces its own Tor policy separate from Cloud AI \
                     tokens, locks on leave or rail switch, and clears clipboard secrets.",
                    cx,
                ))
                .child(kv_group(
                    "private-terms-items",
                    [
                        (
                            "11 Unified Rails Across macOS, Windows & Linux",
                            "Privacy Pools v2, RAILGUN, Zcash, PQAI, Tacit, SEAL, Aztec/zkTLS, \
                             Zama, Monerium, Gnosis VPN, Signer & DeFi.",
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
                    act_btn(
                        "private-terms-accept",
                        "Accept & Open Private Funds",
                        Btn::Primary,
                        cx.listener(|this, _, window, cx| {
                            let wid = this.window_id.clone();
                            update_window_state(cx, &wid, |s| s.terms_accepted = true);
                            ensure_window_inputs(window, cx, &wid);
                            this.refresh_all_stores(cx);
                            this.refresh_private_rails_runtime_status(cx);
                            cx.notify();
                        }),
                    )
                    .small(),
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
        let pinned_apps = self.command_wheel_state(cx).pinned_sphere_apps;
        sidebar_rail("private-rail-sidebar", 180.0, cx).children(GROUPS.iter().flat_map(
            |(grp, rails)| {
                let mut els: Vec<AnyElement> = vec![
                    section_heading_xs(*grp)
                        .px_2()
                        .pt_2()
                        .pb_0p5()
                        .text_color(cx.theme().muted_foreground)
                        .into_any_element(),
                ];
                for &rail in *rails {
                    let selected = active == rail;
                    let pinned = private_rail_is_pinned(rail, &pinned_apps);
                    let mut b = Button::new(format!("private-rail-nav-{}", rail.key()))
                        .xsmall()
                        .w_full()
                        .justify_start()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let wid = this.window_id.clone();
                            let prev = with_window_state(cx, &wid, |s| s.active_rail);
                            if prev != rail {
                                scrub_owned_clipboard_if_matching(cx, &wid, None, &this.service);
                                this.service
                                    .teardown_custody_sidecars("Switched Private Funds rail");
                            }
                            this.switch_private_rail(rail, window, cx);
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1p5()
                                        .child(private_rail_mark(rail, 15.0, cx))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .font_medium()
                                                .truncate()
                                                .child(rail.spec().short_label),
                                        ),
                                )
                                .when(pinned, |row| {
                                    row.child(
                                        lucide_icon(LucideIcon::Pin, 11.0)
                                            .text_color(cx.theme().muted_foreground),
                                    )
                                }),
                        );
                    let active_variant = ButtonCustomVariant::new(cx)
                        .color(cx.theme().primary)
                        .foreground(cx.theme().foreground)
                        .hover(cx.theme().primary.opacity(0.22))
                        .active(cx.theme().primary.opacity(0.26));
                    b = if selected {
                        b.custom(active_variant)
                    } else {
                        b.ghost()
                    };
                    els.push(b.into_any_element());
                }
                els
            },
        ))
    }

    pub(super) fn render_shared_toolbar(
        &self,
        st: &PrivateFundsUiState,
        sess: &AppSession,
        posture: &PrivateFundsPostureDecision,
        show_sidebar: bool,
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
        let restricted = sess.locked
            || sess.offline_session_enforced
            || sess.security_profile == SecurityProfile::LocalOnly;
        if restricted {
            self.service
                .teardown_custody_sidecars("Private Funds posture restricted");
        }
        let needs_scrub = st.pending_clipboard_scrub
            || (st.owned_clipboard_digest.is_some()
                && (restricted || !self.service.has_owned_clipboard_secret()));
        if needs_scrub {
            let wid = self.window_id.clone();
            let svc = self.service.clone();
            cx.defer(move |cx| {
                scrub_owned_clipboard_if_matching(cx, &wid, None, &svc);
            });
        }
        if !st.rails_status_loaded && st.rails_status_gen.is_none() && !restricted {
            let wid = self.window_id.clone();
            let scheduled = with_window_state(cx, &wid, |s| {
                if s.rails_status_loaded || s.rails_status_gen.is_some() {
                    return false;
                }
                let seq = s.next_async_seq();
                s.rails_status_gen = Some(seq);
                true
            });
            if scheduled {
                let weak = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.refresh_private_rails_runtime_status(cx);
                    });
                });
            }
        }
        let modal_btns = [
            (
                "private-open-seed-recovery",
                "Vault & Seed",
                ActivePrivateModal::SeedRecovery,
            ),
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
                    ensure_window_inputs(window, cx, &wid);
                    let need_hw_scan = with_window_state(cx, &wid, |s| {
                        s.active_modal = m;
                        s.pending_modal_focus = m != ActivePrivateModal::None;
                        m == ActivePrivateModal::HardwareSigner && !s.hw_scanned_once
                    });
                    if need_hw_scan {
                        this.scan_hardware_devices_live(cx);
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
                        row_wrap()
                            .min_w_0()
                            .gap_2()
                            .child(
                                Button::new("private-toggle-sidebar")
                                    .xsmall()
                                    .ghost()
                                    .accessibility_label(pick(
                                        st.rail_sidebar_open,
                                        "Hide Private Funds rail sidebar",
                                        "Show Private Funds rail sidebar",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let wid = this.window_id.clone();
                                        update_window_state(cx, &wid, |s| {
                                            s.rail_sidebar_open = !s.rail_sidebar_open;
                                        });
                                        ensure_window_inputs(window, cx, &wid);
                                        cx.notify();
                                    }))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .child(lucide_icon(LucideIcon::PanelLeft, 13.0))
                                            .child(div().text_xs().font_medium().child(pick(
                                                st.rail_sidebar_open,
                                                "Hide Rails",
                                                "Rails (11)",
                                            ))),
                                    ),
                            )
                            .when(st.active_rail != PrivateFundsRailId::Overview, |el| {
                                el.child(
                                    Button::new("private-back-overview")
                                        .xsmall()
                                        .ghost()
                                        .accessibility_label("Return to Private Funds Overview")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let wid = this.window_id.clone();
                                            this.evict_private_funds_qr_slot(cx);
                                            scrub_owned_clipboard_if_matching(
                                                cx,
                                                &wid,
                                                None,
                                                &this.service,
                                            );
                                            this.service.teardown_custody_sidecars(
                                                "Returned to Private Funds Overview",
                                            );
                                            this.switch_private_rail(
                                                PrivateFundsRailId::Overview,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1()
                                                .child(lucide_icon(LucideIcon::ChevronLeft, 13.0))
                                                .child(
                                                    div().text_xs().font_medium().child("Overview"),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(private_rail_mark(st.active_rail, 16.0, cx))
                                    .child(section_heading_sm(st.active_rail.spec().title)),
                            )
                            .child(privacy_pill(pill_text, pill_tone, cx)),
                    )
                    .child(
                        row_wrap()
                            .min_w_0()
                            .max_w_full()
                            .child(act_btn(
                                "private-toggle-shield",
                                pick(st.privacy_shield_hidden, "Show Balances", "Hide Balances"),
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.evict_private_funds_qr_slot(cx);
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
                                cx.listener(|this, _, window, cx| {
                                    let wid = this.window_id.clone();
                                    this.evict_private_funds_qr_slot(cx);
                                    scrub_owned_clipboard_if_matching(
                                        cx,
                                        &wid,
                                        None,
                                        &this.service,
                                    );
                                    this.service
                                        .teardown_custody_sidecars("Private Funds Lock & Wipe");
                                    this.lock_and_wipe_private_funds(window, cx);
                                }),
                            )),
                    ),
            )
            .when(!show_sidebar, |el| {
                el.child(h_flex().w_full().gap_1().flex_wrap().children(
                    PrivateFundsRailId::ALL.iter().copied().map(|r| {
                        choice_btn(
                            format!("private-compact-{}", r.key()),
                            r.spec().short_label,
                            r == st.active_rail,
                            cx.listener(move |this, _, window, cx| {
                                let wid = this.window_id.clone();
                                let prev = with_window_state(cx, &wid, |s| s.active_rail);
                                if prev != r {
                                    scrub_owned_clipboard_if_matching(
                                        cx,
                                        &wid,
                                        None,
                                        &this.service,
                                    );
                                    this.service
                                        .teardown_custody_sidecars("Switched Private Funds rail");
                                }
                                this.switch_private_rail(r, window, cx);
                            }),
                        )
                    }),
                ))
            })
            .child(self.render_posture_banner(st, sess, posture, cx))
    }

    pub(super) fn request_private_funds_unlock(&mut self, cx: &mut Context<Self>) {
        self.request_verified_unlock(cx);
        let sess = self.session.read(cx).clone();
        if !sess.locked {
            self.funds.update(cx, |f, _| f.deactivated_message = None);
            self.pf_update(cx, |s| {
                s.clear_sign_acks.clear();
                s.staged_effect = None;
                s.status_banner = None;
                s.error_banner = None;
                s.mark_session_synced(&sess);
            });
            self.refresh_private_rails_runtime_status(cx);
        }
    }

    pub(super) fn probe_private_funds_tor_circuit(&mut self, cx: &mut Context<Self>) {
        let live = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.pf_update(cx, |s| {
                    s.set_error(format!("Cannot inspect Private Funds session: {err}"));
                });
                return;
            }
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
        {
            self.service
                .teardown_custody_sidecars("Private Funds Tor probe blocked");
            self.pf_update(cx, |s| {
                s.set_error(
                    "Private Funds Tor probe blocked while locked, Offline Session, or Local only.",
                );
            });
            return;
        }
        let win_id = self.window_id.clone();
        let probe_gen = with_window_state(cx, &win_id, |s| {
            let g = s.bump_generation();
            s.tor_probe_gen = Some(g);
            s.set_status("Probing local Private Funds Tor SOCKS5 circuit…");
            g
        });
        cx.notify();
        let data_dir = self.service.data_dir();
        let sgen = live.service_generation;
        let epoch = live.policy_epoch;
        cx.spawn(async move |weak, cx| {
            let (endpoint, tor_bin_found) = cx
                .background_executor()
                .spawn(async move {
                    (
                        probe_private_funds_tor_socks(&data_dir),
                        locate_tor_binary().is_some(),
                    )
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let Ok(now) = this.service.snapshot() else {
                    return;
                };
                let still_valid = !now.locked
                    && !now.offline_session_enforced
                    && now.security_profile != SecurityProfile::LocalOnly
                    && now.service_generation == sgen
                    && now.policy_epoch == epoch
                    && with_window_state(cx, &win_id, |s| {
                        s.ui_generation == probe_gen && s.tor_probe_gen == Some(probe_gen)
                    });
                if !still_valid {
                    return;
                }
                match endpoint {
                    Some(ep) => {
                        this.service
                            .record_private_funds_tor_endpoint(Some(ep.clone()));
                        let _ = this
                            .service
                            .handle_lifecycle_event(LifecycleEvent::TorAvailabilityChanged(true));
                        this.refresh_all_stores(cx);
                        this.pf_update(cx, |s| {
                            s.tor_probe_gen = None;
                            s.set_status(format!("Verified live Private Funds Tor SOCKS5 ({ep})."));
                        });
                        this.refresh_private_rails_runtime_status(cx);
                    }
                    None => {
                        this.service.record_private_funds_tor_endpoint(None);
                        if now.tor_available {
                            let _ = this.service.handle_lifecycle_event(
                                LifecycleEvent::TorAvailabilityChanged(false),
                            );
                            this.refresh_all_stores(cx);
                        }
                        let hint = if tor_bin_found {
                            "Managed Tor binary is installed, but no live SOCKS5 circuit answered \
                             on the managed Unix socket, CLOAK_TOR_SOCKS_PORT, or 127.0.0.1:9050/9150. \
                             Start Cloak's Tor daemon and retry; clearnet fallback stays blocked."
                        } else {
                            "No reachable local Tor SOCKS5 circuit found (and no bundled Tor binary \
                             detected). Start a local Tor SOCKS5 daemon or reinstall Cloak's Tor \
                             runtime; clearnet fallback stays blocked."
                        };
                        this.pf_update(cx, |s| {
                            s.tor_probe_gen = None;
                            s.set_error(hint);
                        });
                    }
                }
            });
        })
        .detach();
    }

    fn render_posture_banner(
        &self,
        st: &PrivateFundsUiState,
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
        let probing = st.tor_probe_gen.is_some();
        col()
            .gap_1p5()
            .child(banner(
                tone,
                posture.headline.clone(),
                posture.detail.clone(),
                cx,
            ))
            .when(sess.locked, |el| {
                el.child(
                    wrap_bar()
                        .child(btn(
                            "private-unlock-fresh",
                            pick(
                                sess.os_auth_in_progress,
                                "Waiting for Owner Presence…",
                                "Unlock with Fresh Owner Presence",
                            ),
                            Btn::Primary,
                            sess.os_auth_in_progress,
                            cx.listener(|this, _, _, cx| {
                                this.request_private_funds_unlock(cx);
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
                    el.child(btn(
                        "private-start-tor",
                        pick(
                            probing,
                            "Probing Tor Circuit…",
                            "Verify Private Funds Tor Circuit",
                        ),
                        Btn::Primary,
                        probing,
                        cx.listener(|this, _, _, cx| {
                            this.probe_private_funds_tor_circuit(cx);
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

        let empty_sub: SharedString = if st.filter_query.is_empty() {
            "Attach a verified custody sidecar to inspect live entries.".into()
        } else {
            format!("No entries match \"{}\".", st.filter_query).into()
        };
        let list_body = list_or_notice(total == 0, empty_message, empty_sub, cx, |cx| {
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
                                    .min_w_0()
                                    .flex_wrap()
                                    .justify_end()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .max_w(px(156.))
                                            .overflow_hidden()
                                            .items_end()
                                            .gap_0p5()
                                            .child(
                                                section_heading_xs(end_truncate(
                                                    &row.trailing_value,
                                                    22,
                                                ))
                                                .whitespace_nowrap(),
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
        });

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
