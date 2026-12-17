//! Schema-driven Cloud & Credits sphere renderer:
//! Overview (`wallets`), provider groups resolved by stable route ID, Cloud Activity ledger,
//! per-window `on_window_closed` eviction, and unconditional `LocalOnly`/`Offline`/Tor teardown.

mod break_ui;
mod detail;
mod overview;
mod schema;
mod state;

use self::schema::{CloudProviderKey, CloudTab, build_provider_schemas, visible_cloud_tabs};
use self::state::CloudSphereGlobal;
use crate::workspace::WorkspaceWindow;
use cloak_core::provider_registry::ProviderRegistry;
use cloak_core::security_profile::SecurityProfile;
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{
    BrandLogo, BreakUiMode, LucideIcon, NoticeTone, PrivacyBadgeTone, brand_logo, card_box,
    dev_preview_banner, icon_choice_btn, lucide_icon, notice_banner, privacy_pill, quiet_value,
    window_mount_hook, zk_api_circle_mark,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const fn cloud_provider_display_label(key: CloudProviderKey) -> &'static str {
    match key {
        CloudProviderKey::Zkapi => "Anon Inference",
        _ => key.short_label(),
    }
}

pub(super) fn gray_brand_mark(size_px: f32, cx: &App) -> AnyElement {
    let mark = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="36 36 108 108"><path d="{}"/></svg>"#,
        cloak_core::GRAY_BRAND_MARK_SVG_PATH
    );
    svg()
        .data(mark.as_bytes())
        .size(px(size_px))
        .text_color(cx.theme().foreground)
        .into_any_element()
}

fn cloud_provider_mark(key: CloudProviderKey, size_px: f32, cx: &App) -> AnyElement {
    let is_dark = cx.theme().is_dark();
    let logo = match key {
        CloudProviderKey::Zkapi => return zk_api_circle_mark(size_px, cx),
        CloudProviderKey::Near => BrandLogo::Near,
        CloudProviderKey::Phala => BrandLogo::Phala,
        CloudProviderKey::Orbio => BrandLogo::Orbio,
        CloudProviderKey::OpenGradient => BrandLogo::OpenGradient,
        CloudProviderKey::Venice => BrandLogo::Venice,
        CloudProviderKey::Surplus => BrandLogo::Surplus,
        CloudProviderKey::Pearl => BrandLogo::Pearl,
        CloudProviderKey::Boundless => BrandLogo::Boundless,
        CloudProviderKey::PrimeInference => BrandLogo::Prime,
        CloudProviderKey::OpenRouter => BrandLogo::OpenRouter,
        CloudProviderKey::Engy => BrandLogo::Engy,
        CloudProviderKey::DeepInfra => BrandLogo::DeepInfra,
        CloudProviderKey::AkashMl => BrandLogo::AkashMl,
        CloudProviderKey::Malibu => BrandLogo::Malibu,
        CloudProviderKey::Antseed => BrandLogo::Antseed,
        CloudProviderKey::Chutes => BrandLogo::Chutes,
        CloudProviderKey::Gray => return gray_brand_mark(size_px, cx),
        CloudProviderKey::Blackthorn => {
            return lucide_icon(LucideIcon::Cpu, size_px)
                .text_color(cx.theme().foreground)
                .into_any_element();
        }
    };
    brand_logo(logo, size_px, is_dark)
}

const CLOUD_PROVIDER_TIERS: &[(&str, PrivacyBadgeTone, &str, &[CloudProviderKey])] = &[
    (
        "Anonymous & Unlinkable",
        PrivacyBadgeTone::AnonymousTor,
        "Unlinkable · Tor",
        &[CloudProviderKey::Zkapi],
    ),
    (
        "Encrypted & Attested",
        PrivacyBadgeTone::LocalOnly,
        "TEE · E2EE",
        &[
            CloudProviderKey::Near,
            CloudProviderKey::Phala,
            CloudProviderKey::Orbio,
            CloudProviderKey::Blackthorn,
        ],
    ),
    (
        "Zero-Retention & Oblivious",
        PrivacyBadgeTone::PrivateCloud,
        "OHTTP / ZDR",
        &[
            CloudProviderKey::OpenGradient,
            CloudProviderKey::Venice,
            CloudProviderKey::Surplus,
        ],
    ),
    (
        "Direct & Gateway",
        PrivacyBadgeTone::Neutral,
        "Direct / Gateway",
        &[
            CloudProviderKey::Pearl,
            CloudProviderKey::Boundless,
            CloudProviderKey::Engy,
            CloudProviderKey::OpenRouter,
            CloudProviderKey::Gray,
            CloudProviderKey::PrimeInference,
            CloudProviderKey::DeepInfra,
            CloudProviderKey::Chutes,
            CloudProviderKey::AkashMl,
            CloudProviderKey::Malibu,
            CloudProviderKey::Antseed,
        ],
    ),
];

impl WorkspaceWindow {
    pub(super) fn update_cloud_ui(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut state::CloudUiState),
    ) {
        f(cx.default_global::<CloudSphereGlobal>()
            .entry_mut(&self.window_id));
        cx.notify();
    }

    pub fn apply_cloud_sub_route(
        &mut self,
        sub: Option<&str>,
        item_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.update_cloud_ui(cx, |st| st.apply_sub_route(sub, item_id));
    }

    pub(crate) fn sync_cloud_from_router(&self, cx: &mut Context<Self>) -> bool {
        let Some(CloakDestination::Cloud { sub }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::Cloud { .. })
            })
        else {
            return false;
        };
        self.update_cloud_ui(cx, |st| {
            st.apply_sub_route(Some(sub.canonical_slug()), None)
        });
        true
    }

    pub(crate) fn cloud_back_to_overview(&self, cx: &mut Context<Self>) -> bool {
        let on_sub = cx
            .try_global::<CloudSphereGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .is_some_and(|st| st.active_tab != CloudTab::Overview);
        if !on_sub {
            return false;
        }
        self.update_cloud_ui(cx, |st| {
            st.active_tab = CloudTab::Overview;
            st.providers_menu_open = false;
            st.selected_item_id = None;
            st.status_notice = None;
        });
        true
    }

    pub(crate) fn close_cloud_providers_menu(&self, cx: &mut Context<Self>) -> bool {
        let open = cx
            .try_global::<CloudSphereGlobal>()
            .and_then(|g| g.0.windows.get(&self.window_id))
            .is_some_and(|st| st.providers_menu_open);
        if !open {
            return false;
        }
        self.update_cloud_ui(cx, |st| st.providers_menu_open = false);
        true
    }

    pub(crate) fn render_cloud_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let offline = sess.offline_session_enforced;
        let effective_profile = if offline {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };

        let pending_sub = crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
            matches!(d, CloakDestination::Cloud { .. })
        })
        .and_then(|d| match d {
            CloakDestination::Cloud { sub } => Some(sub.canonical_slug()),
            _ => None,
        });
        let needs_write = pending_sub.is_some()
            || cx
                .try_global::<CloudSphereGlobal>()
                .and_then(|g| g.0.windows.get(&self.window_id))
                .is_none_or(|st| {
                    st.needs_reconcile(
                        sess.policy_epoch,
                        sess.service_generation,
                        effective_profile,
                        offline,
                        sess.tor_available,
                    )
                });

        let (ui, stamp) = if needs_write {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            if !st.hydrated_from_config && !sess.locked {
                st.hydrate_from_route_settings(&self.service.door_route_settings());
            }
            if let Some(sub) = pending_sub {
                st.apply_sub_route(Some(sub), None);
            }
            let stamp = st.reconcile_posture_persistent(
                sess.policy_epoch,
                sess.service_generation,
                effective_profile,
                offline,
                sess.tor_available,
            );
            (st.clone(), stamp)
        } else {
            let st = cx
                .try_global::<CloudSphereGlobal>()
                .map(|g| g.read_for(&self.window_id))
                .unwrap_or_default();
            let stamp = st.live_stamp(
                sess.policy_epoch,
                sess.service_generation,
                effective_profile,
                offline,
                sess.tor_available,
            );
            (st, stamp)
        };

        let tabs = visible_cloud_tabs(effective_profile, offline);
        let privacy_ctx = ui.privacy_context(sess.tor_available);
        let taxonomy = ProviderRegistry::bundled().evaluate_taxonomy(&privacy_ctx);
        let schemas = build_provider_schemas(&privacy_ctx, &taxonomy);
        let active_notice = ui
            .status_notice
            .as_ref()
            .and_then(|n| n.current(stamp))
            .map(str::to_owned);
        let win_id_evict = self.window_id.clone();

        v_flex()
            .id("cloud-sphere-surface")
            .size_full()
            .min_w_0()
            .child(window_mount_hook(move |window, cx| {
                CloudSphereGlobal::ensure_window_eviction(&win_id_evict, window, cx);
            }))
            .child(self.render_cloud_header_bar(&ui, &tabs, cx))
            .when(self.break_ui_mode(cx) != BreakUiMode::Normal, |el| {
                el.child(div().px_4().pt_2().child(dev_preview_banner(
                    self.break_ui_mode(cx),
                    "Synthetic preview fixture data is displayed (not live account balances or spend).",
                    cx,
                )))
            })
            .when_some(active_notice, |el, note| {
                el.child(div().px_4().pt_2().child(notice_banner(NoticeTone::InfoBlue, note, None, cx)))
            })
            .when(tabs.is_empty(), |el| {
                let names = CloudProviderKey::ALL
                    .iter()
                    .map(|k| cloud_provider_display_label(*k))
                    .collect::<Vec<_>>()
                    .join(" · ");
                el.child(
                    v_flex()
                        .p_4()
                        .gap_3()
                        .min_w_0()
                        .child(notice_banner(
                            NoticeTone::SecurityOrange,
                            if offline {
                                "Strict Offline Session is active"
                            } else {
                                "Local only mode is active"
                            },
                            Some(
                                concat!(
                                    "All cloud inference providers, funding rails, and cross-rail ",
                                    "bridges are disabled and cleared. Switch Security Profile in ",
                                    "Settings to enable Anonymous cloud (Anon Inference) or Private cloud."
                                )
                                .into(),
                            ),
                            cx,
                        ))
                        .child(
                            card_box("cloud-catalog-summary", cx)
                                .gap_1p5()
                                .child(div().text_xs().font_semibold().child(format!(
                                    "Bundled provider catalog (rev {} · {} cloud groups · {} catalog models)",
                                    host.catalog_revision, CloudProviderKey::ALL.len(), host.catalog_model_count
                                )))
                                .child(quiet_value(format!("All paused: {names}"), cx)),
                        ),
                )
            })
            .when(!tabs.is_empty(), |el| {
                el.child(div().flex_1().min_h_0().w_full().min_w_0().overflow_hidden().map(|pane| match ui.active_tab {
                    CloudTab::Overview => pane.child(self.render_cloud_overview(&ui, &schemas, &taxonomy, stamp, cx)),
                    CloudTab::Activity => pane.child(self.render_cloud_activity_tab(&ui, cx)),
                    CloudTab::Provider(CloudProviderKey::Gray) => pane.child(notice_banner(
                        NoticeTone::InfoBlue,
                        "Gray.ai setup and chat are unavailable in this build",
                        Some(CloudProviderKey::Gray.subtitle().into()),
                        cx,
                    )),
                    CloudTab::Provider(key) => {
                        if let Some(schema) = schemas.iter().find(|s| s.key == key) {
                            pane.child(self.render_provider_detail(schema, &ui, &taxonomy, stamp, cx))
                        } else {
                            pane.child(self.render_cloud_overview(&ui, &schemas, &taxonomy, stamp, cx))
                        }
                    }
                }))
            })
    }

    fn render_cloud_header_bar(
        &self,
        ui: &state::CloudUiState,
        tabs: &[CloudTab],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_provider = match ui.active_tab {
            CloudTab::Provider(k) => Some(k),
            _ => None,
        };
        let providers_trigger = {
            let icon_el: AnyElement = match active_provider {
                Some(key) => cloud_provider_mark(key, 14.0, cx),
                None => lucide_icon(LucideIcon::Cloud, 13.0).into_any_element(),
            };
            let label = match active_provider {
                Some(key) => cloud_provider_display_label(key),
                None => "Providers",
            };
            let b = Button::new("cloud-providers-menu-toggle")
                .xsmall()
                .accessibility_label(match active_provider {
                    Some(key) => format!("Provider: {}", cloud_provider_display_label(key)),
                    None => "Providers".to_owned(),
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_cloud_ui(cx, |st| {
                        st.providers_menu_open = !st.providers_menu_open;
                    });
                }))
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(icon_el)
                        .child(div().text_xs().font_medium().child(label))
                        .child(lucide_icon(LucideIcon::ChevronDown, 12.0)),
                );
            if active_provider.is_some() || ui.providers_menu_open {
                let accent = cx.theme().primary;
                b.outline().custom(
                    ButtonCustomVariant::new(cx)
                        .color(accent)
                        .foreground(cx.theme().foreground)
                        .hover(accent.opacity(0.22))
                        .active(accent.opacity(0.28)),
                )
            } else {
                b.ghost()
            }
        };

        v_flex()
            .id("cloud-sphere-tabs-header")
            .w_full()
            .min_w_0()
            .px_4()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .when(!tabs.is_empty(), |row| {
                        row.child(
                            h_flex()
                                .id("cloud-tab-strip")
                                .max_w_full()
                                .min_w_0()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .p(px(2.))
                                .rounded(px(8.))
                                .bg(cx.theme().secondary)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(icon_choice_btn(
                                    "cloud-tab-overview",
                                    LucideIcon::LayoutGrid,
                                    "Overview",
                                    ui.active_tab == CloudTab::Overview,
                                    cx.listener(|this, _, _, cx| {
                                        this.update_cloud_ui(cx, |st| {
                                            st.active_tab = CloudTab::Overview;
                                            st.providers_menu_open = false;
                                            st.selected_item_id = None;
                                            st.status_notice = None;
                                        });
                                    }),
                                ))
                                .child(providers_trigger)
                                .child(icon_choice_btn(
                                    "cloud-tab-activity",
                                    LucideIcon::Activity,
                                    "Activity",
                                    ui.active_tab == CloudTab::Activity,
                                    cx.listener(|this, _, _, cx| {
                                        this.update_cloud_ui(cx, |st| {
                                            st.active_tab = CloudTab::Activity;
                                            st.providers_menu_open = false;
                                            st.selected_item_id = None;
                                            st.status_notice = None;
                                        });
                                    }),
                                )),
                        )
                    })
                    .when(tabs.is_empty(), |row| {
                        row.child(quiet_value(
                            "Cloud providers paused in current privacy mode",
                            cx,
                        ))
                    }),
            )
            .when(!tabs.is_empty() && ui.providers_menu_open, |el| {
                el.child(self.render_cloud_providers_menu(ui, tabs, cx))
            })
    }

    fn render_cloud_providers_menu(
        &self,
        ui: &state::CloudUiState,
        tabs: &[CloudTab],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut sections: Vec<AnyElement> = Vec::new();
        for &(tier_name, badge_tone, badge_label, keys) in CLOUD_PROVIDER_TIERS {
            let allowed: Vec<CloudProviderKey> = keys
                .iter()
                .copied()
                .filter(|k| tabs.contains(&CloudTab::Provider(*k)))
                .collect();
            if allowed.is_empty() {
                continue;
            }
            sections.push(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tier_name),
                            )
                            .child(privacy_pill(badge_label, badge_tone, cx)),
                    )
                    .child(h_flex().w_full().gap_1p5().flex_wrap().children(
                        allowed.into_iter().map(|key| {
                            let selected = ui.active_tab == CloudTab::Provider(key);
                            let b = Button::new(format!("cloud-tab-{}", key.id()))
                                .xsmall()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_cloud_ui(cx, |st| {
                                        if st.active_tab != CloudTab::Provider(key) {
                                            st.selected_item_id = None;
                                        }
                                        st.active_tab = CloudTab::Provider(key);
                                        st.providers_menu_open = false;
                                        st.status_notice = None;
                                    });
                                }))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(cloud_provider_mark(key, 14.0, cx))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .child(cloud_provider_display_label(key)),
                                        ),
                                );
                            if selected {
                                let accent = cx.theme().primary;
                                b.outline().custom(
                                    ButtonCustomVariant::new(cx)
                                        .color(accent)
                                        .foreground(cx.theme().foreground)
                                        .hover(accent.opacity(0.22))
                                        .active(accent.opacity(0.28)),
                                )
                            } else {
                                b.ghost()
                            }
                        }),
                    ))
                    .into_any_element(),
            );
        }

        v_flex()
            .id("cloud-providers-menu")
            .w_full()
            .min_w_0()
            .max_h(px(360.))
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .children(sections)
    }
}
