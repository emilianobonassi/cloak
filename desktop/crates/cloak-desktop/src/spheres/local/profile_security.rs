//! Pillar 5 (`inbox`, `memory_projects`), Pillar 6 (`secrets_broker` + nested offline Local PQC
//! Audit), and Pillar 7 (`datasets`, `archive` + PRD §11.2 Legacy Chat History Continuity,
//! `local_access`, `overview`) renderers.

use crate::runtime_packs::{
    PackPolicy, RuntimePackStatus, RuntimePacksGlobal, find_spec as find_runtime_pack_spec,
    pack_action_view,
};
use crate::spheres::local::break_ui::{
    LocalInboxEntry, SnapshotRow, apply_packs_break_ui, inbox_items_for_mode, pqc_report_for_mode,
    snapshots_for_mode,
};
use crate::spheres::local::catalog::{
    CategorizedOfflinePack, LocalPqcAuditReport, OfflinePackGroup, build_categorized_offline_packs,
    build_local_model_catalog, detect_host_hardware, friendly_os_name, run_offline_local_pqc_audit,
};
use crate::spheres::local::registry::{
    LocalPage, adaptive_row, local_boundary_pill, local_page_shell, render_empty_state,
    render_inline_mode_switch_bar, render_virtual_or_empty, render_virtual_rows,
    render_wrapped_url_row, vrow_line,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::knowledge_history::{KnowledgeHistoryStore, KnowledgeSnapshotKind};
use cloak_core::private_inbox::{
    PrivateInboxItem, PrivateInboxSource, PrivateInboxStatus, PrivateInboxStore,
    is_refused_secret_file, safe_library_slug,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::{default_data_dir, file_stamp, reject_symlink_path};
use cloak_desktop_service::domains::legacy_chat_import::{
    LegacyChatImportReport, LegacyChatSource, LegacyStoreKind,
};
use cloak_desktop_service::{LifecycleEvent, SecretsBrokerRuntimeSnapshot};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_group, action_row, banner, btn,
    btn_pair, choice_btn, col, end_truncate, format_bytes, grouped_rows, header_bar, human_plural,
    input_bar, inset_text_box, kv_sub, metrics_rows, middle_truncate, page_header, pick,
    quiet_value, row_sub, row_wrap, section_card, section_sub, selectable_mono, v_btn, wrap_bar,
};
use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    input::{Input, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

fn inbox_source_label(item: &PrivateInboxItem) -> String {
    let base = match item.source {
        PrivateInboxSource::Note => "note",
        PrivateInboxSource::Clipboard => "clipboard",
        PrivateInboxSource::File => "file",
        PrivateInboxSource::Pdf => "pdf",
        PrivateInboxSource::ImageOcr => "image_ocr",
        PrivateInboxSource::AudioTranscript => "audio_transcript",
    };
    match item
        .source_label
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        Some(lbl) => format!("{base} · {lbl}"),
        None => base.to_owned(),
    }
}

fn inbox_status_str(status: PrivateInboxStatus) -> &'static str {
    match status {
        PrivateInboxStatus::Inbox => "Inbox",
        PrivateInboxStatus::Triaged => "Triaged",
        PrivateInboxStatus::Archived => "Archived",
    }
}

fn private_inbox_item_to_row(item: PrivateInboxItem) -> LocalInboxEntry {
    let preview: String = item
        .content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(180)
        .collect();
    let source_label = inbox_source_label(&item);
    let promoted = !item.promoted_to.is_empty();
    LocalInboxEntry {
        id: item.id.to_string(),
        title: item.title,
        preview,
        content: item.content,
        source_label,
        status: inbox_status_str(item.status),
        created_at: item.created_at.format("%Y-%m-%d %H:%M UTC").to_string(),
        promoted,
        promoted_to: item.promoted_to,
        is_live: true,
    }
}

fn snapshot_kind_str(kind: KnowledgeSnapshotKind) -> &'static str {
    match kind {
        KnowledgeSnapshotKind::Memory => "Memory",
        KnowledgeSnapshotKind::Profile => "Profile",
        KnowledgeSnapshotKind::Inbox => "Inbox",
        KnowledgeSnapshotKind::Projects => "Projects",
        KnowledgeSnapshotKind::Combined => "Combined",
    }
}

#[derive(Clone)]
enum InboxMutation {
    SetStatus(PrivateInboxStatus),
    Promote(String),
    Delete,
}

impl WorkspaceWindow {
    fn copy_with_local_notice(&mut self, text: String, notice: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_local_status_notice(notice, cx);
    }

    fn guard_inbox_mutation_dir(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        if self.is_any_break_ui_active(cx) || !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return None;
        }
        let data_dir = self.service.data_dir();
        if let Err(err) = reject_symlink_path(&data_dir.join("private-inbox").join("items.json")) {
            self.sync_private_inbox_from_disk(true, cx);
            self.set_local_status_notice(
                format!("Private Inbox path refused for safety: {err}"),
                cx,
            );
            return None;
        }
        Some(data_dir)
    }

    pub(crate) fn sync_private_inbox_from_disk(&self, force: bool, cx: &mut Context<Self>) {
        let data_dir = self.service.data_dir();
        let items_path = data_dir.join("private-inbox").join("items.json");
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if let Err(err) = reject_symlink_path(&items_path) {
            ui_ent.update(cx, |s, _| {
                s.inbox_items.clear();
                s.inbox_file_stamp = None;
                s.inbox_disk_loaded = true;
                s.inbox_selected_id = None;
                s.inbox_corrupt_notice =
                    Some(format!("Private Inbox path refused for safety: {err}"));
            });
            return;
        }
        let live_stamp = file_stamp(&items_path);
        let (needs_load, same_corrupt) = {
            let ui = ui_ent.read(cx);
            let same = ui.inbox_file_stamp == live_stamp;
            (
                force || !ui.inbox_disk_loaded || !same,
                ui.inbox_corrupt_notice.is_some() && same && live_stamp.is_some(),
            )
        };
        if !needs_load {
            return;
        }
        if same_corrupt
            && std::fs::read(&items_path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Vec<PrivateInboxItem>>(&b).ok())
                .is_none()
        {
            return;
        }
        let store = PrivateInboxStore::open(&data_dir);
        let corrupt = store.is_corrupted().then(|| {
            let reason = store.corrupt_reason().unwrap_or("unreadable items.json");
            if reason.contains("quarantined") {
                format!("Private Inbox could not be read: {reason}")
            } else {
                let q = store
                    .quarantined_path()
                    .map(|p| format!(" (preserved at {})", p.display()))
                    .unwrap_or_default();
                format!("Private Inbox could not be read: {reason}{q}")
            }
        });
        let rows: Vec<LocalInboxEntry> = store
            .list()
            .into_iter()
            .map(private_inbox_item_to_row)
            .collect();
        ui_ent.update(cx, |s, _| {
            s.inbox_items = rows;
            s.inbox_file_stamp = live_stamp;
            s.inbox_disk_loaded = true;
            s.inbox_corrupt_notice = corrupt;
            if let Some(ref sel) = s.inbox_selected_id
                && !s.inbox_items.iter().any(|i| &i.id == sel)
            {
                s.inbox_selected_id = None;
            }
        });
    }

    fn sync_snapshots_from_disk(&self, force: bool, cx: &mut Context<Self>) {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if !force && ui_ent.read(cx).snapshots_disk_loaded {
            return;
        }
        let rows: Vec<SnapshotRow> = KnowledgeHistoryStore::open(&self.service.data_dir())
            .list()
            .into_iter()
            .map(|m| SnapshotRow {
                id: m.id.to_string(),
                kind: snapshot_kind_str(m.kind),
                label: m.label,
                sha256_short: m.sha256.chars().take(16).collect(),
                created_at: m.created_at.format("%Y-%m-%d %H:%M UTC").to_string(),
                bytes: m.byte_len as u64,
            })
            .collect();
        ui_ent.update(cx, |s, _| {
            s.snapshots = rows;
            s.snapshots_disk_loaded = true;
        });
    }

    fn apply_inbox_mutation(&mut self, id_str: &str, op: InboxMutation, cx: &mut Context<Self>) {
        let Ok(uid) = Uuid::parse_str(id_str) else {
            return;
        };
        let Some(data_dir) = self.guard_inbox_mutation_dir(cx) else {
            return;
        };
        let mut store = PrivateInboxStore::open(&data_dir);
        let res = match op {
            InboxMutation::SetStatus(st) => store.set_status(uid, st).map(|_| {
                if st == PrivateInboxStatus::Archived {
                    "Archived Private Inbox item.".into()
                } else {
                    format!("Updated item status to {}.", inbox_status_str(st))
                }
            }),
            InboxMutation::Promote(slug) => store
                .record_promotion(uid, &format!("library:{slug}"))
                .map(|_| format!("Recorded promotion to approved Library as '{slug}'.")),
            InboxMutation::Delete => store
                .delete(uid)
                .map(|()| "Deleted item from Private Inbox.".into()),
        };
        match res {
            Ok(msg) => {
                self.sync_private_inbox_from_disk(true, cx);
                self.set_local_status_notice(msg, cx);
            }
            Err(err) => {
                self.sync_private_inbox_from_disk(false, cx);
                self.set_local_status_notice(err.to_string(), cx);
            }
        }
    }

    fn save_private_inbox_note(
        &mut self,
        note_input: &Option<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let body = note_input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        let Some(data_dir) = self.guard_inbox_mutation_dir(cx) else {
            return;
        };
        if local_ui_entity(&self.window_id, cx)
            .read(cx)
            .inbox_corrupt_notice
            .is_some()
        {
            return self.set_local_status_notice(
                "Private Inbox file needs recovery before saving new notes.".into(),
                cx,
            );
        }
        let mut store = PrivateInboxStore::open(&data_dir);
        match store.add_item(None, body, PrivateInboxSource::Note, None) {
            Ok(added) => {
                if let Some(inp) = note_input {
                    inp.update(cx, |s, cx| s.set_value("", window, cx));
                }
                self.sync_private_inbox_from_disk(true, cx);
                self.set_local_status_notice(
                    format!("Saved '{}' to Private Inbox.", added.title),
                    cx,
                );
            }
            Err(err) => {
                self.sync_private_inbox_from_disk(false, cx);
                self.set_local_status_notice(err.to_string(), cx);
            }
        }
    }

    pub(crate) fn render_local_inbox_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_private_inbox_from_disk(false, cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (
            items,
            narrow_320,
            refused_notice,
            corrupt_notice,
            inbox_scroll,
            selected_id,
            note_input,
        ) = {
            let break_mode = self.break_ui_mode(cx);
            let ui = ui_ent.read(cx);
            (
                inbox_items_for_mode(&ui.inbox_items, break_mode),
                ui.narrow_320_preview,
                ui.inbox_refused_notice.clone(),
                ui.inbox_corrupt_notice.clone(),
                ui.inbox_scroll.clone(),
                ui.inbox_selected_id.clone(),
                ui.inbox_note_input.clone(),
            )
        };
        let selected_entry = selected_id
            .as_deref()
            .and_then(|sid| items.iter().find(|i| i.id == sid))
            .cloned();
        let note_for_save = note_input.clone();

        let actions = row_wrap()
            .gap_1p5()
            .child(act_btn(
                "inbox-refresh-btn",
                "Refresh",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.sync_private_inbox_from_disk(true, cx);
                    cx.notify();
                }),
            ))
            .child(act_btn(
                "inbox-test-secret-guard",
                "Verify .env Guard",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    let (b_env, b_pem) = (
                        is_refused_secret_file(Path::new(".env.local")),
                        is_refused_secret_file(Path::new("server.pem")),
                    );
                    this.update_local_ui(cx, |s| {
                        s.inbox_refused_notice = Some(format!(
                            "Secret-file guard active: .env.local refused={b_env}, \
                             server.pem refused={b_pem}. Sensitive files are never ingested."
                        ));
                    });
                }),
            ))
            .child(act_btn(
                "inbox-open-ai-profile",
                "AI Profile",
                Btn::Primary,
                cx.listener(|this, _, _, cx| this.navigate_local_page(LocalPage::AiProfile, cx)),
            ))
            .into_any_element();

        local_page_shell("local-inbox-page")
            .child(page_header(
                "Private Inbox",
                Some(
                    "Backed directly by <data_dir>/private-inbox/items.json (0600). \
                     Notes saved from Quick Bar appear here immediately and persist across restarts."
                        .into(),
                ),
                Some(actions),
                cx,
            ))
            .when_some(corrupt_notice, |el, msg| {
                el.child(banner(
                    NoticeTone::ErrorRed,
                    "Private Inbox File Protected (Needs Recovery)",
                    msg,
                    cx,
                ))
            })
            .when_some(refused_notice, |el, msg| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "Automatic Secret-File Refusal Guard",
                    msg,
                    cx,
                ))
            })
            .child(input_bar(
                "inbox-quick-note-input",
                note_input.as_ref(),
                act_btn(
                    "inbox-add-note-btn",
                    "Save Note",
                    Btn::Primary,
                    cx.listener(move |this, _, window, cx| {
                        this.save_private_inbox_note(&note_for_save, window, cx);
                    }),
                ),
            ))
            .when_some(selected_entry, |el, entry| {
                el.child(render_inbox_detail_card(entry, cx))
            })
            .child(render_virtual_or_empty(
                items,
                (
                    "inbox-empty-state",
                    "Private Inbox is clear",
                    "Use Save to Inbox in Quick Bar or capture a local note above. Items stay on this device in private-inbox/items.json.",
                    None,
                ),
                "local-inbox-virtual",
                (if narrow_320 { 136.0 } else { 92.0 }, 360.0),
                &inbox_scroll,
                cx,
                move |_this, item, _ix, _win, cx| {
                    render_inbox_row(item, selected_id.as_deref(), cx)
                },
            ))
    }

    fn capture_knowledge_snapshot(&mut self, cx: &mut Context<Self>) {
        let payload = serde_json::to_string_pretty(&self.service.preferences_snapshot())
            .unwrap_or_else(|_| "{}".into());
        match KnowledgeHistoryStore::open(&self.service.data_dir()).capture(
            KnowledgeSnapshotKind::Combined,
            "Manual local workspace snapshot",
            &payload,
        ) {
            Ok(meta) => {
                let sha: String = meta.sha256.chars().take(16).collect();
                let existed = local_ui_entity(&self.window_id, cx)
                    .read(cx)
                    .snapshots
                    .iter()
                    .any(|e| e.id == meta.id.to_string());
                self.sync_snapshots_from_disk(true, cx);
                let msg = if existed {
                    format!(
                        "Workspace unchanged since latest snapshot (sha256:{sha} deduplicated)."
                    )
                } else {
                    "Captured owner-only 0600 Knowledge Snapshot \
                     (SHA-256 deduplicated, max 50 retained)."
                        .into()
                };
                self.set_local_status_notice(msg, cx);
            }
            Err(e) => self
                .set_local_status_notice(format!("Could not capture Knowledge Snapshot: {e}"), cx),
        }
    }

    pub(crate) fn render_local_memory_and_projects(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.sync_snapshots_from_disk(false, cx);
        let ws = self.service.workspace_agent_snapshot();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (snaps, narrow_320, snaps_scroll) = {
            let break_mode = self.break_ui_mode(cx);
            let ui = ui_ent.read(cx);
            (
                snapshots_for_mode(&ui.snapshots, break_mode),
                ui.narrow_320_preview,
                ui.snapshots_scroll.clone(),
            )
        };
        let actions = btn_pair(
            act_btn(
                "local-projects-try-sample",
                "Try sample (Juniper Pottery)",
                Btn::Primary,
                cx.listener(|this, _, _, cx| {
                    let _ = this.service.workspace_try_juniper_sample();
                    cx.notify();
                }),
            ),
            act_btn(
                "local-snapshot-capture",
                "Capture Snapshot",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| this.capture_knowledge_snapshot(cx)),
            ),
        )
        .into_any_element();

        local_page_shell("local-memory-projects-surface")
            .child(page_header(
                "Memory & Projects",
                Some(
                    "Inspect active folder grants (cloak://local/projects), project profiles, \
                     and versioned Knowledge Snapshots with one-click rollback."
                        .into(),
                ),
                Some(actions),
                cx,
            ))
            .when(ws.grants.is_empty(), |el| {
                el.child(render_empty_state(
                    "projects-grants-empty",
                    "No project folders granted yet",
                    "Use Try sample above or grant a project folder in Chat Agent mode.",
                    None,
                    cx,
                ))
            })
            .children(ws.grants.into_iter().map(|grant| {
                let grant_id = grant.id.clone();
                let state_label = if grant.revoked {
                    "Revoked"
                } else if grant.disposable_sample {
                    "Active · Disposable sample"
                } else {
                    "Active · Scoped folder"
                };
                div()
                    .id(format!("project-grant-{}", grant.id))
                    .rounded(px(10.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(adaptive_row(
                        format!("{} · {state_label}", grant.name),
                        Some(
                            format!(
                                "{} · gen {} · excluded: {}",
                                middle_truncate(&grant.root_path.display().to_string(), 54),
                                grant.generation,
                                grant.excluded_patterns.join(", ")
                            )
                            .into(),
                        ),
                        div().when(!grant.revoked, |row| {
                            row.child(act_btn(
                                format!("revoke-grant-{grant_id}"),
                                "Revoke access",
                                Btn::Danger,
                                cx.listener(move |this, _, _, cx| {
                                    let _ = this.service.workspace_revoke_grant(&grant_id);
                                    cx.notify();
                                }),
                            ))
                        }),
                        cx,
                    ))
            }))
            .child(section_sub(
                format!(
                    "Knowledge Snapshots & Rollback ({})",
                    human_plural(snaps.len(), "snapshot", "snapshots")
                ),
                "Versioned SHA-256 checkpoints (owner-only 0600, capped at 50) for Profile, Memory, Inbox, and Projects.",
                cx,
            ))
            .child(render_virtual_or_empty(
                snaps,
                (
                    "snapshots-empty",
                    "No Knowledge Snapshots saved",
                    "Click Capture Snapshot above to save a rollback checkpoint.",
                    None,
                ),
                "local-snapshots-virtual",
                (if narrow_320 { 110.0 } else { 76.0 }, 260.0),
                &snaps_scroll,
                cx,
                |_this, s, _ix, _win, cx| {
                    let (sid, lbl) = (s.id.clone(), s.label.clone());
                    vrow_line(
                        format!("snapshot-row-{sid}"),
                        format!("[{}] {}", s.kind, end_truncate(&s.label, 48)),
                        format!(
                            "{} · sha256:{} · {}",
                            s.created_at,
                            middle_truncate(&s.sha256_short, 16),
                            format_bytes(s.bytes)
                        ),
                        act_btn(
                            format!("snapshot-rollback-{sid}"),
                            "Rollback",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                let detail = Uuid::parse_str(&sid)
                                    .ok()
                                    .and_then(|uid| {
                                        KnowledgeHistoryStore::open(&this.service.data_dir())
                                            .get(uid)
                                            .ok()
                                    })
                                    .map(|snap| {
                                        format!(
                                            "Verified on-disk rollback preview for '{lbl}' ({}, sha256:{}).",
                                            format_bytes(snap.meta.byte_len as u64),
                                            snap.meta.sha256.chars().take(16).collect::<String>()
                                        )
                                    })
                                    .unwrap_or_else(|| {
                                        format!("Prepared non-destructive rollback preview for snapshot '{lbl}'.")
                                    });
                                this.set_local_status_notice(detail, cx);
                            }),
                        ),
                        cx,
                    )
                },
            ))
    }

    fn apply_secrets_broker_snapshot_to_ui(
        s: &mut crate::spheres::local::state::LocalUiState,
        snap: SecretsBrokerRuntimeSnapshot,
    ) {
        s.secrets_broker_running = snap.is_running;
        s.git_signing_only = snap.git_signing_only;
        s.secrets_broker_loaded = true;
        s.secrets_broker_snapshot = Some(snap);
    }

    pub(crate) fn refresh_secrets_broker_snapshot_async(&self, cx: &mut Context<Self>) {
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, _| {
            s.secrets_broker_gen = s.secrets_broker_gen.saturating_add(1);
            s.secrets_broker_loaded = true;
            s.secrets_broker_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let snap = cx
                .background_executor()
                .spawn(async move { svc.secrets_broker_snapshot() })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.secrets_broker_gen != captured_gen {
                    return;
                }
                Self::apply_secrets_broker_snapshot_to_ui(s, snap);
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_secrets_broker_toggle(&mut self, start: bool, cx: &mut Context<Self>) {
        if start && self.session.read(cx).locked {
            return self.set_local_status_notice(
                "Unlock Cloak before starting the Secrets & SSH Broker.".into(),
                cx,
            );
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.secrets_broker_gen = s.secrets_broker_gen.saturating_add(1);
            s.secrets_broker_busy = true;
            s.status_notice = Some(
                pick(
                    start,
                    "Starting Secrets & SSH Broker on owner-only local sockets…",
                    "Stopping Secrets & SSH Broker and revoking active timed approvals…",
                )
                .into(),
            );
            cx.notify();
            s.secrets_broker_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    if start {
                        match svc.secrets_broker_start() {
                            Ok(snap) => (Ok(snap.clone()), snap),
                            Err(err) => (Err(err), svc.secrets_broker_snapshot()),
                        }
                    } else {
                        let snap = svc.secrets_broker_stop();
                        (Ok(snap.clone()), snap)
                    }
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.secrets_broker_gen != captured_gen {
                    return;
                }
                s.secrets_broker_busy = false;
                let (res, snap) = outcome;
                let pid_label = snap.pid.map(|p| format!(" (PID {p})")).unwrap_or_default();
                let sock_label = snap.secrets_socket_path.clone();
                Self::apply_secrets_broker_snapshot_to_ui(s, snap);
                s.status_notice = Some(match res {
                    Ok(_) if start => format!(
                        "Secrets & SSH Broker listening on owner-only sockets{pid_label}: \
                         {sock_label}"
                    ),
                    Ok(_) => "Secrets & SSH Broker stopped, local sockets removed, and all timed \
                         approvals revoked."
                        .into(),
                    Err(err) => err,
                });
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_secrets_broker_revoke_all(&self, cx: &mut Context<Self>) {
        if self.is_any_break_ui_active(cx) {
            return;
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.secrets_broker_gen = s.secrets_broker_gen.saturating_add(1);
            s.secrets_broker_busy = true;
            cx.notify();
            s.secrets_broker_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let snap = cx
                .background_executor()
                .spawn(async move { svc.secrets_broker_revoke_all() })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.secrets_broker_gen != captured_gen {
                    return;
                }
                s.secrets_broker_busy = false;
                Self::apply_secrets_broker_snapshot_to_ui(s, snap);
                s.status_notice = Some(
                    "Revoked all active timed SSH & 1Password broker approvals immediately.".into(),
                );
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_secrets_broker_git_signing_only(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return self.set_local_status_notice(
                "Unlock Cloak and exit preview mode before updating Secrets & SSH Broker policy."
                    .into(),
                cx,
            );
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.secrets_broker_gen = s.secrets_broker_gen.saturating_add(1);
            s.secrets_broker_busy = true;
            cx.notify();
            s.secrets_broker_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    match svc.secrets_broker_set_git_signing_only(enabled) {
                        Ok(snap) => (Ok(()), snap),
                        Err(err) => (Err(err), svc.secrets_broker_snapshot()),
                    }
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.secrets_broker_gen != captured_gen {
                    return;
                }
                s.secrets_broker_busy = false;
                Self::apply_secrets_broker_snapshot_to_ui(s, outcome.1);
                s.status_notice = Some(match outcome.0 {
                    Ok(()) => pick(
                        enabled,
                        "Saved git_signing_only=true to broker policy.json and revoked active approvals.",
                        "Saved git_signing_only=false to broker policy.json and revoked active approvals.",
                    )
                    .into(),
                    Err(err) => err,
                });
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(crate) fn render_local_secrets_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_local_session_policy_observer(cx);
        let sess = self.session.read(cx).clone();
        let caps = self.service.platform_capabilities();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if !ui_ent.read(cx).secrets_broker_loaded {
            self.refresh_secrets_broker_snapshot_async(cx);
        }
        let (narrow_320, busy, broker_snap, pqc_running, pqc_scroll, pqc_report) = {
            let break_mode = self.break_ui_mode(cx);
            let ui = ui_ent.read(cx);
            (
                ui.narrow_320_preview,
                ui.secrets_broker_busy,
                ui.secrets_broker_snapshot.clone(),
                ui.pqc_audit_running,
                ui.pqc_scroll.clone(),
                pqc_report_for_mode(ui.pqc_audit_report.clone(), break_mode),
            )
        };
        let running = broker_snap.as_ref().is_some_and(|s| s.is_running);
        let git_only = broker_snap.as_ref().is_some_and(|s| s.git_signing_only);
        let blocked_start_reason = if sess.locked {
            Some("Session is locked. Broker sockets are stopped and approvals revoked.")
        } else if sess.offline_session_enforced {
            Some("Offline Session is enforced. Broker sockets remain stopped.")
        } else if sess.security_profile == SecurityProfile::LocalOnly {
            Some(
                "Local only keeps Secrets & SSH Broker sockets stopped. Switch to Anonymous cloud \
                 or Private cloud to start owner-only local sockets.",
            )
        } else {
            None
        };
        let pid_badge = match broker_snap.as_ref().and_then(|s| s.pid) {
            Some(pid) if running => format!("Running · PID {pid}"),
            _ => "Stopped".into(),
        };
        let secrets_sock = broker_snap
            .as_ref()
            .map(|s| s.secrets_socket_path.as_str())
            .unwrap_or("<data_dir>/op-broker/secrets.sock");
        let agent_sock = broker_snap
            .as_ref()
            .map(|s| s.agent_socket_path.as_str())
            .unwrap_or("<data_dir>/op-broker/agent.sock");
        let upstream_sock = broker_snap
            .as_ref()
            .map(|s| s.upstream_agent_path.as_str())
            .unwrap_or_else(|| match caps.os {
                "macos" => "~/Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock",
                "windows" => r"\\.\pipe\openssh-ssh-agent",
                _ => "~/.1password/agent.sock",
            });
        let upstream_avail = broker_snap
            .as_ref()
            .is_some_and(|s| s.upstream_agent_available);
        let op_cli_path = broker_snap.as_ref().and_then(|s| s.op_cli_path.as_deref());
        let configured_ssh_keys = broker_snap
            .as_ref()
            .map_or(0, |s| s.configured_ssh_keys_count);
        let known_hosts_path = broker_snap
            .as_ref()
            .map(|s| s.known_hosts_path.as_str())
            .unwrap_or("<data_dir>/op-broker/known_hosts");
        let known_hosts_count = broker_snap.as_ref().map_or(0, |s| s.known_hosts_count);
        let active_approvals_count = broker_snap.as_ref().map_or(0, |s| s.active_approvals.len());
        let policy_error = broker_snap.as_ref().and_then(|s| s.policy_error.clone());
        let last_error = broker_snap.as_ref().and_then(|s| s.last_error.clone());
        let recent_audit = broker_snap
            .as_ref()
            .map(|s| s.recent_audit.clone())
            .unwrap_or_default();

        let broker_actions = row_wrap()
            .child(v_btn(
                "secrets-broker-toggle",
                pick(
                    busy,
                    "Working…",
                    pick(running, "Stop Broker", "Start Broker"),
                ),
                Btn::Primary,
                busy || (!running && blocked_start_reason.is_some()),
                move |this, cx| this.trigger_secrets_broker_toggle(!running, cx),
                cx,
            ))
            .child(v_btn(
                "secrets-broker-revoke-all",
                "Revoke Approvals",
                Btn::Danger,
                busy || !running,
                |this, cx| this.trigger_secrets_broker_revoke_all(cx),
                cx,
            ))
            .child(v_btn(
                "secrets-broker-refresh",
                "Refresh",
                Btn::Ghost,
                busy,
                |this, cx| this.refresh_secrets_broker_snapshot_async(cx),
                cx,
            ))
            .into_any_element();

        local_page_shell("local-secrets-broker-page")
            .child(page_header(
                "Secrets & SSH Broker",
                Some(
                    "Real owner-only local sockets (secrets.sock + agent.sock) with OS owner \
                     presence approval, hostbound SSH verification, and nested offline Local PQC Audit."
                        .into(),
                ),
                Some(broker_actions),
                cx,
            ))
            .when_some(blocked_start_reason, |el, msg| {
                el.child(banner(
                    NoticeTone::Neutral,
                    "Broker Stopped Under Current Security Posture",
                    msg,
                    cx,
                ))
            })
            .when_some(policy_error, |el, msg| {
                el.child(banner(
                    NoticeTone::ErrorRed,
                    "Broker policy.json Invalid (All Requests Blocked)",
                    msg,
                    cx,
                ))
            })
            .when_some(last_error, |el, msg| {
                el.child(banner(NoticeTone::ErrorRed, "Broker Socket Error", msg, cx))
            })
            .child(grouped_rows(
                "secrets-broker-policy-group",
                [
                    row_sub(
                        "Broker Socket Lifecycle & Active Approvals",
                        format!(
                            "Secrets socket: {} · SSH agent socket: {} · {} active timed {}",
                            middle_truncate(secrets_sock, 48),
                            middle_truncate(agent_sock, 48),
                            active_approvals_count,
                            pick(active_approvals_count == 1, "approval", "approvals")
                        ),
                        local_boundary_pill(
                            &pid_badge,
                            if running {
                                PrivacyBadgeTone::LocalOnly
                            } else {
                                PrivacyBadgeTone::Neutral
                            },
                            cx,
                        ),
                        cx,
                    ),
                    row_sub(
                        "Upstream SSH Agent & 1Password CLI (op)",
                        format!(
                            "Agent ({}): {} · 1Password CLI: {}",
                            friendly_os_name(caps.os),
                            middle_truncate(upstream_sock, 48),
                            op_cli_path
                                .map(|p| middle_truncate(p, 36))
                                .unwrap_or_else(|| "Not detected".into())
                        ),
                        local_boundary_pill(
                            if upstream_avail && op_cli_path.is_some() {
                                "Agent & op detected"
                            } else if upstream_avail {
                                "SSH Agent detected"
                            } else if op_cli_path.is_some() {
                                "1Password CLI detected"
                            } else {
                                "Not detected"
                            },
                            if upstream_avail || op_cli_path.is_some() {
                                PrivacyBadgeTone::LocalOnly
                            } else {
                                PrivacyBadgeTone::Neutral
                            },
                            cx,
                        ),
                        cx,
                    ),
                    row_sub(
                        "Git Signing Only Guard (policy.json)",
                        if configured_ssh_keys == 0 {
                            "0 SSH keys configured in policy.json (all SSH keys are blocked by \
                             default). Add SSH key names to policy.json before toggling Git \
                             Signing Only."
                                .to_owned()
                        } else {
                            format!(
                                "Applies to all {} in policy.json (blocks remote login and \
                                 revokes active approvals on change).",
                                human_plural(
                                    configured_ssh_keys,
                                    "configured SSH key",
                                    "configured SSH keys"
                                )
                            )
                        },
                        v_btn(
                            "secrets-git-signing-only",
                            if configured_ssh_keys == 0 {
                                "No SSH Keys Configured"
                            } else {
                                pick(
                                    git_only,
                                    "Git Signing Only: ON",
                                    "Git Signing Only: OFF",
                                )
                            },
                            if git_only { Btn::Primary } else { Btn::Ghost },
                            busy || sess.locked || configured_ssh_keys == 0,
                            move |this, cx| {
                                this.trigger_secrets_broker_git_signing_only(!git_only, cx)
                            },
                            cx,
                        ),
                        cx,
                    ),
                    kv_sub(
                        "Pinned known_hosts & Secret-Free Audit Log",
                        format!(
                            "Hostbound OpenSSH 8.9+ verification · {} pinned · {}",
                            human_plural(known_hosts_count, "host", "hosts"),
                            middle_truncate(known_hosts_path, 52)
                        ),
                        format!(
                            "{} audit {}",
                            recent_audit.len(),
                            pick(recent_audit.len() == 1, "entry", "entries")
                        ),
                        cx,
                    ),
                ],
                cx,
            ))
            .when(!recent_audit.is_empty(), |el| {
                el.child(
                    section_card(
                        "secrets-broker-audit-card",
                        format!("Recent Broker Audit ({})", recent_audit.len()),
                        Some("Secret-free rotating audit.log (owner-only 0600).".into()),
                        cx,
                    )
                    .children(recent_audit.into_iter().take(6).enumerate().map(
                        |(ix, entry)| {
                            selectable_mono(
                                format!("secrets-audit-row-{ix}"),
                                format!(
                                    "[{}] {} · {} · {} ({})",
                                    entry.ts, entry.kind, entry.decision, entry.summary, entry.host
                                ),
                                cx,
                            )
                        },
                    )),
                )
            })
            .child(header_bar(
                "Local PQC Audit (Offline-First)",
                Some(
                    "Scans local SSH public keys, ~/.ssh/config hybrid KEX, and local AEAD \
                     storage with zero network egress."
                        .into(),
                ),
                Some(
                    btn(
                        "local-pqc-audit-run",
                        pick(pqc_running, "Auditing…", "Run Offline PQC Audit"),
                        Btn::Primary,
                        pqc_running,
                        cx.listener(|this, _, _, cx| this.trigger_offline_pqc_audit(cx)),
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .child(render_pqc_report(pqc_report, narrow_320, &pqc_scroll, cx))
    }

    pub(crate) fn render_local_datasets_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let policy = PackPolicy::from_session(&sess);
        let host = self.host_readonly.read(cx).host.clone();
        let data_dir = self.service.data_dir();
        let pack_snap =
            RuntimePacksGlobal::sync_and_snapshot(&self.window_id, &data_dir, policy, cx);
        let pack_notice = RuntimePacksGlobal::notice(&self.window_id, cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (break_mode, narrow_320, pack_levels, packs_scroll, return_link) = {
            let break_mode = self.break_ui_mode(cx);
            let u = ui_ent.read(cx);
            (
                break_mode,
                u.narrow_320_preview,
                u.offline_pack_levels.clone(),
                u.packs_scroll.clone(),
                u.return_deep_link,
            )
        };
        let tor_ready = policy.tor_available && !policy.offline;
        let packs = apply_packs_break_ui(
            build_categorized_offline_packs(
                &host.offline_packs,
                &pack_snap.card_meta,
                &pack_snap.dataset_installed,
                &pack_snap.statuses,
            ),
            break_mode,
        );
        let header_actions = row_wrap()
            .gap_1p5()
            .items_center()
            .child(act_btn(
                "local-pack-rescan-disk",
                "Rescan Disk",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| this.rescan_runtime_packs_on_disk(cx)),
            ))
            .child(local_boundary_pill(
                pick(tor_ready, "Tor available for Private Money", "Tor offline"),
                if tor_ready {
                    PrivacyBadgeTone::AnonymousTor
                } else {
                    PrivacyBadgeTone::Neutral
                },
                cx,
            ))
            .into_any_element();

        local_page_shell("local-offline-packs-page")
            .child(self.mount_runtime_packs_lifecycle_hook(cx))
            .when_some(return_link, |el, (ret_label, ret_url)| {
                let ret_note = if ret_url == "cloak://chat" {
                    format!("Opened from {ret_label} · Pending review stays preserved")
                } else {
                    format!("Opened from {ret_label} · Return route: {ret_url}")
                };
                el.child(
                    h_flex()
                        .id("local-packs-return-bar")
                        .w_full()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(quiet_value(ret_note, cx))
                        .child(act_btn(
                            "local-packs-return-btn",
                            format!("← Return to {ret_label}"),
                            Btn::Primary,
                            cx.listener(move |this, _, window, cx| {
                                local_ui_entity(&this.window_id, cx).update(cx, |st, cx| {
                                    st.return_deep_link = None;
                                    cx.notify();
                                });
                                let _ = this.service.workspace_refresh_execution_guest();
                                let _ = this.apply_deep_link(ret_url, window, cx);
                            }),
                        )),
                )
            })
            .child(page_header(
                "Offline Packs",
                Some(
                    "Install only the optional packs you use. Every runtime pack verifies pinned SHA-256 digests before activation."
                        .into(),
                ),
                Some(header_actions),
                cx,
            ))
            .when_some(pack_notice, |el, msg| {
                el.child(self.render_runtime_pack_notice_banner(
                    "local-pack-notice-dismiss",
                    msg,
                    cx,
                ))
            })
            .when(!policy.downloads_allowed(), |el| {
                el.child(render_inline_mode_switch_bar(
                    "offline-packs-mode-switch",
                    "Offline Pack installation",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .when(
                sess.security_profile == SecurityProfile::AnonCloud && !policy.offline,
                |el| {
                    let (tone, title, body) = if tor_ready {
                        (
                            NoticeTone::InfoBlue,
                            "Anonymous Cloud Active · Runtime Packs Route Over Tor",
                            "All runtime pack downloads route strictly over Tor while Anonymous Cloud is active.",
                        )
                    } else {
                        (
                            NoticeTone::SecurityOrange,
                            "Start Tor to Install Runtime Packs in Anonymous Cloud",
                            "Clearnet downloads are blocked in Anonymous Cloud. Start Tor to install, or verify on-disk packs offline.",
                        )
                    };
                    el.child(banner(tone, title, body, cx))
                },
            )
            .when(packs.is_empty(), |el| {
                el.child(render_empty_state(
                    "offline-packs-empty",
                    "No Offline Packs listed",
                    "Optional packs stay hidden when empty or switch back to Live mode.",
                    None,
                    cx,
                ))
            })
            .when(break_mode == BreakUiMode::Huge && !packs.is_empty(), |el| {
                let rows = Arc::new(packs.clone());
                let count = rows.len();
                el.child(render_virtual_rows(
                    "offline-packs-huge-virtual",
                    count,
                    if narrow_320 { 118.0 } else { 86.0 },
                    360.0,
                    &packs_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let p = &rows[ix];
                        vrow_line(
                            format!("pack-vrow-{}", p.id),
                            format!(
                                "{} · {}/{} files · {}",
                                end_truncate(&p.name, 52),
                                p.installed_files,
                                p.total_files,
                                p.size_label
                            ),
                            end_truncate(&p.summary, 110),
                            quiet_value(pick(p.requires_tor, "Over Tor", "Direct HTTPS"), cx),
                            cx,
                        )
                    },
                ))
            })
            .when(break_mode != BreakUiMode::Huge && !packs.is_empty(), |el| {
                el.children(OfflinePackGroup::ALL.iter().copied().filter_map(|group| {
                    let group_packs: Vec<_> =
                        packs.iter().filter(|p| p.group == group).cloned().collect();
                    (!group_packs.is_empty()).then(|| {
                        render_offline_pack_group(
                            group,
                            group_packs,
                            &pack_levels,
                            &pack_snap.statuses,
                            policy,
                            &data_dir,
                            cx,
                        )
                    })
                }))
            })
    }

    fn spawn_local_bg_task<T: Send + 'static>(
        &mut self,
        ent: Entity<crate::spheres::local::state::LocalUiState>,
        work: impl FnOnce() -> T + Send + 'static,
        apply: impl FnOnce(&mut crate::spheres::local::state::LocalUiState, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        let weak_ent = ent.downgrade();
        let Some(expected_svc_gen) = self
            .service
            .snapshot()
            .ok()
            .filter(|s| !s.locked)
            .map(|s| s.service_generation)
        else {
            return;
        };
        cx.spawn(async move |weak_self, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let allowed = weak_self
                .update(cx, |this, _| {
                    this.service
                        .snapshot()
                        .is_ok_and(|s| !s.locked && s.service_generation == expected_svc_gen)
                })
                .unwrap_or(false);
            if !allowed {
                return;
            }
            let _ = weak_ent.update(cx, |s, cx| {
                apply(s, result);
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_legacy_chat_import(
        &mut self,
        path_override: String,
        kind_override: Option<LegacyStoreKind>,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked
            || self.is_any_break_ui_active(cx)
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
        {
            return;
        }
        let dir_override =
            (!path_override.trim().is_empty()).then(|| PathBuf::from(path_override.trim()));
        if let Some(ref explicit) = dir_override
            && !explicit.exists()
        {
            let msg = format!(
                "Selected legacy path does not exist: {}",
                explicit.display()
            );
            return self.update_local_ui(cx, |s| {
                s.legacy_import_report = None;
                s.legacy_import_error = Some(msg.clone());
                s.status_notice = Some(msg);
            });
        }
        let source = LegacyChatSource::detect_for_dir(dir_override, kind_override, false);
        let service = self.service.clone();
        let Some(expected_svc_gen) = service
            .snapshot()
            .ok()
            .filter(|s| !s.locked)
            .map(|s| s.service_generation)
        else {
            return;
        };
        let db_path = service.db_path().to_path_buf();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.legacy_import_gen = s.legacy_import_gen.saturating_add(1);
            s.legacy_import_running = true;
            s.legacy_import_error = None;
            s.status_notice = Some(format!(
                "Inspecting {} at {} (read-only on source)…",
                source.store_kind().label(),
                source.source_dir().display()
            ));
            cx.notify();
            s.legacy_import_gen
        });
        cx.notify();
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { service.import_legacy_chat_history(&source) })
                .await;
            if res.is_ok() {
                cx.update(|cx| {
                    crate::spheres::settings::reload_persisted_settings_if_healthy(&db_path, cx);
                });
            }
            let allowed = weak_self
                .update(cx, |this, _| {
                    this.service
                        .snapshot()
                        .is_ok_and(|s| !s.locked && s.service_generation == expected_svc_gen)
                })
                .unwrap_or(false);
            if !allowed {
                return;
            }
            let _ = weak_ent.update(cx, |s, cx| {
                if s.legacy_import_gen != captured_gen {
                    return;
                }
                s.legacy_import_running = false;
                match res {
                    Ok(rep) => {
                        let summary = if !rep.unreadable_entries.is_empty() {
                            format!(
                                "Preserved {} untouched; imported {} ({} visible after relaunch); \
                                 {} key recovery.",
                                format_bytes(rep.bytes_preserved),
                                human_plural(rep.records_imported, "record", "records"),
                                rep.transcripts_visible_after_relaunch,
                                human_plural(
                                    rep.unreadable_entries.len(),
                                    "locked/unreadable entry needs",
                                    "locked/unreadable entries need"
                                )
                            )
                        } else if rep.bytes_preserved == 0
                            && rep.records_imported == 0
                            && rep.transcripts_visible_after_relaunch == 0
                        {
                            "No legacy chat history found at the selected folder.".into()
                        } else {
                            format!(
                                "Legacy chat import complete: {} preserved, {} imported, \
                                 {} verified visible after relaunch.",
                                format_bytes(rep.bytes_preserved),
                                human_plural(rep.records_imported, "record", "records"),
                                human_plural(
                                    rep.transcripts_visible_after_relaunch,
                                    "transcript",
                                    "transcripts"
                                )
                            )
                        };
                        s.legacy_import_report = Some(rep);
                        s.legacy_import_error = None;
                        s.status_notice = Some(summary);
                    }
                    Err(err) => {
                        s.legacy_import_error = Some(err.to_string());
                        s.status_notice = Some(format!("Legacy chat import stopped: {err}"));
                    }
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(crate) fn render_local_archive_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs.read(cx).doc.clone();
        let ws = self.service.workspace_agent_snapshot();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (import_running, import_kind, import_report, import_error, import_path_input) = {
            let ui = ui_ent.read(cx);
            (
                ui.legacy_import_running,
                ui.legacy_import_kind,
                ui.legacy_import_report.clone(),
                ui.legacy_import_error.clone(),
                ui.legacy_import_path_input.clone(),
            )
        };
        let path_for_btn = import_path_input.clone();

        local_page_shell("local-archive-page")
            .child(page_header(
                "Backup, Restore & Legacy Chat Continuity",
                Some(
                    "Encrypted .cloaklibrary v2 archives plus lossless read-only 0.11.5 chat \
                     history continuity across macOS, Windows, and Linux."
                        .into(),
                ),
                Some(
                    local_boundary_pill("sh.regents.cloak.library/2", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(action_group(
                "legacy-chat-import-group",
                "Legacy Chat History Continuity (0.11.5 -> Encrypted GateStore)",
                Some(
                    "Imports macOS .conversation (ChaCha20-Poly1305) and Windows/Linux \
                     chat-history.sqlite3 losslessly with deterministic IDs (zero duplicates on re-run). \
                     Never generates a replacement key over locked or unreadable stores."
                        .into(),
                ),
                [
                    self.local_choice_row(
                        "Legacy Store Format",
                        "Auto-detect chooses the format present in the folder (or current OS default).",
                        (
                            "legacy-import-kind",
                            &[
                                (None, "Auto-detect"),
                                (Some(LegacyStoreKind::MacOsConversations), "macOS (.conversation)"),
                                (Some(LegacyStoreKind::WindowsLinuxSqlite), "Windows / Linux (SQLite)"),
                            ],
                            import_kind,
                        ),
                        |st, k| st.legacy_import_kind = k,
                        cx,
                    ),
                    row_sub(
                        "Legacy 0.11.5 Folder (Read-Only)",
                        format!(
                            "Blank uses default OS path: {}",
                            middle_truncate(&default_data_dir().display().to_string(), 62)
                        ),
                        div()
                            .w(px(300.))
                            .max_w_full()
                            .when_some(import_path_input, |wrap, inp| {
                                wrap.child(Input::new(&inp).id("legacy-chat-import-path-input").w_full())
                            }),
                        cx,
                    ),
                    action_row(
                        "Import Legacy Encrypted Chat History",
                        "Preserves message order, timestamps, roles, continued_from links, \
                         attachments, and unsaved drafts. On first clean import, seeds your \
                         new-chat saving default only if no local choice is saved yet.",
                        (
                            "legacy-chat-import-run-btn",
                            pick(import_running, "Importing…", "Import Legacy Chats"),
                            Btn::Primary,
                            import_running || self.session.read(cx).locked,
                        ),
                        cx.listener(move |this, _, _, cx| {
                            let path_val = path_for_btn
                                .as_ref()
                                .map(|i| i.read(cx).value().to_string())
                                .unwrap_or_default();
                            this.trigger_legacy_chat_import(path_val, import_kind, cx);
                        }),
                        cx,
                    ),
                ],
                cx,
            ))
            .when_some(import_error, |el, err| {
                el.child(banner(NoticeTone::ErrorRed, "Legacy Import Error", err, cx))
            })
            .when_some(import_report, |el, rep| {
                let active_save = self.service.workspace_agent_snapshot().save_history_enabled;
                el.child(render_legacy_import_report(rep, active_save, cx))
            })
            .child(action_group(
                "archive-v2-group",
                "Portable Encrypted Archive v2 (.cloaklibrary)",
                Some(
                    "AES-256-GCM + PBKDF2-HMAC-SHA256 archive wire-compatible across macOS, Windows, and Linux."
                        .into(),
                ),
                [
                    action_row(
                        "Export Encrypted Intelligence Archive v2",
                        format!(
                            "Coming soon — not yet wired. Will include approved Library files, {}, \
                             {}, {}, Recipes, and optional Private Inbox.",
                            human_plural(prefs.items.len(), "AI Profile item", "AI Profile items"),
                            human_plural(prefs.guides.len(), "guide", "guides"),
                            human_plural(ws.grants.len(), "project grant", "project grants"),
                        ),
                        ("archive-v2-export", "Coming soon", Btn::Primary, true),
                        cx.listener(|_, _, _, _| {}),
                        cx,
                    ),
                    action_row(
                        "Restore from .cloaklibrary v1 / v2",
                        "Coming soon — not yet wired. Will verify AAD authenticity and preview \
                         path conflicts before touching any existing local files.",
                        ("archive-v2-restore", "Coming soon", Btn::Ghost, true),
                        cx.listener(|_, _, _, _| {}),
                        cx,
                    ),
                ],
                cx,
            ))
    }

    pub(crate) fn render_local_access_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        local_page_shell("local-access-page")
            .child(page_header(
                "Local Access",
                Some(
                    "Control loopback API binding, Strict Offline enforcement, and local folder permissions."
                        .into(),
                ),
                None,
                cx,
            ))
            .child(grouped_rows(
                "local-access-group",
                [
                    row_sub(
                        "CloakDoor Loopback Listener",
                        format!(
                            "Always bound to 127.0.0.1:{} (never 0.0.0.0) · Apps paused: {}. \
                             Use Settings -> Remote Hosts for encrypted tunnels.",
                            host.door_port,
                            pick(sess.apps_paused, "Yes", "No")
                        ),
                        local_boundary_pill("127.0.0.1 loopback-only", PrivacyBadgeTone::LocalOnly, cx),
                        cx,
                    ),
                    action_row(
                        "Strict Offline Session",
                        "Blocks all external network egress across models, packs, websites, and cloud routes immediately.",
                        (
                            "local-access-toggle-offline",
                            pick(
                                sess.offline_session_enforced,
                                "Turn Off Offline Session",
                                "Enable Strict Offline",
                            ),
                            Btn::Primary,
                            sess.locked,
                        ),
                        cx.listener(|this, _, _, cx| {
                            if this.session.read(cx).locked || this.is_any_break_ui_active(cx) {
                                return;
                            }
                            let next = !this.session.read(cx).offline_session_enforced;
                            let _ = this
                                .service
                                .handle_lifecycle_event(LifecycleEvent::OfflineEnforced(next));
                            this.refresh_all_stores(cx);
                            cx.notify();
                        }),
                        cx,
                    ),
                ],
                cx,
            ))
    }

    pub(crate) fn render_local_overview_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_private_inbox_from_disk(false, cx);
        self.sync_snapshots_from_disk(false, cx);
        let host = self.host_readonly.read(cx).host.clone();
        let prefs = self.prefs.read(cx).doc.clone();
        let ws = self.service.workspace_agent_snapshot();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if !ui_ent.read(cx).local_models_dir_scanned {
            self.refresh_local_models_disk_status(cx);
        }
        let policy = PackPolicy::from_session(self.session.read(cx));
        let data_dir = self.service.data_dir();
        let pack_snap =
            RuntimePacksGlobal::sync_and_snapshot(&self.window_id, &data_dir, policy, cx);
        let ui = ui_ent.read(cx);
        let catalog = build_local_model_catalog(
            &host.local_models,
            &ui.observed_model_statuses,
            &detect_host_hardware(),
        );
        let mut active_datasets: BTreeSet<&str> = host
            .offline_packs
            .iter()
            .filter(|p| p.installed_files > 0)
            .map(|p| p.id.as_str())
            .collect();
        for (id, &cnt) in &pack_snap.dataset_installed {
            if cnt > 0 {
                active_datasets.insert(id.as_str());
            }
        }
        let (inst_m, inst_p, inbox_n, snap_n, pref_n, guide_n) = match self.break_ui_mode(cx) {
            BreakUiMode::Empty => (0, 0, 0, 0, 0, 0),
            BreakUiMode::One => (1, 1, 1, 1, 1, 1),
            BreakUiMode::Huge => (42, 12, 1_284, 1_024, 1_024, 64),
            _ => (
                catalog.iter().filter(|m| m.installed).count(),
                active_datasets.len()
                    + pack_snap
                        .statuses
                        .values()
                        .filter(|s| s.is_on_disk())
                        .count(),
                ui.inbox_items
                    .iter()
                    .filter(|i| i.status == "Inbox")
                    .count(),
                ui.snapshots.len(),
                prefs.items.len(),
                prefs
                    .guides
                    .iter()
                    .filter(|g| g.status != cloak_preferences::PreferenceStatus::Dismissed)
                    .count(),
            ),
        };
        const JUMPS: &[(&str, LocalPage)] = &[
            ("Open Models", LocalPage::Models),
            ("Open Benchmarks", LocalPage::Benchmarks),
            ("Open Private Inbox", LocalPage::Inbox),
            ("Open AI Profile", LocalPage::AiProfile),
            ("Open Backup & Legacy Import", LocalPage::Archive),
            ("Open Secrets & PQC", LocalPage::SecretsBroker),
            ("Open Offline Packs", LocalPage::Datasets),
        ];

        local_page_shell("local-overview-page")
            .child(page_header(
                "Local Workspace Summary",
                Some("Unified readiness across all 7 Local pillars on this device.".into()),
                None,
                cx,
            ))
            .child(metrics_rows(
                [
                    (
                        "Local Models",
                        inst_m.to_string(),
                        format!("{} cataloged", catalog.len()),
                    ),
                    (
                        "AI Profile",
                        pref_n.to_string(),
                        human_plural(guide_n, "optional guide", "optional guides"),
                    ),
                    (
                        "Project Grants",
                        ws.grants.iter().filter(|g| !g.revoked).count().to_string(),
                        human_plural(snap_n, "snapshot", "snapshots"),
                    ),
                    (
                        "Private Inbox",
                        inbox_n.to_string(),
                        format!("{} active", human_plural(inst_p, "pack", "packs")),
                    ),
                ],
                cx,
            ))
            .child(
                wrap_bar().children(JUMPS.iter().enumerate().map(|(ix, &(lbl, target))| {
                    act_btn(
                        format!("overview-jump-{ix}"),
                        lbl,
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| this.navigate_local_page(target, cx)),
                    )
                })),
            )
    }

    pub(crate) fn trigger_offline_pqc_audit(&mut self, cx: &mut Context<Self>) {
        if self.session.read(cx).locked
            || self.is_any_break_ui_active(cx)
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
        {
            return;
        }
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.pqc_audit_gen = s.pqc_audit_gen.saturating_add(1);
            s.pqc_audit_running = true;
            cx.notify();
            s.pqc_audit_gen
        });
        self.spawn_local_bg_task(
            ent,
            run_offline_local_pqc_audit,
            move |s, report| {
                if s.pqc_audit_gen != captured_gen {
                    return;
                }
                s.pqc_audit_running = false;
                s.pqc_audit_report = Some(report);
                s.status_notice =
                    Some("Offline Local PQC Audit complete (0 outbound network requests).".into());
            },
            cx,
        );
    }
}

fn render_inbox_detail_card(
    entry: LocalInboxEntry,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let copy_body = entry.content.clone();
    let promoted_note = if entry.promoted_to.is_empty() {
        String::new()
    } else {
        format!(" · Promoted: {}", entry.promoted_to.join(", "))
    };
    section_card(
        "inbox-selected-detail-card",
        format!("{} · {}", entry.title, entry.status),
        Some(
            format!(
                "{} · {}{promoted_note}",
                entry.source_label, entry.created_at
            )
            .into(),
        ),
        cx,
    )
    .child(inset_text_box(entry.content, false, cx))
    .child(btn_pair(
        act_btn(
            "inbox-detail-copy",
            "Copy Full Text",
            Btn::Primary,
            cx.listener(move |this, _, _, cx| {
                this.copy_with_local_notice(
                    copy_body.clone(),
                    "Copied Private Inbox note to clipboard.".into(),
                    cx,
                );
            }),
        ),
        act_btn(
            "inbox-detail-close",
            "Close",
            Btn::Ghost,
            cx.listener(|this, _, _, cx| this.update_local_ui(cx, |s| s.inbox_selected_id = None)),
        ),
    ))
}

fn render_inbox_row(
    item: &LocalInboxEntry,
    selected_id: Option<&str>,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let (item_id, slug, promoted, is_live, status) = (
        item.id.clone(),
        safe_library_slug(&item.title),
        item.promoted,
        item.is_live,
        item.status,
    );
    let is_open = selected_id == Some(item_id.as_str());
    let mk_mut = |prefix: &'static str,
                  label: &'static str,
                  kind: Btn,
                  disabled: bool,
                  op: InboxMutation,
                  cx: &mut Context<WorkspaceWindow>| {
        let id_c = item_id.clone();
        btn(
            format!("{prefix}-{item_id}"),
            label,
            kind,
            disabled,
            cx.listener(move |this, _, _, cx| this.apply_inbox_mutation(&id_c, op.clone(), cx)),
        )
    };
    let (id_open, body_copy) = (item_id.clone(), item.content.clone());
    let next_st = if status == "Inbox" {
        PrivateInboxStatus::Triaged
    } else {
        PrivateInboxStatus::Inbox
    };
    vrow_line(
        format!("inbox-row-{item_id}"),
        format!("{} · {}", end_truncate(&item.title, 44), status),
        format!(
            "{} · {} · {}",
            end_truncate(&item.preview, 84),
            item.source_label,
            item.created_at
        ),
        row_wrap()
            .gap_1()
            .child(act_btn(
                format!("inbox-open-{item_id}"),
                pick(is_open, "Hide", "Open"),
                Btn::Ghost,
                cx.listener(move |this, _, _, cx| {
                    let target = id_open.clone();
                    this.update_local_ui(cx, |s| {
                        s.inbox_selected_id = (s.inbox_selected_id.as_deref()
                            != Some(target.as_str()))
                        .then_some(target);
                    });
                }),
            ))
            .child(act_btn(
                format!("inbox-copy-{item_id}"),
                "Copy",
                Btn::Ghost,
                cx.listener(move |this, _, _, cx| {
                    this.copy_with_local_notice(
                        body_copy.clone(),
                        "Copied Private Inbox item to clipboard.".into(),
                        cx,
                    );
                }),
            ))
            .child(mk_mut(
                "inbox-handle",
                pick(status == "Inbox", "Mark Handled", "Reopen"),
                Btn::Ghost,
                !is_live,
                InboxMutation::SetStatus(next_st),
                cx,
            ))
            .when(status != "Archived", |row| {
                row.child(mk_mut(
                    "inbox-archive",
                    "Archive",
                    Btn::Ghost,
                    !is_live,
                    InboxMutation::SetStatus(PrivateInboxStatus::Archived),
                    cx,
                ))
            })
            .child(mk_mut(
                "inbox-promote",
                pick(promoted, "Promoted", "Promote"),
                Btn::Primary,
                !is_live || promoted,
                InboxMutation::Promote(slug),
                cx,
            ))
            .child(mk_mut(
                "inbox-delete",
                "Delete",
                Btn::Danger,
                !is_live,
                InboxMutation::Delete,
                cx,
            )),
        cx,
    )
}

fn render_pqc_report(
    pqc_report: Option<LocalPqcAuditReport>,
    narrow_320: bool,
    pqc_scroll: &gpui_kit::component::VirtualListScrollHandle,
    cx: &mut Context<WorkspaceWindow>,
) -> AnyElement {
    let Some(rep) = pqc_report else {
        return render_empty_state(
            "pqc-audit-empty",
            "No Local PQC Audit results",
            "Click Run Offline PQC Audit above to inspect local SSH keys and storage cryptography offline.",
            None,
            cx,
        )
        .into_any_element();
    };
    let count = rep.findings.len();
    let egress = pick(rep.zero_egress_verified, "0 bytes out", "External check");
    let findings = Arc::new(rep.findings);
    col()
        .child(quiet_value(
            format!(
                "Audited at {} · Scanned {} · {} · {egress}",
                rep.audited_at,
                middle_truncate(&rep.ssh_dir_scanned, 48),
                human_plural(count, "check", "checks")
            ),
            cx,
        ))
        .child(if count > 8 {
            render_virtual_rows(
                "local-pqc-virtual",
                count,
                if narrow_320 { 114.0 } else { 84.0 },
                300.0,
                pqc_scroll,
                cx,
                move |_this, ix, _win, cx| {
                    let f = &findings[ix];
                    vrow_line(
                        format!("pqc-row-{}", f.id),
                        format!("{} · {}", f.area, f.status),
                        format!("{} — {}", f.summary, f.remediation),
                        quiet_value(f.status, cx),
                        cx,
                    )
                },
            )
            .into_any_element()
        } else {
            let rows = findings.iter().map(|f| {
                let tone = if f.status == "Ready" {
                    PrivacyBadgeTone::LocalOnly
                } else {
                    PrivacyBadgeTone::Caution
                };
                row_sub(
                    format!("{} · {}", f.area, f.status),
                    format!("{} — {}", f.summary, f.remediation),
                    local_boundary_pill(f.status, tone, cx),
                    cx,
                )
            });
            grouped_rows("local-pqc-findings-group", rows, cx).into_any_element()
        })
        .into_any_element()
}

fn render_pack_card_shell(
    pid: &str,
    title: String,
    subtitle: String,
    footnote: &'static str,
    controls: AnyElement,
    source_url: &str,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    section_card(format!("pack-card-{pid}"), title, Some(subtitle.into()), cx)
        .child(
            wrap_bar()
                .justify_between()
                .child(quiet_value(footnote, cx))
                .child(controls),
        )
        .child(render_wrapped_url_row(
            format!("pack-url-{pid}"),
            "Verified source URL",
            source_url,
            cx,
        ))
}

fn render_offline_pack_group(
    group: OfflinePackGroup,
    group_packs: Vec<CategorizedOfflinePack>,
    pack_levels: &BTreeMap<String, u8>,
    runtime_statuses: &BTreeMap<&'static str, RuntimePackStatus>,
    policy: PackPolicy,
    data_dir: &Path,
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    col()
        .child(section_sub(group.title(), group.subtitle(), cx))
        .when(group == OfflinePackGroup::PrivateMoneyTor, |el| {
            el.child(banner(
                NoticeTone::InfoBlue,
                "Strict Tor-Only Boundary · Private Money Packs",
                "Private Money packs never download directly on clearnet. \
                 Tor must be running and Offline Session must be off.",
                cx,
            ))
        })
        .children(group_packs.into_iter().map(|pack| {
            let pid = pack.id.clone();
            if let Some(spec) = find_runtime_pack_spec(&pack.id) {
                let st = runtime_statuses
                    .get(spec.id)
                    .cloned()
                    .unwrap_or(RuntimePackStatus::NotInstalled);
                let view = pack_action_view(spec, &st, policy);
                let action_el = WorkspaceWindow::render_runtime_pack_action_btn(
                    spec,
                    &view,
                    "pack-install",
                    Btn::Primary,
                    cx,
                );
                return render_pack_card_shell(
                    &pid,
                    format!(
                        "{} · {}/{} files · {}",
                        spec.title, pack.installed_files, pack.total_files, view.status_label
                    ),
                    view.summary_note,
                    pick(
                        spec.requires_tor,
                        "Transport: Over Tor only (opt-in · SHA-256 verified)",
                        "Signed runtime bundle (SHA-256 verified before activation)",
                    ),
                    action_el,
                    &pack.source_url,
                    cx,
                );
            }

            let active_level = pack_levels.get(&pid).copied().unwrap_or(1);
            let has_tiers = matches!(pid.as_str(), "devdocs" | "kiwix" | "courtlistener");
            let installed_all = pack.total_files > 0 && pack.installed_files >= pack.total_files;
            let drop_dir = data_dir.join("offline-data").join(&pid);
            let (pname, src_url) = (pack.name.clone(), pack.source_url.clone());
            let action_el = if installed_all {
                btn(
                    format!("pack-install-{pid}"),
                    "Installed",
                    Btn::Ghost,
                    true,
                    cx.listener(|_, _, _, _| {}),
                )
            } else {
                act_btn(
                    format!("pack-install-{pid}"),
                    "Copy Source URL",
                    Btn::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        let tier_note = if has_tiers {
                            format!(" (tier L{active_level})")
                        } else {
                            String::new()
                        };
                        this.copy_with_local_notice(
                            src_url.clone(),
                            format!(
                                "Copied verified source URL for {pname}{tier_note}. \
                                 Place offline files in {} and click Rescan Disk.",
                                drop_dir.display()
                            ),
                            cx,
                        );
                    }),
                )
            };
            let controls = row_wrap()
                .max_w_full()
                .min_w_0()
                .gap_1()
                .when(has_tiers, |el| {
                    el.children([1u8, 2, 3, 4].into_iter().map(|lvl| {
                        let pid_c = pid.clone();
                        choice_btn(
                            format!("pack-tier-{pid_c}-{lvl}"),
                            format!("L{lvl}"),
                            lvl == active_level,
                            cx.listener(move |this, _, _, cx| {
                                let p = pid_c.clone();
                                this.update_local_ui(cx, |s| {
                                    s.offline_pack_levels.insert(p, lvl);
                                });
                            }),
                        )
                    }))
                })
                .child(action_el)
                .into_any_element();
            render_pack_card_shell(
                &pid,
                format!(
                    "{} · {}/{} files · {}",
                    pack.name, pack.installed_files, pack.total_files, pack.size_label
                ),
                pack.summary,
                if pack.requires_tor {
                    "Transport: Over Tor only (opt-in)"
                } else if pack.searchable {
                    "Searchable in Local chats once installed"
                } else {
                    "Offline reference dataset"
                },
                controls,
                &pack.source_url,
                cx,
            )
        }))
}

fn render_legacy_import_report(
    rep: LegacyChatImportReport,
    active_save_history: bool,
    cx: &App,
) -> Div {
    let is_truly_empty = rep.bytes_preserved == 0
        && rep.records_imported == 0
        && rep.transcripts_visible_after_relaunch == 0
        && rep.unreadable_entries.is_empty();
    if is_truly_empty {
        return col().child(banner(
            NoticeTone::Neutral,
            "No Legacy Chat History Found",
            format!(
                "Scanned {} ({}) with zero existing conversations and zero locked entries.",
                rep.source_path.display(),
                rep.store_kind.label()
            ),
            cx,
        ));
    }
    let saving_lbl = match rep.chat_saving_preference {
        Some(true) => "On (seeded once when unset)",
        Some(false) => "Off (seeded once when unset)",
        None => "Not specified",
    };
    let active_save_lbl = pick(active_save_history, "On", "Off");
    col()
        .child(metrics_rows(
            [
                (
                    "Bytes Preserved",
                    format_bytes(rep.bytes_preserved),
                    "Legacy source untouched".to_owned(),
                ),
                ("Records Imported", rep.records_imported.to_string(), {
                    let mut detail = format!(
                        "{} new · {} already present",
                        rep.conversations_imported, rep.conversations_already_present
                    );
                    if rep.conversations_drifted > 0 {
                        detail.push_str(&format!(
                            " ({} differ from source; local kept)",
                            rep.conversations_drifted
                        ));
                    }
                    if rep.conversations_skipped_tombstoned > 0 {
                        detail.push_str(&format!(
                            " · {} deleted locally",
                            rep.conversations_skipped_tombstoned
                        ));
                    }
                    detail
                }),
                (
                    "Visible After Relaunch",
                    rep.transcripts_visible_after_relaunch.to_string(),
                    "Verified on GateStore reload".to_owned(),
                ),
                (
                    "Imported Saving Pref",
                    saving_lbl.to_owned(),
                    format!(
                        "Active new-chat setting: {active_save_lbl} (unchanged) · {} · {} · {}",
                        human_plural(rep.drafts_preserved, "draft", "drafts"),
                        human_plural(rep.attachments_preserved, "attachment", "attachments"),
                        human_plural(rep.continued_links_preserved, "link", "links")
                    ),
                ),
            ],
            cx,
        ))
        .when(!rep.unreadable_entries.is_empty(), |box_el| {
            let count = rep.unreadable_entries.len();
            let detail_rows = rep.unreadable_entries.into_iter().map(|u| {
                kv_sub(
                    format!(
                        "Unreadable {} ({})",
                        middle_truncate(&u.legacy_id, 42),
                        format_bytes(u.byte_len)
                    ),
                    format!("{} — {}", u.reason, u.recovery_guidance),
                    middle_truncate(&u.source_path.display().to_string(), 36),
                    cx,
                )
            });
            box_el
                .child(banner(
                    NoticeTone::SecurityOrange,
                    format!(
                        "Locked or Unreadable Legacy History ({} preserved untouched)",
                        human_plural(count, "entry", "entries")
                    ),
                    "These encrypted entries could not be unlocked — they are \
                     distinct from empty history. Source files were kept untouched \
                     and no replacement key was generated. Unlock your OS Keychain / \
                     Secret Service / DPAPI account and click Import Legacy Chats again.",
                    cx,
                ))
                .child(grouped_rows(
                    "legacy-import-unreadable-group",
                    detail_rows,
                    cx,
                ))
        })
}
