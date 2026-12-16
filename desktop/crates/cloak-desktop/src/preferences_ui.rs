//! GPUI Kit 1.0 surfaces for AI Profile (`Local -> AI Profile -> How I work`, Onefold v0.2.3),
//! Chat/Agent preference disclosure & Juniper Pottery two-tool check, and
//! Connected Apps optional Onefold sharing (`Save a copy in this app`).

use crate::spheres::local::{
    WORST_LONG_NAME, adaptive_row, ensure_local_inputs, local_ui_entity, render_virtual_rows,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::ai_profile::AiProfileCategory;
use cloak_desktop_service::domains::preferences::{MAX_RUST_PROFILE_ENTRY_CHARS, ProvenanceRow};
use cloak_preferences::model::MAX_SHORT_PREFERENCE_CHARS;
use cloak_preferences::{
    GuideSource, PreferenceStatus, ResolveRequest, ShareTargetApp,
    onefold_adapter::SHARE_DISCLOSURE_NOTE,
};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, PrivacyBadgeTone, end_truncate, human_plural, middle_truncate,
    notice_banner, page_header, privacy_pill, quiet_value, row_divider, section_card,
    settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

impl WorkspaceWindow {
    pub(crate) fn refresh_preferences_store(&mut self, cx: &mut Context<Self>) {
        let doc = self.service.preferences_snapshot();
        let req = ResolveRequest::for_local_agent(doc.active_agent_guide_id.clone());
        let agent_preview = self.service.preview_preferences_for(&req).ok();
        let last_run = self.service.last_juniper_run();
        self.prefs.update(cx, |store, cx| {
            store.doc = doc;
            store.agent_preview = agent_preview;
            store.last_juniper_run = last_run;
            cx.notify();
        });
    }

    pub fn preferences_state(&self, cx: &App) -> crate::state::PreferencesStore {
        self.prefs.read(cx).clone()
    }

    pub fn candidate_input_value(&self, cx: &App) -> String {
        self.candidate_input.read(cx).value().to_string()
    }

    pub fn candidate_input_entity(&self) -> Entity<gpui_kit::component::input::InputState> {
        self.candidate_input.clone()
    }

    /// Synchronizes `candidate_input` ONLY when the active pending candidate ID changes,
    /// and synchronizes `pending_guide_edit_input` ONLY when the active pending guide ID changes,
    /// preserving in-progress edits across unrelated store refreshes.
    /// Also lazily initializes per-window Local Workspace `InputState`s once `Window` is ready.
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
            let next_text = next_pending.map(|(_, text)| text).unwrap_or_default();
            self.candidate_input.update(cx, |inp, cx| {
                inp.set_value(next_text, window, cx);
            });
        }

        let next_pending_guide = doc
            .guides
            .iter()
            .find(|g| g.status == PreferenceStatus::Pending)
            .map(|g| (g.id.clone(), g.body.clone()));
        let next_gid = next_pending_guide.as_ref().map(|(id, _)| id.clone());
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let guide_input_to_update = ui_ent.update(cx, |st, _cx| {
            if st.active_pending_guide_id != next_gid {
                st.active_pending_guide_id = next_gid;
                st.pending_guide_edit_input.clone()
            } else {
                None
            }
        });
        if let Some(inp) = guide_input_to_update {
            let next_body = next_pending_guide.map(|(_, body)| body).unwrap_or_default();
            inp.update(cx, |s, cx| {
                s.set_value(next_body, window, cx);
            });
        }
    }

    pub fn save_pending_candidate(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edited = self.candidate_input.read(cx).value().to_string();
        let char_len = edited.trim().chars().count();
        let save_result = if char_len > MAX_SHORT_PREFERENCE_CHARS {
            // Preserve 501..=1,200+ char entries losslessly; only dismiss candidate AFTER save succeeds!
            self.service
                .add_lossless_preference(
                    AiProfileCategory::HowIWork,
                    &edited,
                    cloak_preferences::PreferenceScope::OnThisDeviceCloakAgent,
                )
                .map(|_| {
                    let _ = self.service.dismiss_candidate_preference(id);
                    "Saved losslessly as a full-length entry on this device (never truncated at 500 chars; no external files written)."
                })
        } else {
            self.service
                .save_candidate_preference(id, Some(&edited))
                .map(
                    |_| "Saved on this device for Cloak Agent. No external app files were written.",
                )
        };

        match save_result {
            Ok(msg) => {
                // Field-scoped mutation (State-Machine Invariant #3): never touches sibling chat toggle!
                let _ = self.service.set_agent_personalization_enabled(true);
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(msg.into());
                    cx.notify();
                });
                let ent = local_ui_entity(&self.window_id, cx);
                ent.update(cx, |s, cx| {
                    s.deliberate_capture_warning = None;
                    s.deliberate_capture_tier = None;
                    cx.notify();
                });
                self.refresh_preferences_store(cx);
                self.sync_candidate_input(window, cx);
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn save_candidate_just_this_chat(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edited = self.candidate_input.read(cx).value().to_string();
        match self
            .service
            .save_just_this_chat_preference(&edited, Some(id))
        {
            Ok(_) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(
                        "Kept for this chat session only (not saved to disk or other chats)."
                            .into(),
                    );
                    cx.notify();
                });
                let ent = local_ui_entity(&self.window_id, cx);
                ent.update(cx, |s, cx| {
                    s.deliberate_capture_warning = None;
                    s.deliberate_capture_tier = None;
                    cx.notify();
                });
                self.refresh_preferences_store(cx);
                self.sync_candidate_input(window, cx);
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn save_pending_guide_proposal(
        &mut self,
        guide_id: &str,
        edited: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self
            .service
            .approve_guide_with_body(guide_id, edited.as_deref())
        {
            Ok(saved) => {
                let _ = self.service.set_agent_personalization_enabled(true);
                let _ = self.service.set_active_agent_guide(Some(saved.id));
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(
                        concat!(
                            "Saved full-length entry losslessly on this device ",
                            "(no external files written)."
                        )
                        .into(),
                    );
                    cx.notify();
                });
                let ent = local_ui_entity(&self.window_id, cx);
                ent.update(cx, |s, cx| {
                    s.deliberate_capture_warning = None;
                    s.deliberate_capture_tier = None;
                    cx.notify();
                });
                self.refresh_preferences_store(cx);
                self.sync_candidate_input(window, cx);
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn save_pending_guide_just_this_chat(
        &mut self,
        guide_id: &str,
        edited: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self
            .service
            .save_just_this_chat_from_guide(guide_id, edited)
        {
            Ok(_) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(
                        concat!(
                            "Kept for this chat session only ",
                            "(not saved to disk or other chats)."
                        )
                        .into(),
                    );
                    cx.notify();
                });
                let ent = local_ui_entity(&self.window_id, cx);
                ent.update(cx, |s, cx| {
                    s.deliberate_capture_warning = None;
                    s.deliberate_capture_tier = None;
                    cx.notify();
                });
                self.refresh_preferences_store(cx);
                self.sync_candidate_input(window, cx);
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn dismiss_pending_candidate(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.service.dismiss_candidate_preference(id);
        self.prefs.update(cx, |p, cx| {
            p.status_notice = Some("Candidate dismissed.".into());
            cx.notify();
        });
        self.refresh_preferences_store(cx);
        self.sync_candidate_input(window, cx);
        cx.notify();
    }

    pub fn run_juniper_check_action(&mut self, cx: &mut Context<Self>) {
        match self.service.run_juniper_pottery_check(None) {
            Ok(run) => {
                self.prefs.update(cx, |p, cx| {
                    p.last_juniper_run = Some(run);
                    cx.notify();
                });
                self.refresh_preferences_store(cx);
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn apply_juniper_patch_action(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.prefs.read(cx).last_juniper_run.clone() else {
            return;
        };
        match self
            .service
            .apply_juniper_patch(&run.run_id, &run.pinned_revision)
        {
            Ok(updated) => {
                self.prefs.update(cx, |p, cx| {
                    p.last_juniper_run = Some(updated);
                    cx.notify();
                });
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn revoke_juniper_preferences_action(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.prefs.read(cx).last_juniper_run.clone() else {
            return;
        };
        match self.service.revoke_active_agent_preferences(&run.run_id) {
            Ok(updated) => {
                self.prefs.update(cx, |p, cx| {
                    p.last_juniper_run = Some(updated);
                    p.status_notice = Some("Changes apply to new conversations.".into());
                    cx.notify();
                });
                self.refresh_preferences_store(cx);
            }
            Err(err) => {
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(err.to_string());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    /// Surface 1: `Local -> AI Profile -> How I work` (Onefold v0.2.3).
    pub(crate) fn render_local_ai_profile_sphere(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.prefs.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let prefs_scroll = ui.prefs_scroll.clone();
        let capture_input = ui.capture_input.clone();
        let pending_guide_edit_input = ui.pending_guide_edit_input.clone();
        let onefold_path_input = ui.onefold_path_input.clone();
        let onefold_preview = ui.onefold_preview.clone();
        let onefold_sel_core = ui.onefold_selected_core.clone();
        let onefold_sel_guides = ui.onefold_selected_guides.clone();
        let onefold_error = ui.onefold_import_error.clone();
        let capture_warning = ui.deliberate_capture_warning.clone();
        let capture_tier = ui.deliberate_capture_tier.clone();

        let pending_candidate = store
            .doc
            .items
            .iter()
            .find(|i| i.status == PreferenceStatus::Pending)
            .cloned();
        let pending_guide_proposal = store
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
        let break_virtual_prefs: Option<Vec<(String, String)>> = match break_mode {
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
                    .when(!narrow_320, |el| el.flex_1().min_w(px(280.)).h_full().overflow_y_scroll())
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
                            Button::new("ai-profile-revoke-all-btn")
                                .xsmall()
                                .danger()
                                .label("Revoke Active")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    // Invalidate any in-flight Onefold folder inspection generation too.
                                    let ent = local_ui_entity(&this.window_id, cx);
                                    ent.update(cx, |s, cx| {
                                        s.import_gen = s.import_gen.saturating_add(1);
                                        s.onefold_preview = None;
                                        s.onefold_import_error = None;
                                        cx.notify();
                                    });
                                    match this
                                        .service
                                        .revoke_all_active_preferences("Owner revoked active preferences.")
                                    {
                                        Ok(rep) => {
                                            this.prefs.update(cx, |p, cx| {
                                                p.status_notice = Some(rep.notice);
                                                p.pending_share_preview = None;
                                                cx.notify();
                                            });
                                            this.refresh_preferences_store(cx);
                                        }
                                        Err(err) => {
                                            this.prefs.update(cx, |p, cx| {
                                                p.status_notice = Some(err.to_string());
                                                cx.notify();
                                            });
                                        }
                                    }
                                    cx.notify();
                                }))
                                .into_any_element(),
                        ),
                        cx,
                    ))
                    .when_some(store.status_notice.clone(), |el, msg| {
                        el.child(
                            div().id("ai-profile-status-notice").child(notice_banner(
                                NoticeTone::Neutral,
                                "Preference Update",
                                Some(msg.into()),
                                cx,
                            )),
                        )
                    })
                    // Deliberate capture ("Remember that I want the change first")
                    .child(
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
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .when_some(capture_input.clone(), |el, inp| {
                                    el.child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&inp)
                                                .id("pref-deliberate-capture-input")
                                                .w_full(),
                                        ),
                                    )
                                })
                                .child(
                                    Button::new("pref-deliberate-capture-btn")
                                        .xsmall()
                                        .primary()
                                        .label("Propose")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let raw = capture_input
                                                .as_ref()
                                                .map(|i| i.read(cx).value().to_string())
                                                .unwrap_or_default();
                                            match this.service.propose_preference_from_utterance(
                                                &raw,
                                                "How I work",
                                            ) {
                                                Ok(prop) => {
                                                    if let Some(inp) = &capture_input {
                                                        inp.update(cx, |s, cx| {
                                                            s.set_value(String::new(), window, cx);
                                                        });
                                                    }
                                                    let ent = local_ui_entity(&this.window_id, cx);
                                                    ent.update(cx, |s, cx| {
                                                        s.deliberate_capture_warning =
                                                            prop.project_fact_warning;
                                                        s.deliberate_capture_tier =
                                                            Some(prop.storage_tier.to_owned());
                                                        cx.notify();
                                                    });
                                                    this.prefs.update(cx, |p, cx| {
                                                        p.status_notice = Some(format!(
                                                            "Proposed {} ({} chars). Review below before saving.",
                                                            prop.storage_tier, prop.char_count
                                                        ));
                                                        cx.notify();
                                                    });
                                                    this.refresh_preferences_store(cx);
                                                    this.sync_candidate_input(window, cx);
                                                }
                                                Err(err) => {
                                                    this.prefs.update(cx, |p, cx| {
                                                        p.status_notice = Some(err.to_string());
                                                        cx.notify();
                                                    });
                                                }
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when_some(capture_warning, |el, warn| {
                            el.child(notice_banner(
                                NoticeTone::SecurityOrange,
                                "Possible Project Detail or One-Off Fact",
                                Some(warn.into()),
                                cx,
                            ))
                        }),
                    )
                    // Pending candidate card ("Save this preference?")
                    .when_some(pending_candidate, |el, cand| {
                        let cand_id = cand.id;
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
                        el.child(
                            v_flex()
                                .id("pref-candidate-card")
                                .w_full()
                                .min_w_0()
                                .p_3()
                                .gap_2()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().secondary)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .justify_between()
                                        .items_center()
                                        .flex_wrap()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .child("Save this preference?"),
                                        )
                                        .child(quiet_value(tier_note, cx)),
                                )
                                .child(
                                    Input::new(&self.candidate_input)
                                        .id("pref-candidate-input")
                                        .w_full(),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            Button::new("pref-candidate-save")
                                                .small()
                                                .primary()
                                                .label("Save preference")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.save_pending_candidate(
                                                            cand_id, window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("pref-candidate-just-this-chat")
                                                .small()
                                                .ghost()
                                                .label("Just this chat")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.save_candidate_just_this_chat(
                                                            cand_id, window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("pref-candidate-dismiss")
                                                .small()
                                                .ghost()
                                                .label("Dismiss")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.dismiss_pending_candidate(
                                                            cand_id, window, cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                ),
                        )
                    })
                    // Pending long entry / Onefold guide proposal card (editable + Just this chat)
                    .when_some(pending_guide_proposal, |el, pguide| {
                        let pg_id_save = pguide.id.clone();
                        let pg_id_chat = pguide.id.clone();
                        let pg_id_dismiss = pguide.id.clone();
                        let edit_inp_save = pending_guide_edit_input.clone();
                        let edit_inp_chat = pending_guide_edit_input.clone();
                        let edit_chars = pending_guide_edit_input
                            .as_ref()
                            .map(|inp| inp.read(cx).value().chars().count())
                            .unwrap_or_else(|| pguide.body.chars().count());
                        let tier_label = if edit_chars <= MAX_RUST_PROFILE_ENTRY_CHARS {
                            format!(
                                "{edit_chars}/{MAX_RUST_PROFILE_ENTRY_CHARS} chars · Lossless full entry"
                            )
                        } else {
                            format!(
                                "{edit_chars} chars · Separate protected guide (zero truncation)"
                            )
                        };
                        el.child(
                            v_flex()
                                .id("pref-pending-guide-card")
                                .w_full()
                                .min_w_0()
                                .p_3()
                                .gap_2()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().secondary)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .justify_between()
                                        .items_center()
                                        .flex_wrap()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .child(format!(
                                                    "Review full-length proposal · {}",
                                                    pguide.title
                                                )),
                                        )
                                        .child(quiet_value(tier_label, cx)),
                                )
                                .when_some(pending_guide_edit_input.clone(), |box_el, inp| {
                                    box_el.child(
                                        Input::new(&inp)
                                            .id("pref-pending-guide-input")
                                            .w_full(),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            Button::new("pref-pending-guide-save")
                                                .small()
                                                .primary()
                                                .label("Save full entry")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        let edited = edit_inp_save
                                                            .as_ref()
                                                            .map(|i| i.read(cx).value().to_string());
                                                        this.save_pending_guide_proposal(
                                                            &pg_id_save,
                                                            edited,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("pref-pending-guide-just-this-chat")
                                                .small()
                                                .ghost()
                                                .label("Just this chat")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        let edited = edit_inp_chat
                                                            .as_ref()
                                                            .map(|i| i.read(cx).value().to_string())
                                                            .unwrap_or_default();
                                                        this.save_pending_guide_just_this_chat(
                                                            &pg_id_chat,
                                                            &edited,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("pref-pending-guide-dismiss")
                                                .small()
                                                .ghost()
                                                .label("Dismiss")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        let _ = this
                                                            .service
                                                            .dismiss_guide(&pg_id_dismiss);
                                                        this.prefs.update(cx, |p, cx| {
                                                            p.status_notice = Some(
                                                                "Full-length proposal dismissed."
                                                                    .into(),
                                                            );
                                                            cx.notify();
                                                        });
                                                        this.refresh_preferences_store(cx);
                                                        this.sync_candidate_input(window, cx);
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                ),
                        )
                    })
                    // Ephemeral "Just this chat" notes (memory-only, never persisted)
                    .when(!ephemeral_notes.is_empty(), |el| {
                        let mut card = section_card(
                            "pref-just-this-chat-card",
                            format!("Just This Chat ({})", ephemeral_notes.len()),
                            Some(
                                "Session-only instructions kept in memory only — never written to disk or shared."
                                    .into(),
                            ),
                            cx,
                        );
                        for note in ephemeral_notes {
                            let nid = note.id;
                            card = card.child(adaptive_row(
                                note.text,
                                Some(format!("Added at {} · Cleared on exit or Revoke", note.created_at).into()),
                                Button::new(format!("pref-ephemeral-rm-{nid}"))
                                    .xsmall()
                                    .ghost()
                                    .label("Remove")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.service.remove_ephemeral_chat_preference(nid);
                                        cx.notify();
                                    })),
                                cx,
                            ));
                        }
                        el.child(card)
                    })
                    // Category toggles (field-scoped, preserving Swift 500-char & Rust 1,200-char)
                    .child(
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
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .flex_wrap()
                                .children(AiProfileCategory::ALL.into_iter().map(|cat| {
                                    let on = store.doc.enabled_categories.contains(&cat);
                                    Checkbox::new(format!("pref-cat-{}", cat.as_str()))
                                        .label(cat.title())
                                        .checked(on)
                                        .on_change(cx.listener(move |this, checked, _, cx| {
                                            let _ = this
                                                .service
                                                .set_preference_category_enabled(cat, *checked);
                                            this.refresh_preferences_store(cx);
                                            cx.notify();
                                        }))
                                })),
                        ),
                    )
                    // Approved short preferences
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p_3()
                            .gap_2()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!(
                                        "Saved preferences ({})",
                                        human_plural(
                                            break_virtual_prefs
                                                .as_ref()
                                                .map_or(approved_items.len(), Vec::len),
                                            "item",
                                            "items",
                                        )
                                    )),
                            )
                            .when_some(break_virtual_prefs.clone(), |el, vrows| {
                                let rows = Arc::new(vrows);
                                let count = rows.len();
                                let row_h = if narrow_320 { 112.0 } else { 78.0 };
                                let list_h = if count > 1 { 260.0 } else { row_h + 12.0 };
                                el.child(render_virtual_rows(
                                    "pref-break-virtual",
                                    count,
                                    row_h,
                                    list_h,
                                    &prefs_scroll,
                                    cx,
                                    move |_this, ix, _win, cx| {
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
                                                    .child(end_truncate(text, 160)),
                                            )
                                            .child(quiet_value(meta.clone(), cx))
                                    },
                                ))
                            })
                            .when(
                                break_virtual_prefs.is_none() && approved_items.is_empty(),
                                |el| {
                                    el.child(quiet_value(
                                        "No saved preferences yet. Propose one above or review a candidate.",
                                        cx,
                                    ))
                                },
                            )
                            .when(break_virtual_prefs.is_none(), |el| {
                                el.children(approved_items.into_iter().enumerate().map(|(idx, item)| {
                                    let item_id = item.id;
                                    let claude_shared = item
                                        .approved_share_targets
                                        .contains(&ShareTargetApp::ClaudeCode);
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .p_2()
                                        .gap_1()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .child(
                                            div().text_xs().font_medium().child(item.text.clone()),
                                        )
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
                                                .child(
                                                    Checkbox::new(format!("pref-enable-{idx}"))
                                                        .label("Enabled")
                                                        .checked(item.enabled)
                                                        .on_change(cx.listener(
                                                            move |this, checked, _, cx| {
                                                                let _ = this
                                                                    .service
                                                                    .set_preference_enabled(
                                                                        item_id, *checked,
                                                                    );
                                                                this.refresh_preferences_store(cx);
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Checkbox::new(format!(
                                                        "pref-share-claude-{idx}"
                                                    ))
                                                    .label("Allow copy to Claude Code")
                                                    .checked(claude_shared)
                                                    .on_change(cx.listener(
                                                        move |this, checked, _, cx| {
                                                            let _ = this
                                                                .service
                                                                .set_preference_share_target(
                                                                    item_id,
                                                                    ShareTargetApp::ClaudeCode,
                                                                    *checked,
                                                                );
                                                            this.refresh_preferences_store(cx);
                                                            cx.notify();
                                                        },
                                                    )),
                                                )
                                                .child(
                                                    Button::new(format!("pref-delete-{idx}"))
                                                        .xsmall()
                                                        .ghost()
                                                        .label("Delete")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let _ = this
                                                                    .service
                                                                    .delete_preference_item(
                                                                        item_id,
                                                                    );
                                                                this.refresh_preferences_store(cx);
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                }))
                            }),
                    )
                    // Optional guides (separate protected storage; dismissed guides hidden cleanly)
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p_3()
                            .gap_2()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!(
                                        "Optional Guides & Long Entries ({})",
                                        visible_guides.len()
                                    )),
                            )
                            .when(visible_guides.is_empty(), |el| {
                                el.child(quiet_value(
                                    "No active optional guides. Add a long entry above or import a Onefold folder.",
                                    cx,
                                ))
                            })
                            .children(visible_guides.into_iter().map(|guide| {
                                let is_selected =
                                    store.doc.active_agent_guide_id.as_deref() == Some(&guide.id);
                                let gid = guide.id.clone();
                                let gid_toggle = guide.id.clone();
                                let gid_approve = guide.id.clone();
                                let gid_dismiss = guide.id.clone();
                                let gid_delete = guide.id.clone();
                                let btn_id = format!("pref-guide-toggle-{}", guide.id);
                                let is_pending = guide.status == PreferenceStatus::Pending;
                                let is_manual = matches!(guide.source, GuideSource::LocalManual);
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .bg(cx.theme().secondary)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .justify_between()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(160.))
                                                    .text_xs()
                                                    .font_semibold()
                                                    .child(format!(
                                                        "{} ({} chars)",
                                                        guide.title,
                                                        guide.body.chars().count()
                                                    )),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .when(is_pending, |el| {
                                                        el.child(
                                                            Button::new(format!(
                                                                "pref-guide-approve-{}",
                                                                guide.id
                                                            ))
                                                            .xsmall()
                                                            .primary()
                                                            .label("Approve")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let _ = this
                                                                        .service
                                                                        .approve_guide(
                                                                            &gid_approve,
                                                                        );
                                                                    this.refresh_preferences_store(
                                                                        cx,
                                                                    );
                                                                    this.sync_candidate_input(
                                                                        window, cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new(format!(
                                                                "pref-guide-dismiss-{}",
                                                                guide.id
                                                            ))
                                                            .xsmall()
                                                            .ghost()
                                                            .label("Dismiss")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let _ = this
                                                                        .service
                                                                        .dismiss_guide(
                                                                            &gid_dismiss,
                                                                        );
                                                                    this.refresh_preferences_store(
                                                                        cx,
                                                                    );
                                                                    this.sync_candidate_input(
                                                                        window, cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!is_pending, |el| {
                                                        el.child(
                                                            Checkbox::new(format!(
                                                                "pref-guide-enabled-{}",
                                                                guide.id
                                                            ))
                                                            .label("Enabled")
                                                            .checked(guide.enabled)
                                                            .on_change(cx.listener(
                                                                move |this, checked, _, cx| {
                                                                    let _ = this
                                                                        .service
                                                                        .set_guide_enabled(
                                                                            &gid_toggle, *checked,
                                                                        );
                                                                    this.refresh_preferences_store(
                                                                        cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new(btn_id)
                                                                .xsmall()
                                                                .label(if is_selected {
                                                                    "Selected for Agent"
                                                                } else {
                                                                    "Select for Agent"
                                                                })
                                                                .disabled(!guide.enabled)
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let next = if is_selected {
                                                                            None
                                                                        } else {
                                                                            Some(gid.clone())
                                                                        };
                                                                        let _ = this
                                                                            .service
                                                                            .set_active_agent_guide(
                                                                                next,
                                                                            );
                                                                        this.refresh_preferences_store(
                                                                            cx,
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                        .when(is_manual && guide.id != "writing", |el| {
                                                            el.child(
                                                                Button::new(format!(
                                                                    "pref-guide-delete-{}",
                                                                    guide.id
                                                                ))
                                                                .xsmall()
                                                                .ghost()
                                                                .label("Delete")
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let _ = this
                                                                            .service
                                                                            .delete_guide(
                                                                                &gid_delete,
                                                                            );
                                                                        this.refresh_preferences_store(
                                                                            cx,
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                    }),
                                            ),
                                    )
                                    .child(quiet_value(format!("When: {}", guide.when), cx))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(end_truncate(guide.body.trim(), 220)),
                                    )
                                    .when_some(guide.inline_hint.clone(), |el, hint| {
                                        el.child(quiet_value(
                                            format!("Inline index hint: {hint}"),
                                            cx,
                                        ))
                                    })
                            })),
                    );

        // Right column: Plain-English 3-Bucket Provenance + Read-Only Onefold v0.2.3 Import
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
            // Advanced · Onefold v0.2.3 Read-Only Folder Import
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .gap_2()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("pref-toggle-advanced-onefold")
                            .xsmall()
                            .ghost()
                            .label(if store.show_advanced_onefold {
                                "Hide Advanced · Onefold v0.2.3 Import"
                            } else {
                                "Advanced · Onefold v0.2.3 Import"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prefs.update(cx, |p, cx| {
                                    p.show_advanced_onefold = !p.show_advanced_onefold;
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                    )
                    .when(store.show_advanced_onefold, |el| {
                        el.child(quiet_value(
                            concat!(
                                "Connect an existing Onefold folder strictly read-only. ",
                                "Cloak never writes external instruction files, ",
                                "runs T3 discovery, or installs the Onefold CLI."
                            ),
                            cx,
                        ))
                        .when_some(onefold_path_input.clone(), |el, inp| {
                            el.child(Input::new(&inp).id("onefold-folder-path-input").w_full())
                        })
                        .child(
                            Button::new("onefold-inspect-readonly-btn")
                                .xsmall()
                                .primary()
                                .label("Inspect Folder (Read-Only)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let path_str = onefold_path_input
                                        .as_ref()
                                        .map(|i| i.read(cx).value().trim().to_owned())
                                        .unwrap_or_default();
                                    this.inspect_onefold_folder_action(&path_str, cx);
                                })),
                        )
                        .when_some(onefold_error, |el, err| {
                            el.child(notice_banner(
                                NoticeTone::ErrorRed,
                                "Read-Only Inspection Error",
                                Some(err.into()),
                                cx,
                            ))
                        })
                        .when_some(onefold_preview, |el, prev| {
                            let layers = prev.preview.layer_labels.join(" -> ");
                            let core_count = prev.preview.core_fragments.len();
                            let guide_count = prev.preview.guide_candidates.len();
                            let conflict_total = prev.conflicts.len();
                            let nothing_selected =
                                onefold_sel_core.is_empty() && onefold_sel_guides.is_empty();
                            let preview_for_accept = prev.preview.clone();
                            el.child(notice_banner(
                                NoticeTone::InfoBlue,
                                "Read-Only Onefold Preview",
                                Some(
                                    format!(
                                        "Layers: {} · {} · {} · {}. {}",
                                        layers,
                                        human_plural(core_count, "core fragment", "core fragments"),
                                        human_plural(guide_count, "guide", "guides"),
                                        human_plural(conflict_total, "conflict/boundary note", "conflict/boundary notes"),
                                        prev.standalone_pi_notice
                                    )
                                    .into(),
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
                                let checked = onefold_sel_core.contains(&idx);
                                Checkbox::new(format!("onefold-core-sel-{idx}"))
                                    .label(format!(
                                        "Core ({}) · {}",
                                        frag.layer_label,
                                        end_truncate(&frag.text, 44)
                                    ))
                                    .checked(checked)
                                    .on_change(cx.listener(move |this, on, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            if *on {
                                                s.onefold_selected_core.insert(idx);
                                            } else {
                                                s.onefold_selected_core.remove(&idx);
                                            }
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }))
                            }))
                            .children(prev.preview.guide_candidates.iter().map(|g| {
                                let gid = g.id.clone();
                                let gid_cb = gid.clone();
                                let checked = onefold_sel_guides.contains(&gid);
                                Checkbox::new(format!("onefold-guide-sel-{gid}"))
                                    .label(format!("Guide: {} ({})", g.id, g.layer_label))
                                    .checked(checked)
                                    .on_change(cx.listener(move |this, on, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            if *on {
                                                s.onefold_selected_guides.insert(gid_cb.clone());
                                            } else {
                                                s.onefold_selected_guides.remove(&gid_cb);
                                            }
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }))
                            }))
                            .child(
                                Button::new("onefold-accept-pending-btn")
                                    .xsmall()
                                    .primary()
                                    .label("Import Selected for Review")
                                    .disabled(nothing_selected)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        let (cores, guides) = {
                                            let st = ent.read(cx);
                                            (
                                                st.onefold_selected_core.clone(),
                                                st.onefold_selected_guides.clone(),
                                            )
                                        };
                                        if cores.is_empty() && guides.is_empty() {
                                            return;
                                        }
                                        match this.service.accept_onefold_import(
                                            &preview_for_accept,
                                            &cores,
                                            &guides,
                                            false,
                                        ) {
                                            Ok((n_items, n_guides)) => {
                                                ent.update(cx, |s, cx| {
                                                    s.onefold_preview = None;
                                                    cx.notify();
                                                });
                                                this.prefs.update(cx, |p, cx| {
                                                    p.status_notice = Some(format!(
                                                        "Imported {} and {} as Pending review. Zero external files written.",
                                                        human_plural(n_items, "preference item", "preference items"),
                                                        human_plural(n_guides, "guide", "guides"),
                                                    ));
                                                    cx.notify();
                                                });
                                                this.refresh_preferences_store(cx);
                                                this.sync_candidate_input(window, cx);
                                            }
                                            Err(err) => {
                                                this.prefs.update(cx, |p, cx| {
                                                    p.status_notice = Some(err.to_string());
                                                    cx.notify();
                                                });
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                    }),
            );

        if narrow_320 {
            v_flex()
                .id("local-ai-profile-surface")
                .size_full()
                .min_w_0()
                .p_3()
                .gap_3()
                .overflow_y_scroll()
                .child(left_col)
                .child(right_col)
                .into_any_element()
        } else {
            h_flex()
                .id("local-ai-profile-surface")
                .size_full()
                .min_w_0()
                .p_4()
                .gap_3()
                .child(left_col)
                .child(right_col)
                .into_any_element()
        }
    }

    fn inspect_onefold_folder_action(&mut self, raw_path: &str, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        if raw_path.is_empty() {
            ent.update(cx, |s, cx| {
                s.onefold_import_error = Some(
                    "Enter an explicit Onefold folder path (automatic $HOME discovery stays off)."
                        .into(),
                );
                cx.notify();
            });
            cx.notify();
            return;
        }
        let captured_gen = ent.update(cx, |s, cx| {
            s.import_gen = s.import_gen.saturating_add(1);
            s.onefold_import_error = None;
            cx.notify();
            s.import_gen
        });
        let path = PathBuf::from(raw_path);
        let svc = self.service.clone();
        let weak_ent = ent.downgrade();
        cx.spawn(async move |_this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.inspect_onefold_folder_root(&path) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                // Generation check (Invariant #2)
                if s.import_gen != captured_gen {
                    return;
                }
                match res {
                    Ok(preview) => {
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
                        s.onefold_import_error = None;
                    }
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
        let chat_on = store.doc.chat_personalization_enabled;
        let agent_on = store.doc.agent_personalization_enabled;
        let summary_text = match &store.agent_preview {
            Some(prev) if prev.personalization_active => {
                let n = prev.eligible.len();
                if n == 1 {
                    "On this device · 1 preference".to_owned()
                } else {
                    format!("On this device · {n} preferences")
                }
            }
            _ => "Preferences off".to_owned(),
        };
        let provenance = self
            .service
            .provenance_breakdown(&ResolveRequest::for_local_agent(
                store.doc.active_agent_guide_id.clone(),
            ))
            .ok();
        let prefs_changed_since_run = store.last_juniper_run.as_ref().is_some_and(|run| {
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
                    .child(
                        Checkbox::new("chat-personalization-toggle")
                            .label("Chat personalization")
                            .checked(chat_on)
                            .on_change(cx.listener(move |this, checked, _, cx| {
                                // Field-scoped update (Invariant #3)
                                let _ = this.service.set_chat_personalization_enabled(*checked);
                                this.refresh_preferences_store(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("agent-personalization-toggle")
                            .label("Local Agent")
                            .checked(agent_on)
                            .on_change(cx.listener(move |this, checked, _, cx| {
                                // Field-scoped update (Invariant #3)
                                let _ = this.service.set_agent_personalization_enabled(*checked);
                                this.refresh_preferences_store(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("agent-prefs-summary")
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(summary_text),
                    )
                    .child(
                        Button::new("chat-prefs-details-toggle")
                            .xsmall()
                            .ghost()
                            .label("Details · Preferences used")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prefs.update(cx, |p, cx| {
                                    p.show_preferences_used_details =
                                        !p.show_preferences_used_details;
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("juniper-run-check")
                            .xsmall()
                            .primary()
                            .label("Check Juniper Pottery")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_juniper_check_action(cx);
                            })),
                    ),
            )
            // Details -> Preferences used disclosure with Included / Available / Excluded provenance
            .when(store.show_preferences_used_details, |el| {
                let active_entries = store
                    .last_juniper_run
                    .as_ref()
                    .map(|r| r.preferences_used.selected_items.clone())
                    .or_else(|| store.agent_preview.as_ref().map(|p| p.eligible.clone()))
                    .unwrap_or_default();
                el.child(
                    v_flex()
                        .id("chat-prefs-details-card")
                        .p_2()
                        .gap_1p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .child("Details · Preferences used"),
                                )
                                .child(
                                    Button::new("chat-prefs-turn-off")
                                        .xsmall()
                                        .ghost()
                                        .label("Turn off")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = this
                                                .service
                                                .set_agent_personalization_enabled(false);
                                            this.refresh_preferences_store(cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(active_entries.is_empty(), |el| {
                            el.child(quiet_value(
                                "No preference text was included in this request.",
                                cx,
                            ))
                        })
                        .children(active_entries.into_iter().map(|entry| {
                            div().text_xs().child(format!(
                                "[Included] \"{}\" — {}",
                                entry.text, entry.source_label
                            ))
                        }))
                        .when_some(provenance, |el, rep| {
                            el.when(!rep.available.is_empty(), |el| {
                                el.child(quiet_value(
                                    format!(
                                        "Available (not included): {}",
                                        rep.available
                                            .iter()
                                            .take(3)
                                            .map(|r| r.label.as_str())
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    ),
                                    cx,
                                ))
                            })
                            .when(!rep.excluded.is_empty(), |el| {
                                el.child(quiet_value(
                                    format!(
                                        "Excluded ({}): {}",
                                        rep.excluded.len(),
                                        rep.excluded
                                            .iter()
                                            .take(2)
                                            .map(|r| r.reason_detail.as_str())
                                            .collect::<Vec<_>>()
                                            .join(" · ")
                                    ),
                                    cx,
                                ))
                            })
                        }),
                )
            })
            // PRD §10.6: When preferences change after a run starts, offer a fresh chat run.
            .when(prefs_changed_since_run, |el| {
                el.child(
                    h_flex()
                        .id("chat-prefs-updated-banner")
                        .w_full()
                        .min_w_0()
                        .p_2()
                        .gap_2()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        .child(quiet_value(
                            "Preferences changed since this conversation started. Active runs keep their initial preferences.",
                            cx,
                        ))
                        .child(
                            Button::new("chat-prefs-use-updated-new-chat")
                                .xsmall()
                                .primary()
                                .label("Use updated preferences in a new chat")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_juniper_check_action(cx);
                                    this.prefs.update(cx, |p, cx| {
                                        p.status_notice = Some(
                                            "Started a fresh conversation with updated preferences."
                                                .into(),
                                        );
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        ),
                )
            })
            // Juniper Pottery two-tool run output & explicit Apply gate
            .when_some(store.last_juniper_run.clone(), |el, run| {
                el.child(
                    v_flex()
                        .id("juniper-run-card")
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .child("Juniper Pottery Check · Tools: read_file, propose_patch"),
                        )
                        .child(div().text_xs().child(run.reply_text.clone()))
                        .child(
                            div()
                                .p_1()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .child(run.proposed_diff.clone()),
                        )
                        .when_some(run.notice.clone(), |el, note| {
                            el.child(quiet_value(note, cx))
                        })
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("juniper-apply-patch")
                                        .xsmall()
                                        .primary()
                                        .label(if run.patch_applied {
                                            "Applied"
                                        } else {
                                            "Apply"
                                        })
                                        .disabled(run.patch_applied || run.patch_invalidated)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_juniper_patch_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("juniper-revoke-prefs")
                                        .xsmall()
                                        .ghost()
                                        .label("Revoke & Stop")
                                        .disabled(run.revoked)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.revoke_juniper_preferences_action(cx);
                                        })),
                                ),
                        ),
                )
            })
    }

    /// Surface 3 (inside `CloakSphere::Apps`): Connected Apps optional external sharing card.
    pub(crate) fn render_connected_apps_share_card(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.prefs.read(cx).clone();
        v_flex()
            .id("apps-share-preferences-card")
            .p_3()
            .gap_2()
            .rounded(px(10.))
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Connected Apps · Share preferences"),
            )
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
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("apps-share-preview-claude")
                            .xsmall()
                            .label("Preview Share (Claude Code)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                match this
                                    .service
                                    .plan_external_share(&[ShareTargetApp::ClaudeCode])
                                {
                                    Ok(preview) => {
                                        this.prefs.update(cx, |p, cx| {
                                            p.pending_share_preview = Some(preview);
                                            p.status_notice = None;
                                            cx.notify();
                                        });
                                    }
                                    Err(err) => {
                                        this.prefs.update(cx, |p, cx| {
                                            p.status_notice = Some(err.to_string());
                                            cx.notify();
                                        });
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("apps-share-check")
                            .xsmall()
                            .ghost()
                            .label("Check Status")
                            .on_click(cx.listener(|this, _, _, cx| {
                                match this.service.check_external_share() {
                                    Ok(rep) => {
                                        this.prefs.update(cx, |p, cx| {
                                            p.last_share_check = Some(rep);
                                            cx.notify();
                                        });
                                    }
                                    Err(err) => {
                                        this.prefs.update(cx, |p, cx| {
                                            p.status_notice = Some(err.to_string());
                                            cx.notify();
                                        });
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("apps-share-remove-preview")
                            .xsmall()
                            .ghost()
                            .label("Preview Removal")
                            .on_click(cx.listener(|this, _, _, cx| {
                                match this.service.plan_external_remove() {
                                    Ok(rem) => {
                                        this.prefs.update(cx, |p, cx| {
                                            p.last_remove_preview = Some(rem);
                                            cx.notify();
                                        });
                                    }
                                    Err(err) => {
                                        this.prefs.update(cx, |p, cx| {
                                            p.status_notice = Some(err.to_string());
                                            cx.notify();
                                        });
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when_some(store.pending_share_preview.clone(), |el, prev| {
                let pid = prev.plan_id.clone();
                let dig = prev.plan_digest_sha256.clone();
                el.child(
                    v_flex()
                        .id("apps-share-plan-preview")
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .bg(cx.theme().secondary)
                        .child(div().text_xs().font_semibold().child(format!(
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
                        .child(
                            Button::new("apps-share-apply")
                                .xsmall()
                                .primary()
                                .label("Approve & Copy")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match this.service.apply_external_share(&pid, &dig, true) {
                                        Ok(res) => {
                                            this.prefs.update(cx, |p, cx| {
                                                p.pending_share_preview = None;
                                                p.last_share_result = Some(res);
                                                p.status_notice =
                                                    Some("Copied approved preferences.".into());
                                                cx.notify();
                                            });
                                        }
                                        Err(err) => {
                                            this.prefs.update(cx, |p, cx| {
                                                p.status_notice = Some(err.to_string());
                                                cx.notify();
                                            });
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(store.last_share_result.clone(), |el, res| {
                el.child(div().text_xs().child(format!(
                    "Copied to {} · Doctor check: {}",
                    human_plural(res.applied_targets.len(), "target", "targets"),
                    if res.doctor_ok { "OK" } else { "Needs review" }
                )))
            })
            .when_some(store.last_share_check.clone(), |el, chk| {
                el.child(div().text_xs().child(format!(
                    "Share status check: {} ({})",
                    if chk.ok { "Healthy" } else { "Drift detected" },
                    human_plural(chk.target_statuses.len(), "target", "targets")
                )))
            })
            .when_some(store.last_remove_preview.clone(), |el, rem| {
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .bg(cx.theme().secondary)
                        .child(div().text_xs().child(format!(
                            "Removal preview: {}. {}",
                            human_plural(
                                rem.items_to_remove.len(),
                                "managed block",
                                "managed blocks"
                            ),
                            rem.disclosure
                        )))
                        .child(
                            Button::new("apps-share-remove-apply")
                                .xsmall()
                                .danger()
                                .label("Confirm Remove")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match this.service.apply_external_remove(true) {
                                        Ok(done) => {
                                            this.prefs.update(cx, |p, cx| {
                                                p.last_remove_preview = None;
                                                p.status_notice = Some(format!(
                                                    "Removed {}; preserved {}.",
                                                    human_plural(
                                                        done.removed_count,
                                                        "block",
                                                        "blocks"
                                                    ),
                                                    human_plural(
                                                        done.preserved_user_lines_total,
                                                        "user line",
                                                        "user lines"
                                                    ),
                                                ));
                                                cx.notify();
                                            });
                                        }
                                        Err(err) => {
                                            this.prefs.update(cx, |p, cx| {
                                                p.status_notice = Some(err.to_string());
                                                cx.notify();
                                            });
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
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
    let mut grp = settings_group(format!("prov-bucket-{title}"), cx);
    grp = grp.child(
        h_flex()
            .px_2p5()
            .py_1p5()
            .justify_between()
            .items_center()
            .child(div().text_xs().font_semibold().child(title.to_owned()))
            .child(privacy_pill(rows.len().to_string(), tone, cx)),
    );
    if rows.is_empty() {
        grp = grp
            .child(row_divider(cx))
            .child(div().px_2p5().py_1p5().child(quiet_value("None", cx)));
        return grp;
    }
    for row in rows.iter().take(6) {
        grp = grp.child(row_divider(cx)).child(adaptive_row(
            format!("{} · {}", row.label, end_truncate(&row.text_preview, 44)),
            Some(format!("{} — {}", row.source_label, row.reason_detail).into()),
            quiet_value(
                if row.bytes > 0 {
                    format!("{} B", row.bytes)
                } else {
                    "—".into()
                },
                cx,
            ),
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
