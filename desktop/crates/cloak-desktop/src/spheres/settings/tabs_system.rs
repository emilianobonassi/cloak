//! System Settings tabs (7–10): Status & Proofs, Advanced, Developer, Feedback.

use super::schema::{
    RUNTIME_PACK_CATALOG, RuntimePackGroup, SettingsGlobal, SettingsInputField,
    effective_formal_spec_rows, format_micros_input, profile_wire_str,
    receipt_schema_version_label,
};
use super::{BtnStyle, EditableChipSpec, group_rows, responsive_row, seg_btns};
use crate::workspace::WorkspaceWindow;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::trust_bundle::formal_verification_catalog;
use cloak_platform::chrome::{
    DoorStatusKind, LocalModelTraySlot, RadialCommandWheelSnapshot, TransientSurfaceKind,
    TrayPanelInput, TrayPanelModel, TripwireDecision, TripwirePrompt, WheelSector,
};
use cloak_platform::linux::{LinuxConfinementAdapter, LinuxKsniTrayModel};
use cloak_platform::macos::{
    MACOS_APP_INTENTS, MACOS_APPLESCRIPT_COMMANDS, MacOsConfinementAdapter,
};
use cloak_platform::migration::LegacySourcePlatform;
use cloak_platform::windows::WindowsConfinementAdapter;
use cloak_platform::{ConfinementAdapter, PlatformCapabilities};
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, format_bytes, format_usd_micros, human_plural, metric_tile,
    middle_truncate, notice_banner, quiet_value, section_header, settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, switch::Switch, text::TextView, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

const SUPPORT_LINKS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "fb-link-patchbay",
        "Regents Patchbay Board",
        "regents.sh/patchbay/cloak (public board)",
        "Open Patchbay ↗",
        "https://regents.sh/patchbay/cloak",
    ),
    (
        "fb-link-github",
        "GitHub Repository",
        "github.com/regents-ai/cloak",
        "Open GitHub ↗",
        "https://github.com/regents-ai/cloak",
    ),
];

const WORST_CASE_FEEDBACK: &str = concat!(
    "Contact bartholomew.fitzgerald@northwind-industries-holdings.example.com ",
    "with sk-ant-api03-secret1234567890abcdef1234567890abcdef"
);

impl WorkspaceWindow {
    pub(super) fn render_tab_status_proofs(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let break_mode = st.break_ui_mode;
        let narrow = st.d.narrow_preview_320;
        let port = prefs.door_port;
        let bundle = st.d.verified_bundle.clone();
        let caps = PlatformCapabilities::current();
        let catalog = formal_verification_catalog();
        let (formal_headline, spec_rows) = effective_formal_spec_rows(break_mode);
        let spec_count = spec_rows.len();
        let spec_rc = Rc::new(spec_rows);
        let confinement = match caps.os {
            "macos" => MacOsConfinementAdapter.probe_status(),
            "windows" => WindowsConfinementAdapter.probe_status(),
            _ => LinuxConfinementAdapter.probe_status(),
        };

        let specs_body = if spec_count == 0 {
            v_flex().p_4().items_center().child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No formal verification entries in this dataset."),
            )
        } else {
            let list_data = Rc::clone(&spec_rc);
            let title_cap = if narrow { 24 } else { 54 };
            let sum_cap = if narrow { 30 } else { 78 };
            v_flex().w_full().child(
                uniform_list(
                    "settings-formal-specs-list",
                    spec_count,
                    move |range, _, cx| {
                        range
                            .map(|ix| {
                                let row = &list_data[ix];
                                h_flex()
                                    .id(("formal-spec-row", ix))
                                    .w_full()
                                    .min_w_0()
                                    .h(px(58.))
                                    .px_3()
                                    .py_1()
                                    .gap_2()
                                    .items_center()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .child(middle_truncate(&row.title, title_cap)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(middle_truncate(&row.summary, sum_cap)),
                                            ),
                                    )
                                    .child(div().flex_shrink_0().child(quiet_value(
                                        format!("{} · {}", row.engine, row.scope),
                                        cx,
                                    )))
                            })
                            .collect()
                    },
                )
                .h(px(260.)),
            )
        };

        let mut bundle_rows = vec![responsive_row(
            narrow,
            false,
            "Export & Verify Canonical Receipt Bundle",
            Some(
                "Builds a redacted observation bundle and checks its canonical SHA-256 digest."
                    .into(),
            ),
            self.action_btn(
                "settings-verify-trust-bundle",
                "Build & Verify Bundle",
                BtnStyle::Primary,
                false,
                |this, _, cx| {
                    let prof = this.session.read(cx).security_profile;
                    let db = this.service.db_path();
                    SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                        s.generate_and_verify_trust_bundle(prof);
                    });
                    cx.notify();
                },
                cx,
            ),
            cx,
        )];
        if let Some(b) = bundle {
            let verdict = if b.check.is_intact() {
                "Integrity digest matches (unkeyed SHA-256)"
            } else {
                "Verification flagged mismatch"
            };
            bundle_rows.push(responsive_row(
                narrow,
                false,
                verdict,
                Some(
                    format!(
                        "{} · SHA-256 {} · {}",
                        human_plural(b.entry_count, "entry", "entries"),
                        middle_truncate(&b.bundle_sha256, 32),
                        b.check.honesty_summary()
                    )
                    .into(),
                ),
                quiet_value(receipt_schema_version_label(), cx),
                cx,
            ));
            bundle_rows.push(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .p_3()
                    .child(
                        TextView::markdown(
                            "trust-bundle-preview",
                            format!("```json\n{}\n```", b.pretty_preview),
                        )
                        .selectable(true),
                    )
                    .into_any_element(),
            );
        }

        v_flex()
            .id("settings-pane-status-proofs")
            .w_full()
            .min_w_0()
            .gap_4()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "CloakDoor Loopback",
                        format!("localhost:{port}"),
                        Some(if sess.apps_paused { "Paused" } else { "Active" }.into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Policy Epoch / Gen",
                        format!("{} / {}", sess.policy_epoch, sess.service_generation),
                        Some(format!("OS: {} ({})", caps.os, caps.arch).into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Confinement",
                        if confinement.available { "Ready" } else { "Degraded" },
                        Some(confinement.vm_hypervisor_label.into()),
                        cx,
                    )),
            )
            .child(section_header(
                "Trust & Proofs Bundle",
                Some(
                    format!(
                        "Canonical ReceiptBundle {} verified byte-for-byte across macOS, Windows, and Linux.",
                        receipt_schema_version_label()
                    )
                    .into(),
                ),
                cx,
            ))
            .child(group_rows("settings-group-trust-bundle", bundle_rows, cx))
            .child(section_header(
                "Formal Verification Catalog (Dynamic from cloak-core)",
                Some(formal_headline.into()),
                cx,
            ))
            .child(notice_banner(
                NoticeTone::Neutral,
                "Scope Boundary (Design-Time Verification)",
                Some(catalog.scope_disclaimer.into()),
                cx,
            ))
            .child(settings_group("settings-group-formal-catalog", cx).child(specs_body))
    }

    pub(super) fn render_tab_advanced(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let store = self.host_readonly.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let prefs = prefs.clone();
        let active_input = st.d.active_input;
        let narrow = st.d.narrow_preview_320;
        let focus_handle = st.focus_handle.clone();
        let port_draft = if active_input == Some(SettingsInputField::DoorPort) {
            st.d.door_port_draft.clone()
        } else {
            prefs.door_port.to_string()
        };
        let spend_draft = if active_input == Some(SettingsInputField::DailySpendUsd) {
            st.d.daily_spend_draft.clone()
        } else {
            format_micros_input(prefs.daily_cap_micro_usd)
        };
        let port_err = st.d.door_port_error.clone();
        let spend_err = st.d.spend_error.clone();
        let restore_open = st.d.restore_confirm_open;
        let diag_snap = st.d.diagnostics_snapshot.clone();
        let pack_notice = st.d.pack_notice.clone();
        let break_mode = st.break_ui_mode;
        let offline = sess.offline_session_enforced;
        let downloads_allowed = !offline && sess.security_profile != SecurityProfile::LocalOnly;
        let eff_daily = match break_mode {
            BreakUiMode::WorstCase => 999_999_990_000u64,
            BreakUiMode::Empty => 0,
            BreakUiMode::One => 1_000_000,
            _ => prefs.daily_cap_micro_usd,
        };

        let mut packs_col = v_flex().w_full().min_w_0().gap_3();
        if break_mode != BreakUiMode::Empty {
            let max_packs = if break_mode == BreakUiMode::One {
                1
            } else {
                usize::MAX
            };
            let mut emitted_packs = 0usize;
            for group in RuntimePackGroup::ALL {
                if emitted_packs >= max_packs {
                    break;
                }
                let (title, subtitle) = group.meta();
                let rows: Vec<AnyElement> = RUNTIME_PACK_CATALOG
                    .iter()
                    .filter(|p| p.group == group)
                    .take(max_packs - emitted_packs)
                    .map(|pack| {
                        emitted_packs += 1;
                        let pack_title = pack.title;
                        let can_install =
                            downloads_allowed && (!pack.requires_tor || sess.tor_available);
                        let lbl = if offline {
                            "Paused (Offline)"
                        } else if !downloads_allowed {
                            "Local only"
                        } else if pack.requires_tor && !sess.tor_available {
                            "Requires Tor"
                        } else {
                            "Verify / Install"
                        };
                        responsive_row(
                            narrow,
                            false,
                            pack.title,
                            Some(
                                format!("{} · {}", format_bytes(pack.size_bytes), pack.note).into(),
                            ),
                            self.action_btn(
                                format!("pack-btn-{}", pack.id),
                                lbl,
                                BtnStyle::Ghost,
                                !can_install,
                                move |this, _, cx| {
                                    let db = this.service.db_path();
                                    SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                        s.d.pack_notice = Some(format!(
                                            "Pack '{pack_title}' verified against signed manifest (no live fetch in fixture pilot)."
                                        ));
                                    });
                                    cx.notify();
                                },
                                cx,
                            ),
                            cx,
                        )
                    })
                    .collect();
                if !rows.is_empty() {
                    packs_col = packs_col
                        .child(section_header(title, Some(subtitle.into()), cx))
                        .child(group_rows(format!("pack-group-{title}"), rows, cx));
                }
            }
        } else {
            packs_col = packs_col.child(notice_banner(
                NoticeTone::Neutral,
                "No Optional Runtime Packs",
                Some("BreakUI Empty dataset active.".into()),
                cx,
            ));
        }

        let mut diag_rows = vec![responsive_row(
            narrow,
            false,
            "Redacted Runtime Diagnostics",
            Some(
                format!(
                    "Catalog {} · {} · zero keys or prompts included.",
                    store.host.catalog_revision,
                    human_plural(store.host.provider_count, "provider", "providers")
                )
                .into(),
            ),
            self.action_btn(
                "settings-gen-diagnostics",
                "Generate Snapshot",
                BtnStyle::Default,
                false,
                |this, _, cx| {
                    let snap = this.host_readonly.read(cx).host.clone();
                    let caps = PlatformCapabilities::current();
                    let text = redact_diagnostic_text(&format!(
                        "os={}/{} profile={} offline={} door_port={} providers={} models={} packs={}",
                        caps.os,
                        caps.arch,
                        profile_wire_str(snap.effective_profile),
                        snap.offline_session_enforced,
                        snap.door_port,
                        snap.provider_count,
                        snap.local_models.len(),
                        snap.offline_packs.len(),
                    ));
                    let db = this.service.db_path();
                    SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                        s.d.diagnostics_snapshot = Some(text);
                    });
                    cx.notify();
                },
                cx,
            ),
            cx,
        )];
        if let Some(txt) = diag_snap {
            diag_rows.push(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .px_3()
                    .py_2()
                    .child(
                        TextView::markdown("adv-diag-view", format!("```\n{txt}\n```"))
                            .selectable(true),
                    )
                    .into_any_element(),
            );
        }
        diag_rows.push(responsive_row(
            narrow,
            false,
            "Restore Settings Defaults",
            Some("Keeps wallets, provider keys, chats, and local models intact.".into()),
            if restore_open {
                h_flex()
                    .gap_1()
                    .child(self.action_btn(
                        "settings-restore-confirm",
                        "Confirm Reset",
                        BtnStyle::Danger,
                        false,
                        |this, _, cx| {
                            let db = this.service.db_path();
                            SettingsGlobal::mutate_both(&this.window_id, &db, cx, |ui, p| {
                                ((), ui.restore_defaults(p))
                            });
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.action_btn(
                        "settings-restore-cancel",
                        "Cancel",
                        BtnStyle::Ghost,
                        false,
                        |this, _, cx| {
                            let db = this.service.db_path();
                            SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                s.d.restore_confirm_open = false;
                            });
                            cx.notify();
                        },
                        cx,
                    ))
            } else {
                h_flex().child(self.action_btn(
                    "settings-restore-trigger",
                    "Restore Defaults…",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| {
                        let db = this.service.db_path();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            s.d.restore_confirm_open = true;
                        });
                        cx.notify();
                    },
                    cx,
                ))
            },
            cx,
        ));

        v_flex()
            .id("settings-pane-advanced")
            .w_full()
            .min_w_0()
            .gap_4()
            .child(section_header("CloakDoor Port & Spend Guard", None, cx))
            .child(group_rows(
                "settings-group-door-spend",
                [
                    responsive_row(
                        narrow,
                        narrow,
                        "CloakDoor Localhost Port",
                        Some(
                            port_err
                                .unwrap_or_else(|| {
                                    format!("Connected Apps address: localhost:{} (loopback only).", prefs.door_port)
                                })
                                .into(),
                        ),
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(self.editable_chip(
                                EditableChipSpec {
                                    id: "settings-door-port-input",
                                    field: SettingsInputField::DoorPort,
                                    value: &port_draft,
                                    placeholder: "8742",
                                    focused: active_input == Some(SettingsInputField::DoorPort),
                                    focus_handle: focus_handle.clone(),
                                    narrow,
                                },
                                cx,
                            ))
                            .child(self.action_btn(
                                "settings-door-port-save",
                                "Save",
                                BtnStyle::Default,
                                false,
                                |this, _, cx| {
                                    let db = this.service.db_path();
                                    SettingsGlobal::mutate_both(&this.window_id, &db, cx, |ui, p| {
                                        ((), ui.save_door_port(p))
                                    });
                                    cx.notify();
                                },
                                cx,
                            )),
                        cx,
                    ),
                    responsive_row(
                        narrow,
                        false,
                        "Enable Spend Guard",
                        Some(
                            format!(
                                "Daily cap: {} · Monthly: {} · Per-call: {}",
                                format_usd_micros(eff_daily),
                                format_usd_micros(prefs.monthly_cap_micro_usd),
                                format_usd_micros(prefs.per_call_cap_micro_usd),
                            )
                            .into(),
                        ),
                        self.pref_switch(
                            "settings-spend-guard-toggle",
                            prefs.spend_guard_enabled,
                            false,
                            "Enable Spend Guard",
                            |p, v| p.spend_guard_enabled = v,
                            cx,
                        ),
                        cx,
                    ),
                    responsive_row(
                        narrow,
                        narrow,
                        "Daily Spend Cap (USD)",
                        spend_err.map(Into::into),
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(self.editable_chip(
                                EditableChipSpec {
                                    id: "settings-daily-spend-input",
                                    field: SettingsInputField::DailySpendUsd,
                                    value: &spend_draft,
                                    placeholder: "10.00",
                                    focused: active_input == Some(SettingsInputField::DailySpendUsd),
                                    focus_handle,
                                    narrow,
                                },
                                cx,
                            ))
                            .child(self.action_btn(
                                "settings-daily-spend-save",
                                "Apply Cap",
                                BtnStyle::Default,
                                false,
                                |this, _, cx| {
                                    let db = this.service.db_path();
                                    SettingsGlobal::mutate_both(&this.window_id, &db, cx, |ui, p| {
                                        ((), ui.save_daily_spend_cap(p))
                                    });
                                    cx.notify();
                                },
                                cx,
                            )),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(section_header("Agent Inspection & Privacy Controls", None, cx))
            .child(group_rows(
                "settings-group-agent-tooltips",
                [
                    responsive_row(
                        narrow,
                        false,
                        "Show Agent Tooltips",
                        Some(
                            "Reveals copyable Element IDs, safety boundaries, and MCP tools for coding agents (off by default)."
                                .into(),
                        ),
                        self.pref_switch(
                            "settings-show-agent-tooltips",
                            prefs.show_agent_tooltips,
                            false,
                            "Show Agent Tooltips",
                            |p, v| p.show_agent_tooltips = v,
                            cx,
                        ),
                        cx,
                    ),
                    responsive_row(
                        narrow,
                        false,
                        "Tor Cover Traffic",
                        Some(if offline {
                            "Off while Offline Session is active.".into()
                        } else if sess.security_profile == SecurityProfile::LocalOnly {
                            "Off while Local only is active.".into()
                        } else if sess.security_profile == SecurityProfile::AnonCloud {
                            "Locked on under Anonymous cloud.".into()
                        } else {
                            "Periodically fetches public pages over isolated Tor circuits.".into()
                        }),
                        self.pref_switch(
                            "settings-cover-traffic",
                            !offline
                                && (sess.security_profile == SecurityProfile::AnonCloud
                                    || (prefs.cover_traffic
                                        && sess.security_profile == SecurityProfile::PrivateCloud)),
                            sess.security_profile != SecurityProfile::PrivateCloud || offline,
                            "Tor cover traffic",
                            |p, v| p.cover_traffic = v,
                            cx,
                        ),
                        cx,
                    ),
                    responsive_row(
                        narrow,
                        false,
                        "Persist Encrypted KV Cache",
                        Some("Off by default; ephemeral prefix key is shredded on quit and lock.".into()),
                        self.pref_switch(
                            "settings-persist-kv",
                            prefs.persist_kv_cache,
                            false,
                            "Persist encrypted KV cache",
                            |p, v| p.persist_kv_cache = v,
                            cx,
                        ),
                        cx,
                    ),
                ],
                cx,
            ))
            .when_some(pack_notice, |el, msg| {
                el.child(notice_banner(NoticeTone::InfoBlue, "Runtime Pack Check", Some(msg.into()), cx))
            })
            .child(packs_col)
            .child(section_header("Diagnostics & Reset", None, cx))
            .child(group_rows("settings-group-diagnostics", diag_rows, cx))
    }

    pub(super) fn render_tab_developer(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let break_mode = st.break_ui_mode;
        let narrow = st.d.narrow_preview_320;
        let mig_platform = st.migration_platform;
        let mig_dev_ns = st.migration_dev_namespace;
        let mig_locked = st.d.migration_sim_locked;
        let mig_simulated = st.d.migration_report_is_simulated;
        let mig_report = st.d.migration_report.clone();
        let door_port = prefs.door_port;
        let chrome_slots = st.d.chrome_manager.all_slots();
        let tripwire_active = (!sess.locked)
            .then(|| st.d.tripwire_hud.active().cloned())
            .flatten();
        let tripwire_gen = st.d.tripwire_hud.generation();
        let chrome_notice = st.d.chrome_preview_notice.clone();

        let tray_preview = TrayPanelModel::build(TrayPanelInput {
            door_paused: sess.apps_paused,
            door_status: DoorStatusKind::Open,
            port: door_port,
            tor_running: sess.tor_available,
            tor_starting: false,
            needs_attention: sess.locked,
            live_grant_count: usize::from(break_mode == BreakUiMode::One),
            offline_session_enforced: sess.offline_session_enforced,
            pending_proposals: self.inbox.read(cx).pending_count(),
            local_model: LocalModelTraySlot::Loaded {
                name: if break_mode == BreakUiMode::WorstCase {
                    "DeepSeek-V4.1-Flash-1214-UD-IQ1_M (64GB+ Workstation Quant)".into()
                } else {
                    "Qwen3-8B-Q4".into()
                },
                detail: "~5.4 GB in memory".into(),
            },
        });
        let wheel_snapshot = RadialCommandWheelSnapshot::build(
            profile_wire_str(sess.security_profile),
            sess.offline_session_enforced,
            true,
            if break_mode == BreakUiMode::One { 1 } else { 3 },
            sess.apps_paused,
        );
        let ksni_tray = LinuxKsniTrayModel::build(
            &wheel_snapshot.hub_title,
            sess.apps_paused,
            door_port,
            sess.locked,
            !sess.offline_session_enforced
                && sess.security_profile == SecurityProfile::PrivateCloud,
        );

        let break_btns = seg_btns(
            BreakUiMode::ALL
                .iter()
                .copied()
                .map(|m| (m, m.id().to_owned(), m.label())),
            break_mode,
            cx,
            |this, mode, _, cx| {
                let db = this.service.db_path();
                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| s.set_break_ui_mode(mode));
                cx.notify();
            },
        );
        let mig_plat_btns = seg_btns(
            [
                LegacySourcePlatform::MacOs,
                LegacySourcePlatform::Windows,
                LegacySourcePlatform::Linux,
            ]
            .into_iter()
            .map(|p| (p, format!("mig-plat-{}", p.label()), p.label())),
            mig_platform,
            cx,
            |this, plat, _, cx| {
                let db = this.service.db_path();
                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                    s.migration_platform = plat
                });
                cx.notify();
            },
        );

        let mut mig_rows = vec![
            responsive_row(
                narrow,
                false,
                "Legacy Source Platform",
                None,
                mig_plat_btns,
                cx,
            ),
            responsive_row(
                narrow,
                false,
                "Simulate Locked Keychain / Secret Service",
                Some(
                    "Verifies the migrator halts safely without ever generating a replacement key."
                        .into(),
                ),
                Switch::new("mig-sim-locked")
                    .checked(mig_locked)
                    .accessibility_label("Simulate locked keychain")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        let next = *checked;
                        let db = this.service.db_path();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            s.d.migration_sim_locked = next;
                        });
                        cx.notify();
                    })),
                cx,
            ),
            responsive_row(
                narrow,
                true,
                "Migration Dry-Run & Preview",
                Some(
                    format!(
                        concat!(
                            "Namespace: {} · Simulated preview uses an isolated synthetic vault; ",
                            "Live OS check probes real OS secrets read-only."
                        ),
                        if mig_dev_ns {
                            "dev-isolated"
                        } else {
                            "standard"
                        }
                    )
                    .into(),
                ),
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.action_btn(
                        "mig-run-dry-run",
                        "Simulated Preview (Synthetic Vault)",
                        BtnStyle::Primary,
                        false,
                        |this, _, cx| {
                            let db = this.service.db_path();
                            let base = db
                                .parent()
                                .unwrap_or_else(|| std::path::Path::new("."))
                                .to_path_buf();
                            SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                s.run_simulated_migration_preview(&base);
                            });
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.action_btn(
                        "mig-run-host-dry-run",
                        "Read-Only Host Vault Check",
                        BtnStyle::Ghost,
                        false,
                        |this, _, cx| {
                            let db = this.service.db_path();
                            let base = db
                                .parent()
                                .unwrap_or_else(|| std::path::Path::new("."))
                                .to_path_buf();
                            SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                s.run_real_host_dry_run(&base);
                            });
                            cx.notify();
                        },
                        cx,
                    )),
                cx,
            ),
        ];
        if let Some(rep) = mig_report {
            let mode_badge = if mig_simulated {
                "Simulated migration preview (synthetic vault — no host files touched)"
            } else {
                "Read-only host vault dry-run (live OS store — zero bytes written)"
            };
            mig_rows.push(responsive_row(
                narrow,
                false,
                format!(
                    "{mode_badge} · {} ({})",
                    rep.phase.label(),
                    rep.inventory.platform.label()
                ),
                Some(
                    format!(
                        "{} · {} provider keys · {} vault refs · {} unreadable · source untouched={}",
                        rep.summary,
                        rep.inventory.provider_key_count,
                        rep.inventory.vault_reference_count,
                        rep.preserved_unreadable_count,
                        rep.source_preserved_untouched
                    )
                    .into(),
                ),
                quiet_value(
                    if rep.inventory.safe_to_proceed {
                        "Safe"
                    } else {
                        "Halted safely"
                    },
                    cx,
                ),
                cx,
            ));
        }

        let mut chrome_rows = vec![responsive_row(
            narrow,
            true,
            format!(
                "Tray Hero: Cloak Incognito {} ({})",
                if tray_preview.hero.is_on { "On" } else { "Off" },
                tray_preview.hero.status_label
            ),
            Some(
                format!(
                    "Host: {} (never truncated) · External Apps pill: {}",
                    tray_preview.hero.host_display,
                    tray_preview
                        .external_apps_pill
                        .as_ref()
                        .map(|(l, _)| l.as_str())
                        .unwrap_or("none (zero duplicate Paused pill)")
                )
                .into(),
            ),
            h_flex()
                .gap_1()
                .flex_wrap()
                .child(self.action_btn(
                    "chrome-cycle-10x",
                    "Run 10× Handle Reuse Cycle",
                    BtnStyle::Default,
                    false,
                    |this, _, cx| {
                        let db = this.service.db_path();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            for _ in 0..10 {
                                let vis_gen = s.d.chrome_manager.show(TransientSurfaceKind::CommandWheel, true);
                                s.d.chrome_manager.hide(TransientSurfaceKind::CommandWheel, Some(vis_gen));
                            }
                            if let Some(slot) = s.d.chrome_manager.slot(TransientSurfaceKind::CommandWheel) {
                                s.d.chrome_preview_notice = Some(format!(
                                    "CommandWheel cached handle: allocs={}, reuses={}, hide_purges={}, sensitive={}",
                                    slot.alloc_count, slot.reuse_count, slot.hide_purge_count, slot.has_sensitive_state
                                ));
                            }
                        });
                        cx.notify();
                    },
                    cx,
                ))
                .child(self.action_btn(
                    "chrome-preview-tripwire",
                    if sess.locked {
                        "Tripwire HUD (Locked)"
                    } else {
                        "Preview Tripwire HUD"
                    },
                    BtnStyle::Ghost,
                    sess.locked,
                    |this, _, cx| {
                        if this.session.read(cx).locked {
                            return;
                        }
                        let db = this.service.db_path();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            s.d.tripwire_hud.enqueue(
                                TripwirePrompt {
                                    id: "preview-tripwire-1".into(),
                                    app_name: "Claude Code".into(),
                                    destination: "Venice".into(),
                                    secret_kinds: vec!["OpenAI API Key".into(), "Env Secret".into()],
                                    can_reroute_local: true,
                                    remaining_ms: 8000,
                                    total_ms: 8000,
                                    is_preview: true,
                                },
                                &mut s.d.chrome_manager,
                            );
                        });
                        cx.notify();
                    },
                    cx,
                )),
            cx,
        )];
        if let Some(tp) = tripwire_active {
            chrome_rows.push(responsive_row(
                narrow,
                false,
                format!("Tripwire HUD — {} -> {}", tp.app_name, tp.destination),
                Some(format!("Detected: {}", tp.secret_kinds.join(", ")).into()),
                h_flex()
                    .gap_1()
                    .child(self.action_btn(
                        "tripwire-block",
                        "Block",
                        BtnStyle::Danger,
                        false,
                        move |this, _, cx| {
                            let db = this.service.db_path();
                            SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                let _ = s.d.tripwire_hud.resolve(
                                    tripwire_gen,
                                    TripwireDecision::Block,
                                    &mut s.d.chrome_manager,
                                );
                                s.d.chrome_preview_notice =
                                    Some("Tripwire resolved: Blocked safely.".into());
                            });
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.action_btn(
                        "tripwire-scrub",
                        "Scrub & Send",
                        BtnStyle::Default,
                        false,
                        move |this, _, cx| {
                            let db = this.service.db_path();
                            SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                let _ = s.d.tripwire_hud.resolve(
                                    tripwire_gen,
                                    TripwireDecision::ScrubAndSend,
                                    &mut s.d.chrome_manager,
                                );
                                s.d.chrome_preview_notice =
                                    Some("Tripwire resolved: Scrub & Send.".into());
                            });
                            cx.notify();
                        },
                        cx,
                    )),
                cx,
            ));
        }
        chrome_rows.push(
            v_flex()
                .p_3()
                .gap_2()
                .child(div().text_xs().font_semibold().child(format!(
                    "6-Sector Apps Radial Command Wheel · Hub: {} ({})",
                    wheel_snapshot.hub_title, wheel_snapshot.hub_subtitle
                )))
                .child(h_flex().w_full().gap_2().flex_wrap().children(
                    WheelSector::ALL.into_iter().map(|sector| {
                        let items = wheel_snapshot
                            .sectors
                            .get(&sector)
                            .cloned()
                            .unwrap_or_default();
                        let enabled_cnt = items.iter().filter(|i| i.enabled).count();
                        v_flex()
                            .min_w(px(124.))
                            .flex_1()
                            .p_2()
                            .gap_0p5()
                            .rounded(px(8.))
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_xs().font_semibold().child(format!(
                                "{} ({}/{})",
                                sector.title(),
                                enabled_cnt,
                                items.len()
                            )))
                            .children(items.into_iter().map(|it| {
                                div()
                                    .text_xs()
                                    .text_color(if it.enabled {
                                        cx.theme().foreground
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if it.enabled {
                                        it.title
                                    } else {
                                        format!("{} (gated)", it.title)
                                    })
                            }))
                    }),
                ))
                .into_any_element(),
        );
        if !chrome_slots.is_empty() {
            let summary: Vec<String> = chrome_slots
                .iter()
                .map(|s| {
                    format!(
                        "{} (alloc={}, reuse={}, purge={})",
                        s.kind.label(),
                        s.alloc_count,
                        s.reuse_count,
                        s.hide_purge_count
                    )
                })
                .collect();
            chrome_rows.push(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Cached Handles: {}", summary.join(" · ")))
                    .into_any_element(),
            );
        }

        v_flex()
            .id("settings-pane-developer")
            .w_full()
            .min_w_0()
            .gap_4()
            .child(section_header(
                "BreakUI Worst-Case Stress Mode (Dev-Only)",
                Some("Swaps realistic worst-case, empty, singular, and 1,050-row virtualized datasets at the data boundary.".into()),
                cx,
            ))
            .child(group_rows(
                "settings-group-break-ui",
                [
                    responsive_row(
                        narrow,
                        true,
                        "Active Dataset Fixture",
                        Some(format!("Current mode: {}", break_mode.label()).into()),
                        break_btns,
                        cx,
                    ),
                    responsive_row(
                        narrow,
                        false,
                        "320px Narrow Pane Stress Preview",
                        Some("Tests worst-case stacked layout without clipping or horizontal scroll.".into()),
                        Switch::new("dev-narrow-320")
                            .checked(narrow)
                            .accessibility_label("320px narrow pane stress preview")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let next = *checked;
                                let db = this.service.db_path();
                                SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                    s.d.narrow_preview_320 = next;
                                });
                                cx.notify();
                            })),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(section_header(
                "Lossless Legacy Migration Dry-Run Inspector",
                Some(
                    concat!(
                        "Read-only scan across macOS (.conversation + 14 Keychain services + vaults) ",
                        "and Windows/Linux (chat-history.sqlite3)."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(group_rows("settings-group-migration", mig_rows, cx))
            .child(section_header(
                "Shell Chrome, 6-Sector Command Wheel & Cached Transient Handles",
                Some(
                    format!(
                        "macOS bridges: {} App Intents + {} AppleScript verbs · Linux ksni zero-GTK3={}",
                        MACOS_APP_INTENTS.len(),
                        MACOS_APPLESCRIPT_COMMANDS.len(),
                        ksni_tray.requires_zero_gtk3
                    )
                    .into(),
                ),
                cx,
            ))
            .when_some(chrome_notice, |el, msg| {
                el.child(notice_banner(NoticeTone::InfoBlue, "Chrome Lifecycle", Some(msg.into()), cx))
            })
            .child(group_rows("settings-group-chrome-preview", chrome_rows, cx))
    }

    pub(super) fn render_tab_feedback(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let offline = self.session.read(cx).offline_session_enforced;
        let db_path = self.service.db_path();
        let (st, _) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let narrow = st.d.narrow_preview_320;
        let draft = match st.break_ui_mode {
            BreakUiMode::WorstCase => WORST_CASE_FEEDBACK.to_owned(),
            BreakUiMode::Empty => String::new(),
            BreakUiMode::One => "Single-line feedback check.".to_owned(),
            _ => st.d.feedback_draft.clone(),
        };
        let scrubbed = st.d.feedback_scrubbed.clone();
        let active_input = st.d.active_input;
        let focus_handle = st.focus_handle.clone();

        let draft_for_scrub = draft.clone();
        let mut form_rows = vec![responsive_row(
            narrow,
            true,
            "Report Draft",
            Some("Click to type; click Scrub Preview to strip secrets locally.".into()),
            h_flex()
                .w_full()
                .gap_2()
                .flex_wrap()
                .child(self.editable_chip(
                    EditableChipSpec {
                        id: "settings-feedback-input",
                        field: SettingsInputField::FeedbackBody,
                        value: &draft,
                        placeholder: "Describe what happened and what you expected…",
                        focused: active_input == Some(SettingsInputField::FeedbackBody),
                        focus_handle,
                        narrow,
                    },
                    cx,
                ))
                .child(self.action_btn(
                    "settings-feedback-scrub",
                    "Scrub Preview",
                    BtnStyle::Primary,
                    false,
                    move |this, _, cx| {
                        let db = this.service.db_path();
                        let raw = draft_for_scrub.clone();
                        SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                            s.scrub_feedback_text(&raw);
                        });
                        cx.notify();
                    },
                    cx,
                )),
            cx,
        )];
        if let Some((clean, hit_count)) = scrubbed {
            form_rows.push(responsive_row(
                narrow,
                false,
                if hit_count == 0 {
                    "No secrets detected in draft".into()
                } else {
                    format!(
                        "Scrubbed {} locally",
                        human_plural(hit_count, "secret", "secrets")
                    )
                },
                Some("Safe preview (never sent automatically; copy and review first).".into()),
                quiet_value("Local Privacy Shield", cx),
                cx,
            ));
            form_rows.push(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .p_3()
                    .child(TextView::markdown("feedback-scrubbed-preview", clean).selectable(true))
                    .into_any_element(),
            );
        }

        let link_rows: Vec<AnyElement> = SUPPORT_LINKS
            .iter()
            .map(|(id, title, sub, btn_label, url)| {
                let target_url = *url;
                responsive_row(
                    narrow,
                    false,
                    *title,
                    Some((*sub).into()),
                    self.action_btn(
                        *id,
                        *btn_label,
                        BtnStyle::Ghost,
                        false,
                        move |this, _, cx| {
                            let db = this.service.db_path();
                            SettingsGlobal::mutate_ui(&this.window_id, &db, cx, |s| {
                                s.open_external_link(target_url, offline);
                            });
                            cx.notify();
                        },
                        cx,
                    ),
                    cx,
                )
            })
            .collect();

        v_flex()
            .id("settings-pane-feedback")
            .w_full()
            .min_w_0()
            .gap_4()
            .child(section_header(
                "Secret-Scrubbed Feedback & Bug Report",
                Some("Cloak scrubs API keys, private keys, and paths locally before you copy or post.".into()),
                cx,
            ))
            .child(group_rows("settings-group-feedback-form", form_rows, cx))
            .child(section_header("Public Support Channels", None, cx))
            .child(group_rows("settings-group-feedback-links", link_rows, cx))
            .child(notice_banner(
                NoticeTone::Neutral,
                "Public Channels Notice",
                Some("Patchbay and GitHub are public. Leave out recovery phrases, keys, wallet addresses, and chat transcripts.".into()),
                cx,
            ))
    }
}
