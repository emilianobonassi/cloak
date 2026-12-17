//! Collapsible `Chat -> Details` drawer (`PRD §4.1, §7, §9, §10, §11`):
//! - Sources & folder grants (with Revoke & excluded patterns) + `ApprovalBindingV3`
//! - Preferences used (Onefold: available / included in this request / excluded)
//! - Tool chronology, Cloud Request Inspector, and honest per-turn receipts (distinct requested vs
//!   observed model, observed vs estimated vs unavailable usage, optional cloud billing)
//! - Host-backed encrypted `GateStore`, Worker Launch Contract, and Linux Guest telemetry
//! - NEVER displays hidden model reasoning.

use super::state::{ChatViewCtx, DetailsTab, muted_xs, toggle_xsmall_btn};
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::{
    ConversationThread, DesktopService, ProjectGrant, TurnReceipt, UsageKind,
    WorkspaceAgentSnapshot,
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
    full_width: bool,
    view_ctx: &ChatViewCtx<'_>,
    cx: &App,
) -> Stateful<Div> {
    let (ws, ui, service, parent) = (view_ctx.ws, view_ctx.ui, view_ctx.service, view_ctx.parent);
    let active_tab = ui.read(cx).details_tab;

    v_flex()
        .id("chat-details-drawer")
        .when(full_width, |d| d.flex_1().min_w_0())
        .when(!full_width, |d| d.w(px(310.)).flex_shrink_0().border_l_1())
        .h_full()
        .p_3()
        .gap_2()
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
                    toggle_xsmall_btn(tab.id(), tab.label(), active_tab == tab).on_click(
                        move |_, _, cx| {
                            ui_c.update(cx, |u, cx| {
                                u.details_tab = tab;
                                cx.notify();
                            });
                        },
                    )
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
                    DetailsTab::StorageAndGuest => {
                        el.child(render_storage_guest_tab(ws, service, cx))
                    }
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
        Some(l) => {
            let label = if l.model_name.trim().is_empty() {
                "No local model selected"
            } else {
                l.model_name.as_str()
            };
            format!("Locked to {label} ({})", l.privacy_label)
        }
        None => {
            let label = if thread.selected_model.trim().is_empty() {
                "No local model selected"
            } else {
                thread.selected_model.as_str()
            };
            format!("Unlocked · {label} ({})", thread.selected_route_id)
        }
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
                .child(muted_xs(
                    format!(
                        "Mode: {} · Policy epoch: {} · Run gen: {}",
                        thread.mode.label(),
                        ws.active_policy_epoch,
                        thread.active_run_generation
                    ),
                    cx,
                ))
                .child(muted_xs(
                    "Hidden model reasoning is never stored or displayed.",
                    cx,
                )),
        )
        .child(
            section_card("details-grant-card", "Folder Grant & Permissions", None, cx).map(|c| {
                let Some(g) = grant else {
                    return c.child(muted_xs("No folder granted for this thread.", cx));
                };
                let (gid, svc, par) = (g.id.clone(), service.clone(), parent.clone());
                c.child(div().text_xs().font_medium().child(format!(
                    "{} ({})",
                    g.name,
                    if g.revoked { "Revoked" } else { "Active" }
                )))
                .child(muted_xs(
                    middle_truncate(&g.root_path.display().to_string(), 42),
                    cx,
                ))
                .child(muted_xs(
                    format!("Excluded: {}", g.excluded_patterns.join(", ")),
                    cx,
                ))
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
            el.child(muted_xs("None included for this turn.", cx))
        })
        .children(
            audit
                .included_items
                .iter()
                .map(|i| div().text_xs().child(format!("• {i}"))),
        )
        .child(div().text_xs().font_semibold().pt_1().child("Excluded:"))
        .when(audit.excluded_items.is_empty(), |el| {
            el.child(muted_xs("None excluded.", cx))
        })
        .children(
            audit
                .excluded_items
                .iter()
                .map(|i| muted_xs(format!("• {i}"), cx)),
        ),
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
                        "Thread spend: {}",
                        format_usd_micros(thread.estimated_cost_micros)
                    )
                    .into(),
                ),
                cx,
            )
            .map(|c| {
                let Some(prev) = &thread.cloud_inspector else {
                    return c.child(muted_xs(
                        "No pending cloud folder transmission. Local turns send zero bytes.",
                        cx,
                    ));
                };
                c.child(div().text_xs().font_medium().child(format!(
                    "{} ({})",
                    prev.provider_name, prev.destination_host
                )))
                .child(muted_xs(
                    format!(
                        "Cap: {} · Est: {} · Masked secrets: {}",
                        format_usd_micros(prev.spend_cap_micros),
                        format_usd_micros(prev.estimated_cost_micros),
                        prev.masked_secret_count
                    ),
                    cx,
                ))
                .children(
                    prev.eligible_categories
                        .iter()
                        .map(|cat| div().text_xs().child(format!("Sent: {cat}"))),
                )
                .children(
                    prev.excluded_categories
                        .iter()
                        .map(|cat| muted_xs(format!("Excluded: {cat}"), cx)),
                )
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
                el.child(muted_xs("No completed turns yet.", cx))
            })
            .children(thread.turn_receipts.iter().rev().take(8).map(|r| {
                let model_line = format_receipt_model_line(r);
                let usage_line = format_receipt_usage_line(r);
                let cost_line = r
                    .cost_micros
                    .map(format_usd_micros)
                    .unwrap_or_else(|| "cost unavailable".into());
                let host_suffix = r
                    .served_host
                    .as_deref()
                    .map(|h| format!(" · {h}"))
                    .unwrap_or_default();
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
                            .child(format!("{model_line} · {}", r.timestamp)),
                    )
                    .child(muted_xs(
                        format!(
                            "{}{host_suffix} · {usage_line} · {cost_line}",
                            r.verification_status
                        ),
                        cx,
                    ))
            })),
        )
        .child(
            section_card("details-tool-chronology", "Tool Chronology", None, cx)
                .when(thread.tool_chronology.is_empty(), |el| {
                    el.child(muted_xs("No tool events yet.", cx))
                })
                .children(thread.tool_chronology.iter().rev().take(12).map(|item| {
                    muted_xs(
                        format!("[{}] {}: {}", item.timestamp, item.kind, item.detail),
                        cx,
                    )
                })),
        )
}

fn format_receipt_model_line(r: &TurnReceipt) -> String {
    match (r.requested_model.as_deref(), r.observed_model.as_deref()) {
        (Some(req), Some(obs)) if !obs.eq_ignore_ascii_case(req) => {
            format!("Observed: {obs} (requested: {req})")
        }
        (_, Some(obs)) => format!("Observed: {obs}"),
        (Some(req), None) => format!("Requested: {req}"),
        (None, None) => r.answering_model.clone(),
    }
}

fn format_receipt_usage_line(r: &TurnReceipt) -> String {
    let fmt_opt =
        |v: Option<u64>, pfx: &str| v.map(|n| format!("{pfx}{n}")).unwrap_or_else(|| "—".into());
    match r.usage_kind {
        UsageKind::Observed => {
            format!(
                "Observed {} in / {} out",
                fmt_opt(r.input_tokens, ""),
                fmt_opt(r.output_tokens, "")
            )
        }
        UsageKind::Estimated => {
            format!(
                "Estimated {} in / {} out",
                fmt_opt(r.input_tokens, "~"),
                fmt_opt(r.output_tokens, "~")
            )
        }
        UsageKind::Unavailable => "Usage unavailable".into(),
    }
}

fn render_storage_guest_tab(
    ws: &WorkspaceAgentSnapshot,
    service: &DesktopService,
    cx: &App,
) -> Div {
    let (gs, eg, wc) = (
        &ws.active_gate_store,
        &ws.execution_guest,
        &ws.worker_contract,
    );
    let orphaned = service.chat_list_orphaned_recovery();
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            section_card("details-gatestore-card", "GateStore Storage", None, cx)
                .child(div().text_xs().font_medium().child(gs.backing_label.clone()))
                .child(muted_xs(
                    format!(
                        "Records: {} · Seq: {} · Epoch: {} · Single writer: {}",
                        gs.record_count,
                        gs.last_seq,
                        gs.epoch,
                        if gs.writer_locked { "Locked" } else { "Idle" }
                    ),
                    cx,
                ))
                .child(muted_xs(
                    format!(
                        "RAM: {} / {} · Disk sealed: {}",
                        format_bytes(gs.ram_bytes_used as u64),
                        format_bytes(gs.ram_cap_bytes as u64),
                        format_bytes(gs.disk_bytes_written)
                    ),
                    cx,
                ))
                .when_some(gs.last_error.clone().or_else(|| ws.storage_load_error.clone()), |el, err| {
                    el.child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().danger_foreground)
                            .child(format!("Storage error: {err}")),
                    )
                }),
        )
        .child(
            section_card(
                "details-orphaned-recovery-card",
                format!("Held File Recovery ({})", orphaned.len()),
                Some("Retained from deleted chats with uncertain file outcomes.".into()),
                cx,
            )
            .role(Role::Region)
            .accessibility_id("details-orphaned-recovery-card")
            .aria_label(format!(
                "Held File Recovery ({}). Retained from deleted chats with uncertain file outcomes.",
                orphaned.len()
            ))
            .when(orphaned.is_empty(), |el| {
                el.child(
                    div()
                        .id("details-orphaned-recovery-empty")
                        .role(Role::Label)
                        .aria_label("No held file recovery records.")
                        .child(muted_xs("No held file recovery records.", cx)),
                )
            })
            .children(orphaned.into_iter().enumerate().map(|(ix, rec)| {
                let heading = format!(
                    "{} · {} ({})",
                    rec.operation_id,
                    human_plural(rec.file_count, "file", "files"),
                    if rec.undo { "undo" } else { "apply" }
                );
                let ax_summary = format!("{heading}. Thread: {}. {}", rec.thread_id, rec.summary);
                v_flex()
                    .id(("details-orphaned-recovery-row", ix))
                    .role(Role::Group)
                    .aria_label(ax_summary)
                    .w_full()
                    .min_w_0()
                    .gap_0p5()
                    .p_1p5()
                    .rounded_sm()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_xs().font_medium().child(heading))
                    .child(muted_xs(format!("Thread: {}", rec.thread_id), cx))
                    .child(muted_xs(rec.summary, cx))
            })),
        )
        .child(
            section_card("details-worker-card", "Nanocode Worker Contract", None, cx)
                .child(div().text_xs().child(format!(
                    "Profile: {} · Alias: {} -> {}",
                    wc.profile.as_str(),
                    wc.model_alias.session_alias,
                    middle_truncate(&wc.model_alias.real_model_id, 28)
                )))
                .child(muted_xs(
                    format!(
                        "without_defaults={} · direct_net={} · subtask_depth={} · tools={}",
                        wc.tools_without_defaults,
                        wc.direct_network,
                        wc.max_subtask_depth,
                        wc.allowed_tools.len()
                    ),
                    cx,
                )),
        )
        .child(
            section_card("details-guest-card", "Execution-Only Linux Guest", None, cx)
                .child(div().text_xs().font_medium().child(eg.backend.display_name))
                .child(muted_xs(
                    format!(
                        "3-OS backends: {} · Helper: {} · Initramfs: {}",
                        eg.all_backends_count, eg.backend.helper_binary, eg.backend.initramfs_asset
                    ),
                    cx,
                ))
                .child(muted_xs(
                    format!(
                        "Pack verified: {} · NIC: off · Host shell fallback: never · Destroyed runs: {}",
                        eg.pack.signature_verified, eg.destroyed_sessions_count
                    ),
                    cx,
                ))
                .child(muted_xs(
                    format!(
                        "Sealed VM floors preserved: {} MiB boot / {} MiB idle (Win {} MiB min)",
                        eg.sealed_vm_boot_floor_mib,
                        eg.sealed_vm_idle_floor_mib,
                        eg.windows_min_dynamic_mib
                    ),
                    cx,
                )),
        )
}
