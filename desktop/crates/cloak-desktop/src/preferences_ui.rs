//! GPUI Kit 1.0 surfaces for AI Profile (`Local → AI Profile → How I work`),
//! Chat/Agent preference disclosure & Juniper Pottery two-tool check, and
//! Connected Apps optional Onefold sharing (`Save a copy in this app`).

use crate::workspace::WorkspaceWindow;
use cloak_preferences::{
    PreferenceStatus, ResolveRequest, ShareTargetApp, onefold_adapter::SHARE_DISCLOSURE_NOTE,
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
    /// preserving in-progress edits across unrelated store refreshes.
    pub(crate) fn sync_candidate_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next_pending = self
            .prefs
            .read(cx)
            .doc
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
    }

    pub fn save_pending_candidate(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edited = self.candidate_input.read(cx).value().to_string();
        match self.service.save_candidate_preference(id, Some(&edited)) {
            Ok(_) => {
                // Saving a Cloak preference stays local on this device and NEVER writes external apps.
                let _ = self.service.set_personalization_toggles(
                    self.prefs.read(cx).doc.chat_personalization_enabled,
                    true,
                );
                self.prefs.update(cx, |p, cx| {
                    p.status_notice = Some(
                        "Saved on this device for Cloak Agent. No external app files were written."
                            .into(),
                    );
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

    /// Surface 1: `Local → AI Profile → How I work`.
    pub(crate) fn render_local_ai_profile_sphere(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.prefs.read(cx).clone();
        let pending_candidate = store
            .doc
            .items
            .iter()
            .find(|i| i.status == PreferenceStatus::Pending)
            .cloned();
        let approved_items: Vec<_> = store
            .doc
            .items
            .iter()
            .filter(|i| i.status == PreferenceStatus::Approved)
            .cloned()
            .collect();

        h_flex()
            .id("local-ai-profile-surface")
            .size_full()
            .p_3()
            .gap_3()
            // Left column: candidate review, approved items, optional guides
            .child(
                v_flex()
                    .id("ai-profile-how-i-work-col")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child("AI Profile · How I work"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(concat!(
                                        "Short preferences stay on this device by default. ",
                                        "Project details like workshop times stay in your project."
                                    )),
                            ),
                    )
                    .when_some(store.status_notice.clone(), |el, msg| {
                        el.child(
                            div()
                                .id("ai-profile-status-notice")
                                .p_2()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .child(msg),
                        )
                    })
                    // Pending candidate card ("Save this preference?")
                    .when_some(pending_candidate, |el, cand| {
                        let cand_id = cand.id;
                        el.child(
                            v_flex()
                                .id("pref-candidate-card")
                                .p_3()
                                .gap_2()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().secondary)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .child("Save this preference?"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("On this device · Cloak Agent"),
                                        ),
                                )
                                .child(
                                    Input::new(&self.candidate_input)
                                        .id("pref-candidate-input")
                                        .w_full(),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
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
                    // Approved short preferences
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!("Saved preferences ({})", approved_items.len())),
                            )
                            .when(approved_items.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("No saved preferences yet. Review a candidate above."),
                                )
                            })
                            .children(approved_items.into_iter().enumerate().map(|(idx, item)| {
                                let item_id = item.id;
                                let claude_shared = item
                                    .approved_share_targets
                                    .contains(&ShareTargetApp::ClaudeCode);
                                v_flex()
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .bg(cx.theme().secondary)
                                    .child(div().text_xs().font_medium().child(item.text))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(item.source.display_label()),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_3()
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
                                                Checkbox::new(format!("pref-share-claude-{idx}"))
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
                                            ),
                                    )
                            })),
                    )
                    // Optional guides (kept separate from 500-char items; never silently truncated)
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_semibold().child("Optional Guides"))
                            .children(store.doc.guides.iter().map(|guide| {
                                let is_selected =
                                    store.doc.active_agent_guide_id.as_deref() == Some(&guide.id);
                                let gid = guide.id.clone();
                                let btn_id = format!("pref-guide-toggle-{}", guide.id);
                                v_flex()
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .bg(cx.theme().secondary)
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .child(guide.title.clone()),
                                            )
                                            .child(
                                                Button::new(btn_id)
                                                    .xsmall()
                                                    .label(if is_selected {
                                                        "Selected for Agent"
                                                    } else {
                                                        "Select for Agent"
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let next = if is_selected {
                                                            None
                                                        } else {
                                                            Some(gid.clone())
                                                        };
                                                        let _ = this
                                                            .service
                                                            .set_active_agent_guide(next);
                                                        this.refresh_preferences_store(cx);
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!("When: {}", guide.when)),
                                    )
                                    .when_some(guide.inline_hint.clone(), |el, hint| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("Inline index hint: {hint}")),
                                        )
                                    })
                            })),
                    ),
            )
            // Right column: Live sample request preview + Advanced Onefold import/export
            .child(
                v_flex()
                    .id("ai-profile-preview-col")
                    .w(px(340.))
                    .h_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .p_3()
                            .gap_1()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child("Preview sample request (Local Agent)"),
                            )
                            .when_some(store.agent_preview.clone(), |el, prev| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} eligible · {} omitted · {} / {} B (~{} tokens)",
                                            prev.eligible.len(),
                                            prev.omitted.len(),
                                            prev.estimated_bytes,
                                            prev.budget_bytes,
                                            prev.estimated_tokens
                                        )),
                                )
                                .children(prev.eligible.into_iter().map(|entry| {
                                    div()
                                        .p_1()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .text_xs()
                                        .child(format!("[{}] {}", entry.label, entry.text))
                                }))
                                .children(prev.omitted.into_iter().take(4).map(|om| {
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("Omitted ({}): {}", om.label, om.detail))
                                }))
                            }),
                    )
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("pref-toggle-advanced-onefold")
                                    .xsmall()
                                    .ghost()
                                    .label(if store.show_advanced_onefold {
                                        "Hide Advanced · Onefold Import / Export"
                                    } else {
                                        "Advanced · Onefold Import / Export"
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
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(concat!(
                                            "Connect an existing Onefold folder read-only with ",
                                            "explicit roots (automatic discovery stays off and ",
                                            "references/ are excluded by default). For multiple ",
                                            "devices, move your approved source folder and rebuild ",
                                            "per device; receipts and backups remain local."
                                        )),
                                )
                            }),
                    ),
            )
    }

    /// Surface 2 (embedded inside `CloakSphere::Chat`): toggles, compact summary,
    /// `Details → Preferences used`, and the two-tool Juniper Pottery Check card.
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
                                let cur_agent =
                                    this.prefs.read(cx).doc.agent_personalization_enabled;
                                let _ = this
                                    .service
                                    .set_personalization_toggles(*checked, cur_agent);
                                this.refresh_preferences_store(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("agent-personalization-toggle")
                            .label("Local Agent")
                            .checked(agent_on)
                            .on_change(cx.listener(move |this, checked, _, cx| {
                                let cur_chat = this.prefs.read(cx).doc.chat_personalization_enabled;
                                let _ =
                                    this.service.set_personalization_toggles(cur_chat, *checked);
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
            // Details → Preferences used disclosure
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
                        .gap_1()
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
                                            let cur_chat = this
                                                .prefs
                                                .read(cx)
                                                .doc
                                                .chat_personalization_enabled;
                                            let _ = this
                                                .service
                                                .set_personalization_toggles(cur_chat, false);
                                            this.refresh_preferences_store(cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(active_entries.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("No preference text was sent for this conversation."),
                            )
                        })
                        .children(active_entries.into_iter().map(|entry| {
                            div()
                                .text_xs()
                                .child(format!("\"{}\" — {}", entry.text, entry.source_label))
                        })),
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
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(note),
                            )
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
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("Connected Apps · Share preferences"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(concat!(
                        "Allow requests through Cloak (live proxy) is separate from ",
                        "Save a copy in this app (permanent Onefold copy). ",
                        "Saving a Cloak preference never writes external app files."
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(SHARE_DISCLOSURE_NOTE),
            )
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
                            "Plan ready: {} shared item(s), {} private item(s) excluded",
                            prev.included_item_ids.len(),
                            prev.excluded_private_count
                        )))
                        .children(prev.targets.iter().map(|t| {
                            div().text_xs().child(format!(
                                "{} -> {} ({}, {} B)",
                                t.app.label(),
                                t.destination_path,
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
                    "Copied to {} target(s) · Doctor check: {}",
                    res.applied_targets.len(),
                    if res.doctor_ok { "OK" } else { "Needs review" }
                )))
            })
            .when_some(store.last_share_check.clone(), |el, chk| {
                el.child(div().text_xs().child(format!(
                    "Share status check: {} ({} target(s))",
                    if chk.ok { "Healthy" } else { "Drift detected" },
                    chk.target_statuses.len()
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
                            "Removal preview: {} managed block(s). {}",
                            rem.items_to_remove.len(),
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
                                                    "Removed {} block(s); preserved {} user line(s).",
                                                    done.removed_count,
                                                    done.preserved_user_lines_total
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
                el.child(div().text_xs().text_color(cx.theme().muted_foreground).child(msg))
            })
    }
}
