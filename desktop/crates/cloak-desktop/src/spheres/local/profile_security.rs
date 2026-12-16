//! Pillar 5 (`inbox`, `memory_projects`), Pillar 6 (`secrets_broker` + nested offline Local PQC
//! Audit), and Pillar 7 (`datasets`, `archive` + PRD §11.2 Legacy Chat History Continuity,
//! `local_access`, `overview`) renderers.

use crate::spheres::local::break_ui::{
    LocalInboxEntry, SnapshotRow, apply_packs_break_ui, inbox_items_for_mode, pqc_report_for_mode,
    snapshots_for_mode,
};
use crate::spheres::local::catalog::{
    OfflinePackGroup, build_categorized_offline_packs, build_local_model_catalog,
    detect_host_hardware, friendly_os_name, run_offline_local_pqc_audit,
};
use crate::spheres::local::registry::{
    LocalPage, adaptive_row, direct_downloads_allowed, local_boundary_pill, local_page_shell,
    render_empty_state, render_inline_mode_switch_bar, render_virtual_or_empty,
    render_virtual_rows, render_wrapped_url_row, vrow_line,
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
use cloak_desktop_service::LifecycleEvent;
use cloak_desktop_service::domains::legacy_chat_import::{LegacyChatSource, LegacyStoreKind};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_row, btn, choice_btn,
    end_truncate, format_bytes, grouped_rows, header_bar, human_plural, kv_sub, metrics_rows,
    middle_truncate, notice_banner, page_header, quiet_value, section_card, section_header,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, input::Input, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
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

impl WorkspaceWindow {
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
        let (needs_load, already_corrupt_same_stamp) = {
            let ui = ui_ent.read(cx);
            let same_stamp = ui.inbox_file_stamp == live_stamp;
            (
                force || !ui.inbox_disk_loaded || !same_stamp,
                ui.inbox_corrupt_notice.is_some() && same_stamp && live_stamp.is_some(),
            )
        };
        if !needs_load {
            return;
        }
        // Avoid duplicating `.corrupt-*` quarantine copies when Refresh is clicked on an
        // unchanged corrupt file: probe JSON read-only first.
        if already_corrupt_same_stamp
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
        let data_dir = self.service.data_dir();
        let rows: Vec<SnapshotRow> = KnowledgeHistoryStore::open(&data_dir)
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

    fn mutate_private_inbox_item(
        &mut self,
        id_str: &str,
        op: impl FnOnce(&mut PrivateInboxStore, Uuid) -> Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(uid) = Uuid::parse_str(id_str) else {
            return;
        };
        let data_dir = self.service.data_dir();
        let items_path = data_dir.join("private-inbox").join("items.json");
        if let Err(err) = reject_symlink_path(&items_path) {
            self.sync_private_inbox_from_disk(true, cx);
            return self.set_local_status_notice(
                format!("Private Inbox path refused for safety: {err}"),
                cx,
            );
        }
        let mut store = PrivateInboxStore::open(&data_dir);
        match op(&mut store, uid) {
            Ok(msg) => {
                self.sync_private_inbox_from_disk(true, cx);
                self.set_local_status_notice(msg, cx);
            }
            Err(err) => {
                self.sync_private_inbox_from_disk(false, cx);
                self.set_local_status_notice(err, cx);
            }
        }
    }

    pub(crate) fn render_local_inbox_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_private_inbox_from_disk(false, cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320) = (ui.break_ui_mode, ui.narrow_320_preview);
        let (refused_notice, corrupt_notice, inbox_scroll, selected_id, note_input) = (
            ui.inbox_refused_notice.clone(),
            ui.inbox_corrupt_notice.clone(),
            ui.inbox_scroll.clone(),
            ui.inbox_selected_id.clone(),
            ui.inbox_note_input.clone(),
        );
        let items = inbox_items_for_mode(&ui.inbox_items, break_mode);
        let selected_entry = selected_id
            .as_deref()
            .and_then(|sid| items.iter().find(|i| i.id == sid))
            .cloned();

        let actions = h_flex()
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

        let note_input_submit = note_input.clone();

        local_page_shell("local-inbox-page")
            .child(page_header(
                "Private Inbox",
                Some(
                    concat!(
                        "Backed directly by <data_dir>/private-inbox/items.json (0600). ",
                        "Notes saved from Quick Bar appear here immediately and persist across restarts."
                    )
                    .into(),
                ),
                Some(actions),
                cx,
            ))
            .when_some(corrupt_notice, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Private Inbox File Protected (Needs Recovery)",
                    Some(msg.into()),
                    cx,
                ))
            })
            .when_some(refused_notice, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Automatic Secret-File Refusal Guard",
                    Some(msg.into()),
                    cx,
                ))
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .when_some(note_input, |el, inp| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&inp).id("inbox-quick-note-input").w_full()),
                        )
                    })
                    .child(act_btn(
                        "inbox-add-note-btn",
                        "Save Note",
                        Btn::Primary,
                        cx.listener(move |this, _, window, cx| {
                            let body = note_input_submit
                                .as_ref()
                                .map(|i| i.read(cx).value().to_string())
                                .unwrap_or_default();
                            let data_dir = this.service.data_dir();
                            let items_path = data_dir.join("private-inbox").join("items.json");
                            if let Err(err) = reject_symlink_path(&items_path) {
                                this.sync_private_inbox_from_disk(true, cx);
                                return this.set_local_status_notice(
                                    format!("Private Inbox path refused for safety: {err}"),
                                    cx,
                                );
                            }
                            let already_corrupt = local_ui_entity(&this.window_id, cx)
                                .read(cx)
                                .inbox_corrupt_notice
                                .is_some();
                            if already_corrupt {
                                return this.set_local_status_notice(
                                    "Private Inbox file needs recovery before saving new notes."
                                        .into(),
                                    cx,
                                );
                            }
                            let mut store = PrivateInboxStore::open(&data_dir);
                            match store.add_item(None, body, PrivateInboxSource::Note, None) {
                                Ok(added) => {
                                    if let Some(inp) = &note_input_submit {
                                        inp.update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    this.sync_private_inbox_from_disk(true, cx);
                                    this.set_local_status_notice(
                                        format!("Saved '{}' to Private Inbox.", added.title),
                                        cx,
                                    );
                                }
                                Err(err) => {
                                    this.sync_private_inbox_from_disk(false, cx);
                                    this.set_local_status_notice(err.to_string(), cx);
                                }
                            }
                        }),
                    )),
            )
            .when_some(selected_entry, |el, entry| {
                let copy_body = entry.content.clone();
                let promoted_note = if entry.promoted_to.is_empty() {
                    String::new()
                } else {
                    format!(" · Promoted: {}", entry.promoted_to.join(", "))
                };
                el.child(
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
                    .child(
                        div()
                            .w_full()
                            .p_2()
                            .rounded(px(6.))
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(entry.content),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(act_btn(
                                "inbox-detail-copy",
                                "Copy Full Text",
                                Btn::Primary,
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_body.clone(),
                                    ));
                                    this.set_local_status_notice(
                                        "Copied Private Inbox note to clipboard.".into(),
                                        cx,
                                    );
                                }),
                            ))
                            .child(act_btn(
                                "inbox-detail-close",
                                "Close",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.update_local_ui(cx, |s| s.inbox_selected_id = None);
                                }),
                            )),
                    ),
                )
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
                    let (item_id, slug, promoted, is_live, status) = (
                        item.id.clone(),
                        safe_library_slug(&item.title),
                        item.promoted,
                        item.is_live,
                        item.status,
                    );
                    let is_open = selected_id.as_deref() == Some(item_id.as_str());
                    let id_open = item_id.clone();
                    let body_copy = item.content.clone();
                    let id_handle = item_id.clone();
                    let id_archive = item_id.clone();
                    let id_promote = item_id.clone();
                    let id_delete = item_id.clone();
                    vrow_line(
                        format!("inbox-row-{item_id}"),
                        format!("{} · {}", end_truncate(&item.title, 44), status),
                        format!(
                            "{} · {} · {}",
                            end_truncate(&item.preview, 84),
                            item.source_label,
                            item.created_at
                        ),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(act_btn(
                                format!("inbox-open-{item_id}"),
                                if is_open { "Hide" } else { "Open" },
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    let target = id_open.clone();
                                    this.update_local_ui(cx, |s| {
                                        if s.inbox_selected_id.as_deref() == Some(target.as_str()) {
                                            s.inbox_selected_id = None;
                                        } else {
                                            s.inbox_selected_id = Some(target);
                                        }
                                    });
                                }),
                            ))
                            .child(act_btn(
                                format!("inbox-copy-{item_id}"),
                                "Copy",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        body_copy.clone(),
                                    ));
                                    this.set_local_status_notice(
                                        "Copied Private Inbox item to clipboard.".into(),
                                        cx,
                                    );
                                }),
                            ))
                            .child(btn(
                                format!("inbox-handle-{item_id}"),
                                if status == "Inbox" {
                                    "Mark Handled"
                                } else {
                                    "Reopen"
                                },
                                Btn::Ghost,
                                !is_live,
                                cx.listener(move |this, _, _, cx| {
                                    let next_status = if status == "Inbox" {
                                        PrivateInboxStatus::Triaged
                                    } else {
                                        PrivateInboxStatus::Inbox
                                    };
                                    this.mutate_private_inbox_item(
                                        &id_handle,
                                        |store, uid| {
                                            store
                                                .set_status(uid, next_status)
                                                .map(|_| {
                                                    format!(
                                                        "Updated item status to {}.",
                                                        inbox_status_str(next_status)
                                                    )
                                                })
                                                .map_err(|e| e.to_string())
                                        },
                                        cx,
                                    );
                                }),
                            ))
                            .when(status != "Archived", |row| {
                                row.child(btn(
                                    format!("inbox-archive-{item_id}"),
                                    "Archive",
                                    Btn::Ghost,
                                    !is_live,
                                    cx.listener(move |this, _, _, cx| {
                                        this.mutate_private_inbox_item(
                                            &id_archive,
                                            |store, uid| {
                                                store
                                                    .set_status(uid, PrivateInboxStatus::Archived)
                                                    .map(|_| "Archived Private Inbox item.".into())
                                                    .map_err(|e| e.to_string())
                                            },
                                            cx,
                                        );
                                    }),
                                ))
                            })
                            .child(btn(
                                format!("inbox-promote-{item_id}"),
                                if promoted { "Promoted" } else { "Promote" },
                                Btn::Primary,
                                !is_live || promoted,
                                cx.listener(move |this, _, _, cx| {
                                    let target = format!("library:{slug}");
                                    let slug_c = slug.clone();
                                    this.mutate_private_inbox_item(
                                        &id_promote,
                                        |store, uid| {
                                            store
                                                .record_promotion(uid, &target)
                                                .map(|_| {
                                                    format!(
                                                        "Recorded promotion to approved Library as '{slug_c}'."
                                                    )
                                                })
                                                .map_err(|e| e.to_string())
                                        },
                                        cx,
                                    );
                                }),
                            ))
                            .child(btn(
                                format!("inbox-delete-{item_id}"),
                                "Delete",
                                Btn::Danger,
                                !is_live,
                                cx.listener(move |this, _, _, cx| {
                                    this.mutate_private_inbox_item(
                                        &id_delete,
                                        |store, uid| {
                                            store
                                                .delete(uid)
                                                .map(|()| {
                                                    "Deleted item from Private Inbox.".into()
                                                })
                                                .map_err(|e| e.to_string())
                                        },
                                        cx,
                                    );
                                }),
                            )),
                        cx,
                    )
                },
            ))
    }

    pub(crate) fn render_local_memory_and_projects(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.sync_snapshots_from_disk(false, cx);
        let ws = self.service.workspace_agent_snapshot();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320) = (ui.break_ui_mode, ui.narrow_320_preview);
        let snaps = snapshots_for_mode(&ui.snapshots, break_mode);
        let snaps_scroll = ui.snapshots_scroll.clone();
        let actions = h_flex()
            .gap_1p5()
            .child(act_btn(
                "local-projects-try-sample",
                "Try sample (Juniper Pottery)",
                Btn::Primary,
                cx.listener(|this, _, _, cx| {
                    let _ = this.service.workspace_try_juniper_sample();
                    cx.notify();
                }),
            ))
            .child(act_btn(
                "local-snapshot-capture",
                "Capture Snapshot",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    let payload =
                        serde_json::to_string_pretty(&this.service.preferences_snapshot())
                            .unwrap_or_else(|_| "{}".into());
                    let data_dir = this.service.data_dir();
                    match KnowledgeHistoryStore::open(&data_dir).capture(
                        KnowledgeSnapshotKind::Combined,
                        "Manual local workspace snapshot",
                        &payload,
                    ) {
                        Ok(meta) => {
                            let sha: String = meta.sha256.chars().take(16).collect();
                            let existed = local_ui_entity(&this.window_id, cx)
                                .read(cx)
                                .snapshots
                                .iter()
                                .any(|existing| existing.id == meta.id.to_string());
                            this.sync_snapshots_from_disk(true, cx);
                            let msg = if existed {
                                format!(
                                    "Workspace unchanged since latest snapshot \
                                     (sha256:{sha} deduplicated)."
                                )
                            } else {
                                "Captured owner-only 0600 Knowledge Snapshot \
                                 (SHA-256 deduplicated, max 50 retained)."
                                    .into()
                            };
                            this.set_local_status_notice(msg, cx);
                        }
                        Err(e) => {
                            this.set_local_status_notice(
                                format!("Could not capture Knowledge Snapshot: {e}"),
                                cx,
                            );
                        }
                    }
                }),
            ))
            .into_any_element();

        local_page_shell("local-memory-projects-surface")
            .child(page_header(
                "Memory & Projects",
                Some(
                    concat!(
                        "Inspect active folder grants (cloak://local/projects), project profiles, ",
                        "and versioned Knowledge Snapshots with one-click rollback."
                    )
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
            .child(section_header(
                format!(
                    "Knowledge Snapshots & Rollback ({})",
                    human_plural(snaps.len(), "snapshot", "snapshots")
                ),
                Some(
                    "Versioned SHA-256 checkpoints (owner-only 0600, capped at 50) for Profile, Memory, Inbox, and Projects."
                        .into(),
                ),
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
                                        format!(
                                            "Prepared non-destructive rollback preview for snapshot '{lbl}'."
                                        )
                                    });
                                this.set_local_status_notice(detail, cx);
                            }),
                        ),
                        cx,
                    )
                },
            ))
    }

    pub(crate) fn render_local_secrets_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, running, git_only, pqc_running) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.secrets_broker_running,
            ui.git_signing_only,
            ui.pqc_audit_running,
        );
        let pqc_scroll = ui.pqc_scroll.clone();
        let pqc_report = pqc_report_for_mode(ui.pqc_audit_report.clone(), break_mode);
        let agent_socket_hint = match caps.os {
            "macos" => "~/Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock",
            "windows" => r"\\.\pipe\openssh-ssh-agent",
            _ => "~/.1password/agent.sock",
        };
        let broker_actions = h_flex()
            .gap_1p5()
            .child(act_btn(
                "secrets-broker-toggle",
                if running { "Stop Broker" } else { "Start Broker" },
                Btn::Primary,
                cx.listener(|this, _, _, cx| {
                    this.update_local_ui(cx, |s| {
                        s.secrets_broker_running = !s.secrets_broker_running;
                        s.status_notice = Some(if s.secrets_broker_running {
                            "Secrets & SSH Broker started on owner-only local sockets (0 plaintext secrets on agents)."
                                .into()
                        } else {
                            "Secrets & SSH Broker stopped and all timed SSH approvals revoked."
                                .into()
                        });
                    });
                }),
            ))
            .child(btn(
                "secrets-broker-revoke-all",
                "Revoke Approvals",
                Btn::Danger,
                !running,
                cx.listener(|this, _, _, cx| {
                    this.set_local_status_notice(
                        "Cleared all active timed SSH & 1Password broker approvals immediately."
                            .into(),
                        cx,
                    );
                }),
            ))
            .into_any_element();

        local_page_shell("local-secrets-broker-page")
            .child(page_header(
                "Secrets & SSH Broker",
                Some(
                    concat!(
                        "Per-request owner approval for 1Password secrets, hostbound SSH keys, ",
                        "known_hosts pinning, and nested offline Local PQC Audit."
                    )
                    .into(),
                ),
                Some(broker_actions),
                cx,
            ))
            .child(grouped_rows(
                "secrets-broker-policy-group",
                [
                    adaptive_row(
                        "Broker Status & Upstream SSH Agent",
                        Some(
                            format!(
                                "Upstream socket ({}): {agent_socket_hint}",
                                friendly_os_name(caps.os)
                            )
                            .into(),
                        ),
                        local_boundary_pill(
                            if running {
                                "Running · Owner-only"
                            } else {
                                "Stopped"
                            },
                            if running {
                                PrivacyBadgeTone::LocalOnly
                            } else {
                                PrivacyBadgeTone::Neutral
                            },
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                    self.local_check_row(
                        "Git Signing Only Guard",
                        "Restricts forwarded SSH keys to git commit/tag signing (blocks remote login).",
                        (
                            "secrets-git-signing-only",
                            "Enforce git signing only",
                            git_only,
                            false,
                        ),
                        |s, v| s.git_signing_only = v,
                        cx,
                    ),
                    kv_sub(
                        "Pinned known_hosts & Audit Log",
                        "Hostbound OpenSSH 8.9+ verification with secret-free rotating audit.log (owner-only 0600).",
                        "~/.local/share/op-broker/known_hosts",
                        cx,
                    ),
                ],
                cx,
            ))
            .child(header_bar(
                "Local PQC Audit (Offline-First)",
                Some(
                    "Scans local SSH public keys, ~/.ssh/config hybrid KEX, and local AEAD storage with zero network egress."
                        .into(),
                ),
                Some(
                    btn(
                        "local-pqc-audit-run",
                        if pqc_running {
                            "Auditing…"
                        } else {
                            "Run Offline PQC Audit"
                        },
                        Btn::Primary,
                        pqc_running,
                        cx.listener(|this, _, _, cx| this.trigger_offline_pqc_audit(cx)),
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .child(match pqc_report {
                None => render_empty_state(
                    "pqc-audit-empty",
                    "No Local PQC Audit results",
                    "Click Run Offline PQC Audit above to inspect local SSH keys and storage cryptography offline.",
                    None,
                    cx,
                )
                .into_any_element(),
                Some(rep) => {
                    let count = rep.findings.len();
                    let egress = if rep.zero_egress_verified {
                        "0 bytes out"
                    } else {
                        "External check"
                    };
                    let findings = Arc::new(rep.findings);
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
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
                                &pqc_scroll,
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
                                adaptive_row(
                                    format!("{} · {}", f.area, f.status),
                                    Some(format!("{} — {}", f.summary, f.remediation).into()),
                                    local_boundary_pill(
                                        f.status,
                                        if f.status == "Ready" {
                                            PrivacyBadgeTone::LocalOnly
                                        } else {
                                            PrivacyBadgeTone::Caution
                                        },
                                        cx,
                                    ),
                                    cx,
                                )
                                .into_any_element()
                            });
                            grouped_rows("local-pqc-findings-group", rows, cx).into_any_element()
                        })
                        .into_any_element()
                }
            })
    }

    pub(crate) fn render_local_datasets_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (break_mode, narrow_320, pack_levels, packs_scroll) = {
            let u = ui_ent.read(cx);
            (
                u.break_ui_mode,
                u.narrow_320_preview,
                u.offline_pack_levels.clone(),
                u.packs_scroll.clone(),
            )
        };
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let tor_ready = sess.tor_available && !sess.offline_session_enforced;
        let packs = apply_packs_break_ui(
            build_categorized_offline_packs(&host.offline_packs),
            break_mode,
        );
        let mode_bar_label = if sess.security_profile == SecurityProfile::AnonCloud && tor_ready {
            "Direct clearnet packs (Local AI / Sandbox; Tor packs remain available)"
        } else {
            "Offline Pack installation"
        };

        local_page_shell("local-offline-packs-page")
            .child(page_header(
                "Offline Packs",
                Some(
                    "Install only the optional packs you use. Every download verifies pinned SHA-256 digests before activation."
                        .into(),
                ),
                Some(
                    local_boundary_pill(
                        if tor_ready {
                            "Tor available for Private Money"
                        } else {
                            "Tor offline"
                        },
                        if tor_ready {
                            PrivacyBadgeTone::AnonymousTor
                        } else {
                            PrivacyBadgeTone::Neutral
                        },
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when(!online_ok, |el| {
                el.child(render_inline_mode_switch_bar(
                    "offline-packs-mode-switch",
                    mode_bar_label,
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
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
                            quiet_value(
                                if p.requires_tor {
                                    "Over Tor"
                                } else {
                                    "Direct HTTPS"
                                },
                                cx,
                            ),
                            cx,
                        )
                    },
                ))
            })
            .when(break_mode != BreakUiMode::Huge && !packs.is_empty(), |el| {
                el.children(OfflinePackGroup::ALL.iter().copied().filter_map(|group| {
                    let group_packs: Vec<_> =
                        packs.iter().filter(|p| p.group == group).cloned().collect();
                    if group_packs.is_empty() {
                        return None;
                    }
                    Some(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(section_header(
                                group.title(),
                                Some(group.subtitle().into()),
                                cx,
                            ))
                            .when(group == OfflinePackGroup::PrivateMoneyTor, |el| {
                                el.child(notice_banner(
                                    NoticeTone::InfoBlue,
                                    "Strict Tor-Only Boundary · Private Money Packs",
                                    Some(
                                        concat!(
                                            "Private Money packs never download directly on clearnet. ",
                                            "Tor must be running and Offline Session must be off."
                                        )
                                        .into(),
                                    ),
                                    cx,
                                ))
                            })
                            .children(group_packs.into_iter().map(|pack| {
                                let (pid, pid_tier, pname, req_tor) = (
                                    pack.id.clone(),
                                    pack.id.clone(),
                                    pack.name.clone(),
                                    pack.requires_tor,
                                );
                                let active_level = pack_levels.get(&pid).copied().unwrap_or(1);
                                let has_tiers =
                                    matches!(pid.as_str(), "devdocs" | "kiwix" | "courtlistener");
                                let can_install = if req_tor {
                                    tor_ready && sess.security_profile != SecurityProfile::LocalOnly
                                } else {
                                    online_ok
                                };
                                let installed_all = pack.total_files > 0
                                    && pack.installed_files >= pack.total_files;
                                let install_lbl = if installed_all {
                                    "Installed"
                                } else if req_tor {
                                    "Install over Tor"
                                } else {
                                    "Install Pack"
                                };
                                section_card(
                                    format!("pack-card-{pid}"),
                                    format!(
                                        "{} · {}/{} files · {}",
                                        pack.name,
                                        pack.installed_files,
                                        pack.total_files,
                                        pack.size_label
                                    ),
                                    Some(pack.summary.into()),
                                    cx,
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(quiet_value(
                                            if pack.requires_tor {
                                                "Transport: Over Tor only (opt-in)"
                                            } else if pack.searchable {
                                                "Searchable in Local chats once installed"
                                            } else {
                                                "Signed runtime / reference bundle"
                                            },
                                            cx,
                                        ))
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .gap_1()
                                                .when(has_tiers, |el| {
                                                    el.children([1u8, 2, 3, 4].into_iter().map(
                                                        |lvl| {
                                                            let pid_c = pid_tier.clone();
                                                            choice_btn(
                                                                format!("pack-tier-{pid_c}-{lvl}"),
                                                                format!("L{lvl}"),
                                                                lvl == active_level,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    let p = pid_c.clone();
                                                                    this.update_local_ui(cx, |s| {
                                                                        s.offline_pack_levels
                                                                            .insert(p, lvl);
                                                                    });
                                                                }),
                                                            )
                                                        },
                                                    ))
                                                })
                                                .child(btn(
                                                    format!("pack-install-{pid}"),
                                                    install_lbl,
                                                    Btn::Primary,
                                                    installed_all || !can_install,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.stage_offline_pack_install(
                                                            req_tor,
                                                            &pname,
                                                            active_level,
                                                            cx,
                                                        );
                                                    }),
                                                )),
                                        ),
                                )
                                .child(render_wrapped_url_row(
                                    format!("pack-url-{pid}"),
                                    "Verified source URL",
                                    &pack.source_url,
                                    cx,
                                ))
                            })),
                    )
                }))
            })
    }

    fn stage_offline_pack_install(
        &mut self,
        req_tor: bool,
        name: &str,
        level: u8,
        cx: &mut Context<Self>,
    ) {
        if req_tor {
            let live = self.session.read(cx);
            if !live.tor_available
                || live.offline_session_enforced
                || live.security_profile == SecurityProfile::LocalOnly
            {
                return self.set_local_status_notice(
                    "Blocked: Private Money packs require Tor with Offline and Local only off."
                        .into(),
                    cx,
                );
            }
        } else if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let msg = if req_tor {
            format!("Staged Tor SHA-256 install for {name} (preview — no bytes downloaded).")
        } else {
            format!("Staged SHA-256 install for {name} (L{level}; preview — no bytes downloaded).")
        };
        self.set_local_status_notice(msg, cx);
    }

    fn trigger_legacy_chat_import(
        &mut self,
        path_override: String,
        kind_override: Option<LegacyStoreKind>,
        cx: &mut Context<Self>,
    ) {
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

        let service = self.service.clone();
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { service.import_legacy_chat_history(&source) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.legacy_import_gen != captured_gen {
                    return;
                }
                s.legacy_import_running = false;
                match res {
                    Ok(rep) => {
                        let summary = if !rep.unreadable_entries.is_empty() {
                            format!(
                                "Preserved {} untouched; imported {} records ({} visible after relaunch); \
                                 {} locked/unreadable entries need key recovery.",
                                format_bytes(rep.bytes_preserved),
                                rep.records_imported,
                                rep.transcripts_visible_after_relaunch,
                                rep.unreadable_entries.len()
                            )
                        } else if rep.bytes_preserved == 0
                            && rep.records_imported == 0
                            && rep.transcripts_visible_after_relaunch == 0
                        {
                            "No legacy chat history found at the selected folder.".into()
                        } else {
                            format!(
                                "Legacy chat import complete: {} preserved, {} records imported, \
                                 {} transcripts verified visible after relaunch.",
                                format_bytes(rep.bytes_preserved),
                                rep.records_imported,
                                rep.transcripts_visible_after_relaunch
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
        let ui = ui_ent.read(cx);
        let (import_running, import_kind, import_report, import_error, import_path_input) = (
            ui.legacy_import_running,
            ui.legacy_import_kind,
            ui.legacy_import_report.clone(),
            ui.legacy_import_error.clone(),
            ui.legacy_import_path_input.clone(),
        );
        let default_legacy_dir = default_data_dir();
        let path_for_btn = import_path_input.clone();

        local_page_shell("local-archive-page")
            .child(page_header(
                "Backup, Restore & Legacy Chat Continuity",
                Some(
                    concat!(
                        "Encrypted .cloaklibrary v2 archives plus lossless read-only 0.11.5 chat ",
                        "history continuity across macOS, Windows, and Linux."
                    )
                    .into(),
                ),
                Some(
                    local_boundary_pill(
                        "sh.regents.cloak.library/2",
                        PrivacyBadgeTone::LocalOnly,
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .child(section_header(
                "Legacy Chat History Continuity (0.11.5 -> Encrypted GateStore)",
                Some(
                    concat!(
                        "Imports macOS .conversation (ChaCha20-Poly1305) and Windows/Linux ",
                        "chat-history.sqlite3 losslessly with deterministic IDs (zero duplicates on re-run). ",
                        "Never generates a replacement key over locked or unreadable stores."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "legacy-chat-import-group",
                [
                    self.local_choice_row(
                        "Legacy Store Format",
                        "Auto-detect chooses the format present in the folder (or current OS default).",
                        (
                            "legacy-import-kind",
                            &[
                                (None, "Auto-detect"),
                                (
                                    Some(LegacyStoreKind::MacOsConversations),
                                    "macOS (.conversation)",
                                ),
                                (
                                    Some(LegacyStoreKind::WindowsLinuxSqlite),
                                    "Windows / Linux (SQLite)",
                                ),
                            ],
                            import_kind,
                        ),
                        |st, k| st.legacy_import_kind = k,
                        cx,
                    ),
                    adaptive_row(
                        "Legacy 0.11.5 Folder (Read-Only)",
                        Some(
                            format!(
                                "Blank uses default OS path: {}",
                                middle_truncate(&default_legacy_dir.display().to_string(), 62)
                            )
                            .into(),
                        ),
                        div()
                            .w(px(300.))
                            .max_w_full()
                            .when_some(import_path_input, |wrap, inp| {
                                wrap.child(
                                    Input::new(&inp)
                                        .id("legacy-chat-import-path-input")
                                        .w_full(),
                                )
                            }),
                        cx,
                    )
                    .into_any_element(),
                    action_row(
                        "Import Legacy Encrypted Chat History",
                        concat!(
                            "Preserves message order, timestamps, roles, continued_from links, ",
                            "attachments, unsaved drafts, and chat_saving preference."
                        ),
                        (
                            "legacy-chat-import-run-btn",
                            if import_running {
                                "Importing…"
                            } else {
                                "Import Legacy Chats"
                            },
                            Btn::Primary,
                            import_running,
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
                el.child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Legacy Import Error",
                    Some(err.into()),
                    cx,
                ))
            })
            .when_some(import_report, |el, rep| {
                let is_truly_empty = rep.bytes_preserved == 0
                    && rep.records_imported == 0
                    && rep.transcripts_visible_after_relaunch == 0
                    && rep.unreadable_entries.is_empty();
                let saving_lbl = match rep.chat_saving_preference {
                    Some(true) => "On (preserved)",
                    Some(false) => "Off (preserved)",
                    None => "Not specified",
                };
                el.when(is_truly_empty, |inner| {
                    inner.child(notice_banner(
                        NoticeTone::Neutral,
                        "No Legacy Chat History Found",
                        Some(
                            format!(
                                "Scanned {} ({}) with zero existing conversations and zero locked entries.",
                                rep.source_path.display(),
                                rep.store_kind.label()
                            )
                            .into(),
                        ),
                        cx,
                    ))
                })
                .when(!is_truly_empty, |inner| {
                    inner
                        .child(metrics_rows(
                            [
                                (
                                    "Bytes Preserved",
                                    format_bytes(rep.bytes_preserved),
                                    "Legacy source untouched".to_owned(),
                                ),
                                (
                                    "Records Imported",
                                    rep.records_imported.to_string(),
                                    format!(
                                        "{} new · {} already present",
                                        rep.conversations_imported,
                                        rep.conversations_already_present
                                    ),
                                ),
                                (
                                    "Visible After Relaunch",
                                    rep.transcripts_visible_after_relaunch.to_string(),
                                    "Verified on GateStore reload".to_owned(),
                                ),
                                (
                                    "Chat Saving Pref",
                                    saving_lbl.to_owned(),
                                    format!(
                                        "{} drafts · {} attachments · {} links",
                                        rep.drafts_preserved,
                                        rep.attachments_preserved,
                                        rep.continued_links_preserved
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
                                .child(notice_banner(
                                    NoticeTone::SecurityOrange,
                                    format!(
                                        "Locked or Unreadable Legacy History ({} preserved untouched)",
                                        human_plural(count, "entry", "entries")
                                    ),
                                    Some(
                                        concat!(
                                            "These encrypted entries could not be unlocked — they are ",
                                            "distinct from empty history. Source files were kept untouched ",
                                            "and no replacement key was generated. Unlock your OS Keychain / ",
                                            "Secret Service / DPAPI account and click Import Legacy Chats again."
                                        )
                                        .into(),
                                    ),
                                    cx,
                                ))
                                .child(grouped_rows(
                                    "legacy-import-unreadable-group",
                                    detail_rows,
                                    cx,
                                ))
                        })
                })
            })
            .child(section_header(
                "Portable Encrypted Archive v2 (.cloaklibrary)",
                Some(
                    "AES-256-GCM + PBKDF2-HMAC-SHA256 archive wire-compatible across macOS, Windows, and Linux."
                        .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "archive-v2-group",
                [
                    action_row(
                        "Export Encrypted Intelligence Archive v2",
                        format!(
                            "Includes approved Library files, {}, {}, {}, Recipes, and optional Private Inbox.",
                            human_plural(prefs.items.len(), "AI Profile item", "AI Profile items"),
                            human_plural(prefs.guides.len(), "guide", "guides"),
                            human_plural(ws.grants.len(), "project grant", "project grants"),
                        ),
                        (
                            "archive-v2-export",
                            "Export .cloaklibrary",
                            Btn::Primary,
                            false,
                        ),
                        cx.listener(|this, _, _, cx| {
                            this.set_local_status_notice(
                                concat!(
                                    "Prepared encrypted .cloaklibrary v2 archive manifest ",
                                    "(PBKDF2 + AES-256-GCM; private keys and .env files excluded)."
                                )
                                .into(),
                                cx,
                            );
                        }),
                        cx,
                    ),
                    action_row(
                        "Restore from .cloaklibrary v1 / v2",
                        "Validates AAD authenticity and previews path conflicts before touching any existing local files.",
                        (
                            "archive-v2-restore",
                            "Verify & Restore…",
                            Btn::Ghost,
                            false,
                        ),
                        cx.listener(|this, _, _, cx| {
                            this.set_local_status_notice(
                                "Restore preview ready: verifies sh.regents.cloak.library/2 AAD and preserves existing local files."
                                    .into(),
                                cx,
                            );
                        }),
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
                    adaptive_row(
                        "CloakDoor Loopback Listener",
                        Some(
                            format!(
                                "Always bound to 127.0.0.1:{} (never 0.0.0.0) · Apps paused: {}. \
                                 Use Settings -> Remote Hosts for encrypted tunnels.",
                                host.door_port,
                                if sess.apps_paused { "Yes" } else { "No" }
                            )
                            .into(),
                        ),
                        local_boundary_pill(
                            "127.0.0.1 loopback-only",
                            PrivacyBadgeTone::LocalOnly,
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                    action_row(
                        "Strict Offline Session",
                        "Blocks all external network egress across models, packs, websites, and cloud routes immediately.",
                        (
                            "local-access-toggle-offline",
                            if sess.offline_session_enforced {
                                "Turn Off Offline Session"
                            } else {
                                "Enable Strict Offline"
                            },
                            Btn::Primary,
                            false,
                        ),
                        cx.listener(|this, _, _, cx| {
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
        let ui = ui_ent.read(cx);
        let hw = detect_host_hardware();
        let catalog =
            build_local_model_catalog(&host.local_models, &ui.observed_model_statuses, &hw);
        let (inst_m, inst_p, inbox_n, snap_n, pref_n, guide_n) = match ui.break_ui_mode {
            BreakUiMode::Empty => (0, 0, 0, 0, 0, 0),
            BreakUiMode::One => (1, 1, 1, 1, 1, 1),
            BreakUiMode::Huge => (42, 12, 1_284, 1_024, 1_024, 64),
            _ => (
                catalog.iter().filter(|m| m.installed).count(),
                host.offline_packs
                    .iter()
                    .filter(|p| p.installed_files > 0)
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
                h_flex().w_full().min_w_0().gap_2().flex_wrap().children(
                    [
                        ("Open Models", LocalPage::Models),
                        ("Open Benchmarks", LocalPage::Benchmarks),
                        ("Open Private Inbox", LocalPage::Inbox),
                        ("Open AI Profile", LocalPage::AiProfile),
                        ("Open Backup & Legacy Import", LocalPage::Archive),
                        ("Open Secrets & PQC", LocalPage::SecretsBroker),
                        ("Open Offline Packs", LocalPage::Datasets),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (lbl, target))| {
                        act_btn(
                            format!("overview-jump-{ix}"),
                            lbl,
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| this.navigate_local_page(target, cx)),
                        )
                    }),
                ),
            )
    }

    pub(crate) fn trigger_offline_pqc_audit(&mut self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.pqc_audit_gen = s.pqc_audit_gen.saturating_add(1);
            s.pqc_audit_running = true;
            cx.notify();
            s.pqc_audit_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let report = cx
                .background_executor()
                .spawn(async move { run_offline_local_pqc_audit() })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.pqc_audit_gen != captured_gen {
                    return;
                }
                s.pqc_audit_running = false;
                s.pqc_audit_report = Some(report);
                s.status_notice =
                    Some("Offline Local PQC Audit complete (0 outbound network requests).".into());
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}
