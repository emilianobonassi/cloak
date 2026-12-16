//! Review Card & Isolated Linux Guest Check surface (`PRD §1.2, §4.1, §8, §9`):
//! - Plain-language summary, citations, impacted files with per-file selection checkboxes
//! - Selectable before/after text AND `gpui-component` `Diff` viewer (`Show exact changes`)
//! - Isolated Linux check approval, unavailable (zero host-shell fallback!), failed, or
//!   verified observed exit-0 result (NEVER green unless a real Linux guest exited 0!)
//! - Visible `Apply changes`, `Discard`, `Undo`, and stale-edit `Review again` (no timeout).

use super::state::ChatViewCtx;
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::{
    AgentRunState, ConversationThread, DesktopService, GuestCheckState, ProjectGrant,
    StagedFileStatus, StagedPatch,
};
use cloak_ui_kit::{NoticeTone, human_plural, middle_truncate, notice_banner};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    diff::{Diff, DiffMode},
    h_flex,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(crate) fn render_review_card(
    thread: &ConversationThread,
    patch: &StagedPatch,
    grant: Option<&ProjectGrant>,
    view_ctx: &ChatViewCtx<'_>,
    cx: &App,
) -> Stateful<Div> {
    let ui = view_ctx.ui;
    let service = view_ctx.service;
    let parent = view_ctx.parent;
    let ui_read = ui.read(cx);
    let show_exact = ui_read.show_exact_diff;
    let diff_mode = ui_read.diff_mode;
    let soft_wrap = ui_read.diff_soft_wrap;
    let diff_state = ui_read.diff_state.clone();
    let before_after_path = ui_read.before_after_path.clone();

    let selected_count = patch.selected_count();
    let has_conflict = patch
        .edits
        .iter()
        .any(|e| e.status == StagedFileStatus::ConflictStale);
    let has_any_pending = patch
        .edits
        .iter()
        .any(|e| e.status == StagedFileStatus::Pending);
    let has_selected_pending = patch
        .edits
        .iter()
        .any(|e| e.status == StagedFileStatus::Pending && e.selected);
    let can_apply = has_selected_pending
        && !has_conflict
        && selected_count > 0
        && patch.approval_binding.is_some();
    let can_undo = !patch.undo_records.is_empty();
    let is_sample = grant.is_some_and(|g| g.disposable_sample);

    let (status_tone, status_title, status_detail) = match &thread.run_state {
        AgentRunState::Verified { summary } => (
            NoticeTone::LiveGreen,
            "Saved & verified on disk",
            Some(summary.clone()),
        ),
        AgentRunState::NeedsReview { reason } => (
            NoticeTone::SecurityOrange,
            "Review needed before saving",
            Some(reason.clone()),
        ),
        _ if has_conflict => (
            NoticeTone::SecurityOrange,
            if can_undo {
                "File changed externally — earlier saved files still have Undo"
            } else {
                "File changed externally — nothing was saved"
            },
            Some(
                "Click Review again to re-read remaining disk files without overwriting external edits."
                    .into(),
            ),
        ),
        _ if can_undo && has_any_pending => (
            NoticeTone::InfoBlue,
            "Partial save active — review remaining changes",
            Some(format!(
                "{} already saved (Undo available) · {} remaining selected · digest {}.",
                human_plural(patch.undo_records.len(), "file", "files"),
                human_plural(selected_count, "file", "files"),
                middle_truncate(&patch.candidate_digest, 16)
            )),
        ),
        _ if can_undo => (
            NoticeTone::LiveGreen,
            "Saved & verified on disk",
            Some(format!(
                "{} saved (Undo available) · no pending edits remain.",
                human_plural(patch.undo_records.len(), "file", "files")
            )),
        ),
        _ => (
            NoticeTone::Neutral,
            "Nothing was saved yet — review before applying",
            Some(format!(
                "{} selected · digest {} · review never times out into consent.",
                human_plural(selected_count, "file", "files"),
                middle_truncate(&patch.candidate_digest, 16)
            )),
        ),
    };

    let selected_before_after = before_after_path
        .as_deref()
        .and_then(|rel| patch.edits.iter().find(|e| e.rel_path == rel).cloned());

    v_flex()
        .id("chat-review-card")
        .w_full()
        .min_w_0()
        .max_h(px(380.))
        .p_3()
        .gap_2()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
        // Plain-language headline + honest disk-state summary (pinned at top)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .child(patch.headline.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "Sources: {}",
                                    if patch.citations.is_empty() {
                                        "Granted project files".to_owned()
                                    } else {
                                        patch
                                            .citations
                                            .iter()
                                            .map(|c| middle_truncate(c, 36))
                                            .collect::<Vec<_>>()
                                            .join(" · ")
                                    }
                                )),
                        ),
                )
                .child({
                    let ui_c = ui.clone();
                    Button::new("chat-review-toggle-exact-diff")
                        .xsmall()
                        .ghost()
                        .label(if show_exact {
                            "Hide exact changes"
                        } else {
                            "Show exact changes"
                        })
                        .on_click(move |_, _, cx| {
                            ui_c.update(cx, |u, cx| {
                                u.show_exact_diff = !u.show_exact_diff;
                                cx.notify();
                            });
                        })
                }),
        )
        // Scrollable middle review body: status, files, before/after, exact diff, guest check
        .child(
            v_flex()
                .id("chat-review-card-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .min_w_0()
                .gap_2()
                .overflow_y_scroll()
                .child(notice_banner(
                    status_tone,
                    status_title,
                    status_detail.map(Into::into),
                    cx,
                ))
                // Impacted files with per-file selection checkboxes + selectable before/after toggle
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .children(patch.edits.iter().enumerate().map(|(idx, edit)| {
                            let rel = edit.rel_path.clone();
                            let rel_ba = edit.rel_path.clone();
                            let svc = service.clone();
                            let par = parent.clone();
                            let ui_c = ui.clone();
                            let is_ba_open =
                                before_after_path.as_deref() == Some(edit.rel_path.as_str());
                            let can_toggle = edit.status == StagedFileStatus::Pending;

                            h_flex()
                                .id(format!("chat-staged-file-{idx}"))
                                .w_full()
                                .min_w_0()
                                .px_2()
                                .py_1p5()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .rounded_sm()
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            Checkbox::new(format!("chat-staged-chk-{idx}"))
                                                .checked(edit.selected)
                                                .disabled(!can_toggle)
                                                .on_change(move |_, _, cx| {
                                                    let _ = svc.workspace_toggle_staged_file(&rel);
                                                    par.update(cx, |_, cx| cx.notify());
                                                }),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .child(middle_truncate(&edit.rel_path, 34)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(format!(
                                                            "{} · {}",
                                                            middle_truncate(&edit.summary, 42),
                                                            edit.status.label()
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    Button::new(format!("chat-staged-ba-{idx}"))
                                        .xsmall()
                                        .ghost()
                                        .label(if is_ba_open {
                                            "Hide before/after"
                                        } else {
                                            "Before / After"
                                        })
                                        .on_click(move |_, _, cx| {
                                            ui_c.update(cx, |u, cx| {
                                                if u.before_after_path.as_deref()
                                                    == Some(rel_ba.as_str())
                                                {
                                                    u.before_after_path = None;
                                                } else {
                                                    u.before_after_path = Some(rel_ba.clone());
                                                }
                                                cx.notify();
                                            });
                                        }),
                                )
                        })),
                )
                // Selectable Before / After text view (PRD §4.1, fence-safe against backticks)
                .when_some(selected_before_after, |el, edit| {
                    let md_before = fenced_text_markdown(&edit.original_text);
                    let md_after = fenced_text_markdown(&edit.proposed_text);
                    el.child(
                        h_flex()
                            .id("chat-before-after-panel")
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(220.))
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .bg(cx.theme().background)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .child(format!(
                                                "Before · {}",
                                                middle_truncate(&edit.rel_path, 32)
                                            )),
                                    )
                                    .child(
                                        TextView::markdown("chat-ba-before", md_before)
                                            .selectable(true),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(220.))
                                    .p_2()
                                    .gap_1()
                                    .rounded_sm()
                                    .bg(cx.theme().background)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .child(format!(
                                                "After · {}",
                                                middle_truncate(&edit.rel_path, 32)
                                            )),
                                    )
                                    .child(
                                        TextView::markdown("chat-ba-after", md_after)
                                            .selectable(true),
                                    ),
                            ),
                    )
                })
                // Real `gpui-component` Diff view (`Show exact changes`)
                .when(show_exact, |el| {
                    let ui_u = ui.clone();
                    let ui_s = ui.clone();
                    let ui_w = ui.clone();
                    let ds_u = diff_state.clone();
                    let ds_s = diff_state.clone();
                    el.child(
                        v_flex()
                            .id("chat-exact-diff-container")
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .child("Exact host-generated diff (gpui-component Diff)"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child({
                                                let mut b = Button::new("chat-diff-unified")
                                                    .xsmall()
                                                    .label("Unified")
                                                    .on_click(move |_, _, cx| {
                                                        ds_u.update(cx, |d, cx| {
                                                            d.set_mode(DiffMode::Unified, cx)
                                                        });
                                                        ui_u.update(cx, |u, cx| {
                                                            u.diff_mode = DiffMode::Unified;
                                                            cx.notify();
                                                        });
                                                    });
                                                b = if diff_mode == DiffMode::Unified {
                                                    b.primary()
                                                } else {
                                                    b.ghost()
                                                };
                                                b
                                            })
                                            .child({
                                                let mut b = Button::new("chat-diff-split")
                                                    .xsmall()
                                                    .label("Split")
                                                    .on_click(move |_, _, cx| {
                                                        ds_s.update(cx, |d, cx| {
                                                            d.set_mode(DiffMode::Split, cx)
                                                        });
                                                        ui_s.update(cx, |u, cx| {
                                                            u.diff_mode = DiffMode::Split;
                                                            cx.notify();
                                                        });
                                                    });
                                                b = if diff_mode == DiffMode::Split {
                                                    b.primary()
                                                } else {
                                                    b.ghost()
                                                };
                                                b
                                            })
                                            .child(
                                                Button::new("chat-diff-wrap")
                                                    .xsmall()
                                                    .ghost()
                                                    .label(if soft_wrap {
                                                        "Wrap: On"
                                                    } else {
                                                        "Wrap: Off"
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        ui_w.update(cx, |u, cx| {
                                                            u.diff_soft_wrap = !u.diff_soft_wrap;
                                                            cx.notify();
                                                        });
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(200.))
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .overflow_hidden()
                                    .child(
                                        Diff::new(&diff_state)
                                            .line_number(true)
                                            .soft_wrap(soft_wrap),
                                    ),
                            ),
                    )
                }),
        )
        // Isolated Linux Guest Check Panel (pinned above actions so approval/unavailable stay visible)
        .child(render_guest_check_section(patch, service, parent, cx))
        // Primary Action Bar (ALWAYS pinned visible at bottom — PRD §4.1: Apply/Discard stay visible!)
        .child(
            h_flex()
                .w_full()
                .pt_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .gap_2()
                .items_center()
                .flex_wrap()
                .child({
                    let svc = service.clone();
                    let par = parent.clone();
                    let ui_c = ui.clone();
                    Button::new("chat-review-apply")
                        .small()
                        .primary()
                        .disabled(!can_apply)
                        .label("Apply changes")
                        .on_click(move |_, _, cx| {
                            match svc.workspace_apply_staged_patch() {
                                Ok(snap) => {
                                    let toast = toast_from_apply_outcome(&snap);
                                    ui_c.update(cx, |u, cx| {
                                        u.bump_gen_and_toast(toast);
                                        cx.notify();
                                    });
                                }
                                Err(err) => {
                                    ui_c.update(cx, |u, cx| {
                                        u.bump_gen_and_toast(format!("Apply refused: {err}"));
                                        cx.notify();
                                    });
                                }
                            }
                            par.update(cx, |_, cx| cx.notify());
                        })
                })
                .child({
                    let svc = service.clone();
                    let par = parent.clone();
                    Button::new("chat-review-run-checks")
                        .small()
                        .ghost()
                        .disabled(selected_count == 0)
                        .label("Run checks")
                        .on_click(move |_, _, cx| {
                            let _ = svc.workspace_request_guest_check();
                            par.update(cx, |_, cx| cx.notify());
                        })
                })
                .child({
                    let svc = service.clone();
                    let par = parent.clone();
                    Button::new("chat-review-discard")
                        .small()
                        .ghost()
                        .label("Discard")
                        .on_click(move |_, _, cx| {
                            let _ = svc.workspace_discard_staged_patch();
                            par.update(cx, |_, cx| cx.notify());
                        })
                })
                .when(can_undo, |el| {
                    let svc = service.clone();
                    let par = parent.clone();
                    let ui_c = ui.clone();
                    el.child(
                        Button::new("chat-review-undo")
                            .small()
                            .ghost()
                            .label("Undo")
                            .on_click(move |_, _, cx| {
                                match svc.workspace_undo_last_apply() {
                                    Ok(snap) => {
                                        let toast = toast_from_apply_outcome(&snap);
                                        ui_c.update(cx, |u, cx| {
                                            u.bump_gen_and_toast(toast);
                                            cx.notify();
                                        });
                                    }
                                    Err(err) => {
                                        ui_c.update(cx, |u, cx| {
                                            u.bump_gen_and_toast(format!("Undo refused: {err}"));
                                            cx.notify();
                                        });
                                    }
                                }
                                par.update(cx, |_, cx| cx.notify());
                            }),
                    )
                })
                .when(
                    has_conflict
                        || matches!(thread.run_state, AgentRunState::NeedsReview { .. })
                        || (has_any_pending && patch.approval_binding.is_none()),
                    |el| {
                        let svc = service.clone();
                        let par = parent.clone();
                        el.child(
                            Button::new("chat-review-again")
                                .small()
                                .primary()
                                .label("Review again")
                                .on_click(move |_, _, cx| {
                                    let _ = svc.workspace_review_again();
                                    par.update(cx, |_, cx| cx.notify());
                                }),
                        )
                    },
                )
                .when(is_sample && has_any_pending && !has_conflict, |el| {
                    let svc = service.clone();
                    let par = parent.clone();
                    let ui_c = ui.clone();
                    el.child(
                        Button::new("chat-review-sim-external-edit")
                            .xsmall()
                            .ghost()
                            .label("Simulate external edit")
                            .on_click(move |_, _, cx| {
                                let _ = svc.workspace_simulate_external_edit();
                                ui_c.update(cx, |u, cx| {
                                    u.bump_gen_and_toast(
                                        "Modified index.md externally — click Apply to test conflict refusal.",
                                    );
                                    cx.notify();
                                });
                                par.update(cx, |_, cx| cx.notify());
                            }),
                    )
                }),
        )
}

fn render_guest_check_section(
    patch: &StagedPatch,
    service: &DesktopService,
    parent: &Entity<WorkspaceWindow>,
    cx: &App,
) -> Stateful<Div> {
    let tone = match &patch.guest_check {
        GuestCheckState::Passed { .. } => NoticeTone::LiveGreen,
        GuestCheckState::Failed { .. } => NoticeTone::ErrorRed,
        GuestCheckState::AwaitingApproval { .. }
        | GuestCheckState::Stale { .. }
        | GuestCheckState::Unavailable { .. } => NoticeTone::SecurityOrange,
        GuestCheckState::NotRun | GuestCheckState::Running { .. } | GuestCheckState::Cancelled => {
            NoticeTone::Neutral
        }
    };

    let mut box_el = v_flex()
        .id("chat-guest-check-panel")
        .w_full()
        .min_w_0()
        .gap_1p5();

    match &patch.guest_check {
        GuestCheckState::NotRun => {
            box_el = box_el.child(notice_banner(
                tone,
                "Isolated Linux check · Not run",
                Some("Runs against the staged copy only with network off. Click Run checks to inspect command scope.".into()),
                cx,
            ));
        }
        GuestCheckState::AwaitingApproval {
            command,
            files_copied,
            candidate_digest,
            host_backend,
        } => {
            let svc_ok = service.clone();
            let svc_cancel = service.clone();
            let par_ok = parent.clone();
            let par_cancel = parent.clone();
            box_el = box_el
                .child(notice_banner(
                    tone,
                    "Run the project checks in an isolated Linux environment?",
                    Some(
                        format!(
                            concat!(
                                "Backend: {} · Network: OFF · ",
                                "Changes cannot write back automatically.\n",
                                "Command: `{}` · Copied: {} · Candidate: {}"
                            ),
                            host_backend,
                            command,
                            files_copied.join(", "),
                            middle_truncate(candidate_digest, 16)
                        )
                        .into(),
                    ),
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            Button::new("chat-guest-approve-run")
                                .xsmall()
                                .primary()
                                .label("Approve & Run checks")
                                .on_click(move |_, _, cx| {
                                    let _ = svc_ok.workspace_approve_and_run_guest_check();
                                    par_ok.update(cx, |_, cx| cx.notify());
                                }),
                        )
                        .child(
                            Button::new("chat-guest-cancel-run")
                                .xsmall()
                                .ghost()
                                .label("Cancel")
                                .on_click(move |_, _, cx| {
                                    let _ = svc_cancel.workspace_cancel_guest_check();
                                    par_cancel.update(cx, |_, cx| cx.notify());
                                }),
                        ),
                );
        }
        GuestCheckState::Running {
            command,
            candidate_digest,
        } => {
            let svc = service.clone();
            let par = parent.clone();
            box_el = box_el
                .child(notice_banner(
                    tone,
                    "Running in isolated networkless Linux guest...",
                    Some(
                        format!(
                            "Command: `{command}` · Candidate: {}",
                            middle_truncate(candidate_digest, 16)
                        )
                        .into(),
                    ),
                    cx,
                ))
                .child(
                    Button::new("chat-guest-stop-running")
                        .xsmall()
                        .danger()
                        .label("Stop guest check")
                        .on_click(move |_, _, cx| {
                            let _ = svc.workspace_cancel_guest_check();
                            par.update(cx, |_, cx| cx.notify());
                        }),
                );
        }
        GuestCheckState::Passed {
            candidate_digest,
            command,
            summary,
            stdout,
        } => {
            box_el = box_el.child(notice_banner(
                tone,
                format!("Isolated Linux check passed · `{command}`"),
                Some(
                    format!(
                        "{summary}\nCandidate: {} · Output: {stdout}",
                        middle_truncate(candidate_digest, 16)
                    )
                    .into(),
                ),
                cx,
            ));
        }
        GuestCheckState::Failed {
            candidate_digest,
            command,
            exit_code,
            stdout,
        } => {
            box_el = box_el.child(notice_banner(
                tone,
                format!("Isolated Linux check failed (exit {exit_code}) · `{command}`"),
                Some(
                    format!(
                        "Candidate: {} · Output: {stdout}",
                        middle_truncate(candidate_digest, 16)
                    )
                    .into(),
                ),
                cx,
            ));
        }
        GuestCheckState::Cancelled => {
            box_el = box_el.child(notice_banner(
                tone,
                "Isolated Linux check cancelled",
                Some("Writable guest layer destroyed; host files untouched.".into()),
                cx,
            ));
        }
        GuestCheckState::Stale { prior_digest } => {
            box_el = box_el.child(notice_banner(
                tone,
                "Previous check is stale (selection changed)",
                Some(format!(
                    "Prior digest {} no longer matches the selected patch. Run checks again if needed.",
                    middle_truncate(prior_digest, 16)
                ).into()),
                cx,
            ));
        }
        GuestCheckState::Unavailable {
            host_os,
            reason,
            setup_link,
        } => {
            let par = parent.clone();
            let link = setup_link.clone();
            box_el = box_el
                .child(notice_banner(
                    tone,
                    format!("Isolated Linux checks unavailable on {host_os}"),
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            Button::new("chat-guest-setup-link")
                                .xsmall()
                                .primary()
                                .label("Set up isolated checks")
                                .on_click(move |_, window, cx| {
                                    par.update(cx, |v, cx| {
                                        let _ = v.apply_deep_link(&link, window, cx);
                                    });
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "You can continue without checks and review/apply directly.",
                                ),
                        ),
                );
        }
    }
    box_el
}

fn fenced_text_markdown(body: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for ch in body.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat(max_run.max(2) + 1);
    format!("{fence}text\n{body}\n{fence}")
}

fn toast_from_apply_outcome(snap: &cloak_desktop_service::WorkspaceAgentSnapshot) -> String {
    match snap.active_thread.as_deref().map(|t| &t.run_state) {
        Some(AgentRunState::Verified { summary }) => summary.clone(),
        Some(AgentRunState::NeedsReview { reason }) => reason.clone(),
        Some(AgentRunState::Stopped) => "Operation stopped.".into(),
        _ => "Review updated.".into(),
    }
}
