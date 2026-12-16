//! Local sphere renderer: AI Profile + Models & Offline Packs (`WP-2B` / `WP-2C` seam).

use crate::state::LocalSubTab;
use crate::workspace::WorkspaceWindow;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkspaceWindow {
    /// Local sphere shell with sub-tabs: `AI Profile` (default) and `Models & Packs` (read-only).
    pub(crate) fn render_local_sphere_with_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sub_tab = self.host_readonly.read(cx).local_sub_tab;
        v_flex()
            .id("local-sphere-root")
            .size_full()
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child({
                        let mut btn = Button::new("local-tab-ai-profile")
                            .xsmall()
                            .label("AI Profile")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.host_readonly.update(cx, |h, cx| {
                                    h.local_sub_tab = LocalSubTab::AiProfile;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        btn = if sub_tab == LocalSubTab::AiProfile {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn
                    })
                    .child({
                        let mut btn = Button::new("local-tab-projects")
                            .xsmall()
                            .label("Memory & Projects")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.host_readonly.update(cx, |h, cx| {
                                    h.local_sub_tab = LocalSubTab::MemoryAndProjects;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        btn = if sub_tab == LocalSubTab::MemoryAndProjects {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn
                    })
                    .child({
                        let mut btn = Button::new("local-tab-models-packs")
                            .xsmall()
                            .label("Models & Offline Packs")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_host_readonly_store(cx);
                                this.host_readonly.update(cx, |h, cx| {
                                    h.local_sub_tab = LocalSubTab::ModelsAndPacks;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        btn = if sub_tab == LocalSubTab::ModelsAndPacks {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .map(|el| match sub_tab {
                        LocalSubTab::AiProfile => el.child(self.render_local_ai_profile_sphere(cx)),
                        LocalSubTab::MemoryAndProjects => {
                            el.child(self.render_local_memory_and_projects(cx))
                        }
                        LocalSubTab::ModelsAndPacks => {
                            el.child(self.render_local_models_and_packs(cx))
                        }
                    }),
            )
    }

    fn render_local_memory_and_projects(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.service.workspace_agent_snapshot();
        v_flex()
            .id("local-memory-projects-surface")
            .size_full()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_semibold().child("Memory & Projects"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        "Inspect active folder grants, scoped paths, and revoke project access at any time.",
                                    ),
                            ),
                    )
                    .child(
                        Button::new("local-projects-try-sample")
                            .xsmall()
                            .primary()
                            .label("Try sample (Juniper Pottery)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.service.workspace_try_juniper_sample();
                                cx.notify();
                            })),
                    ),
            )
            .when(ws.grants.is_empty(), |el| {
                el.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            "No project folders granted yet. Use Try sample above or grant a folder in Chat Agent mode.",
                        ),
                )
            })
            .children(ws.grants.into_iter().map(|grant| {
                let grant_id = grant.id.clone();
                let state_label = if grant.revoked {
                    "Revoked"
                } else if grant.disposable_sample {
                    "Active · Disposable sample"
                } else {
                    "Active · Scoped folder"
                };
                h_flex()
                    .id(format!("project-grant-{}", grant.id))
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!("{} · {state_label}", grant.name)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · gen {} · excluded: {}",
                                        grant.root_path.display(),
                                        grant.generation,
                                        grant.excluded_patterns.join(", ")
                                    )),
                            ),
                    )
                    .when(!grant.revoked, |row| {
                        row.child(
                            Button::new(format!("revoke-grant-{grant_id}"))
                                .xsmall()
                                .danger()
                                .label("Revoke access")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.service.workspace_revoke_grant(&grant_id);
                                    cx.notify();
                                })),
                        )
                    })
            }))
    }

    fn render_local_models_and_packs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host_readonly.read(cx).host.clone();
        h_flex()
            .id("local-models-packs-surface")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                v_flex()
                    .id("local-models-catalog-col")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Local Models Catalog ({} curated · read-only scan)",
                        host.local_models.len()
                    )))
                    .children(host.local_models.into_iter().map(|m| {
                        let status = if m.installed {
                            "Installed"
                        } else if m.has_partials {
                            "Partial download"
                        } else {
                            "Available"
                        };
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_semibold().child(m.display_name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {} · {}.{} GiB RAM · {}",
                                        m.role_title,
                                        m.engine,
                                        m.memory_gib_tenths / 10,
                                        m.memory_gib_tenths % 10,
                                        status
                                    )),
                            )
                    })),
            )
            .child(
                v_flex()
                    .id("local-offline-packs-col")
                    .w(px(320.))
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Offline Packs ({} bundles)",
                        host.offline_packs.len()
                    )))
                    .children(host.offline_packs.into_iter().map(|pack| {
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_semibold().child(pack.name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{}/{} files installed · Level {} · {}",
                                        pack.installed_files,
                                        pack.total_files,
                                        pack.active_level,
                                        if pack.searchable {
                                            "Searchable in Local"
                                        } else {
                                            "Reference bundle"
                                        }
                                    )),
                            )
                    })),
            )
    }
}
