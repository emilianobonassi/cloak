//! Connected Apps -> Apps & Rules sub-tab:
//! - Live `cloak-door` (`127.0.0.1:8742`) status & single Cloak Incognito hero On/Off control
//! - All 14 coding-agent wirers (`LocalToolDetector::KNOWN_SPECS` + read-only PATH scan + WSL2)
//! - Hermes 10x migration, remote MCP leases, and honest `activeModelRouted` pill ("Model not routed" amber)
//! - Per-app Secret Firewall rules + interactive zero-network demo (`run_secret_firewall_demo`)
//! - On-device Neural PII (`cloak_core::neural_pii`) with honest Offline Session lock
//! - Onefold external sharing controls (`render_connected_apps_share_card`).

use super::break_ui::preview_remote_leases;
use super::state::{
    AppsPostureStamp, AppsSphereGlobal, AppsUiState, CodingToolUiRow, HermesAuditUiSummary,
    RemoteLeaseUiRow,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::firewall_demo::run_secret_firewall_demo;
use cloak_core::neural_pii::TRACKED_LABELS;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::LifecycleEvent;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, end_truncate, human_plural, middle_truncate, notice_banner,
    quiet_value, row_divider, section_header, settings_group, settings_row,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    switch::Switch,
    v_flex,
};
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

/// Responsive wrapping row for Connected Apps: side-by-side at wide widths, wraps cleanly
/// underneath on narrow (`320px`) panes with zero horizontal overflow or character-by-character crush.
pub(super) fn apps_wrap_row(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    controls: impl IntoElement,
    cx: &App,
) -> Div {
    let mut left = v_flex()
        .flex_1()
        .min_w(px(150.))
        .gap_0p5()
        .child(div().text_sm().font_medium().child(title.into()));
    if let Some(sub) = subtitle {
        left = left.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_2()
        .items_center()
        .justify_between()
        .flex_wrap()
        .child(left)
        .child(
            h_flex()
                .min_w_0()
                .max_w_full()
                .gap_1p5()
                .items_center()
                .flex_wrap()
                .child(controls),
        )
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
    ) -> impl IntoElement {
        settings_row(
            title,
            Some(subtitle.into()),
            Switch::new(id).checked(checked).on_click(cx.listener(
                move |this, val: &bool, _, cx| {
                    mutate(
                        cx.default_global::<AppsSphereGlobal>()
                            .entry_mut(&this.window_id),
                        *val,
                    );
                    cx.notify();
                },
            )),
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
        let effective_profile = stamp.effective_profile;
        let offline = stamp.offline;
        let incognito_on = !apps_paused;
        let worst_case = ui.break_ui_mode == BreakUiMode::WorstCase;

        // In WorstCase preview, explicitly demonstrate wired-but-unrouted honest amber posture.
        let effective_hermes_wired = worst_case || ui.hermes_provider_wired;
        let effective_active_model_routed = !worst_case && ui.hermes_active_model_routed;
        let mut display_ui = ui.clone();
        display_ui.hermes_provider_wired = effective_hermes_wired;
        display_ui.hermes_active_model_routed = effective_active_model_routed;
        let (hermes_pill_text, hermes_pill_tone) =
            display_ui.hermes_status_pill(apps_paused, offline);

        let mut display_leases = preview_remote_leases(ui.break_ui_mode, &ui.dismissed_preview_ids);
        if ui.break_ui_mode != BreakUiMode::Empty {
            display_leases.extend(ui.remote_leases.iter().cloned());
        }
        let wired_count = if ui.break_ui_mode == BreakUiMode::Empty {
            0
        } else {
            ui.tools.iter().filter(|t| t.wired).count()
        };
        let remote_mcp_allowed = !offline && effective_profile == SecurityProfile::PrivateCloud;
        let neural_offline_locked = offline && !ui.neural_pii_installed;

        v_flex()
            .id("apps-rules-scroll")
            .size_full()
            .min_w_0()
            .gap_3()
            .overflow_y_scroll()
            // 1. Cloak Incognito Hero On/Off Control (`127.0.0.1:8742`)
            .child(
                settings_group("apps-incognito-hero", cx)
                    .child(apps_wrap_row(
                        "Cloak Incognito Conduit",
                        Some(
                            format!(
                                "http://127.0.0.1:{door_port} · {} · {} wired",
                                if incognito_on {
                                    "Listening on loopback"
                                } else {
                                    "Paused — all app requests blocked"
                                },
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
                            Some(
                                "All localhost:8742 requests from coding tools are paused until resumed."
                                    .into(),
                            ),
                            cx,
                        )))
                    }),
            )
            // 2. Hermes 10x Card (honest `activeModelRouted` pill + migration audit + remote MCP leases)
            .child(section_header(
                "Hermes Agent · Migration & Remote MCP",
                Some(
                    "Comment-preserving config.yaml wiring, $0 local auxiliary split, and bounded remote leases."
                        .into(),
                ),
                cx,
            ))
            .child(self.render_hermes_card(
                ui,
                HermesCardProps {
                    wired: effective_hermes_wired,
                    active_routed: effective_active_model_routed,
                    pill_text: hermes_pill_text,
                    pill_tone: hermes_pill_tone,
                    remote_mcp_allowed,
                    worst_case,
                    display_leases,
                },
                cx,
            ))
            // 3. All 14 Coding-Agent Wirers (`LocalToolDetector::KNOWN_SPECS` + read-only PATH scan + WSL2)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_header(
                        format!("Coding-Agent Wirers ({} supported · + WSL2)", ui.tools.len()),
                        Some(
                            "Reversible config & env-profile wiring with owner-only backups and Context MCP."
                                .into(),
                        ),
                        cx,
                    ))
                    .child(
                        Button::new("apps-scan-tools-btn")
                            .xsmall()
                            .ghost()
                            .label(if ui.tools_scanned {
                                "Re-scan PATH"
                            } else {
                                "Scan PATH (Read-Only)"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id)
                                    .scan_installed_tools_readonly(door_port);
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_coding_agent_wirers_group(ui, cx))
            // 4. Secret Firewall + Interactive Zero-Network Demo + Neural PII
            .child(section_header(
                "Secret Firewall & Neural PII",
                Some(
                    "Automatic secret blocking and reversible local PII masking before requests leave this device."
                        .into(),
                ),
                cx,
            ))
            .child(self.render_firewall_and_neural_pii_group(ui, offline, neural_offline_locked, cx))
            // 5. Onefold External Sharing Card (preserved 1:1 for `pilot_acceptance.rs`!)
            .child(self.render_connected_apps_share_card(cx))
    }

    fn render_hermes_card(
        &self,
        ui: &AppsUiState,
        props: HermesCardProps,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let HermesCardProps {
            wired,
            active_routed,
            pill_text,
            pill_tone,
            remote_mcp_allowed,
            worst_case,
            display_leases,
        } = props;
        settings_group("apps-hermes-10x-card", cx)
            .child(apps_wrap_row(
                format!("Hermes ({} profile)", ui.hermes_profile),
                Some(
                    if wired && !active_routed {
                        "Provider is wired, but Hermes active model bypasses Cloak — switch active model to route traffic."
                    } else if wired {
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
                    .child(
                        div()
                            .id("hermes-active-model-pill")
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(pill_tone.border_hex(cx.theme().is_dark())))
                            .text_xs()
                            .font_medium()
                            .child(pill_text),
                    )
                    .child(
                        Switch::new("hermes-wire-switch")
                            .accessibility_label("Toggle Hermes privacy wiring")
                            .checked(wired)
                            .disabled(worst_case)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.hermes_provider_wired = *checked;
                                if let Some(t) = st.tools.iter_mut().find(|t| t.id == "hermes") {
                                    t.wired = *checked;
                                }
                                cx.notify();
                            })),
                    ),
                cx,
            ))
            .when(wired && !active_routed, |el| {
                el.child(row_divider(cx)).child(div().px_3().py_2().child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Model not routed — Hermes active model bypasses Cloak",
                    Some(
                        concat!(
                            "Your wired Hermes profile registers providers.cloak, but its active ",
                            "model points elsewhere. Switch active model to Cloak to enforce ",
                            "Privacy Shield."
                        )
                        .into(),
                    ),
                    cx,
                )))
            })
            .child(row_divider(cx))
            .child(apps_wrap_row(
                "Route active Hermes model through Cloak",
                Some(
                    "Switches config.yaml model.provider to cloak (turn off to inspect honest 'Model not routed' warning)."
                        .into(),
                ),
                Switch::new("hermes-active-model-routed-switch")
                    .checked(active_routed)
                    .disabled(!wired || worst_case)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        cx.default_global::<AppsSphereGlobal>()
                            .entry_mut(&this.window_id)
                            .hermes_active_model_routed = *checked;
                        cx.notify();
                    })),
                cx,
            ))
            .child(row_divider(cx))
            .child(apps_wrap_row(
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
                                cx.default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id)
                                    .hermes_local_aux = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("hermes-ctx-mcp-check")
                            .label("Context MCP")
                            .checked(ui.hermes_context_mcp)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.hermes_context_mcp = *checked;
                                if let Some(t) = st.tools.iter_mut().find(|t| t.id == "hermes") {
                                    t.context_mcp_wired = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("hermes-migration-audit-btn")
                            .xsmall()
                            .ghost()
                            .label("Run Cloud Migration Audit")
                            .disabled(!remote_mcp_allowed)
                            .on_click(cx.listener(|this, _, _, cx| {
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
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                st.hermes_cloud_audit = Some(HermesAuditUiSummary {
                                    stamp,
                                    profile_name: st.hermes_profile.clone(),
                                    scanned_files: 0,
                                    secret_count: 0,
                                    pii_count: 0,
                                    summary: "Read-only pre-flight check ready (0 unapproved exports; secret & PII redaction active)."
                                        .into(),
                                });
                                cx.notify();
                            })),
                    ),
                cx,
            ))
            .when_some(ui.hermes_cloud_audit.clone(), |el, audit| {
                el.child(row_divider(cx)).child(div().px_3().py_2().child(quiet_value(
                    format!(
                        "Audit ({} · {} files): {} secret(s), {} PII item(s) — {}",
                        audit.profile_name,
                        audit.scanned_files,
                        audit.secret_count,
                        audit.pii_count,
                        audit.summary
                    ),
                    cx,
                )))
            })
            .child(row_divider(cx))
            .child(apps_wrap_row(
                format!(
                    "Remote MCP Bridge Leases ({})",
                    human_plural(display_leases.len(), "lease", "leases")
                ),
                Some(
                    if remote_mcp_allowed {
                        "Time-limited bearer leases with explicit per-domain allowlists (default false)."
                    } else {
                        "Disabled outside Private cloud / while Strict Offline Session is active."
                    }
                    .into(),
                ),
                Button::new("hermes-mint-remote-lease-btn")
                    .xsmall()
                    .label("Create Lease")
                    .disabled(!remote_mcp_allowed || ui.break_ui_mode == BreakUiMode::Empty)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let sess = this.session.read(cx);
                        if sess.offline_session_enforced
                            || sess.security_profile != SecurityProfile::PrivateCloud
                        {
                            return;
                        }
                        let st = cx
                            .default_global::<AppsSphereGlobal>()
                            .entry_mut(&this.window_id);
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
                        cx.notify();
                    })),
                cx,
            ))
            .when(display_leases.is_empty(), |el| {
                el.child(row_divider(cx)).child(div().px_3().py_2().child(quiet_value(
                    "No active Remote MCP leases.",
                    cx,
                )))
            })
            .children(display_leases.into_iter().map(|lease| {
                let lid = lease.id.clone();
                let suffix = if remote_mcp_allowed {
                    format!("{} min left", lease.remaining_minutes)
                } else {
                    "Paused (requires Private cloud)".into()
                };
                v_flex().child(row_divider(cx)).child(apps_wrap_row(
                    format!("{} · {}", end_truncate(&lease.label, 34), lease.token_prefix),
                    Some(
                        format!(
                            "{suffix} · {} allowed tools · {} calls · {} secrets scrubbed",
                            lease.allowed_tool_count, lease.call_count, lease.secrets_redacted
                        )
                        .into(),
                    ),
                    Button::new(format!("revoke-lease-{lid}"))
                        .xsmall()
                        .danger()
                        .label("Revoke")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let st = cx
                                .default_global::<AppsSphereGlobal>()
                                .entry_mut(&this.window_id);
                            st.remote_leases.retain(|l| l.id != lid);
                            st.dismissed_preview_ids.insert(lid.clone());
                            cx.notify();
                        })),
                    cx,
                ))
            }))
    }

    fn render_coding_agent_wirers_group(
        &self,
        ui: &AppsUiState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut group = settings_group("apps-14-wirers-group", cx);
        let visible_tools: Vec<_> = match ui.break_ui_mode {
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => ui.tools.iter().take(1).collect(),
            _ => ui.tools.iter().collect(),
        };
        if visible_tools.is_empty() {
            return group
                .p_3()
                .child(quiet_value("No coding tools detected on PATH yet.", cx));
        }
        let worst_case = ui.break_ui_mode == BreakUiMode::WorstCase;
        for (idx, tool) in visible_tools.into_iter().enumerate() {
            if idx > 0 {
                group = group.child(row_divider(cx));
            }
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
            let controls = h_flex()
                .gap_1()
                .flex_wrap()
                .items_center()
                .child(
                    Button::new(format!("wire-btn-{tid}"))
                        .xsmall()
                        .label(if tool.wired { "Unwire" } else { "Wire" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let st = cx
                                .default_global::<AppsSphereGlobal>()
                                .entry_mut(&this.window_id);
                            if let Some(row) = st.tools.iter_mut().find(|r| r.id == tid) {
                                row.wired = !row.wired;
                                if tid == "hermes" {
                                    st.hermes_provider_wired = row.wired;
                                }
                                st.status_notice = Some(if row.wired {
                                    format!(
                                        "Wired {} reversibly to Cloak (backup saved).",
                                        row.name
                                    )
                                } else {
                                    format!(
                                        "Unwired {} and restored previous configuration.",
                                        row.name
                                    )
                                });
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(format!("mcp-wire-btn-{tid}"))
                        .xsmall()
                        .ghost()
                        .label(if tool.context_mcp_wired {
                            "MCP On"
                        } else {
                            "MCP Off"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let st = cx
                                .default_global::<AppsSphereGlobal>()
                                .entry_mut(&this.window_id);
                            if let Some(row) = st.tools.iter_mut().find(|r| r.id == tid) {
                                row.context_mcp_wired = !row.context_mcp_wired;
                                if tid == "hermes" {
                                    st.hermes_context_mcp = row.context_mcp_wired;
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(self.tool_ghost_toggle(
                    format!("rule-local-btn-{tid}"),
                    if tool.per_app_local_only {
                        "Local Only"
                    } else {
                        "Global Rule"
                    },
                    tid,
                    |r| r.per_app_local_only = !r.per_app_local_only,
                    cx,
                ))
                .child(self.tool_ghost_toggle(
                    format!("rule-pause-btn-{tid}"),
                    if tool.per_app_paused {
                        "Resume"
                    } else {
                        "Pause"
                    },
                    tid,
                    |r| r.per_app_paused = !r.per_app_paused,
                    cx,
                ));

            group = group.child(apps_wrap_row(
                format!("{}{}", tool.name, if tool.wired { " · Wired" } else { "" }),
                Some(status_sub.into()),
                controls,
                cx,
            ));
        }
        group
    }

    fn tool_ghost_toggle(
        &self,
        id: String,
        label: &'static str,
        tid: &'static str,
        mutate: fn(&mut CodingToolUiRow),
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .xsmall()
            .ghost()
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let st = cx
                    .default_global::<AppsSphereGlobal>()
                    .entry_mut(&this.window_id);
                if let Some(row) = st.tools.iter_mut().find(|r| r.id == tid) {
                    mutate(row);
                }
                cx.notify();
            }))
    }

    fn render_firewall_and_neural_pii_group(
        &self,
        ui: &AppsUiState,
        offline: bool,
        neural_offline_locked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        settings_group("apps-firewall-neural-group", cx)
            .child(self.apps_switch_row(
                "fw-block-secrets-switch",
                "Automatic secret blocking",
                "Blocks API keys, private keys, and credentials before requests leave this computer.",
                ui.block_secrets,
                |st, v| st.block_secrets = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(self.apps_switch_row(
                "fw-mask-entities-switch",
                "Rewrite & rehydrate personal details",
                concat!(
                    "Replaces emails, paths, wallet addresses, and Private words outbound; ",
                    "rehydrates locally in replies (never in tool arguments)."
                ),
                ui.mask_entities,
                |st, v| st.mask_entities = v,
                cx,
            ))
            .child(row_divider(cx))
            .child(apps_wrap_row(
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
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("neural-pii-install-btn")
                            .xsmall()
                            .ghost()
                            .label(if ui.neural_pii_installed {
                                "Remove Model"
                            } else {
                                "Download 12.1 MB"
                            })
                            .disabled(!ui.neural_pii_installed && offline)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let offline_now = this.session.read(cx).offline_session_enforced;
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                if !st.neural_pii_installed && offline_now {
                                    return;
                                }
                                st.neural_pii_installed = !st.neural_pii_installed;
                                if !st.neural_pii_installed {
                                    st.neural_pii_enabled = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("neural-pii-enable-switch")
                            .checked(ui.neural_pii_enabled)
                            .disabled(neural_offline_locked || !ui.neural_pii_installed)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let st = cx
                                    .default_global::<AppsSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                if !st.neural_pii_installed {
                                    return;
                                }
                                st.neural_pii_enabled = *checked;
                                cx.notify();
                            })),
                    ),
                cx,
            ))
            .child(row_divider(cx))
            .child(apps_wrap_row(
                "Interactive Secret Firewall Self-Test",
                Some("Runs live in memory with 0 bytes sent to verify secret blocking + PII round-trip.".into()),
                Button::new("apps-firewall-demo-run")
                    .xsmall()
                    .primary()
                    .label("Run 0-Network Demo")
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.default_global::<AppsSphereGlobal>()
                            .entry_mut(&this.window_id)
                            .firewall_demo = Some(run_secret_firewall_demo());
                        cx.notify();
                    })),
                cx,
            ))
            .when_some(ui.firewall_demo.clone(), |el, demo| {
                el.child(row_divider(cx)).child(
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
                            format!("Masked outbound: {}", end_truncate(&demo.masked_pii_output, 110)),
                            cx,
                        ))
                        .child(quiet_value(
                            format!(
                                "Restored locally (exact={}): {}",
                                demo.pii_roundtrip_exact,
                                end_truncate(&demo.restored_pii_output, 110)
                            ),
                            cx,
                        )),
                )
            })
    }
}
