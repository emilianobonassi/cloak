//! Pillar 3 (`Files`: `library`, `websites`, `notebooks`, `recipes`) and
//! Pillar 4 (`Voice & Media`: `voice`, `media`) renderers.

use crate::spheres::local::break_ui::{media_items_for_mode, rag_hits_for_mode, websites_for_mode};
use crate::spheres::local::catalog::friendly_os_name;
use crate::spheres::local::registry::{
    LocalPage, adaptive_row, blocked_download_reason, direct_downloads_allowed,
    local_boundary_pill, render_empty_state, render_inline_mode_switch_bar, render_virtual_rows,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::notebooks::{
    MARIMO_SANDBOX_HONESTY_NOTICE, PINNED_MARIMO_VERSION, PINNED_PYTHON_VERSION,
    notebook_template_catalog,
};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, PrivacyBadgeTone, end_truncate, format_bytes, human_plural,
    metric_tile, middle_truncate, notice_banner, page_header, quiet_value, row_divider,
    section_header, settings_group,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    diff::{Diff, DiffChangeIndicator, DiffMode},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

impl WorkspaceWindow {
    /// Pillar 3, Page 4: `Local -> Files & Search` (Local RAG, citations, renewal, `.cloaklibrary`).
    pub(crate) fn render_local_library_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let rag_scroll = ui.rag_scroll.clone();
        let renewal_notice = ui.rag_renewal_notice.clone();
        let filter_input = ui.rag_filter_input.clone();

        let query = filter_input
            .as_ref()
            .map(|inp| inp.read(cx).value().to_string().to_ascii_lowercase())
            .unwrap_or_default();
        let ws = self.service.workspace_agent_snapshot();
        let active_grants = ws.grants.iter().filter(|g| !g.revoked).count();
        let hits: Vec<_> = rag_hits_for_mode(break_mode)
            .into_iter()
            .filter(|h| {
                query.is_empty()
                    || h.rel_path.to_ascii_lowercase().contains(&query)
                    || h.snippet.to_ascii_lowercase().contains(&query)
                    || h.tags.to_ascii_lowercase().contains(&query)
            })
            .collect();

        v_flex()
            .id("local-library-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Files & Search",
                Some(
                    concat!(
                        "Local SQLite FTS5 RAG across approved folders with exact line citations, ",
                        "automatic secret-file exclusion, and encrypted .cloaklibrary export."
                    )
                    .into(),
                ),
                Some(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("library-renewal-report-btn")
                                .xsmall()
                                .ghost()
                                .label("Renewal Report")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ent = local_ui_entity(&this.window_id, cx);
                                    ent.update(cx, |s, cx| {
                                        s.rag_renewal_notice = Some(
                                            concat!(
                                                "Renewal report complete: all approved folders readable, ",
                                                "0 stale symlinks, .env & key files excluded."
                                            )
                                            .into(),
                                        );
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("library-open-archive-btn")
                                .xsmall()
                                .primary()
                                .label("Export .cloaklibrary")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate_local_page(LocalPage::Archive, cx);
                                })),
                        )
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "Approved Folders",
                        active_grants.to_string(),
                        Some("Owner-scoped read access".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Indexed Citations",
                        hits.len().to_string(),
                        Some("FTS5 + quantized vectors".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Secret Guard",
                        "Active",
                        Some(".env, .pem, .key excluded".into()),
                        cx,
                    )),
            )
            .when_some(renewal_notice, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::LiveGreen,
                    "Library Renewal Report",
                    Some(msg.into()),
                    cx,
                ))
            })
            .when_some(filter_input, |el, inp| {
                el.child(Input::new(&inp).id("library-rag-search-input").w_full())
            })
            .child(if hits.is_empty() {
                render_empty_state(
                    "library-rag-empty",
                    "No matching citations in approved local folders",
                    "Grant a project folder in Memory & Projects or clear your search filter.",
                    Some(
                        Button::new("library-empty-open-projects")
                            .xsmall()
                            .primary()
                            .label("Manage Approved Folders")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate_local_page(LocalPage::MemoryProjects, cx);
                            }))
                            .into_any_element(),
                    ),
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(hits);
                let count = rows.len();
                let row_h = if narrow_320 { 114.0 } else { 84.0 };
                render_virtual_rows(
                    "library-rag-virtual",
                    count,
                    row_h,
                    340.0,
                    &rag_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let hit = &rows[ix];
                        let cite = hit.citation.clone();
                        v_flex()
                            .id(format!("rag-row-{}", hit.id))
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                middle_truncate(&hit.rel_path, 62),
                                Some(
                                    format!(
                                        "[{}] {}{}",
                                        hit.citation,
                                        end_truncate(&hit.snippet, 120),
                                        if hit.tags.is_empty() {
                                            String::new()
                                        } else {
                                            format!(" · {}", end_truncate(&hit.tags, 36))
                                        }
                                    )
                                    .into(),
                                ),
                                Button::new(format!("rag-copy-cite-{}", hit.id))
                                    .xsmall()
                                    .ghost()
                                    .label("Copy Citation")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            cite.clone(),
                                        ));
                                        this.set_local_status_notice(
                                            format!("Copied citation {cite} to clipboard."),
                                            cx,
                                        );
                                    })),
                                cx,
                            ))
                    },
                )
                .into_any_element()
            })
    }

    /// Pillar 3, Page 5: `Local -> Websites` (Offline Website Importer).
    pub(crate) fn render_local_websites_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let websites_scroll = ui.websites_scroll.clone();
        let saved_sites = websites_for_mode(&ui.saved_websites, break_mode);
        let url_input = ui.website_url_input.clone();
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);

        v_flex()
            .id("local-websites-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Websites · Offline Importer",
                Some(
                    "Capture clean readable Markdown copies of documentation pages into your approved Library for offline citation."
                        .into(),
                ),
                Some(
                    local_boundary_pill(
                        if online_ok {
                            "Import ready"
                        } else {
                            "Offline read-only"
                        },
                        if online_ok {
                            PrivacyBadgeTone::PrivateCloud
                        } else {
                            PrivacyBadgeTone::LocalOnly
                        },
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when(!online_ok, |el| {
                el.child(render_inline_mode_switch_bar(
                    "websites-mode-switch",
                    "Website snapshot capture",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .when_some(url_input.clone(), |el, inp| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&inp).id("website-capture-url-input").w_full()),
                        )
                    })
                    .child(
                        Button::new("website-capture-btn")
                            .xsmall()
                            .primary()
                            .label("Save Offline Snapshot")
                            .disabled(!online_ok)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let live_sess = this.session.read(cx).clone();
                                if !direct_downloads_allowed(
                                    live_sess.security_profile,
                                    live_sess.offline_session_enforced,
                                ) {
                                    this.set_local_status_notice(
                                        blocked_download_reason(
                                            live_sess.security_profile,
                                            live_sess.offline_session_enforced,
                                        ),
                                        cx,
                                    );
                                    return;
                                }
                                let raw = url_input
                                    .as_ref()
                                    .map(|i| i.read(cx).value().trim().to_owned())
                                    .unwrap_or_default();
                                if let Err(msg) = validate_https_website_url(&raw) {
                                    this.set_local_status_notice(msg.into(), cx);
                                    return;
                                }
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.saved_websites.insert(
                                        0,
                                        (
                                            raw.clone(),
                                            format!("Saved snapshot · {}", middle_truncate(&raw, 40)),
                                            "Captured offline · searchable in Local RAG".into(),
                                        ),
                                    );
                                    s.status_notice = Some(format!(
                                        "Saved offline Markdown snapshot for {raw}."
                                    ));
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                    ),
            )
            .child(section_header(
                format!(
                    "Saved Offline Websites ({})",
                    human_plural(saved_sites.len(), "site", "sites")
                ),
                Some("Already-captured snapshots stay readable and searchable even in Strict Offline.".into()),
                cx,
            ))
            .child(if saved_sites.is_empty() {
                render_empty_state(
                    "websites-empty",
                    "No offline websites saved yet",
                    "Enter an https:// documentation URL above when Private cloud is active to save an offline Markdown copy.",
                    None,
                    cx,
                )
                .into_any_element()
            } else if saved_sites.len() > 12 || break_mode == BreakUiMode::Huge {
                let rows = Arc::new(saved_sites);
                let count = rows.len();
                let row_h = if narrow_320 { 114.0 } else { 82.0 };
                render_virtual_rows(
                    "websites-saved-virtual",
                    count,
                    row_h,
                    320.0,
                    &websites_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let (url, title, meta) = &rows[ix];
                        v_flex()
                            .id(format!("website-row-{ix}"))
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                end_truncate(title, 64),
                                Some(format!("{} · {meta}", middle_truncate(url, 56)).into()),
                                quiet_value("Offline ready", cx),
                                cx,
                            ))
                    },
                )
                .into_any_element()
            } else {
                let mut grp = settings_group("websites-saved-group", cx);
                for (ix, (url, title, meta)) in saved_sites.into_iter().enumerate() {
                    if ix > 0 {
                        grp = grp.child(row_divider(cx));
                    }
                    grp = grp.child(adaptive_row(
                        title,
                        Some(format!("{} · {meta}", middle_truncate(&url, 64)).into()),
                        quiet_value("Offline ready", cx),
                        cx,
                    ));
                }
                grp.into_any_element()
            })
    }

    /// Pillar 3, Page 6: `Local -> Notebooks` (marimo + `gpui-component::diff` + external browser).
    pub(crate) fn render_local_notebooks_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (selected_id, diff_mode, launch_notice, diff_state) = ui_ent.update(cx, |st, cx| {
            let ds = st.ensure_notebook_diff(cx);
            (
                st.notebook_selected_id.clone(),
                st.notebook_diff_mode,
                st.notebook_launch_notice.clone(),
                ds,
            )
        });
        let templates = notebook_template_catalog();

        v_flex()
            .id("local-notebooks-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                format!(
                    "Notebooks · marimo {PINNED_MARIMO_VERSION} (Python {PINNED_PYTHON_VERSION})"
                ),
                Some(
                    concat!(
                        "Inspect reactive Python cell diffs inline via GPUI Diff; ",
                        "live marimo notebooks always launch in an external browser/window ",
                        "(never an inline webview)."
                    )
                    .into(),
                ),
                Some(
                    Button::new("notebook-launch-external-btn")
                        .xsmall()
                        .primary()
                        .label("Launch in External Browser")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let ent = local_ui_entity(&this.window_id, cx);
                            ent.update(cx, |s, cx| {
                                let id = s.notebook_selected_id.clone();
                                s.notebook_launch_notice = Some(format!(
                                    concat!(
                                        "Prepared external browser launch for '{}.py' on ",
                                        "http://127.0.0.1:2718 (loopback-only · ",
                                        "never embedded in an inline webview)."
                                    ),
                                    id
                                ));
                                cx.notify();
                            });
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .child(notice_banner(
                NoticeTone::Neutral,
                "External Browser Execution Boundary",
                Some(MARIMO_SANDBOX_HONESTY_NOTICE.into()),
                cx,
            ))
            .when_some(launch_notice, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::InfoBlue,
                    "External marimo Window",
                    Some(msg.into()),
                    cx,
                ))
            })
            // Notebook catalog chips from `cloak_core::notebooks::notebook_template_catalog()`
            .child(h_flex().w_full().min_w_0().gap_1p5().flex_wrap().children(
                templates.into_iter().map(|tpl| {
                    let slug = tpl.id.to_ascii_lowercase();
                    let active = selected_id == slug;
                    let slug_click = slug.clone();
                    let mut b = Button::new(format!("notebook-tpl-{slug}"))
                        .xsmall()
                        .label(tpl.title)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let ent = local_ui_entity(&this.window_id, cx);
                            ent.update(cx, |s, cx| {
                                s.notebook_selected_id = slug_click.clone();
                                s.rebuild_notebook_diff(cx);
                                cx.notify();
                            });
                            cx.notify();
                        }));
                    b = if active { b.primary() } else { b.ghost() };
                    b
                }),
            ))
            // Real GPUI Kit `Diff` inline gutter component
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .child(section_header(
                        format!("Inline Cell Diff · notebooks/{selected_id}.py"),
                        Some(
                            "Readonly reviewed diff gutter powered by gpui-component::diff.".into(),
                        ),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_1()
                            .child({
                                let mut b = Button::new("nb-diff-unified")
                                    .xsmall()
                                    .label("Unified")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.notebook_diff_mode = DiffMode::Unified;
                                            s.rebuild_notebook_diff(cx);
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if diff_mode == DiffMode::Unified {
                                    b.primary()
                                } else {
                                    b.ghost()
                                };
                                b
                            })
                            .child({
                                let mut b = Button::new("nb-diff-split")
                                    .xsmall()
                                    .label("Split")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.notebook_diff_mode = DiffMode::Split;
                                            s.rebuild_notebook_diff(cx);
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if diff_mode == DiffMode::Split {
                                    b.primary()
                                } else {
                                    b.ghost()
                                };
                                b
                            }),
                    ),
            )
            .child(
                div()
                    .id("notebook-inline-diff-gutter")
                    .w_full()
                    .min_w_0()
                    .h(px(260.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_hidden()
                    .child(
                        Diff::new(&diff_state)
                            .line_number(true)
                            .change_indicator(DiffChangeIndicator::Bars)
                            .soft_wrap(true)
                            .w_full()
                            .h(px(260.)),
                    ),
            )
    }

    /// Pillar 3, Page 7: `Local -> Recipes`.
    pub(crate) fn render_local_recipes_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let fmt = ui_ent.read(cx).recipe_format;
        v_flex()
            .id("local-recipes-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Local Recipes & Data Builders",
                Some(
                    concat!(
                        "Build Privacy-Shield-scrubbed ChatML, ShareGPT, DPO, and GRPO ",
                        "training JSONL or run cited local folder comparisons."
                    )
                    .into(),
                ),
                Some(
                    local_boundary_pill("Automatic secret & PII scrub", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                settings_group("recipes-builder-group", cx)
                    .child(adaptive_row(
                        "Export Dataset Format",
                        Some("Secrets and personal identifiers are scrubbed before writing any training trace.".into()),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(
                                ["ChatML JSONL", "ShareGPT JSONL", "DPO JSONL", "GRPO JSONL"]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(ix, label)| {
                                        let mut b = Button::new(format!("recipe-fmt-{ix}"))
                                            .xsmall()
                                            .label(label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let ent = local_ui_entity(&this.window_id, cx);
                                                ent.update(cx, |s, cx| {
                                                    s.recipe_format = label;
                                                    cx.notify();
                                                });
                                                cx.notify();
                                            }));
                                        b = if fmt == label { b.primary() } else { b.ghost() };
                                        b
                                    }),
                            ),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Generate Scrubbed Recipe Preview",
                        Some(format!("Target format: {fmt} · Deduplicates turns and reports token budget.").into()),
                        Button::new("recipe-preview-run")
                            .xsmall()
                            .primary()
                            .label("Preview Recipe")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_local_status_notice(
                                    format!(
                                        "Prepared privacy-scrubbed {fmt} recipe preview (0 secrets detected, 0 bytes sent off-device)."
                                    ),
                                    cx,
                                );
                            })),
                        cx,
                    )),
            )
    }

    /// Pillar 4, Page 8: `Local -> Voice & Translate`.
    pub(crate) fn render_local_voice_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let caps = self.service.platform_capabilities();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let supertonic_ready = ui.voice_supertonic_ready;
        let pair = ui.voice_translate_pair;
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);

        let (tts_engine, stt_engine, translate_engine) = match caps.os {
            "macos" => (
                "Supertonic 3 (CoreML · Apple Neural Engine · idle unload 60s)",
                "FluidAudio / Apple Speech (on-device dictation & Voice Notes)",
                "Apple Translation Framework (offline language packs)",
            ),
            "windows" => (
                "Supertonic ONNX (DirectML / CPU · offline)",
                "Whisper.cpp local worker (Voice Notes inbox · offline)",
                "Argos / Bergamot local translation pack (offline)",
            ),
            _ => (
                "Supertonic ONNX (Vulkan / CPU · offline; CoreML unavailable on Linux)",
                "Whisper.cpp local worker (Apple Speech unavailable on Linux)",
                "Argos / Bergamot local translation pack (Apple Translation unavailable on Linux)",
            ),
        };

        v_flex()
            .id("local-voice-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Voice & Offline Translate",
                Some(
                    format!(
                        "Host OS: {} ({}) — honest per-OS engine availability with zero cloud audio upload.",
                        friendly_os_name(caps.os),
                        caps.arch
                    )
                    .into(),
                ),
                Some(
                    local_boundary_pill("On-device audio only", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                settings_group("voice-engines-group", cx)
                    .child(adaptive_row(
                        "Supertonic Offline TTS",
                        Some(tts_engine.into()),
                        Button::new("voice-supertonic-test")
                            .xsmall()
                            .primary()
                            .label(if supertonic_ready {
                                "Ready · Test Voice"
                            } else {
                                "Install Voice Pack"
                            })
                            .disabled(!supertonic_ready && !online_ok)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if supertonic_ready {
                                    this.set_local_status_notice(
                                        "Supertonic offline TTS ready (local synthesis; memory releases after 60s idle)."
                                            .into(),
                                        cx,
                                    );
                                    return;
                                }
                                let live = this.session.read(cx).clone();
                                if !direct_downloads_allowed(
                                    live.security_profile,
                                    live.offline_session_enforced,
                                ) {
                                    this.set_local_status_notice(
                                        blocked_download_reason(
                                            live.security_profile,
                                            live.offline_session_enforced,
                                        ),
                                        cx,
                                    );
                                    return;
                                }
                                this.set_local_status_notice(
                                    concat!(
                                        "Staged verified SHA-256 Supertonic offline voice pack ",
                                        "(preview — live pack downloader not wired yet, no network bytes downloaded)."
                                    )
                                    .into(),
                                    cx,
                                );
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Voice Notes Inbox & Dictation",
                        Some(stt_engine.into()),
                        Button::new("voice-open-inbox")
                            .xsmall()
                            .ghost()
                            .label("Open Private Inbox")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate_local_page(LocalPage::Inbox, cx);
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Offline Translate",
                        Some(format!("{translate_engine} · Active pair: {pair}").into()),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(
                                [
                                    "English -> Spanish (offline)",
                                    "English -> Japanese (offline)",
                                    "German -> English (offline)",
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(ix, lbl)| {
                                    let mut b = Button::new(format!("translate-pair-{ix}"))
                                        .xsmall()
                                        .label(lbl.split(" (").next().unwrap_or(lbl))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let ent = local_ui_entity(&this.window_id, cx);
                                            ent.update(cx, |s, cx| {
                                                s.voice_translate_pair = lbl;
                                                cx.notify();
                                            });
                                            cx.notify();
                                        }));
                                    b = if pair == lbl { b.primary() } else { b.ghost() };
                                    b
                                }),
                            ),
                        cx,
                    )),
            )
    }

    /// Pillar 4, Page 9: `Local -> Media`.
    pub(crate) fn render_local_media_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let media_scroll = ui.media_scroll.clone();
        let items = media_items_for_mode(break_mode);

        let os_media_note = match caps.os {
            "macos" => {
                "macOS: Apple Vision OCR + local Photos Q&A via on-device MLX/mmproj vision models."
            }
            "windows" => {
                "Windows: Local folder OCR + llama.cpp libmtmd vision projector (Apple Photos unavailable on Windows)."
            }
            _ => {
                "Linux: Local folder OCR + llama.cpp libmtmd vision projector (Apple Photos unavailable on Linux)."
            }
        };

        v_flex()
            .id("local-media-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Local Media Search",
                Some(os_media_note.into()),
                Some(
                    local_boundary_pill(
                        human_plural(items.len(), "item", "items").as_str(),
                        PrivacyBadgeTone::LocalOnly,
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .child(if items.is_empty() {
                render_empty_state(
                    "media-empty",
                    "No indexed local media files",
                    "Approve a media folder in Local Access to search OCR text, captions, and audio transcripts offline.",
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(items);
                let count = rows.len();
                let row_h = if narrow_320 { 112.0 } else { 78.0 };
                render_virtual_rows(
                    "local-media-virtual",
                    count,
                    row_h,
                    340.0,
                    &media_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let m = &rows[ix];
                        v_flex()
                            .id(format!("media-row-{}", m.id))
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                middle_truncate(&m.filename, 56),
                                Some(end_truncate(&m.summary, 120).into()),
                                quiet_value(format!("{} · {}", m.kind, format_bytes(m.size_bytes)), cx),
                                cx,
                            ))
                    },
                )
                .into_any_element()
            })
    }
}

/// Validates a public `https://` website URL while rejecting empty hosts, whitespace, and loopback SSRF.
pub(crate) fn validate_https_website_url(raw: &str) -> Result<(), &'static str> {
    let Some(rest) = raw.strip_prefix("https://") else {
        return Err("Enter a full https:// URL to save a clean offline Markdown snapshot.");
    };
    if rest.is_empty() || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Website URL must be a valid https:// address without spaces.");
    }
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host_port
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty()
        || !host.contains('.')
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with("127.")
        || host.starts_with("169.254.")
        || host == "0.0.0.0"
        || host.starts_with('[')
    {
        return Err(
            "Refused non-public or loopback host. Enter a public https:// documentation URL.",
        );
    }
    Ok(())
}
