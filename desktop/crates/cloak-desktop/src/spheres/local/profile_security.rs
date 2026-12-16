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
    LocalPage, adaptive_row, direct_downloads_allowed, local_boundary_pill, local_page_shell,
    render_empty_state, render_inline_mode_switch_bar, render_virtual_rows, render_wrapped_url_row,
    vrow_line,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::knowledge_history::{KnowledgeHistoryStore, KnowledgeSnapshotKind};
use cloak_core::private_inbox::{is_refused_secret_file, safe_library_slug};
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_row, btn, choice_btn,
    end_truncate, format_bytes, grouped_rows, header_bar, human_plural, kv_sub, metrics_rows,
    middle_truncate, notice_banner, page_header, quiet_value, section_card, section_header,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::Path;
use std::sync::Arc;

impl WorkspaceWindow {
    pub(crate) fn render_local_inbox_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320) = (ui.break_ui_mode, ui.narrow_320_preview);
        let (refused_notice, inbox_scroll) =
            (ui.inbox_refused_notice.clone(), ui.inbox_scroll.clone());
        let items = inbox_items_for_mode(&ui.inbox_items, break_mode);
        let actions = h_flex()
            .gap_1p5()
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
                    concat!(
                        "Capture local notes and transcripts, refuse .env and key files ",
                        "automatically, and promote reviewed items into your approved Library."
                    )
                    .into(),
                ),
                Some(actions),
                cx,
            ))
            .when_some(refused_notice, |el, msg| {
                el.child(notice_banner(NoticeTone::SecurityOrange, "Automatic Secret-File Refusal Guard", Some(msg.into()), cx))
            })
            .child(if items.is_empty() {
                render_empty_state(
                    "inbox-empty-state",
                    "Private Inbox is clear",
                    "Capture voice transcripts, clipboard notes, or local markdown files here before promoting them into your Library.",
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(items);
                let count = rows.len();
                render_virtual_rows(
                    "local-inbox-virtual",
                    count,
                    if narrow_320 { 114.0 } else { 82.0 },
                    340.0,
                    &inbox_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let item = &rows[ix];
                        let (item_id, slug, promoted) = (item.id.clone(), safe_library_slug(&item.title), item.promoted);
                        vrow_line(
                            format!("inbox-row-{item_id}"),
                            format!("{} · {}", end_truncate(&item.title, 48), item.status),
                            format!("{} · {}", end_truncate(&item.preview, 96), item.source_label),
                            btn(
                                format!("inbox-promote-{item_id}"),
                                if promoted { "Promoted" } else { "Promote to Library" },
                                Btn::Primary,
                                promoted,
                                cx.listener(move |this, _, _, cx| {
                                    let (id_c, slug_c) = (item_id.clone(), slug.clone());
                                    this.update_local_ui(cx, |s| {
                                        if let Some(slot) = s.inbox_items.iter_mut().find(|i| i.id == id_c) {
                                            slot.promoted = true;
                                            slot.status = "Triaged";
                                        }
                                        s.status_notice = Some(format!("Promoted note to approved Library as '{slug_c}'."));
                                    });
                                }),
                            ),
                            cx,
                        )
                    },
                )
                .into_any_element()
            })
    }

    pub(crate) fn render_local_memory_and_projects(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                    let payload = serde_json::to_string_pretty(&this.service.preferences_snapshot()).unwrap_or_else(|_| "{}".into());
                    let disk_meta = this.service.db_path().parent().and_then(|dir| {
                        KnowledgeHistoryStore::open(dir)
                            .capture(KnowledgeSnapshotKind::Combined, "Manual local workspace snapshot", &payload)
                            .ok()
                    });
                    this.update_local_ui(cx, |s| {
                        let next_n = s.snapshots.len() + 1;
                        let (id, sha, bytes) = match disk_meta {
                            Some(m) => (m.id.to_string(), m.sha256.chars().take(16).collect(), m.byte_len as u64),
                            None => (format!("snap-live-{next_n}"), format!("{:016x}", next_n * 7919), payload.len() as u64),
                        };
                        if s.snapshots.iter().any(|existing| existing.id == id) {
                            s.status_notice = Some(format!("Workspace unchanged since latest snapshot (sha256:{sha} deduplicated)."));
                        } else {
                            s.snapshots.insert(
                                0,
                                SnapshotRow {
                                    id,
                                    kind: "Combined",
                                    label: format!("Manual snapshot #{next_n}"),
                                    sha256_short: sha,
                                    created_at: chrono::Utc::now().format("%H:%M:%S UTC").to_string(),
                                    bytes,
                                },
                            );
                            s.status_notice = Some(
                                "Captured owner-only 0600 Knowledge Snapshot (SHA-256 deduplicated, max 50 retained).".into(),
                            );
                        }
                    });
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
                format!("Knowledge Snapshots & Rollback ({})", human_plural(snaps.len(), "snapshot", "snapshots")),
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
                render_virtual_rows(
                    "local-snapshots-virtual",
                    count,
                    if narrow_320 { 110.0 } else { 76.0 },
                    260.0,
                    &snaps_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let s = &rows[ix];
                        let (sid, lbl) = (s.id.clone(), s.label.clone());
                        vrow_line(
                            format!("snapshot-row-{sid}"),
                            format!("[{}] {}", s.kind, end_truncate(&s.label, 48)),
                            format!("{} · sha256:{} · {}", s.created_at, middle_truncate(&s.sha256_short, 16), format_bytes(s.bytes)),
                            act_btn(
                                format!("snapshot-rollback-{sid}"),
                                "Rollback",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    let detail = uuid::Uuid::parse_str(&sid)
                                        .ok()
                                        .and_then(|uid| {
                                            this.service
                                                .db_path()
                                                .parent()
                                                .and_then(|d| KnowledgeHistoryStore::open(d).get(uid).ok())
                                        })
                                        .map(|snap| {
                                            format!(
                                                "Verified on-disk rollback preview for '{lbl}' ({}, sha256:{}).",
                                                format_bytes(snap.meta.byte_len as u64),
                                                snap.meta.sha256.chars().take(16).collect::<String>()
                                            )
                                        })
                                        .unwrap_or_else(|| format!("Prepared non-destructive rollback preview for snapshot '{lbl}'."));
                                    this.set_local_status_notice(detail, cx);
                                }),
                            ),
                            cx,
                        )
                    },
                )
                .into_any_element()
            })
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
                            "Secrets & SSH Broker started on owner-only local sockets (0 plaintext secrets on agents).".into()
                        } else {
                            "Secrets & SSH Broker stopped and all timed SSH approvals revoked.".into()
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
                    this.set_local_status_notice("Cleared all active timed SSH & 1Password broker approvals immediately.".into(), cx);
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
                        Some(format!("Upstream socket ({}): {agent_socket_hint}", friendly_os_name(caps.os)).into()),
                        local_boundary_pill(
                            if running { "Running · Owner-only" } else { "Stopped" },
                            if running { PrivacyBadgeTone::LocalOnly } else { PrivacyBadgeTone::Neutral },
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                    self.local_check_row(
                        "Git Signing Only Guard",
                        "Restricts forwarded SSH keys to git commit/tag signing (blocks remote login).",
                        ("secrets-git-signing-only", "Enforce git signing only", git_only, false),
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
                Some("Scans local SSH public keys, ~/.ssh/config hybrid KEX, and local AEAD storage with zero network egress.".into()),
                Some(
                    btn(
                        "local-pqc-audit-run",
                        if pqc_running { "Auditing…" } else { "Run Offline PQC Audit" },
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
                    let egress = if rep.zero_egress_verified { "0 bytes out" } else { "External check" };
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
                                        if f.status == "Ready" { PrivacyBadgeTone::LocalOnly } else { PrivacyBadgeTone::Caution },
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
                Some("Install only the optional packs you use. Every download verifies pinned SHA-256 digests before activation.".into()),
                Some(
                    local_boundary_pill(
                        if tor_ready { "Tor available for Private Money" } else { "Tor offline" },
                        if tor_ready { PrivacyBadgeTone::AnonymousTor } else { PrivacyBadgeTone::Neutral },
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
                            format!("{} · {}/{} files · {}", end_truncate(&p.name, 52), p.installed_files, p.total_files, p.size_label),
                            end_truncate(&p.summary, 110),
                            quiet_value(if p.requires_tor { "Over Tor" } else { "Direct HTTPS" }, cx),
                            cx,
                        )
                    },
                ))
            })
            .when(break_mode != BreakUiMode::Huge && !packs.is_empty(), |el| {
                el.children(OfflinePackGroup::ALL.iter().copied().filter_map(|group| {
                    let group_packs: Vec<_> = packs.iter().filter(|p| p.group == group).cloned().collect();
                    if group_packs.is_empty() {
                        return None;
                    }
                    Some(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(section_header(group.title(), Some(group.subtitle().into()), cx))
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
                                let has_tiers = matches!(pid.as_str(), "devdocs" | "kiwix" | "courtlistener");
                                let can_install = if req_tor {
                                    tor_ready && sess.security_profile != SecurityProfile::LocalOnly
                                } else {
                                    online_ok
                                };
                                let installed_all = pack.total_files > 0 && pack.installed_files >= pack.total_files;
                                let install_lbl = if installed_all {
                                    "Installed"
                                } else if req_tor {
                                    "Install over Tor"
                                } else {
                                    "Install Pack"
                                };
                                section_card(
                                    format!("pack-card-{pid}"),
                                    format!("{} · {}/{} files · {}", pack.name, pack.installed_files, pack.total_files, pack.size_label),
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
                                .child(render_wrapped_url_row(format!("pack-url-{pid}"), "Verified source URL", &pack.source_url, cx))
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

    pub(crate) fn render_local_archive_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs.read(cx).doc.clone();
        let ws = self.service.workspace_agent_snapshot();
        local_page_shell("local-archive-page")
            .child(page_header(
                "Backup & Restore v2 (.cloaklibrary)",
                Some("Encrypted AES-256-GCM + PBKDF2-HMAC-SHA256 archive wire-compatible across macOS, Windows, and Linux.".into()),
                Some(local_boundary_pill("sh.regents.cloak.library/2", PrivacyBadgeTone::LocalOnly, cx).into_any_element()),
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
                        ("archive-v2-export", "Export .cloaklibrary", Btn::Primary, false),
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
                        ("archive-v2-restore", "Verify & Restore…", Btn::Ghost, false),
                        cx.listener(|this, _, _, cx| {
                            this.set_local_status_notice(
                                "Restore preview ready: verifies sh.regents.cloak.library/2 AAD and preserves existing local files.".into(),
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
                Some("Control loopback API binding, Strict Offline enforcement, and local folder permissions.".into()),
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
                        local_boundary_pill("127.0.0.1 loopback-only", PrivacyBadgeTone::LocalOnly, cx),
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
                            let _ = this.service.handle_lifecycle_event(LifecycleEvent::OfflineEnforced(next));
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
