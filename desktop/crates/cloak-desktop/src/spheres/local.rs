//! Unified 7-Pillar / 17-Page Schema-Driven Local Workspace (`CloakSphere::Local`).
//!
//! Driven by one declarative pillar/page registry (`local/registry.rs`) and shared `cloak-ui-kit`
//! primitives, covering all 7 pillars and 17 3-OS pages with zero duplicated boilerplate,
//! generation-token guarded async actions, unconditional policy-downgrade teardown, and dev-only
//! `/break-ui` stress testing.

mod benchmarks;
mod break_ui;
mod catalog;
mod content_tools;
mod model_download;
mod models_swarm;
mod profile_security;
mod registry;
mod state;
mod voice;

pub(crate) use break_ui::WORST_LONG_NAME;
pub(crate) use registry::{adaptive_row, render_virtual_rows};
pub(crate) use state::{ensure_local_inputs, local_ui_entity};

use crate::spheres::local::registry::{
    LOCAL_PILLARS, LocalPage, LocalPillar, page_spec, pillar_spec, resolve_page_from_route_alias,
};
use crate::state::LocalSubTab;
use crate::workspace::WorkspaceWindow;
use cloak_platform::chrome::{CloakDestination, LocalSubRoute};
use cloak_preferences::PreferenceStatus;
use cloak_ui_kit::{BreakUiMode, NoticeTone, agent_details_strip, notice_banner};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkspaceWindow {
    /// Navigates directly to one of the 17 Local pages while keeping `host_readonly.local_sub_tab`
    /// synchronized for deep-link / test compatibility.
    pub(crate) fn navigate_local_page(&mut self, target: LocalPage, cx: &mut Context<Self>) {
        let coarse = coarse_sub_tab_for_page(target);
        if coarse == LocalSubTab::ModelsAndPacks {
            self.refresh_host_readonly_store(cx);
        }
        self.host_readonly.update(cx, |h, cx| {
            h.local_sub_tab = coarse;
            cx.notify();
        });
        let ent = local_ui_entity(&self.window_id, cx);
        let (should_kick_pqc, should_scan_models_dir) = ent.update(cx, |s, cx| {
            s.active_page = target;
            s.last_synced_sub_tab = coarse;
            cx.notify();
            (
                target == LocalPage::SecretsBroker
                    && s.pqc_audit_report.is_none()
                    && !s.pqc_audit_running,
                matches!(target, LocalPage::Models | LocalPage::Overview),
            )
        });
        if should_kick_pqc {
            self.trigger_offline_pqc_audit(cx);
        }
        if should_scan_models_dir {
            self.refresh_local_models_disk_status(cx);
        }
        cx.notify();
    }

    pub fn apply_local_sub_route(&mut self, sub: Option<&str>, cx: &mut Context<Self>) {
        if let Some(page) = sub.and_then(resolve_page_from_route_alias) {
            self.navigate_local_page(page, cx);
        }
    }

    pub(crate) fn sync_local_from_router(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(CloakDestination::Local { sub }) =
            crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
                matches!(d, CloakDestination::Local { .. })
            })
        else {
            return false;
        };
        let target = resolve_page_from_route_alias(sub.canonical_slug())
            .unwrap_or_else(|| local_page_for_sub_route(sub));
        self.navigate_local_page(target, cx);
        true
    }

    pub(crate) fn set_local_status_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        ent.update(cx, |s, cx| {
            s.status_notice = Some(msg);
            cx.notify();
        });
        cx.notify();
    }

    /// Unified 7-Pillar / 17-Page Local sphere renderer.
    pub(crate) fn render_local_sphere_with_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_private_inbox_from_disk(false, cx);
        let sess = self.session.read(cx).clone();
        let host_store = self.host_readonly.read(cx).clone();
        let pending_prefs = self
            .prefs
            .read(cx)
            .doc
            .items
            .iter()
            .filter(|i| i.status == PreferenceStatus::Pending)
            .count();

        let routed_page = crate::router::consume_destination_for_window(&self.window_id, cx, |d| {
            matches!(d, CloakDestination::Local { .. })
        })
        .and_then(|d| match d {
            CloakDestination::Local { sub } => Some(local_page_for_sub_route(sub)),
            _ => None,
        });
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (
            active_page,
            status_notice,
            break_mode,
            narrow_320,
            show_agent_spec,
            inbox_pending,
            aborted_model,
        ) = ui_ent.update(cx, |st, _cx| {
            // Unconditional teardown when policy tightens to Local only or Offline Session.
            let aborted = st.enforce_policy_teardown(
                sess.policy_epoch,
                sess.security_profile,
                sess.offline_session_enforced,
            );
            // Reconcile typed `CloakDestination::Local` fallback (or legacy `local_sub_tab` switch).
            if let Some(page) = routed_page {
                st.active_page = page;
                st.last_synced_sub_tab = coarse_sub_tab_for_page(page);
            } else if host_store.local_sub_tab != st.last_synced_sub_tab {
                st.active_page = match host_store.local_sub_tab {
                    LocalSubTab::AiProfile => LocalPage::AiProfile,
                    LocalSubTab::MemoryAndProjects => LocalPage::MemoryProjects,
                    LocalSubTab::ModelsAndPacks => LocalPage::Models,
                };
                st.last_synced_sub_tab = host_store.local_sub_tab;
            }
            if host_store.last_deep_link != st.last_synced_deep_link {
                st.last_synced_deep_link = host_store.last_deep_link.clone();
            }
            let inbox_n = st
                .inbox_items
                .iter()
                .filter(|i| i.status == "Inbox")
                .count();
            (
                st.active_page,
                st.status_notice.clone(),
                st.break_ui_mode,
                st.narrow_320_preview,
                st.show_agent_details,
                inbox_n,
                aborted,
            )
        });
        if let Some((spec, models_dir)) = aborted_model {
            self.inspect_aborted_model_on_disk_async(spec, models_dir, cx);
        }

        let active_spec = page_spec(active_page);
        let active_pillar = pillar_spec(active_spec.pillar);
        let attention_count = pending_prefs + inbox_pending;

        v_flex()
            .id("local-sphere-root")
            .size_full()
            .min_w_0()
            // Primary 7-Pillar navigation bar
            .child(
                h_flex()
                    .id("local-pillar-bar")
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .gap_1p5()
                    .flex_wrap()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(LOCAL_PILLARS.iter().map(|pillar| {
                        let selected = pillar.id == active_pillar.id;
                        let target_page = pillar.default_page;
                        let label = if pillar.id == LocalPillar::InboxProfile && attention_count > 0
                        {
                            format!("{} ({attention_count})", pillar.label)
                        } else {
                            pillar.label.to_owned()
                        };
                        let mut btn = Button::new(pillar.element_id)
                            .xsmall()
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate_local_page(target_page, cx);
                            }));
                        btn = if selected { btn.primary() } else { btn.ghost() };
                        btn
                    })),
            )
            // Secondary subpage bar when pillar has > 1 page
            .when(active_pillar.pages.len() > 1, |el| {
                el.child(
                    h_flex()
                        .id("local-subpage-bar")
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_1p5()
                        .gap_1p5()
                        .flex_wrap()
                        .bg(cx.theme().secondary)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .children(active_pillar.pages.iter().copied().map(|pg| {
                            let spec = page_spec(pg);
                            let selected = pg == active_page;
                            let mut btn = Button::new(spec.element_id)
                                .xsmall()
                                .label(spec.title)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate_local_page(pg, cx);
                                }));
                            btn = if selected { btn.primary() } else { btn.ghost() };
                            btn
                        })),
                )
            })
            // Optional Agent Details boundary strip (driven from declarative PageSpec)
            .when(show_agent_spec, |el| {
                let spec_md = active_spec.agent_details.markdown_summary();
                let subtitle = active_spec.subtitle;
                el.child(
                    v_flex()
                        .px_3()
                        .pt_2()
                        .gap_1()
                        .child(agent_details_strip(
                            &active_spec.agent_details,
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(spec_md.clone()));
                            },
                            cx,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(subtitle),
                        ),
                )
            })
            // Dismissible transient status notice banner
            .when_some(status_notice, |el, msg| {
                el.child(
                    h_flex()
                        .px_3()
                        .pt_2()
                        .gap_2()
                        .items_start()
                        .child(div().flex_1().min_w_0().child(notice_banner(
                            NoticeTone::Neutral,
                            "Local Status",
                            Some(msg.into()),
                            cx,
                        )))
                        .child(
                            Button::new("local-status-dismiss")
                                .xsmall()
                                .ghost()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ent = local_ui_entity(&this.window_id, cx);
                                    ent.update(cx, |s, cx| {
                                        s.status_notice = None;
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        ),
                )
            })
            // Active page content (optionally constrained to 320px during dev /break-ui preview)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .map(|container| {
                        let inner = div()
                            .h_full()
                            .min_w_0()
                            .overflow_hidden()
                            .map(|el| {
                                if narrow_320 {
                                    el.w(px(320.)).border_r_1().border_color(cx.theme().border)
                                } else {
                                    el.w_full()
                                }
                            })
                            .child(self.render_local_active_page(active_page, cx));
                        container.child(inner)
                    }),
            )
            // Dev-only `/break-ui` stress-test bar (never compiled into release builds without feature)
            .when(
                cfg!(any(debug_assertions, feature = "fixture-pilot")),
                |el| {
                    el.child(self.render_local_break_ui_bar(
                        break_mode,
                        narrow_320,
                        show_agent_spec,
                        cx,
                    ))
                },
            )
    }

    fn render_local_active_page(&self, page: LocalPage, cx: &mut Context<Self>) -> AnyElement {
        match page {
            LocalPage::Models => self.render_local_models_page(cx).into_any_element(),
            LocalPage::Benchmarks => self.render_local_benchmarks_page(cx).into_any_element(),
            LocalPage::Swarm => self.render_local_swarm_page(cx).into_any_element(),
            LocalPage::Library => self.render_local_library_page(cx).into_any_element(),
            LocalPage::Websites => self.render_local_websites_page(cx).into_any_element(),
            LocalPage::Notebooks => self.render_local_notebooks_page(cx).into_any_element(),
            LocalPage::Recipes => self.render_local_recipes_page(cx).into_any_element(),
            LocalPage::Voice => self.render_local_voice_page(cx).into_any_element(),
            LocalPage::Media => self.render_local_media_page(cx).into_any_element(),
            LocalPage::Inbox => self.render_local_inbox_page(cx).into_any_element(),
            LocalPage::AiProfile => self.render_local_ai_profile_sphere(cx).into_any_element(),
            LocalPage::MemoryProjects => {
                self.render_local_memory_and_projects(cx).into_any_element()
            }
            LocalPage::SecretsBroker => self.render_local_secrets_page(cx).into_any_element(),
            LocalPage::Datasets => self.render_local_datasets_page(cx).into_any_element(),
            LocalPage::Archive => self.render_local_archive_page(cx).into_any_element(),
            LocalPage::LocalAccess => self.render_local_access_page(cx).into_any_element(),
            LocalPage::Overview => self.render_local_overview_page(cx).into_any_element(),
        }
    }

    fn render_local_break_ui_bar(
        &self,
        active_mode: BreakUiMode,
        narrow_320: bool,
        show_agent_spec: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        h_flex()
            .id("local-break-ui-chrome")
            .w_full()
            .min_w_0()
            .px_3()
            .py_1p5()
            .gap_1p5()
            .flex_wrap()
            .items_center()
            .justify_between()
            .bg(cx.theme().secondary)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child("/break-ui (dev):"),
                    )
                    .children(BreakUiMode::ALL.iter().copied().map(|mode| {
                        let selected = mode == active_mode;
                        let mut b = Button::new(format!("local-{}", mode.id()))
                            .xsmall()
                            .label(mode.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.break_ui_mode = mode;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        b = if selected { b.primary() } else { b.ghost() };
                        b
                    })),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child({
                        let mut b = Button::new("local-break-ui-agent-spec")
                            .xsmall()
                            .label(if show_agent_spec {
                                "Agent Spec: ON"
                            } else {
                                "Agent Spec"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.show_agent_details = !s.show_agent_details;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        b = if show_agent_spec {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b
                    })
                    .child({
                        let mut b = Button::new("local-break-ui-320px")
                            .xsmall()
                            .label(if narrow_320 {
                                "320px: ON"
                            } else {
                                "320px pane"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.narrow_320_preview = !s.narrow_320_preview;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        b = if narrow_320 { b.primary() } else { b.ghost() };
                        b
                    }),
            )
    }
}

fn coarse_sub_tab_for_page(target: LocalPage) -> LocalSubTab {
    match target {
        LocalPage::AiProfile | LocalPage::Inbox => LocalSubTab::AiProfile,
        LocalPage::MemoryProjects => LocalSubTab::MemoryAndProjects,
        _ => LocalSubTab::ModelsAndPacks,
    }
}

const fn local_page_for_sub_route(sub: LocalSubRoute) -> LocalPage {
    match sub {
        LocalSubRoute::Overview => LocalPage::Overview,
        LocalSubRoute::Models => LocalPage::Models,
        LocalSubRoute::Benchmarks => LocalPage::Benchmarks,
        LocalSubRoute::Swarm => LocalPage::Swarm,
        LocalSubRoute::Files => LocalPage::Library,
        LocalSubRoute::Websites => LocalPage::Websites,
        LocalSubRoute::Notebooks => LocalPage::Notebooks,
        LocalSubRoute::Recipes => LocalPage::Recipes,
        LocalSubRoute::Voice => LocalPage::Voice,
        LocalSubRoute::Media => LocalPage::Media,
        LocalSubRoute::Inbox => LocalPage::Inbox,
        LocalSubRoute::AiProfile => LocalPage::AiProfile,
        LocalSubRoute::MemoryProjects => LocalPage::MemoryProjects,
        LocalSubRoute::SecretsBroker => LocalPage::SecretsBroker,
        LocalSubRoute::OfflinePacks => LocalPage::Datasets,
        LocalSubRoute::Archive => LocalPage::Archive,
        LocalSubRoute::LocalAccess => LocalPage::LocalAccess,
    }
}
