//! `Local -> Recipes` dataset builder: off-UI-thread `PrivacyShield::scrub_secrets` over
//! actual local workspace conversations for ChatML, ShareGPT, DPO, and GRPO JSONL previews.

use crate::spheres::local::content_tools::{ClampedPreviewCard, ws_cb};
use crate::spheres::local::registry::{local_boundary_pill, local_page_shell};
use crate::spheres::local::state::{RecipePreviewResult, local_ui_entity};
use crate::workspace::WorkspaceWindow;
use cloak_core::privacy_shield::PrivacyShield;
use cloak_desktop_service::ConversationThread;
use cloak_ui_kit::{
    Btn, NoticeTone, PrivacyBadgeTone, banner, format_bytes, grouped_rows, human_plural,
    metrics_rows, page_header, pick, view_action_row,
};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

fn format_chat_entries(format: &'static str, entries: &[(&str, &str)]) -> Value {
    if format == "ShareGPT JSONL" {
        let convs: Vec<_> = entries
            .iter()
            .map(|(r, c)| {
                let from = match *r {
                    "user" => "human",
                    "assistant" => "gpt",
                    other => other,
                };
                json!({ "from": from, "value": c })
            })
            .collect();
        json!({ "conversations": convs })
    } else {
        let msgs: Vec<_> = entries
            .iter()
            .map(|(r, c)| json!({ "role": r, "content": c }))
            .collect();
        json!({ "messages": msgs })
    }
}

/// Computes a real Privacy-Shield-scrubbed JSONL preview across actual local workspace turns.
pub(crate) fn build_scrubbed_recipe_preview(
    format: &'static str,
    threads: &[Arc<ConversationThread>],
) -> RecipePreviewResult {
    let (mut thread_count, mut raw_turn_count, mut secrets_redacted, mut deduped_count) =
        (0, 0, 0, 0);
    let (mut seen, mut lines) = (BTreeSet::new(), Vec::new());
    let mut push = |val: Value| {
        if let Ok(line) = serde_json::to_string(&val) {
            if seen.insert(line.clone()) {
                lines.push(line);
            } else {
                deduped_count += 1;
            }
        }
    };
    let is_pref = matches!(format, "DPO JSONL" | "GRPO JSONL");

    for thread in threads {
        let msgs: Vec<(String, String)> = thread
            .messages
            .iter()
            .filter_map(|m| {
                let t = m.content.trim();
                (!m.streaming && !t.is_empty()).then(|| {
                    let (clean, count) = PrivacyShield::scrub_secrets(t);
                    secrets_redacted += count;
                    (m.role.to_ascii_lowercase(), clean)
                })
            })
            .collect();
        if msgs.is_empty() {
            continue;
        }
        thread_count += 1;
        raw_turn_count += msgs.len();

        let (mut pending_sys, mut ix) = (None::<String>, 0usize);
        while ix < msgs.len() {
            let (role, content) = &msgs[ix];
            if role == "system" {
                pending_sys = Some(match pending_sys.take() {
                    Some(prev) => format!("{prev}\n{content}"),
                    None => content.clone(),
                });
                ix += 1;
                continue;
            }
            let sys = pending_sys.take();
            if role == "user" {
                let next_asst = msgs
                    .get(ix + 1)
                    .filter(|(r, _)| r == "assistant")
                    .map(|(_, c)| c.as_str());
                let prompt = || match sys.as_deref() {
                    Some(s) => format!("[System]\n{s}\n\n{content}"),
                    None => content.clone(),
                };
                let rec = match format {
                    "DPO JSONL" => {
                        json!({ "prompt": prompt(), "chosen": next_asst.unwrap_or(""), "rejected": "" })
                    }
                    "GRPO JSONL" => {
                        json!({ "prompt": prompt(), "reference_answer": next_asst.unwrap_or("") })
                    }
                    _ => {
                        let mut e = Vec::with_capacity(3);
                        if let Some(s) = sys.as_deref() {
                            e.push(("system", s));
                        }
                        e.push(("user", content));
                        if let Some(reply) = next_asst {
                            e.push(("assistant", reply));
                        }
                        format_chat_entries(format, &e)
                    }
                };
                push(rec);
                ix += if next_asst.is_some() { 2 } else { 1 };
            } else {
                if !is_pref {
                    let mut e = Vec::with_capacity(2);
                    if let Some(s) = sys.as_deref() {
                        e.push(("system", s));
                    }
                    e.push((role.as_str(), content));
                    push(format_chat_entries(format, &e));
                }
                ix += 1;
            }
        }
        if let Some(sys) = pending_sys
            && !is_pref
        {
            push(format_chat_entries(format, &[("system", sys.as_str())]));
        }
    }

    let full_jsonl = lines.join("\n");
    let output_bytes = full_jsonl.len();
    let (mut excerpt, mut used_chars, mut truncated_preview) = (Vec::new(), 0usize, false);
    for (i, line) in lines.iter().enumerate() {
        let lc = line.chars().count();
        if i >= 12 || (!excerpt.is_empty() && used_chars + lc > 3_600) {
            truncated_preview = true;
            break;
        }
        used_chars += lc + 1;
        excerpt.push(line.clone());
    }
    RecipePreviewResult {
        format,
        thread_count,
        raw_turn_count,
        included_record_count: lines.len(),
        deduped_count,
        secrets_redacted,
        output_bytes,
        approx_tokens: output_bytes.div_ceil(4),
        full_jsonl,
        preview_excerpt: excerpt.join("\n"),
        truncated_preview,
    }
}

impl WorkspaceWindow {
    fn trigger_recipe_preview(&self, fmt: &'static str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let threads: Vec<Arc<ConversationThread>> = self
            .service
            .workspace_agent_snapshot()
            .thread_summaries
            .iter()
            .filter_map(|s| self.service.workspace_thread_by_id(&s.id))
            .collect();
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.recipe_gen,
            |s| s.recipe_running = true,
            move |_| build_scrubbed_recipe_preview(fmt, &threads),
            move |s, res, _| {
                s.recipe_running = false;
                let notice = if res.raw_turn_count == 0 {
                    format!("No local conversation turns available for {fmt} preview (0 threads with messages). Start a local chat first.")
                } else {
                    format!(
                        "Built {fmt} preview from {} ({}, {} unique, {} deduped): {} redacted, {} (~{}).",
                        human_plural(res.thread_count, "thread", "threads"),
                        human_plural(res.raw_turn_count, "turn", "turns"),
                        res.included_record_count,
                        res.deduped_count,
                        human_plural(res.secrets_redacted, "secret", "secrets"),
                        format_bytes(res.output_bytes as u64),
                        human_plural(res.approx_tokens, "token", "tokens"),
                    )
                };
                s.recipe_preview = Some(res);
                s.status_notice = Some(notice);
            },
            cx,
        );
        cx.notify();
    }

    fn render_recipe_preview_section(
        &self,
        res: RecipePreviewResult,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if res.raw_turn_count == 0 {
            return banner(
                NoticeTone::InfoBlue,
                "No Local Conversation Turns to Export",
                format!(
                    "Inspected local workspace threads for {} (0 threads with messages). Start a \
                     local conversation in Chat first.",
                    res.format
                ),
                cx,
            )
            .into_any_element();
        }
        let copy_jsonl = res.full_jsonl.clone();
        let trunc = pick(
            res.truncated_preview,
            " Preview shows complete leading JSONL lines; Copy copies full scrubbed JSONL.",
            "",
        );
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(metrics_rows(
                [
                    (
                        "Threads & Turns",
                        format!("{} / {}", res.thread_count, res.raw_turn_count),
                        format!(
                            "{} unique ({} deduped)",
                            res.included_record_count, res.deduped_count
                        ),
                    ),
                    (
                        "Secrets Redacted",
                        res.secrets_redacted.to_string(),
                        "PrivacyShield::scrub_secrets".into(),
                    ),
                    (
                        "Scrubbed Output",
                        format_bytes(res.output_bytes as u64),
                        format!(
                            "~{} · {}",
                            human_plural(res.approx_tokens, "token", "tokens"),
                            res.format
                        ),
                    ),
                ],
                cx,
            ))
            .child(
                ClampedPreviewCard::new(
                    "recipe-preview",
                    (
                        format!("Scrubbed {} Preview", res.format),
                        format!(
                            "Computed locally over {} ({}, {} redacted).{trunc}",
                            human_plural(res.thread_count, "thread", "threads"),
                            human_plural(res.raw_turn_count, "turn", "turns"),
                            human_plural(res.secrets_redacted, "secret", "secrets"),
                        ),
                        format!(
                            "format={} | records={} | deduped={} | secrets_redacted={} | bytes={}",
                            res.format,
                            res.included_record_count,
                            res.deduped_count,
                            res.secrets_redacted,
                            res.output_bytes
                        ),
                        res.preview_excerpt,
                    ),
                    (
                        "Clear Preview",
                        "Clear",
                        ws_cb(
                            |t, cx| t.update_local_ui(cx, |s| s.recipe_preview = None),
                            cx,
                        ),
                    ),
                )
                .mono_body()
                .primary(Some((
                    "recipe-preview-copy-btn",
                    "Copy Scrubbed JSONL",
                    false,
                    ws_cb(
                        move |t, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_jsonl.clone()));
                            t.set_local_status_notice(
                                "Copied full scrubbed recipe JSONL to clipboard.".into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ))),
            )
            .into_any_element()
    }

    pub(crate) fn render_local_recipes_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let locked = self.session.read(cx).locked;
        let (fmt, running, preview) = {
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            (
                ui.recipe_format,
                ui.recipe_running,
                ui.recipe_preview.clone(),
            )
        };
        let ws = self.service.workspace_agent_snapshot();
        let threads = ws.thread_summaries.len();
        let msgs: usize = ws.thread_summaries.iter().map(|t| t.message_count).sum();
        let preview_el = preview.map(|r| self.render_recipe_preview_section(r, cx));

        local_page_shell("local-recipes-page")
            .child(page_header(
                "Local Recipes & Data Builders",
                Some(
                    "Build Privacy-Shield-scrubbed ChatML, ShareGPT, DPO, and GRPO training JSONL \
                     over real local workspace conversations."
                        .into(),
                ),
                Some(
                    local_boundary_pill("Automatic secret scrub", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "recipes-builder-group",
                [
                    self.local_choice_row(
                        "Export Dataset Format",
                        "Secrets are scrubbed with PrivacyShield::scrub_secrets before formatting.",
                        (
                            "recipe-fmt",
                            &[
                                ("ChatML JSONL", "ChatML JSONL"),
                                ("ShareGPT JSONL", "ShareGPT JSONL"),
                                ("DPO JSONL", "DPO JSONL"),
                                ("GRPO JSONL", "GRPO JSONL"),
                            ],
                            fmt,
                        ),
                        |s, lbl| {
                            if s.recipe_format != lbl {
                                s.recipe_format = lbl;
                                s.recipe_preview = None;
                            }
                        },
                        cx,
                    ),
                    view_action_row(
                        "Generate Scrubbed Recipe Preview",
                        format!(
                            "Target format: {fmt} · Live workspace: {} ({}).",
                            human_plural(threads, "thread", "threads"),
                            human_plural(msgs, "message", "messages"),
                        ),
                        (
                            "recipe-preview-run",
                            pick(running, "Scrubbing…", "Preview Recipe"),
                            Btn::Primary,
                            locked || running,
                        ),
                        move |t, cx| t.trigger_recipe_preview(fmt, cx),
                        cx,
                    ),
                ],
                cx,
            ))
            .when_some(preview_el, |el, s| el.child(s))
    }
}
