//! 2-part Cloud Provider / Model Picker covering all 20+1 routes (Local Built-in, External
//! Loopback, Blackthorn, Venice, NEAR, Pearl, Malibu, Phala, Surplus, Boundless, zkAPI, Orbio,
//! OpenGradient, etc.), First-Turn Route Lock handoff banner, and Missing-Model inline guidance
//! (`PRD §3.2, §4.1, §4.2, §7.3`).

use super::state::ChatViewCtx;
use cloak_desktop_service::{
    AgentRunState, ConversationThread, LocalPickerModel,
    domains::workspace_agent::catalog::ROUTE_CATALOG,
};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, format_bytes, format_usd_micros, notice_banner,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const PICKER_GROUPS: &[&str] = &[
    "Local",
    "Anonymous Cloud",
    "Private Cloud",
    "Orbio",
    "OpenGradient",
];

/// Renders the 2-part Provider Group / Model Picker driven directly by `ROUTE_CATALOG`.
pub(crate) fn render_two_part_route_picker(
    thread: &ConversationThread,
    view_ctx: &ChatViewCtx<'_>,
    cx: &App,
) -> Stateful<Div> {
    let ws = view_ctx.ws;
    let profile = view_ctx.sess.security_profile;
    let offline = view_ctx.sess.offline_session_enforced;
    let ui = view_ctx.ui;
    let service = view_ctx.service;
    let parent = view_ctx.parent;
    let selected_group = ui.read(cx).picker_group.clone();
    let group_routes: Vec<_> = ROUTE_CATALOG
        .iter()
        .filter(|r| r.provider_group == selected_group)
        .collect();

    v_flex()
        .id("chat-two-part-route-picker")
        .w_full()
        .min_w_0()
        .p_3()
        .gap_2()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .child("Model & Route Picker (20+1 routes)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "Choose where inference runs. Changing routes after turn 1 starts a fresh chat.",
                                ),
                        ),
                )
                .child({
                    let ui_c = ui.clone();
                    Button::new("chat-picker-close")
                        .xsmall()
                        .ghost()
                        .label("Done")
                        .on_click(move |_, _, cx| {
                            ui_c.update(cx, |u, cx| {
                                u.picker_open = false;
                                cx.notify();
                            });
                        })
                }),
        )
        // Part 1: Provider group tabs
        .child(
            h_flex()
                .w_full()
                .gap_1()
                .flex_wrap()
                .children(PICKER_GROUPS.iter().copied().map(|grp| {
                    let active = selected_group == grp;
                    let ui_c = ui.clone();
                    let grp_owned = grp.to_owned();
                    let mut btn = Button::new(format!("chat-picker-grp-{grp}"))
                        .xsmall()
                        .label(grp)
                        .on_click(move |_, _, cx| {
                            ui_c.update(cx, |u, cx| {
                                u.picker_group = grp_owned.clone();
                                cx.notify();
                            });
                        });
                    btn = if active { btn.primary() } else { btn.ghost() };
                    btn
                })),
        )
        // Part 2: Routes & Models inside selected group
        .child(
            v_flex()
                .id("chat-picker-routes-scroll")
                .max_h(px(260.))
                .gap_1p5()
                .overflow_y_scroll()
                .children(group_routes.into_iter().map(|route| {
                    let allowed = route.is_allowed(profile, offline);
                    let tags = route.privacy_tags.join(" · ");
                    let is_builtin_local = route.route_id == "local";
                    let has_installed_local = ws
                        .local_models
                        .iter()
                        .any(|m| m.running || (m.installed && m.runnable_on_host));
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .child(route.display_name),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(if allowed {
                                            format!("{tags} · {}", route.destination_host)
                                        } else {
                                            format!("Blocked in current profile · {tags}")
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(route.retention_summary),
                        )
                        .when(is_builtin_local && !has_installed_local, |el| {
                            let par_loc = parent.clone();
                            el.child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(concat!(
                                                "No local model installed yet. Download any ",
                                                "curated model in Local → Models or import a GGUF file."
                                            )),
                                    )
                                    .child(
                                        Button::new("chat-picker-open-local-models")
                                            .xsmall()
                                            .ghost()
                                            .label("Open Local Models")
                                            .on_click(move |_, window, cx| {
                                                par_loc.update(cx, |v, cx| {
                                                    let _ = v.apply_deep_link(
                                                        "cloak://local-models",
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                            )
                        })
                        .child(if is_builtin_local {
                            render_live_local_model_buttons(
                                thread,
                                &ws.local_models,
                                allowed,
                                service,
                                ui,
                                parent,
                            )
                            .into_any_element()
                        } else {
                            h_flex()
                                .w_full()
                                .gap_1()
                                .flex_wrap()
                                .children(route.models.iter().map(|m| {
                                    let is_sel = thread.selected_route_id == route.route_id
                                        && (thread.selected_model_id.as_deref() == Some(m.id)
                                            || (thread.selected_model_id.is_none()
                                                && thread.selected_model == m.display_name));
                                    let svc = service.clone();
                                    let par = parent.clone();
                                    let ui_c = ui.clone();
                                    let rid = route.route_id.to_owned();
                                    let mid = m.id.to_owned();
                                    let mname = m.display_name.to_owned();
                                    let is_cloud = route.is_cloud;
                                    let cost_note = if m.input_micro_usd_per_1k == 0 {
                                        "$0".to_owned()
                                    } else {
                                        format!(
                                            "{}/1k in",
                                            format_usd_micros(m.input_micro_usd_per_1k)
                                        )
                                    };
                                    let mut b =
                                        Button::new(format!("pick-{}-{}", route.route_id, m.id))
                                            .xsmall()
                                            .label(format!("{} · {cost_note}", m.display_name))
                                            .disabled(!allowed)
                                            .on_click(move |_, _, cx| {
                                                let _ = svc
                                                    .workspace_request_route_change_with_id(
                                                        &rid,
                                                        Some(&mid),
                                                        &mname,
                                                        is_cloud,
                                                    );
                                                ui_c.update(cx, |u, cx| {
                                                    u.picker_open = false;
                                                    cx.notify();
                                                });
                                                par.update(cx, |_, cx| cx.notify());
                                            });
                                    b = if is_sel { b.primary() } else { b.ghost() };
                                    b
                                }))
                                .into_any_element()
                        })
                })),
        )
}

fn local_model_status_badge(m: &LocalPickerModel) -> &'static str {
    if m.running {
        "Running"
    } else if m.imported && m.installed {
        if m.runnable_on_host {
            "Imported"
        } else {
            "Imported · External runtime"
        }
    } else if m.installed {
        if m.runnable_on_host {
            "Installed"
        } else {
            "Installed · External runtime"
        }
    } else if !m.runnable_on_host {
        "Not installed · External runtime"
    } else {
        "Not installed"
    }
}

fn render_live_local_model_buttons(
    thread: &ConversationThread,
    local_models: &[LocalPickerModel],
    allowed: bool,
    service: &cloak_desktop_service::DesktopService,
    ui: &Entity<super::state::ChatUiState>,
    parent: &Entity<crate::workspace::WorkspaceWindow>,
) -> Stateful<Div> {
    h_flex()
        .id("chat-picker-live-local-models")
        .w_full()
        .gap_1()
        .flex_wrap()
        .children(local_models.iter().map(|m| {
            let is_sel = thread.selected_route_id == "local"
                && (thread.selected_model_id.as_deref().is_some_and(|sid| {
                    sid.eq_ignore_ascii_case(&m.model_id)
                        || (!m.imported
                            && !m.manifest_name.is_empty()
                            && sid.eq_ignore_ascii_case(&m.manifest_name))
                }) || (thread.selected_model_id.is_none()
                    && !thread.selected_model.trim().is_empty()
                    && thread.selected_model == m.display_name));
            let badge = local_model_status_badge(m);
            let label = format!("{} · {badge}", end_truncate(&m.display_name, 34));
            let svc = service.clone();
            let par = parent.clone();
            let ui_c = ui.clone();
            let mid = m.model_id.clone();
            let mname = m.display_name.clone();
            let mut b = Button::new(format!("pick-local-{}", m.model_id))
                .xsmall()
                .label(label)
                .disabled(!allowed)
                .on_click(move |_, _, cx| {
                    let _ = svc.workspace_request_route_change_with_id(
                        "local",
                        Some(&mid),
                        &mname,
                        false,
                    );
                    ui_c.update(cx, |u, cx| {
                        u.picker_open = false;
                        cx.notify();
                    });
                    par.update(cx, |_, cx| cx.notify());
                });
            b = if is_sel { b.primary() } else { b.ghost() };
            b
        }))
}

/// First-Turn Route Lock banner offering *Start a new chat* with an optional user-reviewed excerpt.
pub(crate) fn render_route_lock_banner(
    thread: &ConversationThread,
    view_ctx: &ChatViewCtx<'_>,
    cx: &App,
) -> Option<Stateful<Div>> {
    let ui = view_ctx.ui;
    let chat_input = view_ctx.chat_input;
    let service = view_ctx.service;
    let parent = view_ctx.parent;
    let prompt = thread.route_change_prompt.as_ref()?;
    let pending = thread.pending_route_switch.clone();
    let pending_model_id = thread.pending_route_switch_model_id.clone();
    let excerpt_inp = ui.read(cx).excerpt_input.clone();

    Some(
        v_flex()
            .id("chat-route-lock-banner")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(notice_banner(
                NoticeTone::SecurityOrange,
                "First-turn route lock protects your history",
                Some(prompt.clone().into()),
                cx,
            ))
            .when_some(pending, |el, (next_route, next_model)| {
                let svc = service.clone();
                let par = parent.clone();
                let ui_c = view_ctx.ui.clone();
                let c_inp = chat_input.clone();
                let e_inp = excerpt_inp.clone();
                let prev_id = thread.id.clone();
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            Input::new(&excerpt_inp)
                                .id("chat-route-lock-excerpt")
                                .flex_1(),
                        )
                        .child(
                            Button::new("chat-route-lock-new-chat")
                                .xsmall()
                                .primary()
                                .label(format!("Start a new chat on {next_model}"))
                                .on_click(move |_, window, cx| {
                                    let cur_draft = c_inp.read(cx).value().to_string();
                                    svc.workspace_save_thread_draft(&prev_id, &cur_draft);
                                    let excerpt = e_inp.read(cx).value().to_string();
                                    let next = svc.workspace_start_new_chat_for_route_with_id(
                                        &next_route,
                                        pending_model_id.as_deref(),
                                        &next_model,
                                        Some(&excerpt),
                                    );
                                    if next.active_thread_id != prev_id {
                                        let fresh_draft = next
                                            .active_thread
                                            .as_deref()
                                            .map(|t| t.draft.clone())
                                            .unwrap_or_default();
                                        c_inp.update(cx, |inp, cx| {
                                            inp.set_value(fresh_draft, window, cx);
                                        });
                                        e_inp.update(cx, |inp, cx| inp.set_value("", window, cx));
                                        ui_c.update(cx, |u, _| {
                                            u.active_draft_thread_id = next.active_thread_id;
                                        });
                                    }
                                    par.update(cx, |_, cx| cx.notify());
                                }),
                        ),
                )
            }),
    )
}

/// Missing-model inline guidance card (`PRD §4.2`): one tested choice, size, available disk,
/// full clickable wrapped source URL, local file import, and strict offline protection.
pub(crate) fn render_missing_model_card(view_ctx: &ChatViewCtx<'_>, cx: &App) -> Stateful<Div> {
    let ws = view_ctx.ws;
    let offline = view_ctx.sess.offline_session_enforced;
    let ui = view_ctx.ui;
    let service = view_ctx.service;
    let parent = view_ctx.parent;
    let rec = &ws.missing_model_guidance;
    let show_import = ui.read(cx).show_model_import;
    let import_inp = ui.read(cx).model_import_input.clone();
    let url = rec.download_url.clone();

    v_flex()
        .id("chat-missing-model-card")
        .w_full()
        .min_w_0()
        .p_3()
        .gap_2()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_sm()
                .font_semibold()
                .child("No local model ready yet"),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "Recommended curated model: {} [{}] ({}) · Size: {} · Available disk: {}",
                    rec.display_name,
                    rec.model_id,
                    rec.quant_label,
                    format_bytes(rec.size_bytes),
                    format_bytes(rec.available_disk_bytes),
                )),
        )
        .when(!rec.alternative_models.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Also curated in Local → Models: {}",
                        rec.alternative_models.join(" · ")
                    )),
            )
        })
        // Full clickable wrapped source URL (PRD §4.2 & §4.3)
        .child({
            let ui_c = ui.clone();
            let url_copy = url.clone();
            v_flex()
                .w_full()
                .min_w_0()
                .p_2()
                .gap_1()
                .rounded_sm()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("Source URL ({}):", rec.sha256_prefix)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().primary)
                        .child(url.clone()),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            Button::new("chat-missing-model-copy-url")
                                .xsmall()
                                .ghost()
                                .label("Copy full URL")
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        url_copy.clone(),
                                    ));
                                    ui_c.update(cx, |u, cx| {
                                        u.bump_gen_and_toast("Copied verified model URL.");
                                        cx.notify();
                                    });
                                }),
                        )
                        .child({
                            let par = parent.clone();
                            Button::new("chat-missing-model-open-local")
                                .xsmall()
                                .primary()
                                .disabled(offline)
                                .label(if offline {
                                    "Download blocked (Offline)"
                                } else {
                                    "Open Local Models to install"
                                })
                                .on_click(move |_, window, cx| {
                                    par.update(cx, |v, cx| {
                                        let _ =
                                            v.apply_deep_link("cloak://local-models", window, cx);
                                    });
                                })
                        })
                        .child({
                            let ui_i = ui.clone();
                            Button::new("chat-missing-model-import-toggle")
                                .xsmall()
                                .ghost()
                                .label("Import local file")
                                .on_click(move |_, _, cx| {
                                    ui_i.update(cx, |u, cx| {
                                        u.show_model_import = !u.show_model_import;
                                        cx.notify();
                                    });
                                })
                        }),
                )
        })
        .when(offline, |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(rec.offline_blocked_reason),
            )
        })
        .when(show_import, |el| {
            let svc = service.clone();
            let par = parent.clone();
            let ui_c = ui.clone();
            let inp_c = import_inp.clone();
            let par_browse = parent.clone();
            let ui_browse = ui.clone();
            let inp_browse = import_inp.clone();
            let pick_disabled = view_ctx.sess.locked
                || ui.read(cx).break_ui_mode != BreakUiMode::Normal
                || crate::workspace::WorkspaceWindow::is_settings_break_ui_active_readonly(
                    &parent.read(cx).window_id,
                    cx,
                );
            el.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Input::new(&import_inp)
                            .id("chat-model-import-input")
                            .flex_1()
                            .min_w(px(140.)),
                    )
                    .child(
                        Button::new("chat-model-import-browse-btn")
                            .xsmall()
                            .ghost()
                            .disabled(pick_disabled)
                            .label("Browse…")
                            .accessibility_label("Browse for a .gguf model file or MLX folder")
                            .tooltip(if view_ctx.sess.locked {
                                "Unlock Cloak to browse for a model"
                            } else if pick_disabled {
                                "Disabled while BreakUI preview is active"
                            } else {
                                "Choose a local .gguf file or MLX folder"
                            })
                            .on_click(move |_, window, cx| {
                                super::prompt_chat_path_into_input(
                                    PathPromptOptions {
                                        files: true,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some(
                                            "Choose a .gguf model file or MLX folder".into(),
                                        ),
                                    },
                                    inp_browse.clone(),
                                    ui_browse.clone(),
                                    par_browse.clone(),
                                    window,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new("chat-model-import-submit")
                            .xsmall()
                            .primary()
                            .label("Import offline")
                            .on_click(move |_, window, cx| {
                                let p = inp_c.read(cx).value().to_string();
                                let snap = svc.workspace_import_local_model(&p);
                                let import_failed = snap.active_thread.as_deref().is_some_and(|t| {
                                    matches!(
                                        &t.run_state,
                                        AgentRunState::NeedsReview { reason }
                                            if reason.starts_with("Could not import")
                                    )
                                });
                                if !import_failed {
                                    inp_c.update(cx, |s, cx| s.set_value("", window, cx));
                                    ui_c.update(cx, |u, cx| {
                                        u.show_model_import = false;
                                        u.bump_gen_and_toast("Imported local model offline.");
                                        cx.notify();
                                    });
                                } else {
                                    ui_c.update(cx, |u, cx| {
                                        u.bump_gen_and_toast(
                                            "Model path not found or unsupported — choose a .gguf file or MLX folder.",
                                        );
                                        cx.notify();
                                    });
                                }
                                par.update(cx, |_, cx| cx.notify());
                            }),
                    ),
            )
        })
}
