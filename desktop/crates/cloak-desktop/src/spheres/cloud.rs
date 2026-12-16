//! Schema-driven Cloud & Credits sphere renderer (`WP-2D` ownership seam).
//!
//! Covers Overview (`wallets`), ALL 17 cloud provider tabs / 20 cloud routes (+ Local = 21 routes)
//! through ONE parameterized `CloudProviderDetailView` + thin provider-specific panels,
//! virtualized Cloud Activity ledger, unconditional `LocalOnly`/`OfflineSession` gating,
//! and dev-only `/break-ui` stress testing.

mod break_ui;
mod detail;
mod overview;
mod schema;
mod state;

use self::schema::{
    CloudProviderKey, CloudTab, build_provider_schemas, evaluate_full_taxonomy, visible_cloud_tabs,
};
use self::state::CloudSphereGlobal;
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{BreakUiMode, NoticeTone, notice_banner, quiet_value};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkspaceWindow {
    pub(crate) fn render_cloud_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let offline = sess.offline_session_enforced;
        let effective_profile = if offline {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };

        // Read state without mutating global inside render; bind posture to live service epochs.
        let mut ui = cx
            .try_global::<CloudSphereGlobal>()
            .map(|g| g.read_for(&self.window_id))
            .unwrap_or_default();
        let stamp = ui.live_stamp(
            sess.policy_epoch,
            sess.service_generation,
            effective_profile,
            offline,
            sess.tor_available,
        );
        ui.reconcile_posture(stamp);

        let tabs = visible_cloud_tabs(effective_profile, offline);
        let privacy_ctx = ui.privacy_context(sess.tor_available);
        let taxonomy = evaluate_full_taxonomy(&privacy_ctx);
        let schemas = build_provider_schemas(&privacy_ctx);

        v_flex()
            .id("cloud-sphere-surface")
            .size_full()
            .min_w_0()
            .child(self.render_cloud_header_bar(&ui, &tabs, &host.catalog_revision, cx))
            .when_some(ui.status_notice.clone(), |el, note| {
                el.child(div().px_4().pt_2().child(notice_banner(
                    NoticeTone::InfoBlue,
                    note,
                    None,
                    cx,
                )))
            })
            .when(tabs.is_empty(), |el| {
                el.child(
                    v_flex()
                        .p_4()
                        .gap_3()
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
                                    "Settings to enable Anonymous cloud (zkAPI) or Private cloud."
                                )
                                .into(),
                            ),
                            cx,
                        ))
                        .child(self.render_cloud_catalog_readonly_summary(&host, cx)),
                )
            })
            .when(!tabs.is_empty(), |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .map(|pane| match ui.active_tab {
                            CloudTab::Overview => pane.child(self.render_cloud_overview(
                                &ui,
                                &schemas,
                                &taxonomy,
                                effective_profile,
                                offline,
                                cx,
                            )),
                            CloudTab::Activity => {
                                pane.child(self.render_cloud_activity_tab(&ui, cx))
                            }
                            CloudTab::Provider(key) => {
                                if let Some(schema) = schemas.iter().find(|s| s.key == key) {
                                    pane.child(
                                        self.render_provider_detail(
                                            schema, &ui, &taxonomy, stamp, cx,
                                        ),
                                    )
                                } else {
                                    pane.child(self.render_cloud_overview(
                                        &ui,
                                        &schemas,
                                        &taxonomy,
                                        effective_profile,
                                        offline,
                                        cx,
                                    ))
                                }
                            }
                        }),
                )
            })
    }

    fn render_cloud_header_bar(
        &self,
        ui: &state::CloudUiState,
        tabs: &[CloudTab],
        catalog_rev: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                    .child(quiet_value(
                        format!(
                            "Catalog rev {catalog_rev} · 21 routes (Local + 20 cloud) · Gen {}",
                            ui.refresh_generation
                        ),
                        cx,
                    ))
                    .child(self.render_cloud_break_ui_toggle(ui.break_ui_mode, cx)),
            )
            .when(!tabs.is_empty(), |el| {
                el.child(
                    h_flex()
                        .id("cloud-tab-strip")
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .flex_wrap()
                        .children(tabs.iter().copied().map(|tab| {
                            let active = ui.active_tab == tab;
                            let (id, label) = match tab {
                                CloudTab::Overview => ("cloud-tab-overview".to_owned(), "Overview"),
                                CloudTab::Activity => ("cloud-tab-activity".to_owned(), "Activity"),
                                CloudTab::Provider(k) => {
                                    (format!("cloud-tab-{}", k.id()), k.short_label())
                                }
                            };
                            let mut btn = Button::new(id).xsmall().label(label).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    st.active_tab = tab;
                                    st.status_notice = None;
                                    cx.notify();
                                }),
                            );
                            btn = if active { btn.primary() } else { btn.ghost() };
                            btn
                        })),
                )
            })
    }

    #[cfg(any(debug_assertions, test, feature = "fixture-pilot"))]
    fn render_cloud_break_ui_toggle(
        &self,
        current: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .id("cloud-break-ui-bar")
            .gap_1()
            .flex_wrap()
            .items_center()
            .child(quiet_value("Data:", cx))
            .children(BreakUiMode::ALL.iter().copied().map(|mode| {
                let active = current == mode;
                let mut b = Button::new(format!("cloud-{}", mode.id()))
                    .xsmall()
                    .label(mode.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.default_global::<CloudSphereGlobal>()
                            .entry_mut(&this.window_id)
                            .break_ui_mode = mode;
                        cx.notify();
                    }));
                b = if active { b.primary() } else { b.ghost() };
                b
            }))
    }

    #[cfg(not(any(debug_assertions, test, feature = "fixture-pilot")))]
    fn render_cloud_break_ui_toggle(
        &self,
        _current: BreakUiMode,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
    }

    fn render_cloud_catalog_readonly_summary(
        &self,
        host: &cloak_desktop_service::ReadOnlyHostSnapshot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("cloud-catalog-summary")
            .p_3()
            .gap_2()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_xs().font_semibold().child(format!(
                "Bundled Signed Provider Catalog (rev {} · {} providers + Arcium Blackthorn · {} models)",
                host.catalog_revision,
                CloudProviderKey::ALL.len(),
                host.catalog_model_count + 2
            )))
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(CloudProviderKey::ALL.iter().map(|key| {
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{} · paused", key.short_label()))
                    })),
            )
    }
}
