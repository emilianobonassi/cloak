//! Review Card & Isolated Linux Guest Check surface (`PRD §1.2, §4.1, §8, §9`):
//! - Plain-language summary, citations, impacted files with per-file selection checkboxes
//! - Selectable before/after text AND `gpui-component` `Diff` viewer (`Show exact changes`)
//! - Isolated Linux check approval, unavailable (zero host-shell fallback!), failed, or
//!   verified observed exit-0 result (NEVER green unless a real Linux guest exited 0!)
//! - Visible `Apply changes`, `Discard`, `Undo`, and stale-edit `Review again` (no timeout).

use super::state::ChatViewCtx;
use crate::spheres::local::local_ui_entity;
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
                    let short_path = middle_truncate(&edit.rel_path, 32);
                    el.child(
                        h_flex()
                            .id("chat-before-after-panel")
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .flex_wrap()
                            .child(render_before_after_pane(
                                "chat-ba-before",
                                format!("Before · {short_path}"),
                                fenced_text_markdown(&edit.original_text),
                                cx,
                            ))
                            .child(render_before_after_pane(
                                "chat-ba-after",
                                format!("After · {short_path}"),
                                fenced_text_markdown(&edit.proposed_text),
                                cx,
                            )),
                    )
                })
                // Real `gpui-component` Diff view (`Show exact changes`)
                .when(show_exact, |el| {
                    let ui_w = ui.clone();
                    let mode_btns = [
                        ("chat-diff-unified", "Unified", DiffMode::Unified),
                        ("chat-diff-split", "Split", DiffMode::Split),
                    ]
                    .into_iter()
                    .map(|(id, label, mode)| {
                        let ds = diff_state.clone();
                        let ui_m = ui.clone();
                        let b = Button::new(id).xsmall().label(label).on_click(move |_, _, cx| {
                            ds.update(cx, |d, cx| d.set_mode(mode, cx));
                            ui_m.update(cx, |u, cx| {
                                u.diff_mode = mode;
                                cx.notify();
                            });
                        });
                        if diff_mode == mode { b.primary() } else { b.ghost() }
                    });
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
                                            .children(mode_btns)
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
                            report_patch_outcome(
                                svc.workspace_apply_staged_patch(),
                                "Apply refused",
                                &ui_c,
                                &par,
                                cx,
                            );
                        })
                })
                .child(svc_btn(
                    "chat-review-run-checks",
                    "Run checks",
                    ReviewBtn::SmallGhost,
                    selected_count == 0,
                    service,
                    parent,
                    |s| drop(s.workspace_request_guest_check()),
                ))
                .child(svc_btn(
                    "chat-review-discard",
                    "Discard",
                    ReviewBtn::SmallGhost,
                    false,
                    service,
                    parent,
                    |s| drop(s.workspace_discard_staged_patch()),
                ))
                .when(can_undo, |el| {
                    let (svc, par, ui_c) = (service.clone(), parent.clone(), ui.clone());
                    el.child(
                        Button::new("chat-review-undo")
                            .small()
                            .ghost()
                            .label("Undo")
                            .on_click(move |_, _, cx| {
                                report_patch_outcome(
                                    svc.workspace_undo_last_apply(),
                                    "Undo refused",
                                    &ui_c,
                                    &par,
                                    cx,
                                );
                            }),
                    )
                })
                .when(
                    has_conflict
                        || matches!(thread.run_state, AgentRunState::NeedsReview { .. })
                        || (has_any_pending && patch.approval_binding.is_none()),
                    |el| {
                        el.child(svc_btn(
                            "chat-review-again",
                            "Review again",
                            ReviewBtn::SmallPrimary,
                            false,
                            service,
                            parent,
                            |s| drop(s.workspace_review_again()),
                        ))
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
    let (title, detail, footer): (String, String, Option<AnyElement>) = match &patch.guest_check {
        GuestCheckState::NotRun => (
            "Isolated Linux check · Not run".into(),
            "Runs against the staged copy only with network off. Click Run checks to inspect command scope.".into(),
            None,
        ),
        GuestCheckState::AwaitingApproval {
            command,
            files_copied,
            candidate_digest,
            host_backend,
        } => (
            "Run the project checks in an isolated Linux environment?".into(),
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
            ),
            Some(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(svc_btn(
                        "chat-guest-approve-run",
                        "Approve & Run checks",
                        ReviewBtn::XsPrimary,
                        false,
                        service,
                        parent,
                        |s| drop(s.workspace_approve_and_run_guest_check()),
                    ))
                    .child(svc_btn(
                        "chat-guest-cancel-run",
                        "Cancel",
                        ReviewBtn::XsGhost,
                        false,
                        service,
                        parent,
                        |s| drop(s.workspace_cancel_guest_check()),
                    ))
                    .into_any_element(),
            ),
        ),
        GuestCheckState::Running {
            command,
            candidate_digest,
        } => (
            "Running in isolated networkless Linux guest...".into(),
            format!(
                "Command: `{command}` · Candidate: {}",
                middle_truncate(candidate_digest, 16)
            ),
            Some(
                svc_btn(
                    "chat-guest-stop-running",
                    "Stop guest check",
                    ReviewBtn::XsDanger,
                    false,
                    service,
                    parent,
                    |s| drop(s.workspace_cancel_guest_check()),
                )
                .into_any_element(),
            ),
        ),
        GuestCheckState::Passed {
            candidate_digest,
            command,
            summary,
            stdout,
        } => (
            format!("Isolated Linux check passed · `{command}`"),
            format!(
                "{summary}\nCandidate: {} · Output: {stdout}",
                middle_truncate(candidate_digest, 16)
            ),
            None,
        ),
        GuestCheckState::Failed {
            candidate_digest,
            command,
            exit_code,
            stdout,
        } => (
            format!("Isolated Linux check failed (exit {exit_code}) · `{command}`"),
            format!(
                "Candidate: {} · Output: {stdout}",
                middle_truncate(candidate_digest, 16)
            ),
            None,
        ),
        GuestCheckState::Cancelled => (
            "Isolated Linux check cancelled".into(),
            "Writable guest layer destroyed; host files untouched.".into(),
            None,
        ),
        GuestCheckState::Stale { prior_digest } => (
            "Previous check is stale (selection changed)".into(),
            format!(
                "Prior digest {} no longer matches the selected patch. Run checks again if needed.",
                middle_truncate(prior_digest, 16)
            ),
            None,
        ),
        GuestCheckState::Unavailable {
            host_os,
            reason,
            setup_link,
        } => {
            let can_setup = host_supports_isolated_check_setup(host_os, setup_link);
            let title = if can_setup {
                format!("Isolated Linux checks unavailable on {host_os}")
            } else {
                format!("Isolated Linux checks not yet available on {host_os}")
            };
            let foot = if can_setup {
                let (par, link) = (parent.clone(), setup_link.clone());
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Button::new("chat-guest-setup-link")
                            .xsmall()
                            .primary()
                            .label("Set up isolated checks")
                            .on_click(move |_, window, cx| {
                                par.update(cx, |v, cx| {
                                    local_ui_entity(&v.window_id, cx).update(cx, |st, cx| {
                                        st.return_deep_link =
                                            Some(("Chat Review", "cloak://chat"));
                                        cx.notify();
                                    });
                                    let _ = v.apply_deep_link(&link, window, cx);
                                });
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Pending review stays preserved; reading, review, apply, and undo remain available.",
                            ),
                    )
                    .into_any_element()
            } else {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(concat!(
                        "Native isolated Linux check hosts are currently available on Apple Silicon macOS only. ",
                        "Reading, diff review, applying changes, and undo all stay fully available on this OS."
                    ))
                    .into_any_element()
            };
            (title, reason.clone(), Some(foot))
        }
    };
    v_flex()
        .id("chat-guest-check-panel")
        .w_full()
        .min_w_0()
        .gap_1p5()
        .child(notice_banner(tone, title, Some(detail.into()), cx))
        .when_some(footer, |el, foot| el.child(foot))
}

/// Returns `true` only when installing the `linux_vm` runtime pack can satisfy isolated
/// Linux checks on `host_os` (Apple Silicon macOS right now). Windows and Linux host
/// launchers are not yet implemented, so no dead-end setup button is shown there.
pub(crate) fn host_supports_isolated_check_setup(host_os: &str, setup_link: &str) -> bool {
    !setup_link.trim().is_empty()
        && host_os.eq_ignore_ascii_case("macos")
        && cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

fn render_before_after_pane(id: &'static str, heading: String, markdown: String, cx: &App) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(220.))
        .p_2()
        .gap_1()
        .rounded_sm()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .child(div().text_xs().font_semibold().child(heading))
        .child(TextView::markdown(id, markdown).selectable(true))
}

#[derive(Clone, Copy)]
enum ReviewBtn {
    SmallGhost,
    SmallPrimary,
    XsGhost,
    XsPrimary,
    XsDanger,
}

fn svc_btn(
    id: &'static str,
    label: &'static str,
    style: ReviewBtn,
    disabled: bool,
    service: &DesktopService,
    parent: &Entity<WorkspaceWindow>,
    f: impl Fn(&DesktopService) + 'static,
) -> Button {
    let (svc, par) = (service.clone(), parent.clone());
    let b = Button::new(id)
        .disabled(disabled)
        .label(label)
        .on_click(move |_, _, cx| {
            f(&svc);
            par.update(cx, |_, cx| cx.notify());
        });
    match style {
        ReviewBtn::SmallGhost => b.small().ghost(),
        ReviewBtn::SmallPrimary => b.small().primary(),
        ReviewBtn::XsGhost => b.xsmall().ghost(),
        ReviewBtn::XsPrimary => b.xsmall().primary(),
        ReviewBtn::XsDanger => b.xsmall().danger(),
    }
}

fn report_patch_outcome(
    res: Result<cloak_desktop_service::WorkspaceAgentSnapshot, cloak_desktop_service::ServiceError>,
    err_prefix: &str,
    ui: &Entity<super::state::ChatUiState>,
    parent: &Entity<WorkspaceWindow>,
    cx: &mut App,
) {
    let toast = match res {
        Ok(snap) => toast_from_apply_outcome(&snap),
        Err(err) => format!("{err_prefix}: {err}"),
    };
    ui.update(cx, |u, cx| {
        u.bump_gen_and_toast(toast);
        cx.notify();
    });
    parent.update(cx, |_, cx| cx.notify());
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
