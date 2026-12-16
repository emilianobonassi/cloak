//! Schema-driven Cloud & Credits sphere renderer:
//! Overview (`wallets`), ALL 18 cloud provider groups (incl. Antseed P2P Buyer & Arcium
//! Blackthorn GPU-CC) through ONE parameterized `CloudProviderDetailView` resolved strictly
//! by stable `route_id` (zero silent Blackthorn fallback!), virtualized Cloud Activity ledger,
//! per-window `on_window_closed` eviction, and unconditional `LocalOnly`/`Offline`/Tor teardown.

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
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, break_ui_toolbar, card_box, choice_btn, dev_preview_banner,
    mark_deep_link_consumed, notice_banner, parse_deep_link_sub_route, quiet_value,
    window_mount_hook,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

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

    pub(crate) fn render_cloud_sphere(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host_store = self.host_readonly.read(cx);
        let (host, last_dl) = (host_store.host.clone(), host_store.last_deep_link.clone());
        let offline = sess.offline_session_enforced;
        let effective_profile = if offline {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };

        let pending_dl = last_dl.as_deref().and_then(|dl| {
            let (sub, item) = parse_deep_link_sub_route(
                dl,
                &[
                    "Deep link routed to Cloud & Credits (",
                    "Deep link routed to Private Cloud (",
                    "Deep link routed to Cloud (",
                ],
            )?;
            Some((dl.to_owned(), sub.to_owned(), item.map(str::to_owned)))
        });
        let needs_write = pending_dl.is_some()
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
            let consumed_dl = pending_dl
                .as_ref()
                .map(|(raw, _, _)| mark_deep_link_consumed(raw));
            let st = cx
                .default_global::<CloudSphereGlobal>()
                .entry_mut(&self.window_id);
            if let Some((_, sub, item)) = pending_dl {
                st.apply_sub_route(Some(&sub), item.as_deref());
            }
            let stamp = st.reconcile_posture_persistent(
                sess.policy_epoch,
                sess.service_generation,
                effective_profile,
                offline,
                sess.tor_available,
            );
            let out = (st.clone(), stamp);
            if let Some(marked) = consumed_dl {
                self.host_readonly.update(cx, |h, _| {
                    h.last_deep_link = Some(marked);
                });
            }
            out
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
        let taxonomy = evaluate_full_taxonomy(&privacy_ctx, ui.blackthorn_via_tor);
        let schemas = build_provider_schemas(&privacy_ctx, ui.blackthorn_via_tor);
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
            .child(self.render_cloud_header_bar(&ui, &tabs, &host.catalog_revision, cx))
            .when(ui.break_ui_mode != BreakUiMode::Normal, |el| {
                el.child(div().px_4().pt_2().child(dev_preview_banner(
                    ui.break_ui_mode,
                    "Synthetic preview fixture data is displayed (not live account balances or spend).",
                    cx,
                )))
            })
            .when_some(active_notice, |el, note| {
                el.child(div().px_4().pt_2().child(notice_banner(NoticeTone::InfoBlue, note, None, cx)))
            })
            .when(tabs.is_empty(), |el| {
                let names = CloudProviderKey::ALL.iter().map(|k| k.short_label()).collect::<Vec<_>>().join(" · ");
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
                        .child(
                            card_box("cloud-catalog-summary", cx)
                                .gap_1p5()
                                .child(div().text_xs().font_semibold().child(format!(
                                    "Bundled Signed Provider Catalog (rev {} · {} cloud groups · {} catalog models)",
                                    host.catalog_revision, CloudProviderKey::ALL.len(), host.catalog_model_count + 2
                                )))
                                .child(quiet_value(format!("All paused: {names}"), cx)),
                        ),
                )
            })
            .when(!tabs.is_empty(), |el| {
                el.child(div().flex_1().min_h_0().w_full().min_w_0().overflow_hidden().map(|pane| match ui.active_tab {
                    CloudTab::Overview => pane.child(self.render_cloud_overview(&ui, &schemas, &taxonomy, stamp, cx)),
                    CloudTab::Activity => pane.child(self.render_cloud_activity_tab(&ui, cx)),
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
        catalog_rev: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let show_break_ui = cfg!(any(debug_assertions, test, feature = "fixture-pilot"));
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
                            "Catalog rev {catalog_rev} · {} cloud groups · Gen {}",
                            CloudProviderKey::ALL.len(),
                            ui.refresh_generation
                        ),
                        cx,
                    ))
                    .when(show_break_ui, |row| {
                        row.child(break_ui_toolbar(
                            "cloud",
                            ui.break_ui_mode,
                            cx.listener(|this, mode: &BreakUiMode, _, cx| {
                                this.update_cloud_ui(cx, |st| st.break_ui_mode = *mode);
                            }),
                            cx,
                        ))
                    }),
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
                            let (id, label) = match tab {
                                CloudTab::Overview => ("cloud-tab-overview".to_owned(), "Overview"),
                                CloudTab::Activity => ("cloud-tab-activity".to_owned(), "Activity"),
                                CloudTab::Provider(k) => {
                                    (format!("cloud-tab-{}", k.id()), k.short_label())
                                }
                            };
                            choice_btn(
                                id,
                                label,
                                ui.active_tab == tab,
                                cx.listener(move |this, _, _, cx| {
                                    this.update_cloud_ui(cx, |st| {
                                        if st.active_tab != tab {
                                            st.selected_item_id = None;
                                        }
                                        st.active_tab = tab;
                                        st.status_notice = None;
                                    });
                                }),
                            )
                        })),
                )
            })
    }
}
