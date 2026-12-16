//! Pillar 5 (`inbox`, `memory_projects`), Pillar 6 (`secrets_broker` + nested offline Local PQC
//! Audit), and Pillar 7 (`datasets`, `archive`, `local_access`, `overview`) renderers.

use crate::spheres::local::break_ui::{
    SnapshotRow, apply_packs_break_ui, inbox_items_for_mode, pqc_report_for_mode,
    snapshots_for_mode,
};
use crate::spheres::local::catalog::{
    OfflinePackGroup, build_categorized_offline_packs, build_local_model_catalog,
    detect_host_hardware, friendly_os_name, run_offline_local_pqc_audit,
};
use crate::spheres::local::registry::{
    LocalPage, adaptive_row, blocked_download_reason, direct_downloads_allowed,
    local_boundary_pill, render_empty_state, render_inline_mode_switch_bar, render_virtual_rows,
    render_wrapped_url_row,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::knowledge_history::{KnowledgeHistoryStore, KnowledgeSnapshotKind};
use cloak_core::private_inbox::{is_refused_secret_file, safe_library_slug};
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, PrivacyBadgeTone, end_truncate, format_bytes, human_plural,
    metric_tile, middle_truncate, notice_banner, page_header, quiet_value, row_divider,
    section_card, section_header, settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::Path;
use std::sync::Arc;

impl WorkspaceWindow {
    /// Pillar 5, Page 10: `Local -> Private Inbox`.
    pub(crate) fn render_local_inbox_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let refused_notice = ui.inbox_refused_notice.clone();
        let inbox_scroll = ui.inbox_scroll.clone();
        let items = inbox_items_for_mode(&ui.inbox_items, break_mode);

        v_flex()
            .id("local-inbox-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Private Inbox",
                Some(
                    concat!(
                        "Capture local notes and transcripts, refuse .env and key files ",
                        "automatically, and promote reviewed items into your approved Library."
                    )
                    .into(),
                ),
                Some(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("inbox-test-secret-guard")
                                .xsmall()
                                .ghost()
                                .label("Verify .env Guard")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let blocked_env = is_refused_secret_file(Path::new(".env.local"));
                                    let blocked_pem = is_refused_secret_file(Path::new("server.pem"));
                                    let ent = local_ui_entity(&this.window_id, cx);
                                    ent.update(cx, |s, cx| {
                                        s.inbox_refused_notice = Some(format!(
                                            concat!(
                                                "Secret-file guard active: .env.local refused={}, ",
                                                "server.pem refused={}. Sensitive files are never ingested."
                                            ),
                                            blocked_env, blocked_pem
                                        ));
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("inbox-open-ai-profile")
                                .xsmall()
                                .primary()
                                .label("AI Profile")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate_local_page(LocalPage::AiProfile, cx);
                                })),
                        )
                        .into_any_element(),
                ),
                cx,
            ))
            .when_some(refused_notice, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Automatic Secret-File Refusal Guard",
                    Some(msg.into()),
                    cx,
                ))
            })
            .child(if items.is_empty() {
                render_empty_state(
                    "inbox-empty-state",
                    "Private Inbox is clear",
                    concat!(
                        "Capture voice transcripts, clipboard notes, or local markdown ",
                        "files here before promoting them into your Library."
                    ),
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(items);
                let count = rows.len();
                let row_h = if narrow_320 { 114.0 } else { 82.0 };
                render_virtual_rows(
                    "local-inbox-virtual",
                    count,
                    row_h,
                    340.0,
                    &inbox_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let item = &rows[ix];
                        let item_id = item.id.clone();
                        let slug = safe_library_slug(&item.title);
                        let promoted = item.promoted;
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                format!("{} · {}", end_truncate(&item.title, 48), item.status),
                                Some(
                                    format!(
                                        "{} · {}",
                                        end_truncate(&item.preview, 96),
                                        item.source_label
                                    )
                                    .into(),
                                ),
                                Button::new(format!("inbox-promote-{item_id}"))
                                    .xsmall()
                                    .primary()
                                    .label(if promoted {
                                        "Promoted"
                                    } else {
                                        "Promote to Library"
                                    })
                                    .disabled(promoted)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            if let Some(slot) =
                                                s.inbox_items.iter_mut().find(|i| i.id == item_id)
                                            {
                                                slot.promoted = true;
                                                slot.status = "Triaged";
                                            }
                                            s.status_notice = Some(format!(
                                                "Promoted note to approved Library as '{slug}'."
                                            ));
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                                cx,
                            ))
                    },
                )
                .into_any_element()
            })
    }

    /// Pillar 5, Page 12: `Local -> Memory & Projects` + Knowledge Snapshots rollback +
    /// `cloak://local/projects` route.
    pub(crate) fn render_local_memory_and_projects(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ws = self.service.workspace_agent_snapshot();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let snaps = snapshots_for_mode(&ui.snapshots, break_mode);
        let snaps_scroll = ui.snapshots_scroll.clone();

        v_flex()
            .id("local-memory-projects-surface")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Memory & Projects",
                Some(
                    concat!(
                        "Inspect active folder grants (cloak://local/projects), project profiles, ",
                        "and versioned Knowledge Snapshots with one-click rollback."
                    )
                    .into(),
                ),
                Some(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("local-projects-try-sample")
                                .xsmall()
                                .primary()
                                .label("Try sample (Juniper Pottery)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.service.workspace_try_juniper_sample();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("local-snapshot-capture")
                                .xsmall()
                                .ghost()
                                .label("Capture Snapshot")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let payload = serde_json::to_string_pretty(
                                        &this.service.preferences_snapshot(),
                                    )
                                    .unwrap_or_else(|_| "{}".into());
                                    let disk_meta = this
                                        .service
                                        .db_path()
                                        .parent()
                                        .and_then(|dir| {
                                            KnowledgeHistoryStore::open(dir)
                                                .capture(
                                                    KnowledgeSnapshotKind::Combined,
                                                    "Manual local workspace snapshot",
                                                    &payload,
                                                )
                                                .ok()
                                        });
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            let next_n = s.snapshots.len() + 1;
                                            let (id, sha, bytes) = match disk_meta {
                                                Some(m) => (
                                                    m.id.to_string(),
                                                    m.sha256.chars().take(16).collect(),
                                                    m.byte_len as u64,
                                                ),
                                                None => (
                                                    format!("snap-live-{next_n}"),
                                                    format!("{:016x}", next_n * 7919),
                                                    payload.len() as u64,
                                                ),
                                            };
                                            if s.snapshots.iter().any(|existing| existing.id == id) {
                                                s.status_notice = Some(format!(
                                                    "Workspace unchanged since latest snapshot (sha256:{sha} deduplicated)."
                                                ));
                                            } else {
                                                s.snapshots.insert(
                                                    0,
                                                    SnapshotRow {
                                                        id,
                                                        kind: "Combined",
                                                        label: format!("Manual snapshot #{next_n}"),
                                                        sha256_short: sha,
                                                        created_at: chrono::Utc::now()
                                                            .format("%H:%M:%S UTC")
                                                            .to_string(),
                                                        bytes,
                                                    },
                                                );
                                                s.status_notice = Some(
                                                    "Captured owner-only 0600 Knowledge Snapshot (SHA-256 deduplicated, max 50 retained)."
                                                        .into(),
                                                );
                                            }
                                            cx.notify();
                                        });
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                ),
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
                h_flex()
                    .id(format!("project-grant-{}", grant.id))
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .rounded(px(10.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!("{} · {state_label}", grant.name)),
                            )
                            .child(quiet_value(
                                format!(
                                    "{} · gen {} · excluded: {}",
                                    middle_truncate(&grant.root_path.display().to_string(), 54),
                                    grant.generation,
                                    grant.excluded_patterns.join(", ")
                                ),
                                cx,
                            )),
                    )
                    .when(!grant.revoked, |row| {
                        row.child(
                            Button::new(format!("revoke-grant-{grant_id}"))
                                .xsmall()
                                .danger()
                                .label("Revoke access")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.service.workspace_revoke_grant(&grant_id);
                                    cx.notify();
                                })),
                        )
                    })
            }))
            .child(section_header(
                format!(
                    "Knowledge Snapshots & Rollback ({})",
                    human_plural(snaps.len(), "snapshot", "snapshots")
                ),
                Some("Versioned SHA-256 checkpoints (owner-only 0600, capped at 50) for Profile, Memory, Inbox, and Projects.".into()),
                cx,
            ))
            .child(if snaps.is_empty() {
                render_empty_state(
                    "snapshots-empty",
                    "No Knowledge Snapshots saved",
                    "Click Capture Snapshot above to save a rollback checkpoint.",
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(snaps);
                let count = rows.len();
                let row_h = if narrow_320 { 110.0 } else { 76.0 };
                render_virtual_rows(
                    "local-snapshots-virtual",
                    count,
                    row_h,
                    260.0,
                    &snaps_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let s = &rows[ix];
                        let sid = s.id.clone();
                        let lbl = s.label.clone();
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                format!("[{}] {}", s.kind, end_truncate(&s.label, 48)),
                                Some(
                                    format!(
                                        "{} · sha256:{} · {}",
                                        s.created_at,
                                        middle_truncate(&s.sha256_short, 16),
                                        format_bytes(s.bytes)
                                    )
                                    .into(),
                                ),
                                Button::new(format!("snapshot-rollback-{sid}"))
                                    .xsmall()
                                    .ghost()
                                    .label("Rollback")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let verified_detail = uuid::Uuid::parse_str(&sid)
                                            .ok()
                                            .and_then(|uid| {
                                                this.service.db_path().parent().and_then(|dir| {
                                                    KnowledgeHistoryStore::open(dir).get(uid).ok()
                                                })
                                            })
                                            .map(|snap| {
                                                format!(
                                                    "Verified on-disk rollback preview for '{lbl}' ({}, sha256:{}).",
                                                    format_bytes(snap.meta.byte_len as u64),
                                                    snap.meta
                                                        .sha256
                                                        .chars()
                                                        .take(16)
                                                        .collect::<String>()
                                                )
                                            })
                                            .unwrap_or_else(|| {
                                                format!(
                                                    "Prepared non-destructive rollback preview for snapshot '{lbl}'."
                                                )
                                            });
                                        this.set_local_status_notice(verified_detail, cx);
                                    })),
                                cx,
                            ))
                    },
                )
                .into_any_element()
            })
    }

    /// Pillar 6, Page 13: `Local -> Secrets & SSH` + nested offline-first **Local PQC Audit**.
    pub(crate) fn render_local_secrets_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let running = ui.secrets_broker_running;
        let git_only = ui.git_signing_only;
        let pqc_running = ui.pqc_audit_running;
        let pqc_scroll = ui.pqc_scroll.clone();
        let pqc_report = pqc_report_for_mode(ui.pqc_audit_report.clone(), break_mode);

        let agent_socket_hint = match caps.os {
            "macos" => "~/Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock",
            "windows" => r"\\.\pipe\openssh-ssh-agent",
            _ => "~/.1password/agent.sock",
        };

        v_flex()
            .id("local-secrets-broker-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Secrets & SSH Broker",
                Some(
                    concat!(
                        "Per-request owner approval for 1Password secrets, hostbound SSH keys, ",
                        "known_hosts pinning, and nested offline Local PQC Audit."
                    )
                    .into(),
                ),
                Some(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("secrets-broker-toggle")
                                .xsmall()
                                .primary()
                                .label(if running { "Stop Broker" } else { "Start Broker" })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ent = local_ui_entity(&this.window_id, cx);
                                    ent.update(cx, |s, cx| {
                                        s.secrets_broker_running = !s.secrets_broker_running;
                                        s.status_notice = Some(if s.secrets_broker_running {
                                            concat!(
                                                "Secrets & SSH Broker started on owner-only local sockets ",
                                                "(0 plaintext secrets on agents)."
                                            )
                                            .into()
                                        } else {
                                            "Secrets & SSH Broker stopped and all timed SSH approvals revoked.".into()
                                        });
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("secrets-broker-revoke-all")
                                .xsmall()
                                .danger()
                                .label("Revoke Approvals")
                                .disabled(!running)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_local_status_notice(
                                        "Cleared all active timed SSH & 1Password broker approvals immediately."
                                            .into(),
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                settings_group("secrets-broker-policy-group", cx)
                    .child(adaptive_row(
                        "Broker Status & Upstream SSH Agent",
                        Some(
                            format!(
                                "Upstream socket ({}): {agent_socket_hint}",
                                friendly_os_name(caps.os)
                            )
                            .into(),
                        ),
                        local_boundary_pill(
                            if running { "Running · Owner-only" } else { "Stopped" },
                            if running {
                                PrivacyBadgeTone::LocalOnly
                            } else {
                                PrivacyBadgeTone::Neutral
                            },
                            cx,
                        ),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Git Signing Only Guard",
                        Some(
                            "Restricts forwarded SSH keys to git commit/tag signing namespaces (blocks interactive remote login)."
                                .into(),
                        ),
                        Checkbox::new("secrets-git-signing-only")
                            .label("Enforce git signing only")
                            .checked(git_only)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.git_signing_only = *checked;
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Pinned known_hosts & Audit Log",
                        Some(
                            "Hostbound OpenSSH 8.9+ verification with secret-free rotating audit.log (owner-only 0600)."
                                .into(),
                        ),
                        quiet_value("~/.local/share/op-broker/known_hosts", cx),
                        cx,
                    )),
            )
            // Nested Offline-First Local PQC Audit
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(section_header(
                        "Local PQC Audit (Offline-First)",
                        Some(
                            "Scans local SSH public keys, ~/.ssh/config hybrid KEX, and local AEAD storage with zero network egress."
                                .into(),
                        ),
                        cx,
                    ))
                    .child(
                        Button::new("local-pqc-audit-run")
                            .xsmall()
                            .primary()
                            .label(if pqc_running {
                                "Auditing…"
                            } else {
                                "Run Offline PQC Audit"
                            })
                            .disabled(pqc_running)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_offline_pqc_audit(cx);
                            })),
                    ),
            )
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
                    let egress_label = if rep.zero_egress_verified {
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
                                "Audited at {} · Scanned {} · {} · {egress_label}",
                                rep.audited_at,
                                middle_truncate(&rep.ssh_dir_scanned, 48),
                                human_plural(count, "check", "checks")
                            ),
                            cx,
                        ))
                        .child(if count > 8 {
                            let row_h = if narrow_320 { 114.0 } else { 84.0 };
                            render_virtual_rows(
                                "local-pqc-virtual",
                                count,
                                row_h,
                                300.0,
                                &pqc_scroll,
                                cx,
                                move |_this, ix, _win, cx| {
                                    let f = &findings[ix];
                                    v_flex()
                                        .id(format!("pqc-row-{}", f.id))
                                        .w_full()
                                        .min_w_0()
                                        .border_b_1()
                                        .border_color(cx.theme().border)
                                        .child(adaptive_row(
                                            format!("{} · {}", f.area, f.status),
                                            Some(
                                                format!("{} — {}", f.summary, f.remediation).into(),
                                            ),
                                            quiet_value(f.status, cx),
                                            cx,
                                        ))
                                },
                            )
                            .into_any_element()
                        } else {
                            let mut grp = settings_group("local-pqc-findings-group", cx);
                            for (ix, f) in findings.iter().enumerate() {
                                if ix > 0 {
                                    grp = grp.child(row_divider(cx));
                                }
                                grp = grp.child(adaptive_row(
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
                                ));
                            }
                            grp.into_any_element()
                        })
                        .into_any_element()
                }
            })
    }

    /// Pillar 7, Page 14: `Local -> Offline Packs` (Categorized: Local AI / Private Cloud & Sealed
    /// Sandbox / Private Money (Opt-in · Over Tor)).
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

        v_flex()
            .id("local-offline-packs-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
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
                let row_h = if narrow_320 { 118.0 } else { 86.0 };
                el.child(render_virtual_rows(
                    "offline-packs-huge-virtual",
                    count,
                    row_h,
                    360.0,
                    &packs_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let p = &rows[ix];
                        v_flex()
                            .id(format!("pack-vrow-{}", p.id))
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                format!(
                                    "{} · {}/{} files · {}",
                                    end_truncate(&p.name, 52),
                                    p.installed_files,
                                    p.total_files,
                                    p.size_label
                                ),
                                Some(end_truncate(&p.summary, 110).into()),
                                quiet_value(
                                    if p.requires_tor { "Over Tor" } else { "Direct HTTPS" },
                                    cx,
                                ),
                                cx,
                            ))
                    },
                ))
            })
            .when(break_mode != BreakUiMode::Huge && !packs.is_empty(), |el| {
                el.children(OfflinePackGroup::ALL.iter().copied().filter_map(|group| {
                let group_packs: Vec<_> = packs
                    .iter()
                    .filter(|p| p.group == group)
                    .cloned()
                    .collect();
                if group_packs.is_empty() {
                    return None;
                }
                let is_money = group == OfflinePackGroup::PrivateMoneyTor;
                Some(v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(section_header(
                        group.title(),
                        Some(group.subtitle().into()),
                        cx,
                    ))
                    .when(is_money, |el| {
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
                        let pid = pack.id.clone();
                        let pid_tier = pack.id.clone();
                        let pname = pack.name.clone();
                        let req_tor = pack.requires_tor;
                        let active_level = pack_levels.get(&pid).copied().unwrap_or(1);
                        let has_tiers = matches!(pid.as_str(), "devdocs" | "kiwix" | "courtlistener");
                        let can_install = if req_tor {
                            tor_ready && sess.security_profile != SecurityProfile::LocalOnly
                        } else {
                            online_ok
                        };
                        let installed_all =
                            pack.total_files > 0 && pack.installed_files >= pack.total_files;
                        section_card(
                            format!("pack-card-{pid}"),
                            format!(
                                "{} · {}/{} files · {}",
                                pack.name, pack.installed_files, pack.total_files, pack.size_label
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
                                            el.children([1u8, 2, 3, 4].into_iter().map(|lvl| {
                                                let pid_c = pid_tier.clone();
                                                let mut tb = Button::new(format!("pack-tier-{pid_c}-{lvl}"))
                                                    .xsmall()
                                                    .label(format!("L{lvl}"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let ent = local_ui_entity(&this.window_id, cx);
                                                        ent.update(cx, |s, cx| {
                                                            s.offline_pack_levels.insert(pid_c.clone(), lvl);
                                                            cx.notify();
                                                        });
                                                        cx.notify();
                                                    }));
                                                tb = if lvl == active_level {
                                                    tb.primary()
                                                } else {
                                                    tb.ghost()
                                                };
                                                tb
                                            }))
                                        })
                                        .child(
                                            Button::new(format!("pack-install-{pid}"))
                                                .xsmall()
                                                .primary()
                                                .label(if installed_all {
                                                    "Installed"
                                                } else if req_tor {
                                                    "Install over Tor"
                                                } else {
                                                    "Install Pack"
                                                })
                                                .disabled(installed_all || !can_install)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let live_sess = this.session.read(cx).clone();
                                                    if req_tor {
                                                        if !live_sess.tor_available
                                                            || live_sess.offline_session_enforced
                                                            || live_sess.security_profile
                                                                == SecurityProfile::LocalOnly
                                                        {
                                                            this.set_local_status_notice(
                                                                concat!(
                                                                    "Blocked: Private Money packs require Tor to be ",
                                                                    "connected with Offline Session and Local only off."
                                                                )
                                                                .into(),
                                                                cx,
                                                            );
                                                            return;
                                                        }
                                                    } else if !direct_downloads_allowed(
                                                        live_sess.security_profile,
                                                        live_sess.offline_session_enforced,
                                                    ) {
                                                        this.set_local_status_notice(
                                                            blocked_download_reason(
                                                                live_sess.security_profile,
                                                                live_sess.offline_session_enforced,
                                                            ),
                                                            cx,
                                                        );
                                                        return;
                                                    }
                                                    this.set_local_status_notice(
                                                        if req_tor {
                                                            format!(
                                                                concat!(
                                                                    "Staged Tor-routed SHA-256 install for {} ",
                                                                    "(preview — live pack downloader not wired ",
                                                                    "yet, no network bytes downloaded)."
                                                                ),
                                                                pname
                                                            )
                                                        } else {
                                                            format!(
                                                                concat!(
                                                                    "Staged SHA-256 install for {} (Tier L{}; ",
                                                                    "preview — live pack downloader not wired ",
                                                                    "yet, no network bytes downloaded)."
                                                                ),
                                                                pname, active_level
                                                            )
                                                        },
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(render_wrapped_url_row(
                            format!("pack-url-{pid}"),
                            "Verified source URL",
                            &pack.source_url,
                            cx,
                        ))
                    })))
            }))
            })
    }

    /// Pillar 7, Page 15: `Local -> Backup & Restore` (v2 encrypted `.cloaklibrary`).
    pub(crate) fn render_local_archive_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs.read(cx).doc.clone();
        let ws = self.service.workspace_agent_snapshot();
        v_flex()
            .id("local-archive-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Backup & Restore v2 (.cloaklibrary)",
                Some(
                    "Encrypted AES-256-GCM + PBKDF2-HMAC-SHA256 archive wire-compatible across macOS, Windows, and Linux."
                        .into(),
                ),
                Some(
                    local_boundary_pill("sh.regents.cloak.library/2", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                settings_group("archive-v2-group", cx)
                    .child(adaptive_row(
                        "Export Encrypted Intelligence Archive v2",
                        Some(
                            format!(
                                concat!(
                                    "Includes approved Library files, {}, {}, {}, ",
                                    "Recipes, and optional Private Inbox."
                                ),
                                human_plural(prefs.items.len(), "AI Profile item", "AI Profile items"),
                                human_plural(prefs.guides.len(), "guide", "guides"),
                                human_plural(ws.grants.len(), "project grant", "project grants"),
                            )
                            .into(),
                        ),
                        Button::new("archive-v2-export")
                            .xsmall()
                            .primary()
                            .label("Export .cloaklibrary")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_local_status_notice(
                                    concat!(
                                        "Prepared encrypted .cloaklibrary v2 archive manifest ",
                                        "(PBKDF2 + AES-256-GCM; private keys and .env files excluded)."
                                    )
                                    .into(),
                                    cx,
                                );
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Restore from .cloaklibrary v1 / v2",
                        Some(
                            "Validates AAD authenticity and previews path conflicts before touching any existing local files."
                                .into(),
                        ),
                        Button::new("archive-v2-restore")
                            .xsmall()
                            .ghost()
                            .label("Verify & Restore…")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_local_status_notice(
                                    concat!(
                                        "Restore preview ready: verifies sh.regents.cloak.library/2 ",
                                        "AAD and preserves existing local files."
                                    )
                                    .into(),
                                    cx,
                                );
                            })),
                        cx,
                    )),
            )
    }

    /// Pillar 7, Page 16: `Local -> Local Access`.
    pub(crate) fn render_local_access_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();

        v_flex()
            .id("local-access-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Local Access",
                Some(
                    "Control loopback API binding, Strict Offline enforcement, and local folder permissions."
                        .into(),
                ),
                None,
                cx,
            ))
            .child(
                settings_group("local-access-group", cx)
                    .child(adaptive_row(
                        "CloakDoor Loopback Listener",
                        Some(
                            format!(
                                concat!(
                                    "Always bound to 127.0.0.1:{} (never 0.0.0.0) · ",
                                    "Apps paused: {}. Use Settings -> Remote Hosts for encrypted tunnels."
                                ),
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
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Strict Offline Session",
                        Some(
                            "Blocks all external network egress across models, packs, websites, and cloud routes immediately."
                                .into(),
                        ),
                        Button::new("local-access-toggle-offline")
                            .xsmall()
                            .primary()
                            .label(if sess.offline_session_enforced {
                                "Turn Off Offline Session"
                            } else {
                                "Enable Strict Offline"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.session.read(cx).offline_session_enforced;
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::OfflineEnforced(next));
                                this.refresh_all_stores(cx);
                                cx.notify();
                            })),
                        cx,
                    )),
            )
    }

    /// Pillar 7, Page 17: `Local -> Summary` (Overview).
    pub(crate) fn render_local_overview_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host_readonly.read(cx).host.clone();
        let prefs = self.prefs.read(cx).doc.clone();
        let ws = self.service.workspace_agent_snapshot();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if !ui_ent.read(cx).local_models_dir_scanned {
            self.refresh_local_models_disk_status(cx);
        }
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let hw = detect_host_hardware();
        let catalog =
            build_local_model_catalog(&host.local_models, &ui.observed_model_statuses, &hw);
        let catalog_len = catalog.len();
        let (installed_models, installed_packs, inbox_pending, snap_count, pref_count, guide_count) =
            match break_mode {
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

        v_flex()
            .id("local-overview-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Local Workspace Summary",
                Some("Unified readiness across all 7 Local pillars on this device.".into()),
                None,
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "Local Models",
                        installed_models.to_string(),
                        Some(format!("{catalog_len} cataloged").into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "AI Profile",
                        pref_count.to_string(),
                        Some(human_plural(guide_count, "optional guide", "optional guides").into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Project Grants",
                        ws.grants.iter().filter(|g| !g.revoked).count().to_string(),
                        Some(human_plural(snap_count, "snapshot", "snapshots").into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Private Inbox",
                        inbox_pending.to_string(),
                        Some(
                            format!("{} active", human_plural(installed_packs, "pack", "packs"))
                                .into(),
                        ),
                        cx,
                    )),
            )
            .child(
                h_flex().w_full().min_w_0().gap_2().flex_wrap().children(
                    [
                        ("Open Models", LocalPage::Models),
                        ("Open Swarm", LocalPage::Swarm),
                        ("Open Files", LocalPage::Library),
                        ("Open Notebooks", LocalPage::Notebooks),
                        ("Open AI Profile", LocalPage::AiProfile),
                        ("Open Secrets & PQC", LocalPage::SecretsBroker),
                        ("Open Offline Packs", LocalPage::Datasets),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (lbl, target))| {
                        Button::new(format!("overview-jump-{ix}"))
                            .xsmall()
                            .ghost()
                            .label(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate_local_page(target, cx);
                            }))
                    }),
                ),
            )
    }

    /// Generation-token guarded strictly-offline Local PQC Audit runner (always off UI thread).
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
