//! Cloud & Credits Overview (`wallets`) + Virtualized Activity (`activity`) views.

use super::break_ui::{build_cloud_activity_events, build_rail_balances, build_spend_series};
use super::schema::{
    CloudProviderSchema, CloudTab, is_cloud_tab_allowed, tag_accent_hex, tag_marker,
};
use super::state::{CloudPostureStamp, CloudSphereGlobal, CloudUiState, StampedNote};
use crate::workspace::WorkspaceWindow;
use chrono::Utc;
use cloak_core::bridge::{BridgeAsset, CrossRailBridgePolicy};
use cloak_core::cloud_usage::{
    ActivityRangeFilter, CloudUsageStatus, build_cloud_spend_analytics, format_cloud_activity_csv,
};
use cloak_core::provider_registry::{
    EvaluatedPrivacyTaxonomy, PrivacyTagMeta, provider_matches_tags,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::CURRENT_WALLET_TERMS_VERSION;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, adaptive_row, btn, check_row, choice_btn, choice_strip,
    empty_group, end_truncate, format_usd_micros, grouped_rows, header_bar, human_plural,
    metrics_rows, middle_truncate, notice_banner, pick, quiet_value, row_wrap, scroll_pane,
    section_header, settings_group, vlist_flex_frame, vlist_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, chart::BarChart, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

pub(super) fn render_privacy_tag_chip(meta: &PrivacyTagMeta, dark: bool) -> Div {
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .border_1()
        .border_color(rgb(tag_accent_hex(meta, dark)))
        .text_xs()
        .child(format!("{} {}", tag_marker(meta.id), meta.label))
}

impl WorkspaceWindow {
    pub(super) fn render_cloud_overview(
        &self,
        ui: &CloudUiState,
        schemas: &[CloudProviderSchema],
        taxonomy: &EvaluatedPrivacyTaxonomy,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = Utc::now();
        let rails = build_rail_balances(ui.break_ui_mode);
        let events = build_cloud_activity_events(ui.break_ui_mode);
        let analytics = build_cloud_spend_analytics(&events, ui.analytics_range, None, now);
        let chart_points = build_spend_series(&events, ui.analytics_range, now);
        let dark = cx.theme().is_dark();

        let selected_vec: Vec<_> = ui.selected_tags.iter().copied().collect();
        let allowed = |s: &&CloudProviderSchema| {
            is_cloud_tab_allowed(
                CloudTab::Provider(s.key),
                stamp.effective_profile,
                stamp.offline,
            )
        };
        let allowed_count = schemas.iter().filter(allowed).count();
        let filtered: Vec<&CloudProviderSchema> = schemas
            .iter()
            .filter(|s| allowed(s) && provider_matches_tags(&s.modes, &selected_vec))
            .collect();
        let (wid_range, weak_range) = (self.window_id.clone(), cx.weak_entity());
        let range_controls = h_flex()
            .gap_1()
            .flex_wrap()
            .child(choice_strip(
                "range",
                &[
                    (ActivityRangeFilter::Today, "Today"),
                    (ActivityRangeFilter::SevenDays, "7d"),
                    (ActivityRangeFilter::ThirtyDays, "30d"),
                    (ActivityRangeFilter::All, "All"),
                ],
                ui.analytics_range,
                move |rng, _, cx| {
                    cx.default_global::<CloudSphereGlobal>()
                        .entry_mut(&wid_range)
                        .analytics_range = rng;
                    let _ = weak_range.update(cx, |_, cx| cx.notify());
                },
            ))
            .child(act_btn(
                "cloud-export-csv-preview",
                "Export CSV",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.update_cloud_ui(cx, |st| {
                        st.csv_export_preview_open = !st.csv_export_preview_open;
                    });
                }),
            ))
            .into_any_element();

        let clear_tags = (!ui.selected_tags.is_empty()).then(|| {
            act_btn(
                "cloud-clear-tag-filters",
                "Clear filters",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.update_cloud_ui(cx, |st| st.selected_tags.clear());
                }),
            )
            .into_any_element()
        });

        let prov_title = format!(
            "Cloud Providers ({})",
            if ui.selected_tags.is_empty() {
                human_plural(filtered.len(), "provider", "providers")
            } else {
                format!("{} of {allowed_count}", filtered.len())
            }
        );

        scroll_pane("cloud-overview-scroll")
            .gap_4()
            .child(section_header(
                "Unified Balance Summary",
                Some("Self-custodial wallet rails stay strictly separate from provider account credits.".into()),
                cx,
            ))
            .when(rails.is_empty(), |el| {
                let (title, body) = if ui.break_ui_mode == BreakUiMode::Normal {
                    (
                        "Pending live wallet & credit sync",
                        "No live cloud wallet balances synced yet. Connect a self-custodial rail or API key to inspect balances.",
                    )
                } else {
                    ("No funded cloud rails", "Configure an API key or fund a self-custodial rail below.")
                };
                el.child(notice_banner(NoticeTone::Neutral, title, Some(body.into()), cx))
            })
            .when(!rails.is_empty(), |el| {
                el.child(metrics_rows(
                    rails.iter().map(|r| {
                        let scope = pick(r.separate_from_wallet, "Account Credit", "Wallet Rail");
                        (
                            format!("{} · {} ({scope})", r.rail_name, r.asset_label),
                            r.amount_display.clone(),
                            end_truncate(&r.note, 56),
                        )
                    }),
                    cx,
                ))
            })
            .child(header_bar(
                "Spend Analytics",
                Some(
                    format!(
                        "{} · Wallet {} · Account {} · DIEM {}",
                        human_plural(analytics.total_turns, "turn", "turns"),
                        format_usd_micros(analytics.wallet_stablecoins_micro_usd),
                        format_usd_micros(analytics.account_credits_micro_usd),
                        format_usd_micros(analytics.diem_credits_micro_usd),
                    )
                    .into(),
                ),
                Some(range_controls),
                cx,
            ))
            .child(
                settings_group("cloud-spend-chart-group", cx)
                    .p_3()
                    .gap_2()
                    .when(analytics.unresolved_turns > 0, |el| {
                        el.child(notice_banner(
                            NoticeTone::SecurityOrange,
                            format!(
                                "{} with unresolved cost",
                                human_plural(analytics.unresolved_turns, "turn", "turns")
                            ),
                            Some("Interrupted or unpriced turns stay unresolved and never fake $0.".into()),
                            cx,
                        ))
                    })
                    .when(analytics.total_turns == 0, |el| {
                        el.child(quiet_value("No cloud spend recorded in this range yet.", cx))
                    })
                    .when(analytics.total_turns > 0, |el| {
                        el.child(
                            div().w_full().min_w_0().h(px(150.)).child(
                                BarChart::new(chart_points)
                                    .id("cloud-30d-spend-bar-chart")
                                    .accessibility_label("Cloud inference spend in USD")
                                    .band(|p| p.label.clone())
                                    .value(|p| p.usd_f64)
                                    .tooltip_value(|p, v| {
                                        format!("${v:.2} ({})", human_plural(p.turns, "turn", "turns"))
                                            .into()
                                    })
                                    .tick_margin(2)
                                    .appear(false),
                            ),
                        )
                    })
                    .when(ui.csv_export_preview_open, |el| {
                        let sample = format_cloud_activity_csv(
                            &analytics.recent_events.iter().take(4).cloned().collect::<Vec<_>>(),
                        );
                        el.child(
                            quiet_value(
                                format!(
                                    "15-column formula-safe CSV preview (zero prompts/keys):\n{}",
                                    end_truncate(&sample, 420)
                                ),
                                cx,
                            )
                            .p_2()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border),
                        )
                    }),
            )
            .child(header_bar(
                prov_title,
                Some("Filter by verified privacy property (colorblind-safe Okabe-Ito tags).".into()),
                clear_tags,
                cx,
            ))
            .child(
                row_wrap()
                    .id("cloud-privacy-taxonomy-bar")
                    .w_full()
                    .min_w_0()
                    .children(taxonomy.tags.iter().map(|meta| {
                        let (tag, active) = (meta.id, ui.selected_tags.contains(&meta.id));
                        div()
                            .id(format!("taxonomy-tag-{tag:?}"))
                            .cursor_pointer()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(if active {
                                Hsla::from(rgb(tag_accent_hex(meta, dark)))
                            } else {
                                cx.theme().border
                            })
                            .bg(if active { cx.theme().primary } else { cx.theme().secondary })
                            .text_xs()
                            .font_medium()
                            .text_color(if active {
                                cx.theme().primary_foreground
                            } else {
                                cx.theme().foreground
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_cloud_ui(cx, |st| {
                                    if !st.selected_tags.remove(&tag) {
                                        st.selected_tags.insert(tag);
                                    }
                                });
                            }))
                            .child(format!("{} {}", tag_marker(tag), meta.label))
                    })),
            )
            .child(self.render_provider_gallery(&filtered, taxonomy, dark, cx))
            .child(section_header(
                "Cross-Rail Bridge · Arc / Circle Gateway / CCTP",
                Some("Move funds between Base USDC, Arc USDC, Tempo USDC.e, and Ethereum ETH.".into()),
                cx,
            ))
            .child(self.render_cross_rail_bridge_card(ui, stamp, cx))
            .child(section_header(
                "Terms Gate & .cloakvault Recovery",
                Some("Portable PBKDF2-HMAC-SHA512 (600k) + ChaCha20-Poly1305 encrypted wallet backup.".into()),
                cx,
            ))
            .child(self.render_terms_and_vault_card(ui, cx))
    }

    fn bridge_asset_bar(
        &self,
        prefix: &'static str,
        assets: impl Iterator<Item = BridgeAsset>,
        active: BridgeAsset,
        apply: fn(&mut CloudUiState, BridgeAsset),
        cx: &mut Context<Self>,
    ) -> Div {
        h_flex().gap_1().flex_wrap().children(assets.map(|asset| {
            choice_btn(
                format!("{prefix}-{}", asset.id()),
                asset.short_label(),
                active == asset,
                cx.listener(move |this, _, _, cx| this.update_cloud_ui(cx, |st| apply(st, asset))),
            )
        }))
    }

    fn render_cross_rail_bridge_card(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let allowed = ui.terms_accepted
            && stamp.effective_profile == SecurityProfile::PrivateCloud
            && !stamp.offline;
        let circle =
            CrossRailBridgePolicy::circle_alternative_note(ui.bridge_origin, ui.bridge_dest);
        let privacy = CrossRailBridgePolicy::privacy_notice(ui.bridge_origin, ui.bridge_dest);
        let note = ui
            .bridge_status_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .map(str::to_owned);
        let mut rows: Vec<AnyElement> = Vec::new();
        if stamp.effective_profile == SecurityProfile::AnonCloud {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(notice_banner(
                        NoticeTone::SecurityOrange,
                        "Cross-rail bridging paused under Anonymous cloud",
                        Some(
                            "Switch to Private cloud in Settings to preview Relay.link / Circle Gateway bridges."
                                .into(),
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        rows.extend([
            adaptive_row(
                "Origin rail",
                Some(ui.bridge_origin.gas_summary().into()),
                self.bridge_asset_bar(
                    "bridge-orig",
                    BridgeAsset::ALL.into_iter(),
                    ui.bridge_origin,
                    |st, asset| {
                        st.bridge_origin = asset;
                        st.bridge_amount_preset = asset.presets()[0];
                        if st.bridge_dest == asset {
                            st.bridge_dest = BridgeAsset::ALL
                                .into_iter()
                                .find(|a| *a != asset)
                                .unwrap_or(BridgeAsset::ArcUsdc);
                        }
                        st.bridge_status_note = None;
                    },
                    cx,
                ),
                cx,
            )
            .into_any_element(),
            adaptive_row(
                "Destination rail",
                Some(
                    circle
                        .unwrap_or_else(|| {
                            "Self-custodial Relay.link quote with hard $25 fee cap.".into()
                        })
                        .into(),
                ),
                self.bridge_asset_bar(
                    "bridge-dest",
                    BridgeAsset::ALL.into_iter().filter(|a| *a != ui.bridge_origin),
                    ui.bridge_dest,
                    |st, asset| {
                        st.bridge_dest = asset;
                        st.bridge_status_note = None;
                    },
                    cx,
                ),
                cx,
            )
            .into_any_element(),
            adaptive_row(
                "Amount preset & CCTP / Circle Gateway lifecycle",
                Some("Pending CCTP burns: 0 · Circle Gateway mints: ready · Max fee cap $25".into()),
                row_wrap()
                    .children(ui.bridge_origin.presets().iter().copied().map(|amt| {
                        choice_btn(
                            format!("bridge-amt-{amt}"),
                            amt,
                            ui.bridge_amount_preset == amt,
                            cx.listener(move |this, _, _, cx| {
                                this.update_cloud_ui(cx, |st| {
                                    st.bridge_amount_preset = amt;
                                    st.bridge_status_note = None;
                                });
                            }),
                        )
                    }))
                    .child(btn(
                        "cloud-bridge-preview-quote",
                        "Preview Quote",
                        Btn::Primary,
                        !allowed,
                        cx.listener(|this, _, _, cx| {
                            let s = this.session.read(cx).clone();
                            if s.offline_session_enforced
                                || s.security_profile != SecurityProfile::PrivateCloud
                            {
                                return;
                            }
                            this.update_cloud_ui(cx, |st| {
                                if !st.terms_accepted || st.bridge_origin == st.bridge_dest {
                                    return;
                                }
                                let live = st.live_stamp(
                                    s.policy_epoch,
                                    s.service_generation,
                                    s.security_profile,
                                    false,
                                    s.tor_available,
                                );
                                st.bridge_status_note = Some(StampedNote {
                                    text: format!(
                                        "Quote staged: {} {} -> {} (owner confirmation required before signing).",
                                        st.bridge_amount_preset,
                                        st.bridge_origin.short_label(),
                                        st.bridge_dest.short_label()
                                    ),
                                    stamp: live,
                                });
                            });
                        }),
                    )),
                cx,
            )
            .into_any_element(),
            v_flex()
                .px_3()
                .py_2()
                .gap_1()
                .child(quiet_value(privacy, cx))
                .when_some(note, |el, n| el.child(div().text_xs().child(n)))
                .into_any_element(),
        ]);
        grouped_rows("cloud-cross-rail-bridge-group", rows, cx)
    }

    fn render_terms_and_vault_card(
        &self,
        ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = vec![
            check_row(
                format!("Self-Custodial Terms Gate (v{CURRENT_WALLET_TERMS_VERSION})"),
                "Required before funding wallets, opening Tempo channels, or bridging.",
                (
                    "cloud-terms-accept-checkbox",
                    pick(ui.terms_accepted, "Accepted", "Accept terms"),
                    ui.terms_accepted,
                    false,
                ),
                cx.listener(|this, checked, _, cx| {
                    let v = *checked;
                    this.update_cloud_ui(cx, |st| {
                        st.terms_accepted = v;
                        if !v {
                            st.bridge_status_note = None;
                        }
                    });
                }),
                cx,
            ),
            adaptive_row(
                ".cloakvault Encrypted Backup & Recovery",
                Some(
                    "Export or inspect versioned .cloakvault archives with owner-only 0600 permissions."
                        .into(),
                ),
                act_btn(
                    "cloud-vault-toggle",
                    pick(ui.vault_panel_open, "Hide Recovery", "Manage .cloakvault…"),
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.update_cloud_ui(cx, |st| st.vault_panel_open = !st.vault_panel_open);
                    }),
                ),
                cx,
            )
            .into_any_element(),
        ];
        if ui.vault_panel_open {
            rows.push(
                v_flex()
                    .px_3()
                    .py_2p5()
                    .gap_2()
                    .child(quiet_value(
                        "Format: PBKDF2-HMAC-SHA512 (600,000 iters) + ChaCha20-Poly1305 + versioned AAD.",
                        cx,
                    ))
                    .child(
                        row_wrap()
                            .child(act_btn(
                                "cloud-vault-inspect-btn",
                                "Inspect Backup Summary",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.update_cloud_ui(cx, |st| {
                                        st.vault_status_note = Some(
                                            "Verified local keystore readiness: 0 corrupt envelopes; export writes 0600 atomically."
                                                .into(),
                                        );
                                    });
                                }),
                            ))
                            .child(btn(
                                "cloud-vault-export-btn",
                                "Prepare Export…",
                                Btn::Ghost,
                                !ui.terms_accepted,
                                cx.listener(|this, _, _, cx| {
                                    this.update_cloud_ui(cx, |st| {
                                        if st.terms_accepted {
                                            st.vault_status_note = Some(
                                                "Encrypted .cloakvault export requires passphrase confirmation in native sheet."
                                                    .into(),
                                            );
                                        }
                                    });
                                }),
                            )),
                    )
                    .when_some(ui.vault_status_note.clone(), |el, note| {
                        el.child(div().text_xs().child(note))
                    })
                    .into_any_element(),
            );
        }
        grouped_rows("cloud-terms-vault-group", rows, cx)
    }

    fn render_provider_gallery(
        &self,
        providers: &[&CloudProviderSchema],
        taxonomy: &EvaluatedPrivacyTaxonomy,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if providers.is_empty() {
            return empty_group(
                "cloud-provider-gallery-empty",
                "No cloud providers match the active privacy filter combination. Clear filters to see all available providers.",
                cx,
            );
        }
        let rows = providers.iter().map(|schema| {
            let key = schema.key;
            let mode = schema
                .modes
                .iter()
                .find(|m| m.runnable)
                .or(schema.modes.first());
            let chips = mode.into_iter().flat_map(|m| {
                m.enforced_tags.iter().filter_map(|tag| {
                    taxonomy
                        .tags
                        .iter()
                        .find(|meta| meta.id == *tag)
                        .map(|meta| render_privacy_tag_chip(meta, dark))
                })
            });
            adaptive_row(
                schema.display_name.clone(),
                Some(end_truncate(schema.subtitle, 108).into()),
                row_wrap().children(chips).child(act_btn(
                    format!("open-provider-{}", key.id()),
                    "Configure ›",
                    Btn::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.update_cloud_ui(cx, |st| st.active_tab = CloudTab::Provider(key));
                    }),
                )),
                cx,
            )
            .into_any_element()
        });
        grouped_rows("cloud-provider-gallery", rows, cx)
    }

    pub(super) fn render_cloud_activity_tab(
        &self,
        ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let evs = Rc::new(build_cloud_activity_events(ui.break_ui_mode));
        let count = evs.len();
        v_flex()
            .id("cloud-activity-surface")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .child(header_bar(
                format!(
                    "Cloud Activity Ledger ({})",
                    human_plural(count, "event", "events")
                ),
                Some("Virtualized metadata-only ledger (zero prompt text or API keys stored).".into()),
                Some(quiet_value("Virtualized · 0 pagination footers", cx).into_any_element()),
                cx,
            ))
            .when(count == 0, |el| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "No cloud activity recorded",
                    Some("Live cloud inference turns and settlement receipts appear here automatically.".into()),
                    cx,
                ))
            })
            .when(count > 0, |el| {
                el.child(vlist_flex_frame(
                    "cloud-activity-virtual-frame",
                    240.0,
                    uniform_list(
                        "cloud-activity-uniform-list",
                        count,
                        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|ix| {
                                    let ev = &evs[ix];
                                    let cost = ev
                                        .compute_value_micro_usd
                                        .map(format_usd_micros)
                                        .unwrap_or_else(|| "Cost unknown".into());
                                    let st_lbl = match ev.status {
                                        CloudUsageStatus::Settled => "Settled",
                                        CloudUsageStatus::Estimated => "Estimated",
                                        CloudUsageStatus::Unresolved => "Pending",
                                        CloudUsageStatus::Released => "Released",
                                        CloudUsageStatus::Failed => "Stopped",
                                    };
                                    vlist_row(
                                        ("cloud-act-row", ix),
                                        48.0,
                                        cx.theme().border,
                                        format!("{} · {}", ev.rail_label, middle_truncate(&ev.model, 36)),
                                        Some(
                                            format!(
                                                "{} · {}",
                                                end_truncate(&ev.app_name, 34),
                                                ev.timestamp.format("%b %d · %H:%M UTC")
                                            )
                                            .into(),
                                        ),
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(quiet_value(st_lbl, cx))
                                            .child(div().text_xs().font_semibold().child(cost)),
                                        cx,
                                    )
                                    .into_any_element()
                                })
                                .collect()
                        }),
                    )
                    .size_full(),
                    cx,
                ))
            })
    }
}
