//! Schema-driven Cloud & Credits sphere renderer (`WP-2D` ownership seam).
//!
//! Covers Overview (`wallets`), ALL 17 cloud provider tabs / 20 cloud routes (+ Local = 21 routes)
//! through ONE parameterized `CloudProviderDetailView` + thin provider-specific panels,
//! virtualized Cloud Activity ledger, unconditional persistent `LocalOnly`/`OfflineSession`/Tor
//! teardown, and dev-only `/break-ui` stress testing.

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

        // Read via side-effect-free `try_global` on steady frames; only mutate `default_global`
        // when this window entry is missing or a posture/Tor transition requires persistent teardown.
        let needs_write = match cx
            .try_global::<CloudSphereGlobal>()
            .and_then(|g| g.windows.get(&self.window_id))
        {
            Some(st) => st.needs_reconcile(
                sess.policy_epoch,
                sess.service_generation,
                effective_profile,
                offline,
                sess.tor_available,
            ),
            None => true,
        };
        let (ui, stamp) = if needs_write {
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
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
                .and_then(|g| g.windows.get(&self.window_id))
                .cloned()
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
        let taxonomy = evaluate_full_taxonomy(&privacy_ctx, ui.blackthorn_via_tor);
        let schemas = build_provider_schemas(&privacy_ctx, ui.blackthorn_via_tor);
        let active_notice = ui
            .status_notice
            .as_ref()
            .and_then(|n| n.current(stamp))
            .map(str::to_owned);

        v_flex()
            .id("cloud-sphere-surface")
            .size_full()
            .min_w_0()
            .child(self.render_cloud_header_bar(&ui, &tabs, &host.catalog_revision, cx))
            .when(ui.break_ui_mode != BreakUiMode::Normal, |el| {
                el.child(div().px_4().pt_2().child(notice_banner(
                    NoticeTone::InfoBlue,
                    format!("Dev Preview Mode: {}", ui.break_ui_mode.label()),
                    Some(
                        "Synthetic preview fixture data is displayed (not live account balances or spend)."
                            .into(),
                    ),
                    cx,
                )))
            })
            .when_some(active_notice, |el, note| {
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
                        .min_w_0()
                        .overflow_hidden()
                        .map(|pane| match ui.active_tab {
                            CloudTab::Overview => pane.child(self.render_cloud_overview(
                                &ui, &schemas, &taxonomy, stamp, cx,
                            )),
                            CloudTab::Activity => {
                                pane.child(self.render_cloud_activity_tab(&ui, cx))
                            }
                            CloudTab::Provider(key) => {
                                if let Some(schema) = schemas.iter().find(|s| s.key == key) {
                                    pane.child(self.render_provider_detail(
                                        schema, &ui, &taxonomy, stamp, cx,
                                    ))
                                } else {
                                    pane.child(self.render_cloud_overview(
                                        &ui, &schemas, &taxonomy, stamp, cx,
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
                            let btn = Button::new(id).xsmall().label(label).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    st.active_tab = tab;
                                    st.status_notice = None;
                                    cx.notify();
                                },
                            ));
                            if active { btn.primary() } else { btn.ghost() }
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
                let b = Button::new(format!("cloud-{}", mode.id()))
                    .xsmall()
                    .label(mode.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.default_global::<CloudSphereGlobal>()
                            .entry_mut(&this.window_id)
                            .break_ui_mode = mode;
                        cx.notify();
                    }));
                if active { b.primary() } else { b.ghost() }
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
        let names = CloudProviderKey::ALL
            .iter()
            .map(|k| k.short_label())
            .collect::<Vec<_>>()
            .join(" · ");
        v_flex()
            .id("cloud-catalog-summary")
            .w_full()
            .min_w_0()
            .p_3()
            .gap_1p5()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_xs().font_semibold().child(format!(
                "Bundled Signed Provider Catalog (rev {} · {} cloud providers / 20 cloud routes · {} catalog models)",
                host.catalog_revision,
                CloudProviderKey::ALL.len(),
                host.catalog_model_count + 2
            )))
            .child(quiet_value(format!("All paused: {names}"), cx))
    }
}
