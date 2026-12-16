//! Collapsible `Chat -> Details` drawer (`PRD §4.1, §7, §9, §10, §11`):
//! - Sources & folder grants (with Revoke & excluded patterns) + `ApprovalBindingV3`
//! - Preferences used (Onefold: available / included in this request / excluded)
//! - Tool chronology, Cloud Request Inspector, and per-turn verified/observed receipts
//! - Host-backed encrypted `GateStore` status, Nanocode Worker Launch Contract, and
//!   3-OS Execution-Only Linux Guest Controller telemetry
//! - NEVER displays hidden model reasoning.

use super::state::{ChatViewCtx, DetailsTab};
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::{
    ConversationThread, DesktopService, ProjectGrant, WorkspaceAgentSnapshot,
};
use cloak_ui_kit::{format_bytes, format_usd_micros, human_plural, middle_truncate, section_card};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(crate) fn render_details_drawer(
    thread: &ConversationThread,
    grant: Option<&ProjectGrant>,
    view_ctx: &ChatViewCtx<'_>,
    cx: &App,
) -> Stateful<Div> {
    let ws = view_ctx.ws;
    let ui = view_ctx.ui;
    let service = view_ctx.service;
    let parent = view_ctx.parent;
    let active_tab = ui.read(cx).details_tab;

    v_flex()
        .id("chat-details-drawer")
        .w(px(310.))
        .flex_shrink_0()
        .h_full()
        .p_3()
        .gap_2()
        .border_l_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_1()
                .child(div().text_xs().font_semibold().child("Details & Evidence"))
                .child({
                    let ui_c = ui.clone();
                    Button::new("chat-details-close")
                        .xsmall()
                        .ghost()
                        .label("Close")
                        .on_click(move |_, _, cx| {
                            ui_c.update(cx, |u, cx| {
                                u.details_open = false;
                                cx.notify();
                            });
                        })
                }),
        )
        .child(
            h_flex()
                .w_full()
                .gap_1()
                .flex_wrap()
                .children(DetailsTab::ALL.iter().copied().map(|tab| {
                    let ui_c = ui.clone();
                    let mut b = Button::new(tab.id()).xsmall().label(tab.label()).on_click(
                        move |_, _, cx| {
                            ui_c.update(cx, |u, cx| {
                                u.details_tab = tab;
                                cx.notify();
                            });
                        },
                    );
                    b = if active_tab == tab {
                        b.primary()
                    } else {
                        b.ghost()
                    };
                    b
                })),
        )
        .child(
            v_flex()
                .id("chat-details-scroll")
                .flex_1()
                .min_h_0()
                .gap_2()
                .overflow_y_scroll()
                .map(|el| match active_tab {
                    DetailsTab::Summary => {
                        el.child(render_summary_tab(thread, grant, ws, service, parent, cx))
                    }
                    DetailsTab::Preferences => el.child(render_preferences_tab(thread, cx)),
                    DetailsTab::ToolsAndCloud => el.child(render_tools_cloud_tab(thread, cx)),
                    DetailsTab::StorageAndGuest => el.child(render_storage_guest_tab(ws, cx)),
                }),
        )
}

fn render_summary_tab(
    thread: &ConversationThread,
    grant: Option<&ProjectGrant>,
    ws: &WorkspaceAgentSnapshot,
    service: &DesktopService,
    parent: &Entity<WorkspaceWindow>,
    cx: &App,
) -> Div {
    let lock_text = match &thread.locked_route {
        Some(l) => format!("Locked to {} ({})", l.model_name, l.privacy_label),
        None => format!(
            "Unlocked · {} ({})",
            thread.selected_model, thread.selected_route_id
        ),
    };
    let binding_note = thread
        .staged_patch
        .as_ref()
        .and_then(|p| p.approval_binding.as_ref())
        .map(|b| {
            format!(
                "ApprovalBindingV3 · {} · epoch {} · digest {}",
                b.operation_kind,
                b.policy_epoch,
                middle_truncate(&b.artifact_or_args_sha256, 20)
            )
        })
        .unwrap_or_else(|| "No pending write/execution approval bound.".into());

    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            section_card("details-model-card", "Model & Route Lock", None, cx)
                .child(div().text_xs().child(lock_text))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Mode: {} · Policy epoch: {} · Run gen: {}",
                            thread.mode.label(),
                            ws.active_policy_epoch,
                            thread.active_run_generation
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Hidden model reasoning is never stored or displayed."),
                ),
        )
        .child(
            section_card("details-grant-card", "Folder Grant & Permissions", None, cx).map(|c| {
                if let Some(g) = grant {
                    let gid = g.id.clone();
                    let svc = service.clone();
                    let par = parent.clone();
                    c.child(div().text_xs().font_medium().child(format!(
                        "{} ({})",
                        g.name,
                        if g.revoked { "Revoked" } else { "Active" }
                    )))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(middle_truncate(&g.root_path.display().to_string(), 42)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Excluded: {}", g.excluded_patterns.join(", "))),
                    )
                    .when(!g.revoked, |inner| {
                        inner.child(
                            Button::new("details-revoke-grant")
                                .xsmall()
                                .danger()
                                .label("Revoke folder access")
                                .on_click(move |_, _, cx| {
                                    let _ = svc.workspace_revoke_grant(&gid);
                                    par.update(cx, |_, cx| cx.notify());
                                }),
                        )
                    })
                } else {
                    c.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("No folder granted for this thread."),
                    )
                }
            }),
        )
        .child(
            section_card("details-binding-card", "Exact-Effect Approval", None, cx)
                .child(div().text_xs().child(binding_note)),
        )
}

fn render_preferences_tab(thread: &ConversationThread, cx: &App) -> Div {
    let audit = &thread.preference_audit;
    v_flex().w_full().min_w_0().gap_2().child(
        section_card(
            "details-onefold-card",
            "Preferences used (Onefold)",
            Some(
                format!(
                    "Available: {} · Included: {} · Excluded: {} · Rev {}",
                    audit.available_count,
                    audit.included_items.len(),
                    audit.excluded_items.len(),
                    audit.preference_revision
                )
                .into(),
            ),
            cx,
        )
        .when(thread.exclude_personal_context, |el| {
            el.child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().warning_foreground)
                    .child(
                        "Isolated Work thread: Personal AI Profile & local memory are excluded.",
                    ),
            )
        })
        .child(
            div()
                .text_xs()
                .font_semibold()
                .child("Included in this request:"),
        )
        .when(audit.included_items.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("None included for this turn."),
            )
        })
        .children(
            audit
                .included_items
                .iter()
                .map(|item| div().text_xs().child(format!("• {item}"))),
        )
        .child(div().text_xs().font_semibold().pt_1().child("Excluded:"))
        .when(audit.excluded_items.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("None excluded."),
            )
        })
        .children(audit.excluded_items.iter().map(|item| {
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!("• {item}"))
        })),
    )
}

fn render_tools_cloud_tab(thread: &ConversationThread, cx: &App) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            section_card(
                "details-cloud-inspector",
                "Cloud Request Inspector",
                Some(
                    format!(
                        "Thread est. spend: {}",
                        format_usd_micros(thread.estimated_cost_micros)
                    )
                    .into(),
                ),
                cx,
            )
            .map(|c| {
                if let Some(prev) = &thread.cloud_inspector {
                    c.child(
                        div()
                            .text_xs()
                            .font_medium()
                            .child(format!("{} ({})", prev.provider_name, prev.destination_host)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Cap: {} · Est: {} · Masked secrets: {}",
                                format_usd_micros(prev.spend_cap_micros),
                                format_usd_micros(prev.estimated_cost_micros),
                                prev.masked_secret_count
                            )),
                    )
                    .children(prev.eligible_categories.iter().map(|cat| {
                        div().text_xs().child(format!("Sent: {cat}"))
                    }))
                    .children(prev.excluded_categories.iter().map(|cat| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Excluded: {cat}"))
                    }))
                } else {
                    c.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("No pending cloud folder transmission. Local turns send zero bytes."),
                    )
                }
            }),
        )
        .child(
            section_card(
                "details-turn-receipts",
                "Per-Turn Receipts",
                Some(human_plural(thread.turn_receipts.len(), "receipt", "receipts").into()),
                cx,
            )
            .when(thread.turn_receipts.is_empty(), |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No completed turns yet."),
                )
            })
            .children(thread.turn_receipts.iter().rev().take(8).map(|r| {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p_1p5()
                    .rounded_sm()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .child(format!("{} · {}", r.answering_model, r.timestamp)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} · {} in / {} out · {}",
                                r.verification_status,
                                r.input_tokens,
                                r.output_tokens,
                                format_usd_micros(r.cost_micros)
                            )),
                    )
            })),
        )
        .child(
            section_card("details-tool-chronology", "Tool Chronology", None, cx)
                .when(thread.tool_chronology.is_empty(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("No tool events yet."),
                    )
                })
                .children(thread.tool_chronology.iter().rev().take(12).map(|item| {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("[{}] {}: {}", item.timestamp, item.kind, item.detail))
                })),
        )
}

fn render_storage_guest_tab(ws: &WorkspaceAgentSnapshot, cx: &App) -> Div {
    let gs = &ws.active_gate_store;
    let eg = &ws.execution_guest;
    let wc = &ws.worker_contract;

    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            section_card("details-gatestore-card", "GateStore Storage", None, cx)
                .child(div().text_xs().font_medium().child(gs.backing_label.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Records: {} · Seq: {} · Epoch: {} · Single writer: {}",
                            gs.record_count,
                            gs.last_seq,
                            gs.epoch,
                            if gs.writer_locked { "Locked" } else { "Idle" }
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "RAM: {} / {} · Disk sealed: {}",
                            format_bytes(gs.ram_bytes_used as u64),
                            format_bytes(gs.ram_cap_bytes as u64),
                            format_bytes(gs.disk_bytes_written)
                        )),
                )
                .when_some(
                    gs.last_error
                        .clone()
                        .or_else(|| ws.storage_load_error.clone()),
                    |el, err| {
                        el.child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().danger_foreground)
                                .child(format!("Storage error: {err}")),
                        )
                    },
                ),
        )
        .child(
            section_card("details-worker-card", "Nanocode Worker Contract", None, cx)
                .child(
                    div()
                        .text_xs()
                        .child(format!(
                            "Profile: {} · Alias: {} -> {}",
                            wc.profile.as_str(),
                            wc.model_alias.session_alias,
                            middle_truncate(&wc.model_alias.real_model_id, 28)
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "without_defaults={} · direct_net={} · subtask_depth={} · tools={}",
                            wc.tools_without_defaults,
                            wc.direct_network,
                            wc.max_subtask_depth,
                            wc.allowed_tools.len()
                        )),
                ),
        )
        .child(
            section_card("details-guest-card", "Execution-Only Linux Guest", None, cx)
                .child(div().text_xs().font_medium().child(eg.backend.display_name))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "3-OS backends: {} · Helper: {} · Initramfs: {}",
                            eg.all_backends_count,
                            eg.backend.helper_binary,
                            eg.backend.initramfs_asset
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Pack verified: {} · NIC: off · Host shell fallback: never · Destroyed runs: {}",
                            eg.pack.signature_verified, eg.destroyed_sessions_count
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Sealed VM floors preserved: {} MiB boot / {} MiB idle (Win {} MiB min)",
                            eg.sealed_vm_boot_floor_mib,
                            eg.sealed_vm_idle_floor_mib,
                            eg.windows_min_dynamic_mib
                        )),
                ),
        )
}
