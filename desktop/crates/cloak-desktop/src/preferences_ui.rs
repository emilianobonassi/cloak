//! GPUI Kit 1.0 surfaces for AI Profile (`Local -> AI Profile -> How I work`, Onefold v0.2.3),
//! Chat/Agent preference disclosure & Juniper Pottery two-tool check, and
//! Connected Apps optional Onefold sharing (`Save a copy in this app`).

use crate::spheres::local::{
    WORST_LONG_NAME, adaptive_row, ensure_local_inputs, local_ui_entity, render_virtual_rows,
};
use crate::state::PreferencesStore;
use crate::workspace::WorkspaceWindow;
use cloak_core::ai_profile::AiProfileCategory;
use cloak_desktop_service::domains::preferences::{
    LosslessSaveOutcome, MAX_RUST_PROFILE_ENTRY_CHARS, OnefoldAcceptOutcome,
    OnefoldImportPreviewWithConflicts, ProvenanceRow,
};
use cloak_preferences::model::MAX_SHORT_PREFERENCE_CHARS;
use cloak_preferences::{
    GuideSource, PreferenceGuide, PreferenceItem, PreferenceStatus, ResolveRequest, ShareTargetApp,
    onefold_adapter::SHARE_DISCLOSURE_NOTE,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, banner, btn, btn_pair, card_box,
    end_truncate, human_plural, input_bar, labeled_checkbox, middle_truncate, muted_card_box,
    page_header, pick, privacy_pill, quiet_value, row_divider, row_wrap, section_card,
    section_heading_sm, section_heading_xs, settings_group, sub_surface, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

fn toggle_set<T: Ord>(set: &mut BTreeSet<T>, val: T, on: bool) {
    if on {
        set.insert(val);
    } else {
        set.remove(&val);
    }
}

fn apply_onefold_preview_selection(
    s: &mut crate::spheres::local::LocalUiState,
    preview: OnefoldImportPreviewWithConflicts,
) {
    s.onefold_selected_core = preview
        .preview
        .core_fragments
        .iter()
        .map(|f| f.index)
        .collect();
    s.onefold_selected_guides = preview
        .preview
        .guide_candidates
        .iter()
        .filter(|g| g.restricted_runtimes.is_empty())
        .map(|g| g.id.clone())
        .collect::<BTreeSet<_>>();
    s.onefold_preview = Some(preview);
    s.onefold_accept_busy = false;
    s.onefold_import_error = None;
}

struct ProposalCardSpec {
    card_id: &'static str,
    title: SharedString,
    tier_note: String,
    input: Option<(Entity<InputState>, &'static str)>,
    save_id: &'static str,
    save_label: &'static str,
    chat_id: &'static str,
    dismiss_id: &'static str,
}

impl WorkspaceWindow {
    fn update_prefs(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut PreferencesStore)) {
        self.prefs.update(cx, |p, cx| {
            f(p);
            cx.notify();
        });
        cx.notify();
    }

    fn set_pref_notice(&self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let msg = msg.into();
        self.update_prefs(cx, |p| p.status_notice = Some(msg));
    }

    fn apply_pref_result(
        &mut self,
        res: Result<(), impl std::fmt::Display>,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = res {
            self.set_pref_notice(err.to_string(), cx);
        }
        self.refresh_preferences_store(cx);
    }

    fn finish_proposal_save(
        &mut self,
        res: Result<impl Into<String>, impl std::fmt::Display>,
        clear_capture: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match res {
            Ok(msg) => {
                self.set_pref_notice(msg, cx);
                if clear_capture {
                    self.update_local_ui(cx, |s| {
                        s.deliberate_capture_warning = None;
                        s.deliberate_capture_tier = None;
                    });
                }
                self.refresh_preferences_store(cx);
                self.sync_candidate_input(window, cx);
            }
            Err(err) => self.set_pref_notice(err.to_string(), cx),
        }
        cx.notify();
    }

    pub(crate) fn refresh_preferences_store(&mut self, cx: &mut Context<Self>) {
        let doc = self.service.preferences_snapshot();
        let req = ResolveRequest::for_local_agent(doc.active_agent_guide_id.clone());
        let agent_preview = self.service.preview_preferences_for(&req).ok();
        let last_run = self.service.last_juniper_run();
        self.update_prefs(cx, |store| {
            store.doc = doc;
            store.agent_preview = agent_preview;
            store.last_juniper_run = last_run;
        });
    }

    pub fn preferences_state(&self, cx: &App) -> PreferencesStore {
        self.prefs.read(cx).clone()
    }

    pub fn candidate_input_value(&self, cx: &App) -> String {
        self.candidate_input.read(cx).value().to_string()
    }

    pub fn candidate_input_entity(&self) -> Entity<InputState> {
        self.candidate_input.clone()
    }

    /// Synchronizes `candidate_input` ONLY when the active pending candidate ID changes,
    /// and `pending_guide_edit_input` ONLY when the active pending guide ID changes,
    /// preserving in-progress edits across unrelated store refreshes.
    pub(crate) fn sync_candidate_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ensure_local_inputs(&self.window_id, window, cx);
        let doc = self.prefs.read(cx).doc.clone();
        let next_pending = doc
            .items
            .iter()
            .find(|i| i.status == PreferenceStatus::Pending)
            .map(|i| (i.id, i.text.clone()));
        let next_id = next_pending.as_ref().map(|(id, _)| *id);
        if next_id != self.active_candidate_id {
            self.active_candidate_id = next_id;
            let next_text = next_pending.map(|(_, t)| t).unwrap_or_default();
            self.candidate_input
                .update(cx, |inp, cx| inp.set_value(next_text, window, cx));
        }
        let next_guide = doc
            .guides
            .iter()
            .find(|g| g.status == PreferenceStatus::Pending)
            .map(|g| (g.id.clone(), g.body.clone()));
        let next_gid = next_guide.as_ref().map(|(id, _)| id.clone());
        let guide_inp = local_ui_entity(&self.window_id, cx).update(cx, |st, _| {
            if st.active_pending_guide_id != next_gid {
                st.active_pending_guide_id = next_gid;
                st.pending_guide_edit_input.clone()
            } else {
                None
            }
        });
        if let Some(inp) = guide_inp {
            let body = next_guide.map(|(_, b)| b).unwrap_or_default();
            inp.update(cx, |s, cx| s.set_value(body, window, cx));
        }
    }

    pub fn save_pending_candidate(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_any_break_ui_active(cx) || self.session.read(cx).locked {
            return;
        }
        let edited = self.candidate_input.read(cx).value().to_string();
        let res = self
            .service
            .save_pending_candidate_for_agent(id, &edited)
            .map(|outcome| match outcome {
                LosslessSaveOutcome::LongGuide(_) => {
                    "Saved losslessly as a full-length entry on this device (never truncated at 500 chars; no external files written)."
                }
                LosslessSaveOutcome::ShortItem(_) => {
                    "Saved on this device for Cloak Agent. No external app files were written."
                }
            });
        self.finish_proposal_save(res, true, window, cx);
    }

    pub fn save_candidate_just_this_chat(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_any_break_ui_active(cx) || self.session.read(cx).locked {
            return;
        }
        let edited = self.candidate_input.read(cx).value().to_string();
        let res = self
            .service
            .save_just_this_chat_preference(&edited, Some(id))
            .map(|_| "Kept for this chat session only (not saved to disk or other chats).");
        self.finish_proposal_save(res, true, window, cx);
    }

    fn save_pending_guide_proposal(
        &mut self,
        guide_id: &str,
        edited: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_any_break_ui_active(cx) || self.session.read(cx).locked {
            return;
        }
        let res = self
            .service
            .approve_pending_guide_for_agent(guide_id, edited.as_deref())
            .map(|_| "Saved full-length entry losslessly on this device (no external files written).");
        self.finish_proposal_save(res, true, window, cx);
    }

    fn save_pending_guide_just_this_chat(
        &mut self,
        guide_id: &str,
        edited: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_any_break_ui_active(cx) || self.session.read(cx).locked {
            return;
        }
        let res = self
            .service
            .save_just_this_chat_from_guide(guide_id, edited)
            .map(|_| "Kept for this chat session only (not saved to disk or other chats).");
        self.finish_proposal_save(res, true, window, cx);
    }

    pub fn dismiss_pending_candidate(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_any_break_ui_active(cx) || self.session.read(cx).locked {
            return;
        }
        let res = self
            .service
            .dismiss_candidate_preference(id)
            .map(|()| "Candidate dismissed.");
        self.finish_proposal_save(res, false, window, cx);
    }

    fn run_juniper_check_inner(&mut self, cx: &mut Context<Self>) -> bool {
        let active_tid = self.service.workspace_agent_snapshot().active_thread_id;
        match self.service.run_juniper_pottery_check(None) {
            Ok(run) => {
                self.update_prefs(cx, |p| {
                    p.last_juniper_run = Some(run);
                    p.juniper_run_thread_id = (!active_tid.is_empty()).then_some(active_tid);
                });
                self.refresh_preferences_store(cx);
                true
            }
            Err(err) => {
                self.set_pref_notice(err.to_string(), cx);
                false
            }
        }
    }

    pub fn run_juniper_check_action(&mut self, cx: &mut Context<Self>) {
        let _ = self.run_juniper_check_inner(cx);
    }

    pub fn apply_juniper_patch_action(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.prefs.read(cx).last_juniper_run.clone() else {
            return;
        };
        match self
            .service
            .apply_juniper_patch(&run.run_id, &run.pinned_revision)
        {
            Ok(updated) => self.update_prefs(cx, |p| p.last_juniper_run = Some(updated)),
            Err(err) => self.set_pref_notice(err.to_string(), cx),
        }
    }

    pub fn revoke_juniper_preferences_action(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.prefs.read(cx).last_juniper_run.clone() else {
            return;
        };
        match self.service.revoke_active_agent_preferences(&run.run_id) {
            Ok(updated) => {
                self.update_prefs(cx, |p| {
                    p.last_juniper_run = Some(updated);
                    p.status_notice = Some("Changes apply to new conversations.".into());
                });
                self.refresh_preferences_store(cx);
            }
            Err(err) => self.set_pref_notice(err.to_string(), cx),
        }
    }

    /// Surface 1: `Local -> AI Profile -> How I work` (Onefold v0.2.3).
    pub(crate) fn render_local_ai_profile_sphere(
        &self,
        narrow_320: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.prefs.read(cx).clone();
        let (
            break_mode,
            prefs_scroll,
            capture_input,
            pending_guide_edit_input,
            capture_warning,
            capture_tier,
        ) = {
            let break_mode = self.break_ui_mode(cx);
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            (
                break_mode,
                ui.prefs_scroll.clone(),
                ui.capture_input.clone(),
                ui.pending_guide_edit_input.clone(),
                ui.deliberate_capture_warning.clone(),
                ui.deliberate_capture_tier.clone(),
            )
        };
        let pending_candidate = store
            .doc
            .items
            .iter()
            .find(|i| i.status == PreferenceStatus::Pending)
            .cloned();
        let pending_guide = store
            .doc
            .guides
            .iter()
            .find(|g| g.status == PreferenceStatus::Pending)
            .cloned();
        let visible_guides: Vec<_> = store
            .doc
            .guides
            .iter()
            .filter(|g| g.status != PreferenceStatus::Dismissed)
            .cloned()
            .collect();
        let approved_items: Vec<_> = match break_mode {
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => store
                .doc
                .items
                .iter()
                .filter(|i| i.status == PreferenceStatus::Approved)
                .take(1)
                .cloned()
                .collect(),
            _ => store
                .doc
                .items
                .iter()
                .filter(|i| i.status == PreferenceStatus::Approved)
                .cloned()
                .collect(),
        };
        let ephemeral_notes = self.service.ephemeral_chat_preferences();
        let candidate_chars = self.candidate_input.read(cx).value().chars().count();
        let provenance = self
            .service
            .provenance_breakdown(&ResolveRequest::for_local_agent(
                store.doc.active_agent_guide_id.clone(),
            ))
            .ok();

        let left_col = v_flex()
            .id("ai-profile-how-i-work-col")
            .when(!narrow_320, |el| {
                el.flex_1().min_w(px(280.)).h_full().overflow_y_scroll()
            })
            .when(narrow_320, |el| el.w_full().min_w_0())
            .gap_3()
            .child(page_header(
                "AI Profile · How I work",
                Some(
                    concat!(
                        "Short preferences stay on this device by default. ",
                        "Project facts like workshop times stay in your project. ",
                        "Powered locally by Onefold v0.2.3."
                    )
                    .into(),
                ),
                Some(
                    act_btn(
                        "ai-profile-revoke-all-btn",
                        "Revoke Active",
                        Btn::Danger,
                        cx.listener(|this, _, _, cx| this.revoke_all_active_prefs_action(cx)),
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when_some(store.status_notice.clone(), |el, msg| {
                el.child(div().id("ai-profile-status-notice").child(banner(
                    NoticeTone::Neutral,
                    "Preference Update",
                    msg,
                    cx,
                )))
            })
            .child(self.render_deliberate_capture_card(capture_input, capture_warning, cx))
            .when_some(pending_candidate, |el, cand| {
                let cid = cand.id;
                let tier_note = capture_tier.clone().unwrap_or_else(|| {
                    if candidate_chars <= MAX_SHORT_PREFERENCE_CHARS {
                        format!(
                            "{candidate_chars}/{MAX_SHORT_PREFERENCE_CHARS} chars · Short preference"
                        )
                    } else {
                        format!(
                            "{candidate_chars}/{MAX_RUST_PROFILE_ENTRY_CHARS} chars · Saved whole without truncation"
                        )
                    }
                });
                el.child(self.render_proposal_review_card(
                    ProposalCardSpec {
                        card_id: "pref-candidate-card",
                        title: "Save this preference?".into(),
                        tier_note,
                        input: Some((self.candidate_input.clone(), "pref-candidate-input")),
                        save_id: "pref-candidate-save",
                        save_label: "Save preference",
                        chat_id: "pref-candidate-just-this-chat",
                        dismiss_id: "pref-candidate-dismiss",
                    },
                    move |this, w, cx| this.save_pending_candidate(cid, w, cx),
                    move |this, w, cx| this.save_candidate_just_this_chat(cid, w, cx),
                    move |this, w, cx| this.dismiss_pending_candidate(cid, w, cx),
                    cx,
                ))
            })
            .when_some(pending_guide, |el, pg| {
                let edit_inp = pending_guide_edit_input.clone();
                let chars = edit_inp
                    .as_ref()
                    .map(|i| i.read(cx).value().chars().count())
                    .unwrap_or_else(|| pg.body.chars().count());
                let tier_note = if chars <= MAX_RUST_PROFILE_ENTRY_CHARS {
                    format!("{chars}/{MAX_RUST_PROFILE_ENTRY_CHARS} chars · Lossless full entry")
                } else {
                    format!("{chars} chars · Separate protected guide (zero truncation)")
                };
                let (id_s, id_c, id_d) = (pg.id.clone(), pg.id.clone(), pg.id.clone());
                let (inp_s, inp_c, pg_body_chat) =
                    (edit_inp.clone(), edit_inp.clone(), pg.body.clone());
                el.child(self.render_proposal_review_card(
                    ProposalCardSpec {
                        card_id: "pref-pending-guide-card",
                        title: format!("Review full-length proposal · {}", pg.title).into(),
                        tier_note,
                        input: edit_inp.map(|i| (i, "pref-pending-guide-input")),
                        save_id: "pref-pending-guide-save",
                        save_label: "Save full entry",
                        chat_id: "pref-pending-guide-just-this-chat",
                        dismiss_id: "pref-pending-guide-dismiss",
                    },
                    move |this, w, cx| {
                        let edited = inp_s.as_ref().map(|i| i.read(cx).value().to_string());
                        this.save_pending_guide_proposal(&id_s, edited, w, cx);
                    },
                    move |this, w, cx| {
                        let edited = inp_c
                            .as_ref()
                            .map(|i| i.read(cx).value().to_string())
                            .unwrap_or_else(|| pg_body_chat.clone());
                        this.save_pending_guide_just_this_chat(&id_c, &edited, w, cx);
                    },
                    move |this, w, cx| {
                        if this.is_any_break_ui_active(cx) || this.session.read(cx).locked {
                            return;
                        }
                        let res = this
                            .service
                            .dismiss_guide(&id_d)
                            .map(|()| "Full-length proposal dismissed.");
                        this.finish_proposal_save(res, false, w, cx);
                    },
                    cx,
                ))
            })
            .when(!ephemeral_notes.is_empty(), |el| {
                let card = section_card(
                    "pref-just-this-chat-card",
                    format!("Just This Chat ({})", ephemeral_notes.len()),
                    Some(
                        "Session-only instructions kept in memory only — never written to disk or shared."
                            .into(),
                    ),
                    cx,
                )
                .children(ephemeral_notes.into_iter().map(|note| {
                    let nid = note.id;
                    adaptive_row(
                        note.text,
                        Some(format!("Added at {} · Cleared on exit or Revoke", note.created_at).into()),
                        btn(
                            format!("pref-ephemeral-rm-{nid}"),
                            "Remove",
                            Btn::Ghost,
                            self.is_any_break_ui_active(cx) || self.session.read(cx).locked,
                            cx.listener(move |this, _, _, cx| {
                                if this.is_any_break_ui_active(cx)
                                    || this.session.read(cx).locked
                                {
                                    return;
                                }
                                this.service.remove_ephemeral_chat_preference(nid);
                                cx.notify();
                            }),
                        ),
                        cx,
                    )
                }));
                el.child(card)
            })
            .child(self.render_categories_card(&store, cx))
            .child(self.render_approved_prefs_card(
                approved_items,
                break_mode,
                narrow_320,
                &prefs_scroll,
                cx,
            ))
            .child(self.render_guides_card(
                visible_guides,
                store.doc.active_agent_guide_id.as_deref(),
                cx,
            ));

        let right_col = v_flex()
            .id("ai-profile-preview-col")
            .when(!narrow_320, |el| {
                el.w(px(320.)).min_w(px(280.)).h_full().overflow_y_scroll()
            })
            .when(narrow_320, |el| el.w_full().min_w_0())
            .gap_3()
            .child(
                section_card(
                    "ai-profile-provenance-card",
                    "Provenance · Sample Local Agent Request",
                    Some(
                        "Distinguishes included, available, and excluded items in plain English."
                            .into(),
                    ),
                    cx,
                )
                .when_some(provenance, |card, rep| {
                    card.child(quiet_value(
                        format!(
                            "{} included · {} available · {} excluded · {} / {} B (~{} tok)",
                            rep.included.len(),
                            rep.available.len(),
                            rep.excluded.len(),
                            rep.estimated_bytes,
                            rep.budget_bytes,
                            rep.estimated_tokens
                        ),
                        cx,
                    ))
                    .child(render_provenance_bucket(
                        "Included in this request",
                        PrivacyBadgeTone::LocalOnly,
                        &rep.included,
                        cx,
                    ))
                    .child(render_provenance_bucket(
                        "Available (not included)",
                        PrivacyBadgeTone::Neutral,
                        &rep.available,
                        cx,
                    ))
                    .child(render_provenance_bucket(
                        "Excluded",
                        PrivacyBadgeTone::Caution,
                        &rep.excluded,
                        cx,
                    ))
                }),
            )
            .child(self.render_advanced_onefold_card(&store, cx));

        div()
            .id("local-ai-profile-surface")
            .flex()
            .size_full()
            .min_w_0()
            .gap_3()
            .when(narrow_320, |el| el.flex_col().p_3().overflow_y_scroll())
            .when(!narrow_320, |el| el.flex_row().p_4())
            .child(left_col)
            .child(right_col)
            .into_any_element()
    }

    fn revoke_all_active_prefs_action(&mut self, cx: &mut Context<Self>) {
        // Invalidate any in-flight Onefold folder inspection generation too.
        self.update_local_ui(cx, |s| {
            s.import_gen = s.import_gen.saturating_add(1);
            s.onefold_preview = None;
            s.onefold_import_error = None;
        });
        match self
            .service
            .revoke_all_active_preferences("Owner revoked active preferences.")
        {
            Ok(rep) => {
                self.update_prefs(cx, |p| {
                    p.status_notice = Some(rep.notice);
                    p.pending_share_preview = None;
                });
                self.refresh_preferences_store(cx);
            }
            Err(err) => self.set_pref_notice(err.to_string(), cx),
        }
    }

    fn render_deliberate_capture_card(
        &self,
        capture_input: Option<Entity<InputState>>,
        capture_warning: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let capture_for_click = capture_input.clone();
        section_card(
            "pref-deliberate-capture-card",
            "Deliberate Capture",
            Some(
                concat!(
                    "Type a preference such as \"Remember that I want the change first\" ",
                    "to create an editable proposal. Nothing saves until you confirm."
                )
                .into(),
            ),
            cx,
        )
        .child(input_bar(
            "pref-deliberate-capture-input",
            capture_input.as_ref(),
            act_btn(
                "pref-deliberate-capture-btn",
                "Propose",
                Btn::Primary,
                cx.listener(move |this, _, window, cx| {
                    let raw = capture_for_click
                        .as_ref()
                        .map(|i| i.read(cx).value().to_string())
                        .unwrap_or_default();
                    match this
                        .service
                        .propose_preference_from_utterance(&raw, "How I work")
                    {
                        Ok(prop) => {
                            if let Some(inp) = &capture_for_click {
                                inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                            }
                            this.update_local_ui(cx, |s| {
                                s.deliberate_capture_warning = prop.project_fact_warning;
                                s.deliberate_capture_tier = Some(prop.storage_tier.to_owned());
                            });
                            let msg = format!(
                                "Proposed {} ({} chars). Review below before saving.",
                                prop.storage_tier, prop.char_count
                            );
                            this.finish_proposal_save(
                                Ok::<_, std::convert::Infallible>(msg),
                                false,
                                window,
                                cx,
                            );
                        }
                        Err(err) => this.set_pref_notice(err.to_string(), cx),
                    }
                }),
            ),
        ))
        .when_some(capture_warning, |el, warn| {
            el.child(banner(
                NoticeTone::SecurityOrange,
                "Possible Project Detail or One-Off Fact",
                warn,
                cx,
            ))
        })
    }

    fn render_proposal_review_card(
        &self,
        spec: ProposalCardSpec,
        on_save: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        on_chat: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        on_dismiss: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = self.is_any_break_ui_active(cx) || self.session.read(cx).locked;
        card_box(spec.card_id, cx)
            .child(
                wrap_bar()
                    .justify_between()
                    .gap_1()
                    .child(section_heading_xs(spec.title))
                    .child(quiet_value(spec.tier_note, cx)),
            )
            .when_some(spec.input, |el, (inp, id)| {
                el.child(Input::new(&inp).id(id).w_full())
            })
            .child(
                row_wrap()
                    .gap_2()
                    .child(
                        btn(
                            spec.save_id,
                            spec.save_label,
                            Btn::Primary,
                            blocked,
                            cx.listener(move |this, _, w, cx| on_save(this, w, cx)),
                        )
                        .small(),
                    )
                    .child(
                        btn(
                            spec.chat_id,
                            "Just this chat",
                            Btn::Ghost,
                            blocked,
                            cx.listener(move |this, _, w, cx| on_chat(this, w, cx)),
                        )
                        .small(),
                    )
                    .child(
                        btn(
                            spec.dismiss_id,
                            "Dismiss",
                            Btn::Ghost,
                            blocked,
                            cx.listener(move |this, _, w, cx| on_dismiss(this, w, cx)),
                        )
                        .small(),
                    ),
            )
    }

    fn render_categories_card(
        &self,
        store: &PreferencesStore,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        section_card(
            "pref-categories-card",
            "Enabled Categories",
            Some(
                concat!(
                    "Local Cloak Agent uses How I Work and My Instructions by default; ",
                    "Biography and Projects stay excluded unless explicitly selected."
                )
                .into(),
            ),
            cx,
        )
        .child(
            wrap_bar().children(AiProfileCategory::ALL.into_iter().map(|cat| {
                let on = store.doc.enabled_categories.contains(&cat);
                labeled_checkbox(
                    format!("pref-cat-{}", cat.as_str()),
                    cat.title(),
                    on,
                    false,
                    cx.listener(move |this, checked, _, cx| {
                        let res = this.service.set_preference_category_enabled(cat, *checked);
                        this.apply_pref_result(res, cx);
                    }),
                )
            })),
        )
    }

    fn render_approved_prefs_card(
        &self,
        approved_items: Vec<PreferenceItem>,
        break_mode: BreakUiMode,
        narrow_320: bool,
        prefs_scroll: &gpui_kit::component::VirtualListScrollHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let break_rows: Option<Vec<(String, String)>> = match break_mode {
            BreakUiMode::WorstCase => Some(vec![(
                format!(
                    concat!(
                        "Always lead with exact unified diffs and never truncate {} — verify ",
                        "https://docs.regents.sh/onefold/v0.2.3/provenance#strict-no-auto-write ",
                        "before summarizing."
                    ),
                    WORST_LONG_NAME
                ),
                "Manual · How I Work · 500/500 chars · WorstCase stress entry".into(),
            )]),
            BreakUiMode::Huge => Some(
                (1..=1_024)
                    .map(|ix| {
                        (
                            format!(
                                concat!(
                                    "Preference #{:04}: Lead with concrete code changes, ",
                                    "keep summaries concise, and cite local file paths."
                                ),
                                ix
                            ),
                            format!("Onefold v0.2.3 · How I Work · 108 chars · row #{ix:04}"),
                        )
                    })
                    .collect(),
            ),
            _ => None,
        };
        let count = break_rows.as_ref().map_or(approved_items.len(), Vec::len);
        muted_card_box("pref-approved-list-card", cx)
            .child(section_heading_xs(format!(
                "Saved preferences ({})",
                human_plural(count, "item", "items")
            )))
            .when_some(break_rows.clone(), |el, vrows| {
                let rows = Arc::new(vrows);
                let n = rows.len();
                let row_h = if narrow_320 { 112.0 } else { 78.0 };
                let list_h = if n > 1 { 260.0 } else { row_h + 12.0 };
                el.child(render_virtual_rows(
                    "pref-break-virtual",
                    n,
                    row_h,
                    list_h,
                    prefs_scroll,
                    cx,
                    move |_, ix, _, cx| {
                        let (text, meta) = &rows[ix];
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p_2()
                            .gap_1()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_xs()
                                    .font_medium()
                                    .child(end_truncate(text, if narrow_320 { 68 } else { 160 })),
                            )
                            .child(quiet_value(meta.clone(), cx))
                    },
                ))
            })
            .when(break_rows.is_none() && approved_items.is_empty(), |el| {
                el.child(quiet_value(
                    "No saved preferences yet. Propose one above or review a candidate.",
                    cx,
                ))
            })
            .when(break_rows.is_none(), |el| {
                el.children(approved_items.into_iter().enumerate().map(|(idx, item)| {
                    let item_id = item.id;
                    let shared = item
                        .approved_share_targets
                        .contains(&ShareTargetApp::ClaudeCode);
                    sub_surface(cx)
                        .child(div().text_xs().font_medium().child(item.text.clone()))
                        .child(quiet_value(
                            format!(
                                "{} · {} · {} chars",
                                item.source.display_label(),
                                item.category.title(),
                                item.text.chars().count()
                            ),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap_3()
                                .flex_wrap()
                                .items_center()
                                .child(labeled_checkbox(
                                    format!("pref-enable-{idx}"),
                                    "Enabled",
                                    item.enabled,
                                    false,
                                    cx.listener(move |this, checked, _, cx| {
                                        let res =
                                            this.service.set_preference_enabled(item_id, *checked);
                                        this.apply_pref_result(res, cx);
                                    }),
                                ))
                                .child(labeled_checkbox(
                                    format!("pref-share-claude-{idx}"),
                                    "Allow copy to Claude Code",
                                    shared,
                                    false,
                                    cx.listener(move |this, checked, _, cx| {
                                        let res = this.service.set_preference_share_target(
                                            item_id,
                                            ShareTargetApp::ClaudeCode,
                                            *checked,
                                        );
                                        this.apply_pref_result(res, cx);
                                    }),
                                ))
                                .child(act_btn(
                                    format!("pref-delete-{idx}"),
                                    "Delete",
                                    Btn::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        let res = this.service.delete_preference_item(item_id);
                                        this.apply_pref_result(res, cx);
                                    }),
                                )),
                        )
                }))
            })
    }

    fn render_guides_card(
        &self,
        visible_guides: Vec<PreferenceGuide>,
        active_guide_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        muted_card_box("pref-optional-guides-card", cx)
            .child(section_heading_xs(format!(
                "Optional Guides & Long Entries ({})",
                visible_guides.len()
            )))
            .when(visible_guides.is_empty(), |el| {
                el.child(quiet_value(
                    "No active optional guides. Add a long entry above or import a Onefold folder.",
                    cx,
                ))
            })
            .children(visible_guides.into_iter().map(|guide| {
                let is_selected = active_guide_id == Some(guide.id.as_str());
                let is_pending = guide.status == PreferenceStatus::Pending;
                let is_manual = matches!(guide.source, GuideSource::LocalManual);
                let (gid, gid_t, gid_a, gid_d, gid_rm) = (
                    guide.id.clone(),
                    guide.id.clone(),
                    guide.id.clone(),
                    guide.id.clone(),
                    guide.id.clone(),
                );
                let actions = row_wrap()
                    .flex_shrink_0()
                    .when(is_pending, |el| {
                        el.child(act_btn(
                            format!("pref-guide-approve-{}", guide.id),
                            "Approve",
                            Btn::Primary,
                            cx.listener(move |this, _, w, cx| {
                                let res = this
                                    .service
                                    .approve_guide(&gid_a)
                                    .map(|()| "Guide approved.");
                                this.finish_proposal_save(res, false, w, cx);
                            }),
                        ))
                        .child(act_btn(
                            format!("pref-guide-dismiss-{}", guide.id),
                            "Dismiss",
                            Btn::Ghost,
                            cx.listener(move |this, _, w, cx| {
                                let res = this
                                    .service
                                    .dismiss_guide(&gid_d)
                                    .map(|()| "Guide dismissed.");
                                this.finish_proposal_save(res, false, w, cx);
                            }),
                        ))
                    })
                    .when(!is_pending, |el| {
                        el.child(labeled_checkbox(
                            format!("pref-guide-enabled-{}", guide.id),
                            "Enabled",
                            guide.enabled,
                            false,
                            cx.listener(move |this, checked, _, cx| {
                                let res = this.service.set_guide_enabled(&gid_t, *checked);
                                this.apply_pref_result(res, cx);
                            }),
                        ))
                        .child(btn(
                            format!("pref-guide-toggle-{}", guide.id),
                            pick(is_selected, "Selected for Agent", "Select for Agent"),
                            Btn::Ghost,
                            !guide.enabled,
                            cx.listener(move |this, _, _, cx| {
                                let next = (!is_selected).then(|| gid.clone());
                                let res = this.service.set_active_agent_guide(next);
                                this.apply_pref_result(res, cx);
                            }),
                        ))
                        .when(is_manual && guide.id != "writing", |el| {
                            el.child(act_btn(
                                format!("pref-guide-delete-{}", guide.id),
                                "Delete",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    let res = this.service.delete_guide(&gid_rm);
                                    this.apply_pref_result(res, cx);
                                }),
                            ))
                        })
                    });

                sub_surface(cx)
                    .child(
                        wrap_bar()
                            .justify_between()
                            .child(
                                section_heading_xs(format!(
                                    "{} ({} chars)",
                                    guide.title,
                                    guide.body.chars().count()
                                ))
                                .flex_1()
                                .min_w(px(160.)),
                            )
                            .child(actions),
                    )
                    .child(quiet_value(format!("When: {}", guide.when), cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(end_truncate(guide.body.trim(), 220)),
                    )
                    .when_some(guide.inline_hint.clone(), |el, hint| {
                        el.child(quiet_value(format!("Inline index hint: {hint}"), cx))
                    })
            }))
    }

    fn render_advanced_onefold_card(
        &self,
        store: &PreferencesStore,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (path_inp, onefold_preview, accept_busy, sel_core, sel_guides, onefold_error) = {
            let ui = local_ui_entity(&self.window_id, cx).read(cx);
            (
                ui.onefold_path_input.clone(),
                ui.onefold_preview.clone(),
                ui.onefold_accept_busy,
                ui.onefold_selected_core.clone(),
                ui.onefold_selected_guides.clone(),
                ui.onefold_import_error.clone(),
            )
        };
        let locked_now = self.session.read(cx).locked;
        muted_card_box("pref-advanced-onefold-card", cx)
            .child(act_btn(
                "pref-toggle-advanced-onefold",
                pick(
                    store.show_advanced_onefold,
                    "Hide Advanced · Onefold v0.2.3 Import",
                    "Advanced · Onefold v0.2.3 Import",
                ),
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.update_prefs(cx, |p| p.show_advanced_onefold = !p.show_advanced_onefold);
                }),
            ))
            .when(store.show_advanced_onefold, |el| {
                el.child(quiet_value(
                    concat!(
                        "Connect an existing Onefold folder strictly read-only. ",
                        "Cloak never writes external instruction files, ",
                        "runs T3 discovery, or installs the Onefold CLI."
                    ),
                    cx,
                ))
                .when_some(path_inp.clone(), |el, inp| {
                    el.child(Input::new(&inp).id("onefold-folder-path-input").w_full())
                })
                .child(act_btn(
                    "onefold-inspect-readonly-btn",
                    "Inspect Folder (Read-Only)",
                    Btn::Primary,
                    cx.listener(move |this, _, _, cx| {
                        let path_str = path_inp
                            .as_ref()
                            .map(|i| i.read(cx).value().trim().to_owned())
                            .unwrap_or_default();
                        this.inspect_onefold_folder_action(&path_str, cx);
                    }),
                ))
                .when_some(onefold_error, |el, err| {
                    el.child(banner(
                        NoticeTone::ErrorRed,
                        "Read-Only Inspection Error",
                        err,
                        cx,
                    ))
                })
                .when_some(onefold_preview, |el, prev| {
                    let conflict_total = prev.conflicts.len();
                    let nothing_selected = sel_core.is_empty() && sel_guides.is_empty();
                    let preview_accept = prev.preview.clone();
                    el.child(banner(
                        NoticeTone::InfoBlue,
                        "Read-Only Onefold Preview",
                        format!(
                            "Layers: {} · {} · {} · {}. {}",
                            prev.preview.layer_labels.join(" -> "),
                            human_plural(
                                prev.preview.core_fragments.len(),
                                "core fragment",
                                "core fragments"
                            ),
                            human_plural(prev.preview.guide_candidates.len(), "guide", "guides"),
                            human_plural(
                                conflict_total,
                                "conflict/boundary note",
                                "conflict/boundary notes"
                            ),
                            prev.standalone_pi_notice
                        ),
                        cx,
                    ))
                    .children(prev.conflicts.iter().take(6).map(|c| {
                        quiet_value(format!("[{}] {}: {}", c.kind, c.target, c.detail), cx)
                    }))
                    .when(conflict_total > 6, |el| {
                        el.child(quiet_value(
                            format!(
                                "+{} more in preview",
                                human_plural(conflict_total - 6, "note", "notes")
                            ),
                            cx,
                        ))
                    })
                    .children(prev.preview.core_fragments.iter().map(|frag| {
                        let idx = frag.index;
                        labeled_checkbox(
                            format!("onefold-core-sel-{idx}"),
                            format!(
                                "Core ({}) · {}",
                                frag.layer_label,
                                end_truncate(&frag.text, 44)
                            ),
                            sel_core.contains(&idx),
                            false,
                            cx.listener(move |this, on, _, cx| {
                                this.update_local_ui(cx, |s| {
                                    toggle_set(&mut s.onefold_selected_core, idx, *on);
                                });
                            }),
                        )
                    }))
                    .children(prev.preview.guide_candidates.iter().map(|g| {
                        let (gid, gid_cb) = (g.id.clone(), g.id.clone());
                        labeled_checkbox(
                            format!("onefold-guide-sel-{gid}"),
                            format!("Guide: {} ({})", g.id, g.layer_label),
                            sel_guides.contains(&gid),
                            false,
                            cx.listener(move |this, on, _, cx| {
                                let id = gid_cb.clone();
                                this.update_local_ui(cx, |s| {
                                    toggle_set(&mut s.onefold_selected_guides, id, *on);
                                });
                            }),
                        )
                    }))
                    .child(btn(
                        "onefold-accept-pending-btn",
                        pick(accept_busy, "Importing...", "Import Selected for Review"),
                        Btn::Primary,
                        nothing_selected || accept_busy || locked_now,
                        cx.listener(move |this, _, window, cx| {
                            if this.session.read(cx).locked
                                || this.service.snapshot().is_ok_and(|s| s.locked)
                            {
                                return;
                            }
                            let captured_svc_gen = this
                                .service
                                .snapshot()
                                .map_or(0, |s| s.service_generation);
                            let ent = local_ui_entity(&this.window_id, cx);
                            let (cores, guides, captured_gen) = ent.update(cx, |s, cx| {
                                if s.onefold_accept_busy {
                                    return (BTreeSet::new(), BTreeSet::new(), 0);
                                }
                                let c = s.onefold_selected_core.clone();
                                let g = s.onefold_selected_guides.clone();
                                if c.is_empty() && g.is_empty() {
                                    return (c, g, 0);
                                }
                                s.onefold_accept_busy = true;
                                s.import_gen = s.import_gen.saturating_add(1);
                                s.onefold_import_error = None;
                                cx.notify();
                                (c, g, s.import_gen)
                            });
                            if captured_gen == 0 || (cores.is_empty() && guides.is_empty()) {
                                return;
                            }
                            let svc = this.service.clone();
                            let prev = preview_accept.clone();
                            let weak_ent = ent.downgrade();
                            let win_handle = window.window_handle();
                            cx.spawn(async move |weak_self, cx| {
                                let res = cx
                                    .background_executor()
                                    .spawn(async move {
                                        svc.accept_onefold_import_if_unchanged(
                                            &prev, &cores, &guides, false,
                                        )
                                    })
                                    .await;
                                let is_current = weak_ent
                                    .update(cx, |s, cx| {
                                        if s.import_gen != captured_gen {
                                            return false;
                                        }
                                        s.onefold_accept_busy = false;
                                        cx.notify();
                                        true
                                    })
                                    .unwrap_or(false);
                                if !is_current {
                                    return;
                                }
                                let _ = cx.update_window(win_handle, |_, window, cx| {
                                    let _ = weak_self.update(cx, |this, cx| {
                                        let snap_ok = this.service.snapshot().is_ok_and(|s| {
                                            !s.locked && s.service_generation == captured_svc_gen
                                        });
                                        if this.session.read(cx).locked || !snap_ok {
                                            return;
                                        }
                                        match res {
                                            Ok(OnefoldAcceptOutcome::Imported {
                                                items,
                                                guides,
                                            }) => {
                                                this.update_local_ui(cx, |s| {
                                                    s.onefold_preview = None;
                                                });
                                                let msg = format!(
                                                    "Imported {} and {} as Pending review. Zero external files written.",
                                                    human_plural(
                                                        items,
                                                        "preference item",
                                                        "preference items"
                                                    ),
                                                    human_plural(guides, "guide", "guides"),
                                                );
                                                this.finish_proposal_save(
                                                    Ok::<_, String>(msg),
                                                    false,
                                                    window,
                                                    cx,
                                                );
                                            }
                                            Ok(OnefoldAcceptOutcome::Stale { refreshed }) => {
                                                this.update_local_ui(cx, |s| {
                                                    apply_onefold_preview_selection(s, *refreshed);
                                                });
                                                this.set_pref_notice(
                                                    concat!(
                                                        "The Onefold folder changed during review. ",
                                                        "Review the updated preview before importing."
                                                    ),
                                                    cx,
                                                );
                                                cx.notify();
                                            }
                                            Err(err) => {
                                                this.set_pref_notice(err.to_string(), cx);
                                                cx.notify();
                                            }
                                        }
                                    });
                                });
                            })
                            .detach();
                        }),
                    ))
                })
            })
    }

    fn inspect_onefold_folder_action(&mut self, raw_path: &str, cx: &mut Context<Self>) {
        if raw_path.is_empty() {
            return self.update_local_ui(cx, |s| {
                s.onefold_import_error = Some(
                    "Enter an explicit Onefold folder path (automatic $HOME discovery stays off)."
                        .into(),
                );
            });
        }
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.import_gen = s.import_gen.saturating_add(1);
            s.onefold_import_error = None;
            cx.notify();
            s.import_gen
        });
        let (path, svc, weak_ent) = (
            PathBuf::from(raw_path),
            self.service.clone(),
            ent.downgrade(),
        );
        cx.spawn(async move |_this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.inspect_onefold_folder_root(&path) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.import_gen != captured_gen {
                    return;
                }
                match res {
                    Ok(preview) => apply_onefold_preview_selection(s, preview),
                    Err(err) => {
                        s.onefold_preview = None;
                        s.onefold_import_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Surface 2 (embedded inside `CloakSphere::Chat`): field-scoped toggles, compact summary,
    /// `Details -> Preferences used` with 3-bucket provenance, and Juniper Pottery Check card.
    pub(crate) fn render_chat_preferences_header(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.prefs.read(cx).clone();
        let summary_text = match &store.agent_preview {
            Some(prev) if prev.personalization_active => {
                format!(
                    "On this device · {}",
                    human_plural(prev.eligible.len(), "preference", "preferences")
                )
            }
            _ => "Preferences off".into(),
        };
        let provenance = self
            .service
            .provenance_breakdown(&ResolveRequest::for_local_agent(
                store.doc.active_agent_guide_id.clone(),
            ))
            .ok();
        let active_tid = self.service.workspace_agent_snapshot().active_thread_id;
        let active_juniper_run = store.last_juniper_run.clone().filter(|_| {
            store
                .juniper_run_thread_id
                .as_deref()
                .is_none_or(|tid| tid == active_tid)
        });
        let prefs_changed = active_juniper_run.as_ref().is_some_and(|run| {
            !run.revoked
                && provenance
                    .as_ref()
                    .is_some_and(|rep| rep.revision != run.pinned_revision)
        });

        v_flex()
            .id("chat-preferences-panel")
            .gap_2()
            .child(
                h_flex()
                    .p_2()
                    .gap_3()
                    .items_center()
                    .flex_wrap()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(labeled_checkbox(
                        "chat-personalization-toggle",
                        "Chat personalization",
                        store.doc.chat_personalization_enabled,
                        false,
                        cx.listener(|this, checked, _, cx| {
                            // Field-scoped update (Invariant #3)
                            let res = this.service.set_chat_personalization_enabled(*checked);
                            this.apply_pref_result(res, cx);
                        }),
                    ))
                    .child(labeled_checkbox(
                        "agent-personalization-toggle",
                        "Local Agent",
                        store.doc.agent_personalization_enabled,
                        false,
                        cx.listener(|this, checked, _, cx| {
                            // Field-scoped update (Invariant #3)
                            let res = this.service.set_agent_personalization_enabled(*checked);
                            this.apply_pref_result(res, cx);
                        }),
                    ))
                    .child(quiet_value(summary_text, cx).id("agent-prefs-summary"))
                    .child(act_btn(
                        "chat-prefs-details-toggle",
                        "Details · Preferences used",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.update_prefs(cx, |p| {
                                p.show_preferences_used_details = !p.show_preferences_used_details;
                            });
                        }),
                    ))
                    .child(act_btn(
                        "juniper-run-check",
                        "Check Juniper Pottery",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| this.run_juniper_check_action(cx)),
                    )),
            )
            .when(store.show_preferences_used_details, |el| {
                let active_entries = active_juniper_run
                    .as_ref()
                    .map(|r| r.preferences_used.selected_items.clone())
                    .or_else(|| store.agent_preview.as_ref().map(|p| p.eligible.clone()))
                    .unwrap_or_default();
                el.child(
                    muted_card_box("chat-prefs-details-card", cx)
                        .p_2()
                        .gap_1p5()
                        .rounded_sm()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(section_heading_xs("Details · Preferences used"))
                                .child(act_btn(
                                    "chat-prefs-turn-off",
                                    "Turn off",
                                    Btn::Ghost,
                                    cx.listener(|this, _, _, cx| {
                                        let res = this
                                            .service
                                            .set_agent_personalization_enabled(false);
                                        this.apply_pref_result(res, cx);
                                    }),
                                )),
                        )
                        .when(active_entries.is_empty(), |el| {
                            el.child(quiet_value(
                                "No preference text was included in this request.",
                                cx,
                            ))
                        })
                        .children(active_entries.into_iter().map(|e| {
                            div()
                                .text_xs()
                                .child(format!("[Included] \"{}\" — {}", e.text, e.source_label))
                        }))
                        .when_some(provenance, |el, rep| {
                            el.when(!rep.available.is_empty(), |el| {
                                let names: Vec<_> =
                                    rep.available.iter().take(3).map(|r| r.label.as_str()).collect();
                                el.child(quiet_value(
                                    format!("Available (not included): {}", names.join(", ")),
                                    cx,
                                ))
                            })
                            .when(!rep.excluded.is_empty(), |el| {
                                let reasons: Vec<_> = rep
                                    .excluded
                                    .iter()
                                    .take(2)
                                    .map(|r| r.reason_detail.as_str())
                                    .collect();
                                el.child(quiet_value(
                                    format!(
                                        "Excluded ({}): {}",
                                        rep.excluded.len(),
                                        reasons.join(" · ")
                                    ),
                                    cx,
                                ))
                            })
                        }),
                )
            })
            .when(prefs_changed, |el| {
                el.child(
                    wrap_bar()
                        .id("chat-prefs-updated-banner")
                        .p_2()
                        .justify_between()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .child(quiet_value(
                            "Preferences changed since this conversation started. Active runs keep their initial preferences.",
                            cx,
                        ))
                        .child(act_btn(
                            "chat-prefs-use-updated-new-chat",
                            "Use updated preferences in a new chat",
                            Btn::Primary,
                            cx.listener(|this, _, window, cx| {
                                let prev_tid =
                                    this.service.workspace_agent_snapshot().active_thread_id;
                                if !prev_tid.is_empty() {
                                    this.update_prefs(cx, |p| {
                                        if p.last_juniper_run.is_some()
                                            && p.juniper_run_thread_id.is_none()
                                        {
                                            p.juniper_run_thread_id = Some(prev_tid);
                                        }
                                    });
                                }
                                if this.start_new_local_chat(None, window, cx) {
                                    this.refresh_preferences_store(cx);
                                    this.set_pref_notice(
                                        "Started a fresh conversation with updated preferences.",
                                        cx,
                                    );
                                }
                            }),
                        )),
                )
            })
            .when_some(active_juniper_run, |el, run| {
                el.child(
                    muted_card_box("juniper-run-card", cx)
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .child(section_heading_xs(
                            "Juniper Pottery Check · Tools: read_file, propose_patch",
                        ))
                        .child(div().text_xs().child(run.reply_text))
                        .child(
                            div()
                                .p_1()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .child(run.proposed_diff),
                        )
                        .when_some(run.notice, |el, note| el.child(quiet_value(note, cx)))
                        .child(btn_pair(
                            btn(
                                "juniper-apply-patch",
                                pick(run.patch_applied, "Applied", "Apply"),
                                Btn::Primary,
                                run.patch_applied || run.patch_invalidated,
                                cx.listener(|this, _, _, cx| this.apply_juniper_patch_action(cx)),
                            ),
                            btn(
                                "juniper-revoke-prefs",
                                "Revoke & Stop",
                                Btn::Ghost,
                                run.revoked,
                                cx.listener(|this, _, _, cx| {
                                    this.revoke_juniper_preferences_action(cx)
                                }),
                            ),
                        )),
                )
            })
            .when_some(store.status_notice.clone(), |el, msg| {
                el.child(quiet_value(msg, cx).id("chat-prefs-status-notice"))
            })
    }

    /// Surface 3 (inside `CloakSphere::Apps`): Connected Apps optional external sharing card.
    pub(crate) fn render_connected_apps_share_card(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.prefs.read(cx).clone();
        muted_card_box("apps-share-preferences-card", cx)
            .child(section_heading_sm("Connected Apps · Share preferences"))
            .child(quiet_value(
                concat!(
                    "Allow requests through Cloak (live proxy) is separate from ",
                    "Save a copy in this app (permanent Onefold copy). ",
                    "Saving a Cloak preference never writes external app files."
                ),
                cx,
            ))
            .child(quiet_value(SHARE_DISCLOSURE_NOTE, cx))
            .child(
                row_wrap()
                    .gap_2()
                    .child(act_btn(
                        "apps-share-preview-claude",
                        "Preview Share (Claude Code)",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            match this
                                .service
                                .plan_external_share(&[ShareTargetApp::ClaudeCode])
                            {
                                Ok(prev) => this.update_prefs(cx, |p| {
                                    p.pending_share_preview = Some(prev);
                                    p.status_notice = None;
                                }),
                                Err(err) => this.set_pref_notice(err.to_string(), cx),
                            }
                        }),
                    ))
                    .child(act_btn(
                        "apps-share-check",
                        "Check Status",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| match this.service.check_external_share() {
                            Ok(rep) => this.update_prefs(cx, |p| p.last_share_check = Some(rep)),
                            Err(err) => this.set_pref_notice(err.to_string(), cx),
                        }),
                    ))
                    .child(act_btn(
                        "apps-share-remove-preview",
                        "Preview Removal",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| match this.service.plan_external_remove() {
                            Ok(rem) => this.update_prefs(cx, |p| p.last_remove_preview = Some(rem)),
                            Err(err) => this.set_pref_notice(err.to_string(), cx),
                        }),
                    )),
            )
            .when_some(store.pending_share_preview.clone(), |el, prev| {
                let (pid, dig) = (prev.plan_id.clone(), prev.plan_digest_sha256.clone());
                el.child(
                    sub_surface(cx)
                        .id("apps-share-plan-preview")
                        .child(section_heading_xs(format!(
                            "Plan ready: {}, {} excluded",
                            human_plural(
                                prev.included_item_ids.len(),
                                "shared item",
                                "shared items"
                            ),
                            human_plural(
                                prev.excluded_private_count,
                                "private item",
                                "private items"
                            ),
                        )))
                        .children(prev.targets.iter().map(|t| {
                            div().text_xs().child(format!(
                                "{} -> {} ({}, {} B)",
                                t.app.label(),
                                middle_truncate(&t.destination_path, 48),
                                t.status,
                                t.projected_bytes
                            ))
                        }))
                        .child(act_btn(
                            "apps-share-apply",
                            "Approve & Copy",
                            Btn::Primary,
                            cx.listener(move |this, _, _, cx| {
                                match this.service.apply_external_share(&pid, &dig, true) {
                                    Ok(applied) => this.update_prefs(cx, |p| {
                                        p.pending_share_preview = None;
                                        p.last_share_result = Some(applied);
                                        p.status_notice =
                                            Some("Copied approved preferences.".into());
                                    }),
                                    Err(err) => this.set_pref_notice(err.to_string(), cx),
                                }
                            }),
                        )),
                )
            })
            .when_some(store.last_share_result.clone(), |el, res| {
                el.child(div().text_xs().child(format!(
                    "Copied to {} · Doctor check: {}",
                    human_plural(res.applied_targets.len(), "target", "targets"),
                    pick(res.doctor_ok, "OK", "Needs review")
                )))
            })
            .when_some(store.last_share_check.clone(), |el, chk| {
                el.child(div().text_xs().child(format!(
                    "Share status check: {} ({})",
                    pick(chk.ok, "Healthy", "Drift detected"),
                    human_plural(chk.target_statuses.len(), "target", "targets")
                )))
            })
            .when_some(store.last_remove_preview.clone(), |el, rem| {
                el.child(
                    sub_surface(cx)
                        .child(div().text_xs().child(format!(
                            "Removal preview: {}. {}",
                            human_plural(
                                rem.items_to_remove.len(),
                                "managed block",
                                "managed blocks"
                            ),
                            rem.disclosure
                        )))
                        .child(act_btn(
                            "apps-share-remove-apply",
                            "Confirm Remove",
                            Btn::Danger,
                            cx.listener(|this, _, _, cx| {
                                match this.service.apply_external_remove(true) {
                                    Ok(done) => this.update_prefs(cx, |p| {
                                        p.last_remove_preview = None;
                                        p.status_notice = Some(format!(
                                            "Removed {}; preserved {}.",
                                            human_plural(done.removed_count, "block", "blocks"),
                                            human_plural(
                                                done.preserved_user_lines_total,
                                                "user line",
                                                "user lines"
                                            ),
                                        ));
                                    }),
                                    Err(err) => this.set_pref_notice(err.to_string(), cx),
                                }
                            }),
                        )),
                )
            })
            .when_some(store.status_notice.clone(), |el, msg| {
                el.child(quiet_value(msg, cx))
            })
    }
}

fn render_provenance_bucket(
    title: &str,
    tone: PrivacyBadgeTone,
    rows: &[ProvenanceRow],
    cx: &App,
) -> Stateful<Div> {
    let mut grp = settings_group(format!("prov-bucket-{title}"), cx).child(
        h_flex()
            .px_2p5()
            .py_1p5()
            .justify_between()
            .items_center()
            .child(section_heading_xs(title.to_owned()))
            .child(privacy_pill(rows.len().to_string(), tone, cx)),
    );
    if rows.is_empty() {
        return grp
            .child(row_divider(cx))
            .child(div().px_2p5().py_1p5().child(quiet_value("None", cx)));
    }
    for row in rows.iter().take(6) {
        let bytes = if row.bytes > 0 {
            format!("{} B", row.bytes)
        } else {
            "—".into()
        };
        grp = grp.child(row_divider(cx)).child(adaptive_row(
            format!("{} · {}", row.label, end_truncate(&row.text_preview, 44)),
            Some(format!("{} — {}", row.source_label, row.reason_detail).into()),
            quiet_value(bytes, cx),
            cx,
        ));
    }
    if rows.len() > 6 {
        grp = grp
            .child(row_divider(cx))
            .child(div().px_2p5().py_1p5().child(quiet_value(
                format!(
                    "+{} more in this bucket",
                    human_plural(rows.len() - 6, "item", "items")
                ),
                cx,
            )));
    }
    grp
}
