//! `Local -> Recipes`: Full `0.11.5` Document-Recipe Shelf (`<data_dir>/recipes.sqlite3`)
//! + Wave 6B Privacy-Shield-scrubbed Chat JSONL dataset builder in its own dedicated sub-tab.
//!
//! Guarantees:
//! - Persistent `recipes.sqlite3` shelf pre-seeded with built-in **Renewal Review** + custom CRUD
//! - Off-UI-thread clause matching over approved collections (`LocalFolderRagIndex`)
//! - Live freshness verification (`library::verify_citation_freshness`) before opening citations
//! - Immediate stale invalidation whenever selected collection, selected recipe, lock, or policy changes
//! - Atomic owner-only (`0600`) off-UI-thread Markdown / JSON report export (locked-session gated)
//! - Local offline brief drafting + Security-Profile-gated reviewed cloud brief preview
//! - Honest offline readiness checks

use crate::spheres::local::content_tools::{
    ClampedPreviewCard, bordered_alert_card, read_input_raw, read_input_trimmed, ws_cb,
};
use crate::spheres::local::library::{CitationTarget, verify_citation_freshness};
use crate::spheres::local::registry::{
    LocalPage, local_boundary_pill, local_page_shell, render_empty_state,
};
use crate::spheres::local::state::{
    RecipePreviewResult, RecipesSubTab, VerifiedRecipeCitation, local_ui_entity,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::privacy_shield::PrivacyShield;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{
    BUILTIN_RENEWAL_RECIPE_ID, CloudRecipeBriefPreview, ConversationThread, DocumentRecipe,
    ProjectGrant, RecipeComparisonReport, RecipeReadinessCheckItem, RecipeRunResult,
    SAMPLE_RECIPE_BRIEFS, build_recipe_comparison, draft_recipe_locally_from_brief,
    export_recipe_report_atomic, format_recipe_report_json, format_recipe_report_markdown,
    prepare_cloud_recipe_brief_preview, run_document_recipe_on_folder,
};
use cloak_ui_kit::{
    Btn, NoticeTone, PrivacyBadgeTone, banner, btn, btn_pair, card_box, choice_btn, col,
    end_truncate, format_bytes, grouped_rows, human_plural, metrics_rows, middle_truncate,
    page_header, pick, quiet_value, row_sub, row_wrap, section_card, section_sub, selectable_text,
    v_btn, v_primary, v_row_btn, wrap_bar,
};
use gpui_kit::component::{input::Input, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

// ============================================================================
// Wave 6B Scrubbed Chat JSONL Builder (preserved intact)
// ============================================================================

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

fn parse_phrases_field(raw: &str) -> Vec<String> {
    raw.split(['\n', ',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn safe_report_filename(title: &str, ext: &str) -> String {
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let clean = slug.trim_matches('-');
    let base = if clean.is_empty() { "recipe" } else { clean };
    format!("{base}-report.{ext}")
}

// ============================================================================
// WorkspaceWindow — `Local -> Recipes` Controller & Renderer
// ============================================================================

impl WorkspaceWindow {
    fn sync_recipes_shelf_and_selection(
        &self,
        grants: &[ProjectGrant],
        policy_epoch: u64,
        cx: &mut Context<Self>,
    ) {
        let ent = local_ui_entity(&self.window_id, cx);
        let need_load = ent.update(cx, |s, _| {
            let mut invalidated = false;
            if s.recipes_last_policy_epoch != 0 && s.recipes_last_policy_epoch != policy_epoch {
                invalidated = true;
            }
            s.recipes_last_policy_epoch = policy_epoch;

            let matched_grant = s
                .recipes_selected_collection_id
                .as_deref()
                .and_then(|cid| grants.iter().find(|g| g.id == cid));
            match matched_grant {
                Some(g) => {
                    let fp = (g.id.clone(), g.root_path.clone(), g.generation);
                    if s.recipes_selected_collection_fp.as_ref() != Some(&fp) {
                        if s.recipes_selected_collection_fp.is_some() {
                            invalidated = true;
                        }
                        s.recipes_selected_collection_fp = Some(fp);
                    }
                }
                None => {
                    let next_grant = grants.first();
                    let next_col = next_grant.map(|g| g.id.clone());
                    let next_fp =
                        next_grant.map(|g| (g.id.clone(), g.root_path.clone(), g.generation));
                    if s.recipes_selected_collection_id != next_col
                        || s.recipes_selected_collection_fp != next_fp
                    {
                        s.recipes_selected_collection_id = next_col;
                        s.recipes_selected_collection_fp = next_fp;
                        invalidated = true;
                    }
                }
            }
            if !s
                .recipes_shelf
                .iter()
                .any(|r| r.id == s.recipes_selected_id)
            {
                s.recipes_selected_id = BUILTIN_RENEWAL_RECIPE_ID.into();
                invalidated = true;
            }
            if invalidated {
                s.invalidate_recipes_scoped_state();
            }
            !s.recipes_loaded
        });
        if need_load {
            self.reload_document_recipes_async(cx);
        }
    }

    fn reload_document_recipes_async(&self, cx: &mut Context<Self>) {
        let svc = self.service.clone();
        self.bump_and_spawn_local_bg(
            false,
            |s| &mut s.recipes_load_gen,
            |s| s.recipes_loaded = true,
            move |_| svc.recipes_list(),
            |s, res, _| match res {
                Ok(list) => {
                    s.recipes_shelf_error = None;
                    let prev_sel = s.recipes_selected_id.clone();
                    s.recipes_shelf = list;
                    if !s.recipes_shelf.iter().any(|r| r.id == prev_sel) {
                        s.recipes_selected_id = BUILTIN_RENEWAL_RECIPE_ID.into();
                        s.invalidate_recipes_scoped_state();
                    }
                }
                Err(err) => {
                    s.recipes_shelf_error = Some(err);
                }
            },
            cx,
        );
    }

    fn select_recipe_collection(&mut self, grant: &ProjectGrant, cx: &mut Context<Self>) {
        let next_id = grant.id.clone();
        let next_fp = (grant.id.clone(), grant.root_path.clone(), grant.generation);
        self.update_local_ui(cx, |s| {
            if s.recipes_selected_collection_id.as_deref() != Some(next_id.as_str())
                || s.recipes_selected_collection_fp.as_ref() != Some(&next_fp)
            {
                s.recipes_selected_collection_id = Some(next_id);
                s.recipes_selected_collection_fp = Some(next_fp);
                s.invalidate_recipes_scoped_state();
            }
        });
    }

    fn select_document_recipe(&mut self, recipe_id: String, cx: &mut Context<Self>) {
        self.update_local_ui(cx, |s| {
            if s.recipes_selected_id != recipe_id {
                s.recipes_selected_id = recipe_id;
                s.invalidate_recipes_scoped_state();
            }
        });
    }

    fn trigger_run_document_recipe(
        &self,
        grant: ProjectGrant,
        recipe: DocumentRecipe,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let expected_col = grant.id.clone();
        let expected_rec = recipe.id.clone();
        let folder_root = grant.root_path.clone();
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.recipes_run_gen,
            |s| {
                s.recipes_running_match = true;
                s.recipes_run_result = None;
                s.recipes_comparison = None;
                s.recipes_verified_citation = None;
                s.recipes_citation_error = None;
                s.recipes_export_notice = None;
            },
            move |_| run_document_recipe_on_folder(&folder_root, &recipe),
            move |s, res, _| {
                s.recipes_running_match = false;
                if s.recipes_selected_collection_id.as_deref() != Some(expected_col.as_str())
                    || s.recipes_selected_id != expected_rec
                {
                    return;
                }
                match res {
                    Ok(run) => {
                        s.status_notice = Some(format!(
                            "Ran '{}' across '{}': {} matched ({}).",
                            run.recipe_title,
                            run.folder_name,
                            human_plural(run.matched_docs, "document", "documents"),
                            human_plural(run.total_hits, "clause", "clauses")
                        ));
                        s.recipes_run_result = Some(run);
                    }
                    Err(err) => {
                        s.status_notice = Some(err);
                    }
                }
            },
            cx,
        );
        cx.notify();
    }

    fn trigger_verify_recipe_citation(
        &mut self,
        folder_root: PathBuf,
        folder_name: String,
        relative_path: String,
        citation: String,
        passage: String,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return;
        }
        if !self.grant_still_active_for_root(&folder_root) {
            return self.update_local_ui(cx, |s| {
                s.recipes_verified_citation = None;
                s.recipes_citation_error = Some(
                    "Approved folder access was revoked. Re-grant and re-run the recipe.".into(),
                );
            });
        }
        let (expected_col, expected_rec) = {
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            (
                ui.recipes_selected_collection_id.clone(),
                ui.recipes_selected_id.clone(),
            )
        };
        let target = CitationTarget::Passage {
            folder_root: folder_root.clone(),
            relative_path: relative_path.clone(),
            citation: citation.clone(),
            indexed_text: passage.clone(),
        };
        let verified_card = VerifiedRecipeCitation {
            relative_path,
            citation,
            passage,
            folder_name,
        };
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.recipes_verify_gen,
            |s| s.recipes_citation_error = None,
            move |_| verify_citation_freshness(&target),
            move |s, res, _| {
                if s.recipes_selected_collection_id != expected_col
                    || s.recipes_selected_id != expected_rec
                {
                    return;
                }
                match res {
                    Ok(()) => {
                        s.recipes_citation_error = None;
                        s.status_notice = Some(format!(
                            "Verified fresh on disk: {} [{}].",
                            verified_card.relative_path, verified_card.citation
                        ));
                        s.recipes_verified_citation = Some(verified_card);
                    }
                    Err(err) => {
                        s.recipes_verified_citation = None;
                        s.recipes_citation_error = Some(err.clone());
                        s.status_notice = Some(err);
                    }
                }
            },
            cx,
        );
        cx.notify();
    }

    fn trigger_export_recipe_report(&mut self, as_json: bool, cx: &mut Context<Self>) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return self.set_local_status_notice(
                "Unlock Cloak and exit preview mode before exporting a recipe report.".into(),
                cx,
            );
        }
        let (run_opt, cmp_opt, expected_col, expected_rec, run_gen) = {
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            (
                ui.recipes_run_result.clone(),
                ui.recipes_comparison.clone(),
                ui.recipes_selected_collection_id.clone(),
                ui.recipes_selected_id.clone(),
                ui.recipes_run_gen,
            )
        };
        let Some(run) = run_opt else {
            return;
        };
        let ext = pick(as_json, "json", "md");
        let suggested = safe_report_filename(&run.recipe_title, ext);
        let default_dir = self.service.data_dir().join("recipe-reports");
        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn(async move |weak, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            let Some(dest_path) = picked else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.session.read(cx).locked {
                    return;
                }
                let still_matching = {
                    let ui = local_ui_entity(&this.window_id, cx).read(cx);
                    ui.recipes_selected_collection_id == expected_col
                        && ui.recipes_selected_id == expected_rec
                        && ui.recipes_run_gen == run_gen
                        && ui.recipes_run_result.is_some()
                };
                if !still_matching {
                    return this.set_local_status_notice(
                        "Collection or recipe changed before saving — re-run the recipe before \
                         exporting."
                            .into(),
                        cx,
                    );
                }
                if !this.grant_still_active_for_root(&run.folder_root) {
                    return this.set_local_status_notice(
                        "Approved folder access was revoked before export — re-grant and re-run \
                         the recipe first."
                            .into(),
                        cx,
                    );
                }
                let run_bg = run.clone();
                let cmp_bg = cmp_opt.clone();
                let path_bg = dest_path.clone();
                let exp_col_done = expected_col.clone();
                let exp_rec_done = expected_rec.clone();
                this.bump_and_spawn_local_bg(
                    true,
                    |s| &mut s.recipes_export_gen,
                    |s| {
                        s.recipes_exporting = true;
                        s.recipes_export_notice = None;
                    },
                    move |_| {
                        let content = if as_json {
                            format_recipe_report_json(&run_bg, cmp_bg.as_ref())?
                        } else {
                            format_recipe_report_markdown(&run_bg, cmp_bg.as_ref())
                        };
                        let bytes = export_recipe_report_atomic(&path_bg, content.as_bytes())?;
                        Ok::<_, String>((path_bg, bytes))
                    },
                    move |s, res, _| {
                        s.recipes_exporting = false;
                        if s.recipes_selected_collection_id != exp_col_done
                            || s.recipes_selected_id != exp_rec_done
                        {
                            return;
                        }
                        match res {
                            Ok((saved_path, bytes)) => {
                                let msg = format!(
                                    "Exported owner-only (0600) report ({}) to {}.",
                                    format_bytes(bytes),
                                    saved_path.display()
                                );
                                s.recipes_export_notice = Some(msg.clone());
                                s.status_notice = Some(msg);
                            }
                            Err(err) => {
                                s.status_notice = Some(err);
                            }
                        }
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn trigger_save_document_recipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let (title_in, phrases_in, replacing_id) = {
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            (
                ui.recipes_title_input.clone(),
                ui.recipes_phrases_input.clone(),
                ui.recipes_editing_id.clone(),
            )
        };
        let saved_title_raw = read_input_raw(&title_in, cx);
        let saved_phrases_raw = read_input_raw(&phrases_in, cx);
        let title = saved_title_raw.trim().to_owned();
        let phrases = parse_phrases_field(saved_phrases_raw.trim());
        let svc = self.service.clone();
        let replacing_bg = replacing_id.clone();
        let expected_gen = local_ui_entity(&self.window_id, cx).update(cx, |s, _| {
            s.recipes_mutate_gen = s.recipes_mutate_gen.saturating_add(1);
            s.recipes_mutate_gen
        });
        let weak_ent = local_ui_entity(&self.window_id, cx).downgrade();
        let title_clear = title_in.clone();
        let phrases_clear = phrases_in.clone();
        let win_handle = window.window_handle();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let saved = svc.recipes_save(&title, phrases, replacing_bg.as_deref())?;
                    let shelf = svc.recipes_list()?;
                    Ok::<_, String>((saved, shelf))
                })
                .await;
            let locked = weak_self
                .read_with(cx, |this, cx| this.session.read(cx).locked)
                .unwrap_or(true);
            let live_title_raw = title_clear
                .as_ref()
                .map(|inp| inp.read_with(cx, |st, _| st.value().to_string()))
                .unwrap_or_default();
            let live_phrases_raw = phrases_clear
                .as_ref()
                .map(|inp| inp.read_with(cx, |st, _| st.value().to_string()))
                .unwrap_or_default();
            let inputs_unchanged =
                live_title_raw == saved_title_raw && live_phrases_raw == saved_phrases_raw;
            let mut cleared = false;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.recipes_mutate_gen != expected_gen {
                    return;
                }
                match res {
                    Ok((saved, shelf)) => {
                        s.recipes_shelf = shelf;
                        s.recipes_shelf_error = None;
                        s.invalidate_recipes_scoped_state();
                        if !locked && inputs_unchanged && s.recipes_editing_id == replacing_id {
                            cleared = true;
                            s.recipes_selected_id = saved.id.clone();
                            s.recipes_editing_id = None;
                            s.recipes_tab = RecipesSubTab::RunRecipe;
                            s.status_notice = Some(format!(
                                "Saved recipe '{}' ({}) to recipes.sqlite3.",
                                saved.title,
                                human_plural(saved.phrases.len(), "phrase", "phrases")
                            ));
                        } else {
                            s.status_notice = Some(format!(
                                "Saved recipe '{}' — kept your newer edits in the editor.",
                                saved.title
                            ));
                        }
                    }
                    Err(err) => {
                        s.status_notice = Some(err);
                    }
                }
                cx.notify();
            });
            if cleared {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let still_same = read_input_raw(&title_clear, cx) == saved_title_raw
                        && read_input_raw(&phrases_clear, cx) == saved_phrases_raw;
                    if !still_same {
                        return;
                    }
                    if let Some(inp) = title_clear.as_ref() {
                        inp.update(cx, |st, cx| st.set_value("", window, cx));
                    }
                    if let Some(inp) = phrases_clear.as_ref() {
                        inp.update(cx, |st, cx| st.set_value("", window, cx));
                    }
                });
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_delete_document_recipe(&mut self, recipe: DocumentRecipe, cx: &mut Context<Self>) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let svc = self.service.clone();
        let target_id = recipe.id.clone();
        let target_title = recipe.title.clone();
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.recipes_mutate_gen,
            |_| {},
            move |_| {
                let deleted = svc.recipes_delete(&target_id)?;
                let shelf = svc.recipes_list()?;
                Ok::<_, String>((deleted, shelf))
            },
            move |s, res, _| match res {
                Ok((deleted, shelf)) => {
                    s.recipes_shelf = shelf;
                    s.recipes_selected_id = BUILTIN_RENEWAL_RECIPE_ID.into();
                    s.recipes_editing_id = None;
                    s.invalidate_recipes_scoped_state();
                    s.status_notice = Some(if deleted {
                        format!(
                            "Deleted recipe '{target_title}' from recipes.sqlite3 (documents \
                             were not modified)."
                        )
                    } else {
                        format!("Recipe '{target_title}' was already removed.")
                    });
                }
                Err(err) => s.status_notice = Some(err),
            },
            cx,
        );
    }

    fn trigger_offline_readiness_checks(
        &self,
        grant: Option<ProjectGrant>,
        recipe: DocumentRecipe,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let svc = self.service.clone();
        let expected_col = grant.as_ref().map(|g| g.id.clone());
        let expected_rec = recipe.id.clone();
        self.bump_and_spawn_local_bg(
            true,
            |s| &mut s.recipes_readiness_gen,
            |s| {
                s.recipes_readiness_running = true;
                s.recipes_readiness_checks.clear();
            },
            move |_| {
                let mut checks = Vec::new();
                // 1 & 2. Single-pass symlink- & reparse-safe FTS5 index + selected recipe scan
                match &grant {
                    None => {
                        checks.push(RecipeReadinessCheckItem {
                            id: "readiness-library",
                            label: "Document Search (FTS5)",
                            ready: false,
                            detail: "No approved collection folder selected. Grant a folder in \
                                     Memory & Projects first."
                                .into(),
                        });
                        checks.push(RecipeReadinessCheckItem {
                            id: "readiness-recipe",
                            label: "Selected Recipe Scan",
                            ready: false,
                            detail: "Approve and select a collection folder first.".into(),
                        });
                    }
                    Some(g) => match run_document_recipe_on_folder(&g.root_path, &recipe) {
                        Ok(run) => {
                            let readable_docs = run.sources.iter().filter(|s| s.had_text).count();
                            checks.push(RecipeReadinessCheckItem {
                                id: "readiness-library",
                                label: "Document Search (FTS5)",
                                ready: run.total_docs > 0 && readable_docs > 0,
                                detail: format!(
                                    "Indexed {} ({} readable) in '{}'.",
                                    human_plural(run.total_docs, "document", "documents"),
                                    readable_docs,
                                    g.name
                                ),
                            });
                            checks.push(RecipeReadinessCheckItem {
                                id: "readiness-recipe",
                                label: "Selected Recipe Scan",
                                ready: run.total_docs > 0,
                                detail: format!(
                                    "'{}' scanned {} ({} matched, {}).",
                                    run.recipe_title,
                                    human_plural(run.total_docs, "document", "documents"),
                                    run.matched_docs,
                                    human_plural(run.total_hits, "clause", "clauses")
                                ),
                            });
                        }
                        Err(err) => {
                            checks.push(RecipeReadinessCheckItem {
                                id: "readiness-library",
                                label: "Document Search (FTS5)",
                                ready: false,
                                detail: format!("Could not index '{}': {err}", g.name),
                            });
                            checks.push(RecipeReadinessCheckItem {
                                id: "readiness-recipe",
                                label: "Selected Recipe Scan",
                                ready: false,
                                detail: err,
                            });
                        }
                    },
                }
                // 3. Local model availability
                let models = svc.workspace_agent_snapshot().local_models;
                let runnable: Vec<String> = models
                    .iter()
                    .filter(|m| m.installed && m.runnable_on_host)
                    .map(|m| m.display_name.clone())
                    .collect();
                checks.push(RecipeReadinessCheckItem {
                    id: "readiness-model",
                    label: "Local Model Runtime",
                    ready: !runnable.is_empty(),
                    detail: if runnable.is_empty() {
                        "No host-runnable local model installed yet. Download or import one in \
                         Local -> Models."
                            .into()
                    } else {
                        format!(
                            "{} ready on this device ({}).",
                            human_plural(runnable.len(), "local model", "local models"),
                            runnable.into_iter().take(2).collect::<Vec<_>>().join(", ")
                        )
                    },
                });
                // 4. Recipes SQLite shelf check
                match svc.recipes_list() {
                    Ok(list) => checks.push(RecipeReadinessCheckItem {
                        id: "readiness-shelf",
                        label: "Saved Recipes Shelf (recipes.sqlite3)",
                        ready: !list.is_empty(),
                        detail: format!(
                            "{} available offline (including built-in Renewal Review).",
                            human_plural(list.len(), "recipe", "recipes")
                        ),
                    }),
                    Err(err) => checks.push(RecipeReadinessCheckItem {
                        id: "readiness-shelf",
                        label: "Saved Recipes Shelf (recipes.sqlite3)",
                        ready: false,
                        detail: err,
                    }),
                }
                checks
            },
            move |s, checks, _| {
                s.recipes_readiness_running = false;
                if s.recipes_selected_collection_id != expected_col
                    || s.recipes_selected_id != expected_rec
                {
                    return;
                }
                let ready_n = checks.iter().filter(|c| c.ready).count();
                s.status_notice = Some(format!(
                    "Offline readiness check complete: {ready_n}/{} ready.",
                    checks.len()
                ));
                s.recipes_readiness_checks = checks;
            },
            cx,
        );
        cx.notify();
    }

    // --- Wave 6B Scrubbed Chat JSONL handler ---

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
                s.status_notice = Some(if res.raw_turn_count == 0 {
                    format!(
                        "No local conversation turns available for {fmt} preview (0 threads with \
                         messages). Start a local chat first."
                    )
                } else {
                    format!(
                        "Built {fmt} preview from {} ({}, {} unique, {} deduped): {} redacted, \
                         {} (~{}).",
                        human_plural(res.thread_count, "thread", "threads"),
                        human_plural(res.raw_turn_count, "turn", "turns"),
                        res.included_record_count,
                        res.deduped_count,
                        human_plural(res.secrets_redacted, "secret", "secrets"),
                        format_bytes(res.output_bytes as u64),
                        human_plural(res.approx_tokens, "token", "tokens"),
                    )
                });
                s.recipe_preview = Some(res);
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
        let copy_btn = v_primary(
            "recipe-preview-copy-btn",
            "Copy Scrubbed JSONL",
            false,
            move |t, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_jsonl.clone()));
                t.set_local_status_notice(
                    "Copied full scrubbed recipe JSONL to clipboard.".into(),
                    cx,
                );
            },
            cx,
        );
        let clear_cb = ws_cb(
            |t, cx| t.update_local_ui(cx, |s| s.recipe_preview = None),
            cx,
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
                    ("Clear Preview", "Clear", clear_cb),
                )
                .mono_body()
                .primary(Some(copy_btn)),
            )
            .into_any_element()
    }

    pub(crate) fn render_local_recipes_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_content_tools_observers(cx);
        let sess = self.session.read(cx).clone();
        let grants = self.active_project_grants();
        self.sync_recipes_shelf_and_selection(&grants, sess.policy_epoch, cx);

        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let active_tab = ui.recipes_tab;
        let shelf = ui.recipes_shelf.clone();
        let shelf_err = ui.recipes_shelf_error.clone();
        let selected_id = ui.recipes_selected_id.clone();
        let selected_col_id = ui.recipes_selected_collection_id.clone();
        let selected_recipe = shelf
            .iter()
            .find(|r| r.id == selected_id)
            .cloned()
            .unwrap_or_else(DocumentRecipe::built_in_renewal_review);
        let selected_grant = selected_col_id
            .as_deref()
            .and_then(|cid| grants.iter().find(|g| g.id == cid))
            .cloned();

        let body = match active_tab {
            RecipesSubTab::RunRecipe => self.render_recipes_run_tab(
                &grants,
                &shelf,
                selected_grant,
                selected_recipe,
                &sess,
                cx,
            ),
            RecipesSubTab::DraftManage => self.render_recipes_draft_tab(&sess, cx),
            RecipesSubTab::OfflineReadiness => self.render_recipes_readiness_tab(
                &grants,
                &shelf,
                selected_grant,
                selected_recipe,
                &sess,
                cx,
            ),
            RecipesSubTab::ScrubbedJsonl => self.render_recipes_jsonl_tab(sess.locked, cx),
        };

        let shelf_pill = format!("{} saved", human_plural(shelf.len(), "recipe", "recipes"));
        local_page_shell("local-recipes-page")
            .child(page_header(
                "Recipes",
                Some(
                    "Saved document-review recipes (recipes.sqlite3) over approved local \
                     collections with live citation verification, comparison, and report export, \
                     plus Scrubbed Chat JSONL export."
                        .into(),
                ),
                Some(
                    local_boundary_pill(&shelf_pill, PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(wrap_bar().id("recipes-subtab-bar").gap_1p5().children(
                RecipesSubTab::ALL.iter().copied().map(|tab| {
                    choice_btn(
                        tab.id(),
                        tab.label(),
                        tab == active_tab,
                        cx.listener(move |this, _, _, cx| {
                            this.update_local_ui(cx, |s| s.recipes_tab = tab);
                        }),
                    )
                }),
            ))
            .when_some(shelf_err, |el, err| {
                el.child(banner(
                    NoticeTone::ErrorRed,
                    "Recipes Shelf Error (recipes.sqlite3)",
                    err,
                    cx,
                ))
            })
            .child(body)
    }

    fn render_recipes_collection_picker(
        &self,
        grants: &[ProjectGrant],
        selected_col_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if grants.is_empty() {
            let open_btn = v_primary(
                "recipes-open-projects-btn",
                "Manage Approved Folders",
                false,
                |t, cx| t.navigate_local_page(LocalPage::MemoryProjects, cx),
                cx,
            )
            .into_any_element();
            return render_empty_state(
                "recipes-no-collections",
                "No approved collection folders yet",
                "Approve a folder in Memory & Projects to run document recipes offline.",
                Some(open_btn),
                cx,
            )
            .into_any_element();
        }
        row_sub(
            "Approved Collection Folder",
            "Changing the selected collection immediately invalidates stale match, comparison, \
             and export state.",
            wrap_bar()
                .gap_1()
                .children(grants.iter().enumerate().map(|(ix, g)| {
                    let grant_c = g.clone();
                    let active = selected_col_id == Some(g.id.as_str());
                    choice_btn(
                        format!("recipes-col-{ix}"),
                        g.name.clone(),
                        active,
                        cx.listener(move |this, _, _, cx| {
                            this.select_recipe_collection(&grant_c, cx);
                        }),
                    )
                })),
            cx,
        )
        .into_any_element()
    }

    fn render_recipes_run_tab(
        &self,
        grants: &[ProjectGrant],
        shelf: &[DocumentRecipe],
        selected_grant: Option<ProjectGrant>,
        selected_recipe: DocumentRecipe,
        sess: &crate::state::AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let (
            running,
            exporting,
            only_matched,
            run_res,
            cmp_res,
            verified_cit,
            cit_err,
            export_note,
        ) = (
            ui.recipes_running_match,
            ui.recipes_exporting,
            ui.recipes_only_matched_docs,
            ui.recipes_run_result.clone(),
            ui.recipes_comparison.clone(),
            ui.recipes_verified_citation.clone(),
            ui.recipes_citation_error.clone(),
            ui.recipes_export_notice.clone(),
        );
        let locked = sess.locked;
        let selected_col_id = selected_grant.as_ref().map(|g| g.id.as_str());
        let recipe_for_edit = selected_recipe.clone();
        let recipe_for_del = selected_recipe.clone();
        let grant_for_run = selected_grant.clone();
        let recipe_for_run = selected_recipe.clone();
        let run_for_cmp = run_res.clone();

        let selector_rows = vec![
            row_sub(
                "Saved Recipe Shelf (recipes.sqlite3)",
                format!("Search phrases: {}", selected_recipe.phrases.join(" · ")),
                wrap_bar()
                    .gap_1()
                    .children(shelf.iter().enumerate().map(|(ix, rec)| {
                        let rid = rec.id.clone();
                        let active = rec.id == selected_recipe.id;
                        choice_btn(
                            format!("recipes-pick-{ix}"),
                            rec.title.clone(),
                            active,
                            cx.listener(move |this, _, _, cx| {
                                this.select_document_recipe(rid.clone(), cx);
                            }),
                        )
                    }))
                    .when(!selected_recipe.built_in, |bar| {
                        let title_val = recipe_for_edit.title.clone();
                        let phrases_val = recipe_for_edit.phrases.join("\n");
                        let edit_id = recipe_for_edit.id.clone();
                        let del_rec = recipe_for_del.clone();
                        bar.child(btn_pair(
                            btn(
                                "recipes-edit-selected",
                                "Edit",
                                Btn::Ghost,
                                locked || running,
                                cx.listener(move |this, _, window, cx| {
                                    if this.session.read(cx).locked {
                                        return;
                                    }
                                    let (t_in, p_in) = {
                                        let u = local_ui_entity(&this.window_id, cx).read(cx);
                                        (
                                            u.recipes_title_input.clone(),
                                            u.recipes_phrases_input.clone(),
                                        )
                                    };
                                    if let Some(inp) = t_in {
                                        inp.update(cx, |st, cx| {
                                            st.set_value(title_val.clone(), window, cx)
                                        });
                                    }
                                    if let Some(inp) = p_in {
                                        inp.update(cx, |st, cx| {
                                            st.set_value(phrases_val.clone(), window, cx)
                                        });
                                    }
                                    let eid = edit_id.clone();
                                    this.update_local_ui(cx, |s| {
                                        s.recipes_editing_id = Some(eid);
                                        s.recipes_tab = RecipesSubTab::DraftManage;
                                    });
                                }),
                            ),
                            v_btn(
                                "recipes-delete-selected",
                                "Delete",
                                Btn::Danger,
                                locked || running,
                                move |t, cx| t.trigger_delete_document_recipe(del_rec.clone(), cx),
                                cx,
                            ),
                        ))
                    }),
                cx,
            )
            .into_any_element(),
            self.render_recipes_collection_picker(grants, selected_col_id, cx),
            row_sub(
                "Run Recipe, Compare & Export",
                "Searches the selected approved folder offline and verifies citations against live \
                 disk bytes before opening.",
                row_wrap()
                    .child(v_btn(
                        "recipes-run-now",
                        pick(running, "Scanning…", "Run on This Device"),
                        Btn::Primary,
                        locked || running || grant_for_run.is_none(),
                        move |t, cx| {
                            if let Some(g) = grant_for_run.clone() {
                                t.trigger_run_document_recipe(g, recipe_for_run.clone(), cx);
                            }
                        },
                        cx,
                    ))
                    .when_some(run_for_cmp, |bar, r| {
                        bar.child(v_btn(
                            "recipes-compare-btn",
                            "Compare Across Docs",
                            Btn::Ghost,
                            locked || running,
                            move |t, cx| {
                                let report = build_recipe_comparison(&r);
                                t.update_local_ui(cx, |s| {
                                    s.recipes_comparison = Some(report);
                                });
                            },
                            cx,
                        ))
                        .child(v_btn(
                            "recipes-export-md-btn",
                            pick(exporting, "Exporting…", "Export Markdown…"),
                            Btn::Ghost,
                            locked || running || exporting,
                            |t, cx| t.trigger_export_recipe_report(false, cx),
                            cx,
                        ))
                        .child(v_btn(
                            "recipes-export-json-btn",
                            "Export JSON…",
                            Btn::Ghost,
                            locked || running || exporting,
                            |t, cx| t.trigger_export_recipe_report(true, cx),
                            cx,
                        ))
                    }),
                cx,
            )
            .into_any_element(),
            self.local_check_row(
                "Filter Matching Documents",
                "Hide documents with 0 matching clauses in the results list below.",
                (
                    "recipes-only-matched-toggle",
                    "Show matched documents only",
                    only_matched,
                    false,
                ),
                |s, v| s.recipes_only_matched_docs = v,
                cx,
            ),
        ];

        col()
            .child(grouped_rows("recipes-run-controls", selector_rows, cx))
            .when_some(export_note, |el, msg| {
                el.child(banner(NoticeTone::LiveGreen, "Report Exported", msg, cx))
            })
            .when_some(cit_err, |el, msg| {
                el.child(bordered_alert_card(
                    Some("recipes-citation-error-card"),
                    NoticeTone::ErrorRed,
                    "Citation Out of Date — Re-run Recipe Required",
                    "recipes-citation-error-text",
                    msg,
                    None,
                    cx,
                ))
            })
            .when_some(verified_cit, |el, cit| {
                let close_cb = ws_cb(
                    |t, cx| t.update_local_ui(cx, |s| s.recipes_verified_citation = None),
                    cx,
                );
                el.child(ClampedPreviewCard::new(
                    "recipes-verified-citation",
                    (
                        format!("Verified Passage · {}", cit.relative_path),
                        format!("Verified fresh on disk · Collection: {}", cit.folder_name),
                        cit.citation,
                        cit.passage,
                    ),
                    ("Close Passage", "Close", close_cb),
                ))
            })
            .when_some(cmp_res, |el, cmp| {
                let root_opt = run_res.as_ref().map(|r| r.folder_root.clone());
                el.child(self.render_recipe_comparison_card(cmp, root_opt, locked, cx))
            })
            .when_some(run_res, |el, run| {
                el.child(self.render_recipe_run_results(run, locked, only_matched, cx))
            })
            .into_any_element()
    }

    fn render_recipe_comparison_card(
        &self,
        cmp: RecipeComparisonReport,
        folder_root: Option<PathBuf>,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let folder_name = cmp.folder_name.clone();
        section_card(
            "recipes-comparison-card",
            format!("Cross-Document Comparison · {}", cmp.recipe_title),
            Some(cmp.summary.into()),
            cx,
        )
        .when(!cmp.missing_clause_docs.is_empty(), |el| {
            el.child(banner(
                NoticeTone::SecurityOrange,
                format!(
                    "Documents Missing Matching Clauses ({})",
                    cmp.missing_clause_docs.len()
                ),
                cmp.missing_clause_docs.join(" · "),
                cx,
            ))
        })
        .children(
            cmp.grounded_findings
                .into_iter()
                .take(24)
                .enumerate()
                .map(|(ix, entry)| {
                    let root_c = folder_root.clone();
                    let fname_c = folder_name.clone();
                    let rel_c = entry.relative_path.clone();
                    let cit_c = entry.citation.clone();
                    let pass_c = entry.passage.clone();
                    let terms_note = if entry.extracted_terms.is_empty() {
                        String::new()
                    } else {
                        format!(" · Key terms: {}", entry.extracted_terms.join(", "))
                    };
                    row_sub(
                        format!(
                            "[{}] {} ({})",
                            entry.citation_index,
                            middle_truncate(&entry.relative_path, 48),
                            entry.citation
                        ),
                        format!("Matched: {}{terms_note}", entry.matched_phrases.join(", ")),
                        v_btn(
                            format!("recipes-cmp-open-{ix}"),
                            "Verify Citation",
                            Btn::Ghost,
                            locked || root_c.is_none(),
                            move |t, cx| {
                                if let Some(root) = root_c.clone() {
                                    t.trigger_verify_recipe_citation(
                                        root,
                                        fname_c.clone(),
                                        rel_c.clone(),
                                        cit_c.clone(),
                                        pass_c.clone(),
                                        cx,
                                    );
                                }
                            },
                            cx,
                        ),
                        cx,
                    )
                }),
        )
    }

    fn render_recipe_run_results(
        &self,
        run: RecipeRunResult,
        locked: bool,
        only_matched: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let root = run.folder_root.clone();
        let fname = run.folder_name.clone();
        let visible_sources: Vec<_> = run
            .sources
            .into_iter()
            .filter(|doc| !only_matched || !doc.hits.is_empty())
            .collect();
        let no_docs = run.total_docs == 0;
        let filtered_empty = !no_docs && visible_sources.is_empty();
        col()
            .child(metrics_rows(
                [
                    (
                        "Indexed Documents",
                        run.total_docs.to_string(),
                        format!("Collection: {}", run.folder_name),
                    ),
                    (
                        "Matched Documents",
                        run.matched_docs.to_string(),
                        format!("Recipe: {}", run.recipe_title),
                    ),
                    (
                        "Matching Clauses",
                        run.total_hits.to_string(),
                        format!("Ran at {}", run.ran_at),
                    ),
                ],
                cx,
            ))
            .when(no_docs, |el| {
                el.child(banner(
                    NoticeTone::Neutral,
                    "No Supported Documents Indexed",
                    "Add readable text, Markdown, code, or PDF files to the approved folder.",
                    cx,
                ))
            })
            .when(filtered_empty, |el| {
                el.child(banner(
                    NoticeTone::Neutral,
                    "No Matching Documents",
                    "0 documents matched the selected recipe. Uncheck 'Show matched documents \
                     only' above to inspect all indexed documents.",
                    cx,
                ))
            })
            .children(
                visible_sources
                    .into_iter()
                    .enumerate()
                    .map(|(doc_ix, doc)| {
                        let hit_count = doc.hits.len();
                        let root_d = root.clone();
                        let fname_d = fname.clone();
                        section_card(
                            format!("recipes-doc-{doc_ix}"),
                            format!(
                                "{} · {}",
                                middle_truncate(&doc.relative_path, 58),
                                human_plural(hit_count, "clause", "clauses")
                            ),
                            None,
                            cx,
                        )
                        .when(doc.hits.is_empty(), |card| {
                            card.child(quiet_value(
                        pick(
                            doc.had_text,
                            "No matching clause found in indexed passages. Review the original.",
                            "No readable passages. Review the original.",
                        ),
                        cx,
                    ))
                        })
                        .children(doc.hits.into_iter().enumerate().map(|(hit_ix, hit)| {
                            let root_h = root_d.clone();
                            let fname_h = fname_d.clone();
                            let rel_h = hit.relative_path.clone();
                            let cit_h = hit.citation.clone();
                            let pass_h = hit.passage.clone();
                            card_box(format!("recipes-hit-{doc_ix}-{hit_ix}"), cx).child(row_sub(
                                format!(
                                    "[{}] · matched: {}",
                                    hit.citation,
                                    hit.matched_phrases.join(", ")
                                ),
                                end_truncate(&hit.passage.replace('\n', " "), 200),
                                v_btn(
                                    format!("recipes-verify-hit-{doc_ix}-{hit_ix}"),
                                    "Verify & Open",
                                    Btn::Ghost,
                                    locked,
                                    move |t, cx| {
                                        t.trigger_verify_recipe_citation(
                                            root_h.clone(),
                                            fname_h.clone(),
                                            rel_h.clone(),
                                            cit_h.clone(),
                                            pass_h.clone(),
                                            cx,
                                        );
                                    },
                                    cx,
                                ),
                                cx,
                            ))
                        }))
                    }),
            )
    }

    fn render_recipes_draft_tab(
        &self,
        sess: &crate::state::AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let (brief_in, title_in, phrases_in, editing_id, cloud_prev, cloud_err) = (
            ui.recipes_brief_input.clone(),
            ui.recipes_title_input.clone(),
            ui.recipes_phrases_input.clone(),
            ui.recipes_editing_id.clone(),
            ui.recipes_cloud_preview.clone(),
            ui.recipes_cloud_error.clone(),
        );
        let brief_for_local = brief_in.clone();
        let brief_for_cloud = brief_in.clone();
        let title_for_draft = title_in.clone();
        let phrases_for_draft = phrases_in.clone();
        let title_for_clear = title_in.clone();
        let phrases_for_clear = phrases_in.clone();
        let locked = sess.locked;
        let profile = sess.security_profile;
        let offline = sess.offline_session_enforced;
        let live_brief = read_input_trimmed(&brief_in, cx);
        let live_secret_kinds: Vec<String> = PrivacyShield::detect_secrets(&live_brief)
            .into_iter()
            .map(|h| h.kind)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let cloud_blocked_reason = if offline {
            Some(
                "Offline Session is enforced: cloud recipe brief preview is disabled. Use Draft Locally or Write Manually.",
            )
        } else if profile == SecurityProfile::LocalOnly {
            Some(
                "Local only blocks cloud recipe brief preview. Switch to Anonymous cloud or Private cloud, or use Draft Locally.",
            )
        } else {
            None
        };
        // Immediately drop stale cloud previews whenever the user edits the brief text.
        let active_cloud_prev = cloud_prev.filter(|p| p.source_brief == live_brief);

        col()
            .child(section_sub(
                "Draft from Brief (Local Offline or Reviewed Cloud Preview)",
                "Describe what clauses to find using fictional terms. None of your approved \
                 folders, files, or memory ever enter this builder.",
                cx,
            ))
            .child(
                wrap_bar()
                    .gap_1()
                    .children(
                        SAMPLE_RECIPE_BRIEFS
                            .iter()
                            .enumerate()
                            .map(|(ix, &(lbl, text))| {
                                let b_in = brief_in.clone();
                                btn(
                                    format!("recipes-sample-brief-{ix}"),
                                    lbl,
                                    Btn::Ghost,
                                    locked,
                                    cx.listener(move |this, _, window, cx| {
                                        if this.session.read(cx).locked {
                                            return;
                                        }
                                        if let Some(inp) = b_in.as_ref() {
                                            inp.update(cx, |st, cx| st.set_value(text, window, cx));
                                        }
                                        this.update_local_ui(cx, |s| {
                                            s.recipes_cloud_preview = None;
                                            s.recipes_cloud_error = None;
                                        });
                                    }),
                                )
                            }),
                    ),
            )
            .when_some(brief_in, |el, inp| {
                el.child(Input::new(&inp).id("recipes-brief-input").w_full())
            })
            .when(!live_secret_kinds.is_empty(), |el| {
                el.child(banner(
                    NoticeTone::ErrorRed,
                    "Secret Detected in Brief",
                    format!(
                        "Remove {} from this brief before previewing or sending to a cloud model.",
                        live_secret_kinds.join(", ")
                    ),
                    cx,
                ))
            })
            .when_some(cloud_blocked_reason, |el, msg| {
                el.child(banner(
                    NoticeTone::Neutral,
                    "Cloud Recipe Drafting Paused",
                    msg,
                    cx,
                ))
            })
            .child(
                row_wrap()
                    .child(btn(
                        "recipes-draft-locally-btn",
                        "Draft Locally (Offline)",
                        Btn::Primary,
                        locked,
                        cx.listener(move |this, _, window, cx| {
                            if this.session.read(cx).locked {
                                return;
                            }
                            let brief = read_input_trimmed(&brief_for_local, cx);
                            match draft_recipe_locally_from_brief(&brief) {
                                Ok(draft) => {
                                    if let Some(inp) = title_for_draft.as_ref() {
                                        inp.update(cx, |st, cx| {
                                            st.set_value(draft.title.clone(), window, cx)
                                        });
                                    }
                                    if let Some(inp) = phrases_for_draft.as_ref() {
                                        inp.update(cx, |st, cx| {
                                            st.set_value(draft.phrases.join("\n"), window, cx)
                                        });
                                    }
                                    this.update_local_ui(cx, |s| {
                                        s.recipes_editing_id = None;
                                        s.recipes_cloud_error = None;
                                        s.status_notice = Some(format!(
                                            "Drafted '{}' locally with {} — review or edit below \
                                             then click Save Recipe.",
                                            draft.title,
                                            human_plural(draft.phrases.len(), "phrase", "phrases")
                                        ));
                                    });
                                }
                                Err(err) => this.set_local_status_notice(err, cx),
                            }
                        }),
                    ))
                    .child(btn(
                        "recipes-preview-cloud-brief-btn",
                        "Review Cloud Brief (NEAR)…",
                        Btn::Ghost,
                        locked || cloud_blocked_reason.is_some() || !live_secret_kinds.is_empty(),
                        cx.listener(move |this, _, _, cx| {
                            if this.session.read(cx).locked {
                                return;
                            }
                            let brief = read_input_trimmed(&brief_for_cloud, cx);
                            match prepare_cloud_recipe_brief_preview(&brief, profile, offline) {
                                Ok(preview) => this.update_local_ui(cx, |s| {
                                    s.recipes_cloud_error = None;
                                    s.recipes_cloud_preview = Some(preview);
                                }),
                                Err(err) => this.update_local_ui(cx, |s| {
                                    s.recipes_cloud_preview = None;
                                    s.recipes_cloud_error = Some(err);
                                }),
                            }
                        }),
                    )),
            )
            .when_some(cloud_err, |el, err| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "Cloud Brief Preview Blocked",
                    err,
                    cx,
                ))
            })
            .when_some(active_cloud_prev, |el, prev| {
                el.child(self.render_cloud_brief_preview_card(prev, cx))
            })
            .child(
                section_card(
                    "recipes-manual-editor-card",
                    pick(
                        editing_id.is_some(),
                        "Edit Saved Recipe",
                        "Create or Save Recipe (1–12 Phrases)",
                    ),
                    Some(
                        "Persisted directly in <data_dir>/recipes.sqlite3. Separate phrases with \
                         commas, semicolons, or newlines."
                            .into(),
                    ),
                    cx,
                )
                .when_some(title_in, |el, inp| {
                    el.child(Input::new(&inp).id("recipes-title-input").w_full())
                })
                .when_some(phrases_in, |el, inp| {
                    el.child(Input::new(&inp).id("recipes-phrases-input").w_full())
                })
                .child(btn_pair(
                    btn(
                        "recipes-save-btn",
                        pick(editing_id.is_some(), "Update Recipe", "Save Recipe"),
                        Btn::Primary,
                        locked,
                        cx.listener(move |this, _, window, cx| {
                            if !this.session.read(cx).locked {
                                this.trigger_save_document_recipe(window, cx);
                            }
                        }),
                    ),
                    btn(
                        "recipes-clear-editor-btn",
                        "Clear",
                        Btn::Ghost,
                        locked,
                        cx.listener(move |this, _, window, cx| {
                            if this.session.read(cx).locked {
                                return;
                            }
                            if let Some(inp) = title_for_clear.as_ref() {
                                inp.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                            if let Some(inp) = phrases_for_clear.as_ref() {
                                inp.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                            this.update_local_ui(cx, |s| s.recipes_editing_id = None);
                        }),
                    ),
                )),
            )
            .into_any_element()
    }

    fn render_cloud_brief_preview_card(
        &self,
        prev: CloudRecipeBriefPreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copy_prompt = prev.request_prompt.clone();
        let copy_btn = v_primary(
            "recipes-cloud-copy-prompt",
            "Copy Reviewed Prompt",
            false,
            move |t, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_prompt.clone()));
                t.set_local_status_notice(
                    "Copied reviewed NEAR recipe prompt to clipboard (0 Library files attached)."
                        .into(),
                    cx,
                );
            },
            cx,
        );
        let dismiss_cb = ws_cb(
            |t, cx| t.update_local_ui(cx, |s| s.recipes_cloud_preview = None),
            cx,
        );
        ClampedPreviewCard::new(
            "recipes-cloud-preview",
            (
                format!("Reviewed Cloud Brief Preview · {}", prev.privacy_profile),
                format!(
                    "{} · Preview only (nothing has been sent automatically; zero folders or \
                     documents attached).",
                    prev.destination
                ),
                format!(
                    "secrets_scrubbed={} | zero_library_attached={}",
                    prev.secrets_scrubbed, prev.zero_library_attached
                ),
                prev.wire_preview_json,
            ),
            ("Close Preview", "Close", dismiss_cb),
        )
        .mono_body()
        .primary(Some(copy_btn))
        .into_any_element()
    }

    fn render_recipes_readiness_tab(
        &self,
        grants: &[ProjectGrant],
        shelf: &[DocumentRecipe],
        selected_grant: Option<ProjectGrant>,
        selected_recipe: DocumentRecipe,
        sess: &crate::state::AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let (running, checks) = (
            ui.recipes_readiness_running,
            ui.recipes_readiness_checks.clone(),
        );
        let selected_col_id = selected_grant.as_ref().map(|g| g.id.as_str());
        let grant_bg = selected_grant.clone();
        let rec_bg = selected_recipe.clone();
        let has_checks = !checks.is_empty();
        let locked = sess.locked;

        col()
            .child(grouped_rows(
                "recipes-readiness-controls",
                [
                    self.render_recipes_collection_picker(grants, selected_col_id, cx),
                    row_sub(
                        "Recipe to Verify Offline",
                        format!("Selected: {}", selected_recipe.title),
                        wrap_bar().gap_1().children(shelf.iter().enumerate().map(|(ix, rec)| {
                            let rid = rec.id.clone();
                            choice_btn(
                                format!("recipes-ready-pick-{ix}"),
                                rec.title.clone(),
                                rec.id == selected_recipe.id,
                                cx.listener(move |this, _, _, cx| {
                                    this.select_document_recipe(rid.clone(), cx);
                                }),
                            )
                        })),
                        cx,
                    )
                    .into_any_element(),
                    row_sub(
                        "Run Honest Offline Readiness Checks",
                        "Tests real FTS5 document indexing, selected recipe matching, host-runnable \
                         local model presence, and recipes.sqlite3 readability on this device.",
                        v_btn(
                            "recipes-run-readiness-btn",
                            pick(running, "Checking…", "Test Offline Readiness"),
                            Btn::Primary,
                            locked || running,
                            move |t, cx| {
                                t.trigger_offline_readiness_checks(
                                    grant_bg.clone(),
                                    rec_bg.clone(),
                                    cx,
                                )
                            },
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .when(has_checks, |el| {
                let rows = checks.into_iter().map(|c| {
                    row_sub(
                        c.label,
                        c.detail,
                        local_boundary_pill(
                            pick(c.ready, "Ready", "Action Needed"),
                            if c.ready {
                                PrivacyBadgeTone::LocalOnly
                            } else {
                                PrivacyBadgeTone::Caution
                            },
                            cx,
                        ),
                        cx,
                    )
                });
                el.child(grouped_rows("recipes-readiness-results", rows, cx))
            })
            .when(!has_checks && !running, |el| {
                el.child(selectable_text(
                    "recipes-readiness-empty-note",
                    "Click Test Offline Readiness above to verify your selected collection, \
                     recipe, local model, and SQLite shelf before going offline.",
                    cx,
                ))
            })
            .into_any_element()
    }

    fn render_recipes_jsonl_tab(&self, locked: bool, cx: &mut Context<Self>) -> AnyElement {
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
        const FMTS: &[(&str, &str)] = &[
            ("ChatML JSONL", "ChatML JSONL"),
            ("ShareGPT JSONL", "ShareGPT JSONL"),
            ("DPO JSONL", "DPO JSONL"),
            ("GRPO JSONL", "GRPO JSONL"),
        ];
        col()
            .child(section_sub(
                "Scrubbed Chat JSONL Export",
                "Build Privacy-Shield-scrubbed ChatML, ShareGPT, DPO, and GRPO training JSONL \
                 over real local workspace conversations (Wave 6B tool).",
                cx,
            ))
            .child(grouped_rows(
                "recipes-builder-group",
                [
                    self.local_choice_row(
                        "Export Dataset Format",
                        "Secrets are scrubbed with PrivacyShield::scrub_secrets before formatting.",
                        ("recipe-fmt", FMTS, fmt),
                        |s, lbl| {
                            if s.recipe_format != lbl {
                                s.recipe_format = lbl;
                                s.recipe_preview = None;
                            }
                        },
                        cx,
                    ),
                    v_row_btn(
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
            .into_any_element()
    }
}
