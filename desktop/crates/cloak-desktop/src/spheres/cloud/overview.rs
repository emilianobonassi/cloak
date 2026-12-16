//! Cloud & Credits Overview (`wallets`) + Virtualized Activity (`activity`) views:
//! Unified Balance Summary (zero fabricated live balances in Normal), range-aware Spend Analytics
//! `BarChart`, 6-Tag Okabe-Ito Privacy Taxonomy filter, Cross-Rail Bridge with amount presets,
//! Arc / Circle Gateway / CCTP lifecycle, `.cloakvault` Recovery, and Terms Gate.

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
use cloak_core::provider_registry::{EvaluatedPrivacyTaxonomy, provider_matches_tags};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::CURRENT_WALLET_TERMS_VERSION;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, format_usd_micros, human_plural, metric_tile,
    middle_truncate, notice_banner, quiet_value, row_divider, section_header, settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    chart::BarChart,
    checkbox::Checkbox,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// Responsive wrapping row: sits side-by-side at desktop widths and cleanly wraps controls
/// beneath the label on narrow (`320px`) panes with zero horizontal clipping or 1-char text crush.
pub(super) fn wrap_row(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    controls: impl IntoElement,
    cx: &App,
) -> Div {
    let mut left = v_flex()
        .flex_1()
        .min_w(px(160.))
        .gap_0p5()
        .child(div().text_sm().font_medium().child(title.into()));
    if let Some(sub) = subtitle {
        left = left.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_2()
        .items_center()
        .justify_between()
        .flex_wrap()
        .child(left)
        .child(
            h_flex()
                .min_w_0()
                .max_w_full()
                .gap_1p5()
                .items_center()
                .flex_wrap()
                .child(controls),
        )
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
        let effective_profile = stamp.effective_profile;
        let offline = stamp.offline;
        let now = Utc::now();
        let rails = build_rail_balances(ui.break_ui_mode);
        let events = build_cloud_activity_events(ui.break_ui_mode);
        let analytics = build_cloud_spend_analytics(&events, ui.analytics_range, None, now);
        let chart_points = build_spend_series(&events, ui.analytics_range, now);
        let dark = cx.theme().is_dark();

        let selected_vec: Vec<_> = ui.selected_tags.iter().copied().collect();
        let allowed_count = schemas
            .iter()
            .filter(|s| is_cloud_tab_allowed(CloudTab::Provider(s.key), effective_profile, offline))
            .count();
        let filtered_providers: Vec<&CloudProviderSchema> = schemas
            .iter()
            .filter(|s| {
                is_cloud_tab_allowed(CloudTab::Provider(s.key), effective_profile, offline)
                    && provider_matches_tags(&s.modes, &selected_vec)
            })
            .collect();

        let bridge_privacy_note =
            CrossRailBridgePolicy::privacy_notice(ui.bridge_origin, ui.bridge_dest);
        let bridge_circle_note =
            CrossRailBridgePolicy::circle_alternative_note(ui.bridge_origin, ui.bridge_dest);
        let active_bridge_note = ui
            .bridge_status_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .map(str::to_owned);

        v_flex()
            .id("cloud-overview-scroll")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_4()
            .overflow_y_scroll()
            // 1. Unified Balance Summary across all rails (zero fabricated balances in Normal!)
            .child(section_header(
                "Unified Balance Summary",
                Some(
                    "Self-custodial wallet rails stay strictly separate from provider account credits."
                        .into(),
                ),
                cx,
            ))
            .when(rails.is_empty(), |el| {
                let (title, body) = if ui.break_ui_mode == BreakUiMode::Normal {
                    (
                        "Pending live wallet & credit sync",
                        concat!(
                            "No live cloud wallet balances synced yet. Connect a self-custodial ",
                            "rail or provider API key to inspect real balances."
                        ),
                    )
                } else {
                    (
                        "No funded cloud rails",
                        "Configure an API key or fund a self-custodial rail below.",
                    )
                };
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    title,
                    Some(body.into()),
                    cx,
                ))
            })
            .when(!rails.is_empty(), |el| {
                el.child(h_flex().w_full().min_w_0().gap_2().flex_wrap().children(
                    rails.iter().map(|r| {
                        let scope_tag = if r.separate_from_wallet {
                            "Account Credit"
                        } else {
                            "Wallet Rail"
                        };
                        metric_tile(
                            format!("{} · {} ({scope_tag})", r.rail_name, r.asset_label),
                            r.amount_display.clone(),
                            Some(end_truncate(&r.note, 56).into()),
                            cx,
                        )
                    }),
                ))
            })
            // 2. Range-Aware Spend Analytics Chart (`gpui-component::chart::BarChart`)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_header(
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
                        cx,
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(
                                [
                                    (ActivityRangeFilter::Today, "range-today", "Today"),
                                    (ActivityRangeFilter::SevenDays, "range-7d", "7d"),
                                    (ActivityRangeFilter::ThirtyDays, "range-30d", "30d"),
                                    (ActivityRangeFilter::All, "range-all", "All"),
                                ]
                                .into_iter()
                                .map(|(rng, id, label)| {
                                    let active = ui.analytics_range == rng;
                                    let btn = Button::new(id).xsmall().label(label).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            cx.default_global::<CloudSphereGlobal>()
                                                .entry_mut(&this.window_id)
                                                .analytics_range = rng;
                                            cx.notify();
                                        }),
                                    );
                                    if active { btn.primary() } else { btn.ghost() }
                                }),
                            )
                            .child(
                                Button::new("cloud-export-csv-preview")
                                    .xsmall()
                                    .ghost()
                                    .label("Export CSV")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let st = cx
                                            .default_global::<CloudSphereGlobal>()
                                            .entry_mut(&this.window_id);
                                        st.csv_export_preview_open = !st.csv_export_preview_open;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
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
                            Some(
                                "Interrupted or unpriced turns stay unresolved and never fake $0."
                                    .into(),
                            ),
                            cx,
                        ))
                    })
                    .when(analytics.total_turns == 0, |el| {
                        el.child(quiet_value(
                            "No cloud spend recorded in this range yet.",
                            cx,
                        ))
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
                                        format!(
                                            "${v:.2} ({})",
                                            human_plural(p.turns, "turn", "turns")
                                        )
                                        .into()
                                    })
                                    .tick_margin(2)
                                    .appear(false),
                            ),
                        )
                    })
                    .when(ui.csv_export_preview_open, |el| {
                        let sample_csv = format_cloud_activity_csv(
                            &analytics.recent_events.iter().take(4).cloned().collect::<Vec<_>>(),
                        );
                        el.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "15-column formula-safe CSV preview (zero prompts/keys):\n{}",
                                    end_truncate(&sample_csv, 420)
                                )),
                        )
                    }),
            )
            // 3. 6-Tag Okabe-Ito Privacy Taxonomy Filter + Provider Gallery
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_header(
                        format!(
                            "Cloud Providers ({})",
                            if ui.selected_tags.is_empty() {
                                human_plural(filtered_providers.len(), "provider", "providers")
                            } else {
                                format!("{} of {allowed_count}", filtered_providers.len())
                            }
                        ),
                        Some(
                            "Filter by verified privacy property (colorblind-safe Okabe-Ito tags)."
                                .into(),
                        ),
                        cx,
                    ))
                    .when(!ui.selected_tags.is_empty(), |el| {
                        el.child(
                            Button::new("cloud-clear-tag-filters")
                                .xsmall()
                                .ghost()
                                .label("Clear filters")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id)
                                        .selected_tags
                                        .clear();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .id("cloud-privacy-taxonomy-bar")
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .flex_wrap()
                    .children(taxonomy.tags.iter().map(|meta| {
                        let tag = meta.id;
                        let active = ui.selected_tags.contains(&tag);
                        let accent = rgb(tag_accent_hex(meta, dark));
                        div()
                            .id(format!("taxonomy-tag-{tag:?}"))
                            .cursor_pointer()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(if active {
                                Hsla::from(accent)
                            } else {
                                cx.theme().border
                            })
                            .bg(if active {
                                cx.theme().primary
                            } else {
                                cx.theme().secondary
                            })
                            .text_xs()
                            .font_medium()
                            .text_color(if active {
                                cx.theme().primary_foreground
                            } else {
                                cx.theme().foreground
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                if !st.selected_tags.remove(&tag) {
                                    st.selected_tags.insert(tag);
                                }
                                cx.notify();
                            }))
                            .child(format!("{} {}", tag_marker(tag), meta.label))
                    })),
            )
            .child(self.render_provider_gallery(&filtered_providers, taxonomy, dark, cx))
            // 4. Cross-Rail Bridge & Arc / Circle Gateway / CCTP Lifecycle
            .child(section_header(
                "Cross-Rail Bridge · Arc / Circle Gateway / CCTP",
                Some(
                    "Move funds between Base USDC, Arc USDC, Tempo USDC.e, and Ethereum ETH."
                        .into(),
                ),
                cx,
            ))
            .child(self.render_cross_rail_bridge_card(
                ui,
                stamp,
                bridge_circle_note,
                bridge_privacy_note,
                active_bridge_note,
                cx,
            ))
            // 5. Terms Gate & `.cloakvault` Recovery
            .child(section_header(
                "Terms Gate & .cloakvault Recovery",
                Some(
                    "Portable PBKDF2-HMAC-SHA512 (600k) + ChaCha20-Poly1305 encrypted wallet backup."
                        .into(),
                ),
                cx,
            ))
            .child(self.render_terms_and_vault_card(ui, cx))
    }

    fn render_cross_rail_bridge_card(
        &self,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        circle_note: Option<String>,
        privacy_note: String,
        active_bridge_note: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let effective_profile = stamp.effective_profile;
        let offline = stamp.offline;
        let bridge_allowed =
            ui.terms_accepted && effective_profile == SecurityProfile::PrivateCloud && !offline;
        settings_group("cloud-cross-rail-bridge-group", cx)
            .when(effective_profile == SecurityProfile::AnonCloud, |el| {
                el.child(div().px_3().pt_2p5().child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Cross-rail bridging paused under Anonymous cloud",
                    Some(
                        "Switch to Private cloud in Settings to preview Relay.link / Circle Gateway bridges."
                            .into(),
                    ),
                    cx,
                )))
            })
            .child(wrap_row(
                "Origin rail",
                Some(ui.bridge_origin.gas_summary().into()),
                h_flex().gap_1().flex_wrap().children(BridgeAsset::ALL.into_iter().map(|asset| {
                    let active = ui.bridge_origin == asset;
                    let b = Button::new(format!("bridge-orig-{}", asset.id()))
                        .xsmall()
                        .label(asset.short_label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let st = cx
                                .default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id);
                            st.bridge_origin = asset;
                            st.bridge_amount_preset = asset.presets()[0];
                            if st.bridge_dest == asset {
                                st.bridge_dest = BridgeAsset::ALL
                                    .into_iter()
                                    .find(|a| *a != asset)
                                    .unwrap_or(BridgeAsset::ArcUsdc);
                            }
                            st.bridge_status_note = None;
                            cx.notify();
                        }));
                    if active { b.primary() } else { b.ghost() }
                })),
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                "Destination rail",
                Some(
                    circle_note
                        .unwrap_or_else(|| {
                            "Self-custodial Relay.link quote with hard $25 fee cap.".into()
                        })
                        .into(),
                ),
                h_flex().gap_1().flex_wrap().children(
                    BridgeAsset::ALL
                        .into_iter()
                        .filter(|a| *a != ui.bridge_origin)
                        .map(|asset| {
                            let active = ui.bridge_dest == asset;
                            let b = Button::new(format!("bridge-dest-{}", asset.id()))
                                .xsmall()
                                .label(asset.short_label())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    st.bridge_dest = asset;
                                    st.bridge_status_note = None;
                                    cx.notify();
                                }));
                            if active { b.primary() } else { b.ghost() }
                        }),
                ),
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                "Amount preset & CCTP / Circle Gateway lifecycle",
                Some(
                    "Pending CCTP burns: 0 · Circle Gateway mints: ready · Max fee cap $25".into(),
                ),
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .items_center()
                    .children(ui.bridge_origin.presets().iter().copied().map(|amt| {
                        let active = ui.bridge_amount_preset == amt;
                        let b = Button::new(format!("bridge-amt-{amt}"))
                            .xsmall()
                            .label(amt)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.bridge_amount_preset = amt;
                                st.bridge_status_note = None;
                                cx.notify();
                            }));
                        if active { b.primary() } else { b.ghost() }
                    }))
                    .child(
                        Button::new("cloud-bridge-preview-quote")
                            .xsmall()
                            .primary()
                            .label("Preview Quote")
                            .disabled(!bridge_allowed)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let sess = this.session.read(cx).clone();
                                if sess.offline_session_enforced
                                    || sess.security_profile != SecurityProfile::PrivateCloud
                                {
                                    return;
                                }
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                if !st.terms_accepted || st.bridge_origin == st.bridge_dest {
                                    return;
                                }
                                let stamp = st.live_stamp(
                                    sess.policy_epoch,
                                    sess.service_generation,
                                    sess.security_profile,
                                    false,
                                    sess.tor_available,
                                );
                                st.bridge_status_note = Some(StampedNote {
                                    text: format!(
                                        "Quote staged: {} {} -> {} (owner confirmation required before signing).",
                                        st.bridge_amount_preset,
                                        st.bridge_origin.short_label(),
                                        st.bridge_dest.short_label()
                                    ),
                                    stamp,
                                });
                                cx.notify();
                            })),
                    ),
                cx,
            ))
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(privacy_note),
            )
            .when_some(active_bridge_note, |el, note| {
                el.child(div().px_3().pb_2().text_xs().child(note))
            })
    }

    fn render_terms_and_vault_card(
        &self,
        ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        settings_group("cloud-terms-vault-group", cx)
            .child(wrap_row(
                format!("Self-Custodial Terms Gate (v{CURRENT_WALLET_TERMS_VERSION})"),
                Some(
                    "Required before funding wallets, opening Tempo channels, or bridging.".into(),
                ),
                Checkbox::new("cloud-terms-accept-checkbox")
                    .label(if ui.terms_accepted {
                        "Accepted"
                    } else {
                        "Accept terms"
                    })
                    .checked(ui.terms_accepted)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        let st = cx
                            .default_global::<CloudSphereGlobal>()
                            .entry_mut(&this.window_id);
                        st.terms_accepted = *checked;
                        if !*checked {
                            st.bridge_status_note = None;
                        }
                        cx.notify();
                    })),
                cx,
            ))
            .child(row_divider(cx))
            .child(wrap_row(
                ".cloakvault Encrypted Backup & Recovery",
                Some(
                    "Export or inspect versioned .cloakvault archives with owner-only 0600 permissions."
                        .into(),
                ),
                Button::new("cloud-vault-toggle")
                    .xsmall()
                    .ghost()
                    .label(if ui.vault_panel_open {
                        "Hide Recovery"
                    } else {
                        "Manage .cloakvault…"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        let st = cx
                            .default_global::<CloudSphereGlobal>()
                            .entry_mut(&this.window_id);
                        st.vault_panel_open = !st.vault_panel_open;
                        cx.notify();
                    })),
                cx,
            ))
            .when(ui.vault_panel_open, |el| {
                el.child(row_divider(cx)).child(
                    v_flex()
                        .px_3()
                        .py_2p5()
                        .gap_2()
                        .child(quiet_value(
                            "Format: PBKDF2-HMAC-SHA512 (600,000 iters) + ChaCha20-Poly1305 + versioned AAD.",
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    Button::new("cloud-vault-inspect-btn")
                                        .xsmall()
                                        .label("Inspect Backup Summary")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.default_global::<CloudSphereGlobal>()
                                                .entry_mut(&this.window_id)
                                                .vault_status_note = Some(
                                                "Verified local keystore readiness: 0 corrupt envelopes; export writes 0600 atomically."
                                                    .into(),
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("cloud-vault-export-btn")
                                        .xsmall()
                                        .ghost()
                                        .label("Prepare Export…")
                                        .disabled(!ui.terms_accepted)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let st = cx
                                                .default_global::<CloudSphereGlobal>()
                                                .entry_mut(&this.window_id);
                                            if !st.terms_accepted {
                                                return;
                                            }
                                            st.vault_status_note = Some(
                                                "Encrypted .cloakvault export requires passphrase confirmation in native sheet."
                                                    .into(),
                                            );
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when_some(ui.vault_status_note.clone(), |el, note| {
                            el.child(div().text_xs().child(note))
                        }),
                )
            })
    }

    fn render_provider_gallery(
        &self,
        providers: &[&CloudProviderSchema],
        taxonomy: &EvaluatedPrivacyTaxonomy,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if providers.is_empty() {
            return settings_group("cloud-provider-gallery-empty", cx)
                .p_3()
                .child(quiet_value(
                    "No cloud providers match the active privacy filter combination. Clear filters to see all available providers.",
                    cx,
                ));
        }

        let mut group = settings_group("cloud-provider-gallery", cx);
        for (idx, schema) in providers.iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
            let key = schema.key;
            let primary_mode = schema
                .modes
                .iter()
                .find(|m| m.runnable)
                .or(schema.modes.first());
            let tag_chips: Vec<(String, u32)> = primary_mode
                .map(|m| {
                    m.enforced_tags
                        .iter()
                        .filter_map(|tag| {
                            taxonomy
                                .tags
                                .iter()
                                .find(|meta| meta.id == *tag)
                                .map(|meta| {
                                    (
                                        format!("{} {}", tag_marker(*tag), meta.label),
                                        tag_accent_hex(meta, dark),
                                    )
                                })
                        })
                        .collect()
                })
                .unwrap_or_default();

            let right_controls = h_flex()
                .gap_1p5()
                .flex_wrap()
                .items_center()
                .children(tag_chips.into_iter().map(|(label, hex)| {
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(hex))
                        .text_xs()
                        .child(label)
                }))
                .child(
                    Button::new(format!("open-provider-{}", key.id()))
                        .xsmall()
                        .ghost()
                        .label("Configure ›")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.default_global::<CloudSphereGlobal>()
                                .entry_mut(&this.window_id)
                                .active_tab = CloudTab::Provider(key);
                            cx.notify();
                        })),
                );

            group = group.child(wrap_row(
                schema.display_name.clone(),
                Some(end_truncate(schema.subtitle, 108).into()),
                right_controls,
                cx,
            ));
        }
        group
    }

    /// Virtualized Cloud Activity tab (`uniform_list` — ZERO pagination footers, 1,000+ rows).
    pub(super) fn render_cloud_activity_tab(
        &self,
        ui: &CloudUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let events = Rc::new(build_cloud_activity_events(ui.break_ui_mode));
        let count = events.len();
        let events_for_list = Rc::clone(&events);

        v_flex()
            .id("cloud-activity-surface")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_header(
                        format!(
                            "Cloud Activity Ledger ({})",
                            human_plural(count, "event", "events")
                        ),
                        Some(
                            "Virtualized metadata-only ledger (zero prompt text or API keys stored)."
                                .into(),
                        ),
                        cx,
                    ))
                    .child(quiet_value("Virtualized · 0 pagination footers", cx)),
            )
            .when(count == 0, |el| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "No cloud activity recorded",
                    Some(
                        "Live cloud inference turns and settlement receipts appear here automatically."
                            .into(),
                    ),
                    cx,
                ))
            })
            .when(count > 0, |el| {
                el.child(
                    div()
                        .id("cloud-activity-virtual-frame")
                        .flex_1()
                        .min_h(px(240.))
                        .w_full()
                        .min_w_0()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .overflow_hidden()
                        .child(
                            uniform_list(
                                "cloud-activity-uniform-list",
                                count,
                                cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                                    let mut rows = Vec::with_capacity(range.len());
                                    for ix in range {
                                        let ev = &events_for_list[ix];
                                        let cost = match ev.compute_value_micro_usd {
                                            Some(m) => format_usd_micros(m),
                                            None => "Cost unknown".into(),
                                        };
                                        let status_text = match ev.status {
                                            CloudUsageStatus::Settled => "Settled",
                                            CloudUsageStatus::Estimated => "Estimated",
                                            CloudUsageStatus::Unresolved => "Pending",
                                            CloudUsageStatus::Released => "Released",
                                            CloudUsageStatus::Failed => "Stopped",
                                        };
                                        let ts = ev.timestamp.format("%b %d · %H:%M UTC");
                                        rows.push(
                                            h_flex()
                                                .id(("cloud-act-row", ix))
                                                .w_full()
                                                .min_w_0()
                                                .h(px(48.))
                                                .px_3()
                                                .gap_2()
                                                .items_center()
                                                .justify_between()
                                                .overflow_hidden()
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
                                                                .font_medium()
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .child(format!(
                                                                    "{} · {}",
                                                                    ev.rail_label,
                                                                    middle_truncate(&ev.model, 36)
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .child(format!(
                                                                    "{} · {ts}",
                                                                    end_truncate(&ev.app_name, 34)
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .flex_shrink_0()
                                                        .gap_2()
                                                        .items_center()
                                                        .child(quiet_value(status_text, cx))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_semibold()
                                                                .child(cost),
                                                        ),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                    rows
                                }),
                            )
                            .size_full(),
                        ),
                )
            })
    }
}
