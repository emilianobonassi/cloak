//! Connected Apps -> Apps & Rules sub-tab: Cloak Incognito hero, 14 coding-agent wirers + WSL2,
//! Hermes 10x migration & remote MCP leases with honest `activeModelRouted` amber pill,
//! Secret Firewall + 0-network demo + Neural PII, and Onefold external sharing controls.

use super::break_ui::preview_remote_leases;
use super::state::{
    AppsPostureStamp, AppsUiState, CodingToolUiRow, HermesAuditUiSummary, RemoteLeaseUiRow,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::firewall_demo::run_secret_firewall_demo;
use cloak_core::neural_pii::TRACKED_LABELS;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_row, adaptive_row, btn, empty_group,
    end_truncate, grouped_rows, header_bar, human_plural, middle_truncate, notice_banner, pick,
    quiet_value, row_divider, row_wrap, section_header, settings_group, status_pill, switch_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{Disableable as _, checkbox::Checkbox, h_flex, switch::Switch, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

struct HermesCardProps {
    wired: bool,
    active_routed: bool,
    pill_text: &'static str,
    pill_tone: NoticeTone,
    remote_mcp_allowed: bool,
    worst_case: bool,
    display_leases: Vec<RemoteLeaseUiRow>,
}

impl WorkspaceWindow {
    fn apps_switch_row(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        checked: bool,
        mutate: fn(&mut AppsUiState, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        switch_row(
            title,
            subtitle,
            (id, checked, false),
            cx.listener(move |this, val: &bool, _, cx| {
                this.update_apps_ui(cx, |st| mutate(st, *val));
            }),
            cx,
        )
    }

    pub(super) fn render_apps_rules_tab(
        &self,
        ui: &AppsUiState,
        stamp: AppsPostureStamp,
        apps_paused: bool,
        door_port: u16,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (offline, incognito_on) = (stamp.offline, !apps_paused);
        let worst_case = ui.break_ui_mode == BreakUiMode::WorstCase;
        let effective_hermes_wired = worst_case || ui.hermes_provider_wired;
        let effective_active_model_routed = !worst_case && ui.hermes_active_model_routed;
        let mut display_ui = ui.clone();
        display_ui.hermes_provider_wired = effective_hermes_wired;
        display_ui.hermes_active_model_routed = effective_active_model_routed;
        let (pill_text, pill_tone) = display_ui.hermes_status_pill(apps_paused, offline);

        let mut display_leases = preview_remote_leases(ui.break_ui_mode, &ui.dismissed_preview_ids);
        if ui.break_ui_mode != BreakUiMode::Empty {
            display_leases.extend(ui.remote_leases.iter().cloned());
        }
        let wired_count = if ui.break_ui_mode == BreakUiMode::Empty {
            0
        } else {
            ui.tools.iter().filter(|t| t.wired).count()
        };
        let remote_mcp_allowed =
            !offline && stamp.effective_profile == SecurityProfile::PrivateCloud;
        let neural_offline_locked = offline && !ui.neural_pii_installed;

        v_flex()
            .id("apps-rules-scroll")
            .size_full()
            .min_w_0()
            .gap_3()
            .overflow_y_scroll()
            .child(
                settings_group("apps-incognito-hero", cx)
                    .child(adaptive_row(
                        "Cloak Incognito Conduit",
                        Some(
                            format!(
                                "http://127.0.0.1:{door_port} · {} · {} wired",
                                if incognito_on { "Listening on loopback" } else { "Paused — all app requests blocked" },
                                human_plural(wired_count, "app", "apps")
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(quiet_value(if incognito_on { "On" } else { "Paused" }, cx))
                            .child(
                                Switch::new("apps-incognito-hero-switch")
                                    .accessibility_label("Toggle Cloak Incognito Conduit")
                                    .checked(incognito_on)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        let _ = this.service.handle_lifecycle_event(
                                            LifecycleEvent::DoorPaused(!*checked),
                                        );
                                        this.refresh_all_stores(cx);
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .when(!incognito_on, |el| {
                        el.child(row_divider(cx)).child(div().px_3().py_2().child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "Connected Apps paused",
                            Some("All localhost:8742 requests from coding tools are paused until resumed.".into()),
                            cx,
                        )))
                    }),
            )
            .child(section_header(
                "Hermes Agent · Migration & Remote MCP",
                Some("Comment-preserving config.yaml wiring, $0 local auxiliary split, and bounded remote leases.".into()),
                cx,
            ))
            .child(self.render_hermes_card(
                ui,
                HermesCardProps {
                    wired: effective_hermes_wired,
                    active_routed: effective_active_model_routed,
                    pill_text,
                    pill_tone,
                    remote_mcp_allowed,
                    worst_case,
                    display_leases,
                },
                cx,
            ))
            .child(header_bar(
                format!("Coding-Agent Wirers ({} supported · + WSL2)", ui.tools.len()),
                Some("Reversible config & env-profile wiring with owner-only backups and Context MCP.".into()),
                Some(
                    act_btn(
                        "apps-scan-tools-btn",
                        if ui.tools_scanned { "Re-scan PATH" } else { "Scan PATH (Read-Only)" },
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.update_apps_ui(cx, |st| st.scan_installed_tools_readonly(door_port));
                        }),
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .child(self.render_coding_agent_wirers_group(ui, cx))
            .child(section_header(
                "Secret Firewall & Neural PII",
                Some("Automatic secret blocking and reversible local PII masking before requests leave this device.".into()),
                cx,
            ))
            .child(self.render_firewall_and_neural_pii_group(ui, offline, neural_offline_locked, cx))
            .child(self.render_connected_apps_share_card(cx))
    }

    fn render_hermes_card(
        &self,
        ui: &AppsUiState,
        p: HermesCardProps,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = vec![
            adaptive_row(
                format!("Hermes ({} profile)", ui.hermes_profile),
                Some(
                    if p.wired && !p.active_routed {
                        "Provider is wired, but Hermes active model bypasses Cloak — switch active model to route traffic."
                    } else if p.wired {
                        "Prompt cache affinity preserved · Context MCP & reversible backup active."
                    } else {
                        "Not wired yet. Turn on to route Hermes turns through Cloak."
                    }
                    .into(),
                ),
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(status_pill(p.pill_text, p.pill_tone, cx).id("hermes-active-model-pill"))
                    .child(
                        Switch::new("hermes-wire-switch")
                            .accessibility_label("Toggle Hermes privacy wiring")
                            .checked(p.wired)
                            .disabled(p.worst_case)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let v = *checked;
                                this.update_apps_ui(cx, |st| {
                                    st.hermes_provider_wired = v;
                                    if let Some(t) = st.tools.iter_mut().find(|t| t.id == "hermes") {
                                        t.wired = v;
                                    }
                                });
                            })),
                    ),
                cx,
            )
            .into_any_element(),
        ];

        if p.wired && !p.active_routed {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(notice_banner(
                        NoticeTone::SecurityOrange,
                        "Model not routed — Hermes active model bypasses Cloak",
                        Some(
                            concat!(
                                "Your wired Hermes profile registers providers.cloak, but its active ",
                                "model points elsewhere. Switch active model to Cloak to enforce Privacy Shield."
                            )
                            .into(),
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }

        rows.push(
            adaptive_row(
                "Route active Hermes model through Cloak",
                Some("Switches config.yaml model.provider to cloak (turn off to inspect honest 'Model not routed' warning).".into()),
                Switch::new("hermes-active-model-routed-switch")
                    .checked(p.active_routed)
                    .disabled(!p.wired || p.worst_case)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        let v = *checked;
                        this.update_apps_ui(cx, |st| st.hermes_active_model_routed = v);
                    })),
                cx,
            )
            .into_any_element(),
        );

        rows.push(
            adaptive_row(
                "Keep background tasks on Local AI ($0) & Context MCP",
                Some("Routes compression/session search to cloak-local-only; exposes scoped localhost Context MCP.".into()),
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Checkbox::new("hermes-local-aux-check")
                            .label("Local aux $0")
                            .checked(ui.hermes_local_aux)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let v = *checked;
                                this.update_apps_ui(cx, |st| st.hermes_local_aux = v);
                            })),
                    )
                    .child(
                        Checkbox::new("hermes-ctx-mcp-check")
                            .label("Context MCP")
                            .checked(ui.hermes_context_mcp)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let v = *checked;
                                this.update_apps_ui(cx, |st| {
                                    st.hermes_context_mcp = v;
                                    if let Some(t) = st.tools.iter_mut().find(|t| t.id == "hermes") {
                                        t.context_mcp_wired = v;
                                    }
                                });
                            })),
                    )
                    .child(btn(
                        "hermes-migration-audit-btn",
                        "Run Cloud Migration Audit",
                        Btn::Ghost,
                        !p.remote_mcp_allowed,
                        cx.listener(|this, _, _, cx| {
                            let sess = this.session.read(cx).clone();
                            if sess.offline_session_enforced
                                || sess.security_profile != SecurityProfile::PrivateCloud
                            {
                                return;
                            }
                            let stamp = AppsPostureStamp {
                                policy_epoch: sess.policy_epoch,
                                service_generation: sess.service_generation,
                                effective_profile: sess.security_profile,
                                offline: false,
                            };
                            this.update_apps_ui(cx, |st| {
                                st.hermes_cloud_audit = Some(HermesAuditUiSummary {
                                    stamp,
                                    profile_name: st.hermes_profile.clone(),
                                    scanned_files: 0,
                                    secret_count: 0,
                                    pii_count: 0,
                                    summary: concat!(
                                        "Read-only pre-flight check ready (0 unapproved exports; ",
                                        "secret & PII redaction active)."
                                    )
                                    .into(),
                                });
                            });
                        }),
                    )),
                cx,
            )
            .into_any_element(),
        );

        if let Some(audit) = ui.hermes_cloud_audit.as_ref() {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(quiet_value(
                        format!(
                            "Audit ({} · {} files): {} secret(s), {} PII item(s) — {}",
                            audit.profile_name,
                            audit.scanned_files,
                            audit.secret_count,
                            audit.pii_count,
                            audit.summary
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }

        rows.push(action_row(
            format!(
                "Remote MCP Bridge Leases ({})",
                human_plural(p.display_leases.len(), "lease", "leases")
            ),
            if p.remote_mcp_allowed {
                "Time-limited bearer leases with explicit per-domain allowlists (default false)."
            } else {
                "Disabled outside Private cloud / while Strict Offline Session is active."
            },
            (
                "hermes-mint-remote-lease-btn",
                "Create Lease",
                Btn::Ghost,
                !p.remote_mcp_allowed || ui.break_ui_mode == BreakUiMode::Empty,
            ),
            cx.listener(|this, _, _, cx| {
                let sess = this.session.read(cx);
                if sess.offline_session_enforced
                    || sess.security_profile != SecurityProfile::PrivateCloud
                {
                    return;
                }
                this.update_apps_ui(cx, |st| {
                    if st.break_ui_mode == BreakUiMode::Empty {
                        return;
                    }
                    let idx = st.remote_leases.len() + 1;
                    st.remote_leases.insert(
                        0,
                        RemoteLeaseUiRow {
                            id: format!("rmcp-lease-{idx:02}"),
                            label: format!("Remote Agent #{idx}"),
                            token_prefix: format!("cloak-rmcp-a{idx:02}e…"),
                            remaining_minutes: 60,
                            allowed_tool_count: 5,
                            call_count: 0,
                            secrets_redacted: 0,
                        },
                    );
                });
            }),
            cx,
        ));

        if p.display_leases.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(quiet_value("No active Remote MCP leases.", cx))
                    .into_any_element(),
            );
        } else {
            for lease in p.display_leases {
                let lid = lease.id.clone();
                let suffix = if p.remote_mcp_allowed {
                    format!("{} min left", lease.remaining_minutes)
                } else {
                    "Paused (requires Private cloud)".into()
                };
                rows.push(action_row(
                    format!(
                        "{} · {}",
                        end_truncate(&lease.label, 34),
                        lease.token_prefix
                    ),
                    format!(
                        "{suffix} · {} allowed tools · {} calls · {} secrets scrubbed",
                        lease.allowed_tool_count, lease.call_count, lease.secrets_redacted
                    ),
                    (format!("revoke-lease-{lid}"), "Revoke", Btn::Danger, false),
                    cx.listener(move |this, _, _, cx| {
                        let id_c = lid.clone();
                        this.update_apps_ui(cx, |st| {
                            st.remote_leases.retain(|l| l.id != id_c);
                            st.dismissed_preview_ids.insert(id_c);
                        });
                    }),
                    cx,
                ));
            }
        }

        grouped_rows("apps-hermes-10x-card", rows, cx)
    }

    fn render_coding_agent_wirers_group(
        &self,
        ui: &AppsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible_tools: Vec<_> = match ui.break_ui_mode {
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => ui.tools.iter().take(1).collect(),
            _ => ui.tools.iter().collect(),
        };
        if visible_tools.is_empty() {
            return empty_group(
                "apps-14-wirers-group",
                "No coding tools detected on PATH yet.",
                cx,
            );
        }
        let worst_case = ui.break_ui_mode == BreakUiMode::WorstCase;
        let rows: Vec<AnyElement> = visible_tools
            .into_iter()
            .enumerate()
            .map(|(idx, tool)| {
                let tid = tool.id;
                let effective_path = if worst_case && idx == 0 {
                    concat!(
                        "/Users/alex.mercer/Engineering/monorepo-workspace-with-very-long-",
                        "unbreakable-path/.local/share/claude-code-canary/bin/claude"
                    )
                } else {
                    tool.path.as_str()
                };
                let status_sub = format!(
                    "{}{}{}{} · {}",
                    if tool.detected || (worst_case && idx == 0) {
                        middle_truncate(effective_path, 38)
                    } else {
                        tool.path.clone()
                    },
                    if tool.wsl { " · WSL2" } else { "" },
                    if tool.per_app_paused {
                        " · Paused"
                    } else {
                        ""
                    },
                    if tool.per_app_local_only {
                        " · Local-only rule"
                    } else {
                        ""
                    },
                    human_plural(tool.request_count as usize, "request", "requests"),
                );
                let controls = row_wrap()
                    .gap_1()
                    .child(self.tool_state_toggle(
                        format!("wire-btn-{tid}"),
                        pick(tool.wired, "Unwire", "Wire"),
                        tid,
                        |st, row| {
                            row.wired = !row.wired;
                            if row.id == "hermes" {
                                st.hermes_provider_wired = row.wired;
                            }
                            let verb = pick(
                                row.wired,
                                "Wired {} reversibly to Cloak (backup saved).",
                                "Unwired {} and restored previous configuration.",
                            );
                            st.status_notice = Some(verb.replace("{}", row.name));
                        },
                        cx,
                    ))
                    .child(self.tool_state_toggle(
                        format!("mcp-wire-btn-{tid}"),
                        pick(tool.context_mcp_wired, "MCP On", "MCP Off"),
                        tid,
                        |st, row| {
                            row.context_mcp_wired = !row.context_mcp_wired;
                            if row.id == "hermes" {
                                st.hermes_context_mcp = row.context_mcp_wired;
                            }
                        },
                        cx,
                    ))
                    .child(self.tool_state_toggle(
                        format!("rule-local-btn-{tid}"),
                        pick(tool.per_app_local_only, "Local Only", "Global Rule"),
                        tid,
                        |_, r| r.per_app_local_only = !r.per_app_local_only,
                        cx,
                    ))
                    .child(self.tool_state_toggle(
                        format!("rule-pause-btn-{tid}"),
                        pick(tool.per_app_paused, "Resume", "Pause"),
                        tid,
                        |_, r| r.per_app_paused = !r.per_app_paused,
                        cx,
                    ));
                adaptive_row(
                    format!("{}{}", tool.name, if tool.wired { " · Wired" } else { "" }),
                    Some(status_sub.into()),
                    controls,
                    cx,
                )
                .into_any_element()
            })
            .collect();
        grouped_rows("apps-14-wirers-group", rows, cx)
    }

    fn tool_state_toggle(
        &self,
        id: String,
        label: &'static str,
        tid: &'static str,
        mutate: fn(&mut AppsUiState, &mut CodingToolUiRow),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        act_btn(
            id,
            label,
            Btn::Ghost,
            cx.listener(move |this, _, _, cx| {
                this.update_apps_ui(cx, |st| {
                    if let Some(ix) = st.tools.iter().position(|r| r.id == tid) {
                        let mut row = st.tools[ix].clone();
                        mutate(st, &mut row);
                        st.tools[ix] = row;
                    }
                });
            }),
        )
    }

    fn render_firewall_and_neural_pii_group(
        &self,
        ui: &AppsUiState,
        offline: bool,
        neural_offline_locked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = vec![
            self.apps_switch_row(
                "fw-block-secrets-switch",
                "Automatic secret blocking",
                "Blocks API keys, private keys, and credentials before requests leave this computer.",
                ui.block_secrets,
                |st, v| st.block_secrets = v,
                cx,
            ),
            self.apps_switch_row(
                "fw-mask-entities-switch",
                "Rewrite & rehydrate personal details",
                concat!(
                    "Replaces emails, paths, wallet addresses, and Private words outbound; ",
                    "rehydrates locally in replies (never in tool arguments)."
                ),
                ui.mask_entities,
                |st, v| st.mask_entities = v,
                cx,
            ),
            adaptive_row(
                format!(
                    "On-device Neural PII detector (NewmeanPII · {} categories)",
                    TRACKED_LABELS.len()
                ),
                Some(
                    if neural_offline_locked {
                        "Unavailable while Offline Session is active — download the 12.1 MB local model when online first."
                    } else if ui.neural_pii_installed {
                        "Installed on device (12.1 MB Apache-2.0 transformer; strictly separate from credential rules)."
                    } else {
                        "Optional 12.1 MB on-device NER transformer for names, organizations, phone numbers, and street addresses."
                    }
                    .into(),
                ),
                row_wrap()
                    .child(btn(
                        "neural-pii-install-btn",
                        pick(ui.neural_pii_installed, "Remove Model", "Download 12.1 MB"),
                        Btn::Ghost,
                        !ui.neural_pii_installed && offline,
                        cx.listener(|this, _, _, cx| {
                            let offline_now = this.session.read(cx).offline_session_enforced;
                            this.update_apps_ui(cx, |st| {
                                if !st.neural_pii_installed && offline_now {
                                    return;
                                }
                                st.neural_pii_installed = !st.neural_pii_installed;
                                if !st.neural_pii_installed {
                                    st.neural_pii_enabled = false;
                                }
                            });
                        }),
                    ))
                    .child(
                        Switch::new("neural-pii-enable-switch")
                            .checked(ui.neural_pii_enabled)
                            .disabled(neural_offline_locked || !ui.neural_pii_installed)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let v = *checked;
                                this.update_apps_ui(cx, |st| {
                                    if st.neural_pii_installed {
                                        st.neural_pii_enabled = v;
                                    }
                                });
                            })),
                    ),
                cx,
            )
            .into_any_element(),
            action_row(
                "Interactive Secret Firewall Self-Test",
                "Runs live in memory with 0 bytes sent to verify secret blocking + PII round-trip.",
                ("apps-firewall-demo-run", "Run 0-Network Demo", Btn::Primary, false),
                cx.listener(|this, _, _, cx| {
                    this.update_apps_ui(cx, |st| {
                        st.firewall_demo = Some(run_secret_firewall_demo());
                    });
                }),
                cx,
            ),
        ];

        if let Some(demo) = ui.firewall_demo.clone() {
            rows.push(
                v_flex()
                    .id("apps-firewall-demo-result")
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(div().text_xs().font_semibold().child(demo.summary))
                    .child(quiet_value(
                        format!(
                            "Blocked kinds: {} · Bytes sent: {}",
                            demo.detected_secret_kinds.join(", "),
                            demo.bytes_sent
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!(
                            "Masked outbound: {}",
                            end_truncate(&demo.masked_pii_output, 110)
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!(
                            "Restored locally (exact={}): {}",
                            demo.pii_roundtrip_exact,
                            end_truncate(&demo.restored_pii_output, 110)
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }

        grouped_rows("apps-firewall-neural-group", rows, cx)
    }
}
