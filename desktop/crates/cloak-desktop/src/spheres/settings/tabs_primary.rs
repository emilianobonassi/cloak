//! Primary Settings tabs (1–6): General, Remote Hosts, Interface, Themes, Shortcuts, Notifications.

use super::schema::{
    ColorSchemePref, ExternalConfirmOrigin, InterfaceStylePref, PaneDensityPref,
    RemoteHostProtocol, SettingsGlobal, SettingsInputField, SurfaceTheme, effective_remote_hosts,
    profile_wire_str,
};
use super::{
    BoolPrefRow, BtnStyle, InputSubmitSpec, enum_seg_btns, group_rows, kv_rows, responsive_row,
    row, seg_btns, settings_pane, text_note_row, virtual_two_line_row, wide_row,
};
use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{LifecycleEvent, TrayMenuAction, build_redacted_notification};
use cloak_platform::evaluate_signed_updater_gate;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, human_plural, middle_truncate, notice_banner, quiet_value,
    section_header, settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, ThemeMode,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;
use wallet_clear_sign_core::DisplayLocale;

const WALLET_BOUNDARIES: &[(&str, Option<&str>, &str)] = &[
    (
        "Operating EVM Wallets",
        Some("Exported via encrypted .cloakvault v1 backups."),
        "Device-local custody",
    ),
    (
        "Private Funds · EVM & Zcash",
        Some("Separate 12-word EVM and 24-word Zcash seeds isolated per rail."),
        "Isolated seeds",
    ),
];

const APP_SHORTCUTS: &[(&str, Option<&str>, &str)] = &[
    (
        "Switch Workspaces (Chat -> Regents)",
        None,
        "⌘⌥1–7 / Ctrl+Alt+1–7",
    ),
    ("Open Settings", None, "⌘, / Ctrl+,"),
    ("Open Bundled Offline Cloak Guide", None, "F1"),
    ("Pop Out / Dock Active Chat", None, "⌘⇧P / Ctrl+Shift+P"),
    ("Close Review or Help Overlay", None, "Esc"),
];

const GENERAL_TOGGLES: &[BoolPrefRow] = &[
    BoolPrefRow {
        id: "settings-launch-login",
        title: "Launch at Login",
        subtitle: "Starts Cloak ready in the tray without loading heavy local models.",
        a11y: "Launch at login",
        get: |p| p.launch_at_login,
        set: |p, v| p.launch_at_login = v,
    },
    BoolPrefRow {
        id: "settings-save-history",
        title: "Save Chat History",
        subtitle: "Off keeps new chats strictly in memory until quit.",
        a11y: "Save chat history",
        get: |p| p.save_chat_history,
        set: |p, v| p.save_chat_history = v,
    },
];

const NOTIF_CATEGORIES: &[BoolPrefRow] = &[
    BoolPrefRow {
        id: "notif-cat-security",
        title: "Security & Firewall Alerts",
        subtitle: "Clipboard scrubs, secret tripwires, and deposit expiry notices.",
        a11y: "Security and firewall alerts",
        get: |p| p.notify_security,
        set: |p, v| p.notify_security = v,
    },
    BoolPrefRow {
        id: "notif-cat-downloads",
        title: "Model Downloads",
        subtitle: "Notify when an offline model or voice pack finishes verifying.",
        a11y: "Model downloads",
        get: |p| p.notify_downloads,
        set: |p, v| p.notify_downloads = v,
    },
    BoolPrefRow {
        id: "notif-cat-chat",
        title: "Background Chat Replies",
        subtitle: "Notify when an answer finishes while Cloak is in the background.",
        a11y: "Background chat replies",
        get: |p| p.notify_chat_replies,
        set: |p, v| p.notify_chat_replies = v,
    },
    BoolPrefRow {
        id: "notif-cat-work",
        title: "Work & Taskmarket Updates",
        subtitle: "Idle compute pauses, job approvals, and Taskmarket status changes.",
        a11y: "Work and Taskmarket updates",
        get: |p| p.notify_work,
        set: |p, v| p.notify_work = v,
    },
];

impl WorkspaceWindow {
    pub(super) fn render_tab_general(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let store = self.host_readonly.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let prefs = prefs.clone();
        let break_mode = st.break_ui_mode;
        let inputs = st.inputs.clone();

        let eff = if sess.offline_session_enforced {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };
        let gate = evaluate_signed_updater_gate(
            profile_wire_str(eff),
            sess.offline_session_enforced,
            prefs.auto_check_updates,
        );
        let profile_btns = seg_btns(
            [
                (
                    SecurityProfile::LocalOnly,
                    "settings-prof-local".into(),
                    "Local only",
                ),
                (
                    SecurityProfile::AnonCloud,
                    "settings-prof-anon".into(),
                    "Anonymous cloud",
                ),
                (
                    SecurityProfile::PrivateCloud,
                    "settings-prof-private".into(),
                    "Private cloud",
                ),
            ],
            sess.security_profile,
            cx,
            |this, prof, _, cx| {
                let _ = this
                    .service
                    .handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(prof));
                let offline = this.session.read(cx).offline_session_enforced;
                SettingsGlobal::on_posture_change(profile_wire_str(prof), offline, cx);
                this.refresh_all_stores(cx);
                cx.notify();
            },
        );
        let locale_btns = seg_btns(
            [
                (
                    DisplayLocale::EnUs,
                    "settings-loc-en".into(),
                    "en-US (25.000001)",
                ),
                (
                    DisplayLocale::DeDe,
                    "settings-loc-de".into(),
                    "de-DE (25,000001)",
                ),
                (
                    DisplayLocale::FrFr,
                    "settings-loc-fr".into(),
                    "fr-FR (25,000001)",
                ),
            ],
            sess.display_locale,
            cx,
            |this, loc, _, cx| {
                this.session.update(cx, |s, cx| {
                    s.display_locale = loc;
                    cx.notify();
                });
                cx.notify();
            },
        );

        let update_sub = gate
            .paused_reason
            .as_deref()
            .unwrap_or(if gate.auto_check_effective {
                "Signed update checks enabled (automatic)."
            } else {
                "Signed update checks allowed on request."
            });
        let mut host_rows = vec![
            row(
                narrow,
                "Automatic Signed Update Checks",
                update_sub,
                self.pref_switch(
                    "settings-auto-updates",
                    gate.auto_check_effective,
                    !gate.check_allowed,
                    "Automatic signed update checks",
                    |p, v| p.auto_check_updates = v,
                    cx,
                ),
                cx,
            ),
            wide_row(
                narrow,
                "Tray & Deep-Link Actions",
                &format!(
                    "Tray: {} · {} pending · {} installed · {} bundled",
                    store.tray.profile_label,
                    human_plural(store.tray.pending_inbox_count, "proposal", "proposals"),
                    human_plural(store.tray.installed_model_count, "model", "models"),
                    human_plural(store.tray.installed_pack_count, "pack", "packs"),
                ),
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.action_btn(
                        "tray-action-toggle-pause",
                        "Tray: Toggle Pause",
                        BtnStyle::Ghost,
                        false,
                        |this, w, cx| this.execute_tray_action(TrayMenuAction::TogglePause, w, cx),
                        cx,
                    ))
                    .child(self.action_btn(
                        "tray-action-check-updates",
                        "Tray: Check Updates",
                        BtnStyle::Ghost,
                        false,
                        |this, w, cx| this.execute_tray_action(TrayMenuAction::CheckUpdates, w, cx),
                        cx,
                    ))
                    .child(self.action_btn(
                        "deeplink-open-models",
                        "Deep link: cloak://local-models",
                        BtnStyle::Ghost,
                        false,
                        |this, w, cx| {
                            this.apply_deep_link("cloak://local-models", w, cx);
                        },
                        cx,
                    )),
                cx,
            ),
        ];
        if let Some(dl) = store.last_deep_link {
            host_rows.push(text_note_row("settings-last-deeplink", dl, false, cx));
        }
        if let Some(note) = store.last_notification {
            host_rows.push(text_note_row(
                "settings-last-notification",
                format!(
                    "Notification [{}]: {} — {}",
                    note.category, note.title, note.body
                ),
                true,
                cx,
            ));
        }

        let device_row = if break_mode == BreakUiMode::Normal {
            self.input_submit_row(
                InputSubmitSpec {
                    narrow,
                    stack_wide: narrow,
                    title: "Device Label",
                    subtitle: Some(
                        "Identifies this computer for companion pairing and diagnostics.".into(),
                    ),
                    field: SettingsInputField::DeviceLabel,
                    btn_id: "settings-device-label-save",
                    btn_label: "Save",
                    style: BtnStyle::Default,
                },
                inputs.as_ref(),
                |ui, p| ui.save_device_label(p),
                cx,
            )
        } else {
            let preview = match break_mode {
                BreakUiMode::WorstCase => middle_truncate(
                    "Aleksandra Wiśniewska-Kowalczyk — Primary Studio Workstation (macOS 26.2)",
                    if narrow { 26 } else { 48 },
                ),
                BreakUiMode::Empty => "No device label set".into(),
                BreakUiMode::One => "Jo".into(),
                _ => prefs.device_label.clone(),
            };
            responsive_row(
                narrow,
                narrow,
                "Device Label",
                Some("Identifies this computer for companion pairing and diagnostics.".into()),
                quiet_value(preview, cx),
                cx,
            )
        };

        let mut device_rows = vec![
            device_row,
            wide_row(
                narrow,
                "Display Locale (Presentation Only)",
                "Formats numbers for display without altering exact integer quantities.",
                locale_btns,
                cx,
            ),
        ];
        device_rows.extend(self.toggle_rows(GENERAL_TOGGLES, &prefs, narrow, false, cx));

        let wallet_rows = kv_rows(narrow, WALLET_BOUNDARIES, cx);

        settings_pane("settings-pane-general")
            .child(section_header(
                "Connections & Global Security Profile",
                Some(
                    "One global control governs every workspace, download, and update check.".into(),
                ),
                cx,
            ))
            .child(group_rows(
                "settings-group-profile",
                [
                    wide_row(
                        narrow,
                        "Security Profile",
                        profile_summary(eff, sess.offline_session_enforced),
                        profile_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "Offline Session",
                        "Pauses all cloud routes, signed updates, and remote hosts immediately.",
                        self.action_btn(
                            "settings-toggle-offline",
                            if sess.offline_session_enforced {
                                "Disable Offline Session"
                            } else {
                                "Enforce Offline Session"
                            },
                            BtnStyle::Default,
                            false,
                            |this, _, cx| {
                                let cur = this.session.read(cx).clone();
                                let next = !cur.offline_session_enforced;
                                let _ = this
                                    .service
                                    .handle_lifecycle_event(LifecycleEvent::OfflineEnforced(next));
                                SettingsGlobal::on_posture_change(
                                    profile_wire_str(cur.security_profile),
                                    next,
                                    cx,
                                );
                                this.refresh_all_stores(cx);
                                this.refresh_host_readonly_store(cx);
                                cx.notify();
                            },
                            cx,
                        ),
                        cx,
                    ),
                    wide_row(
                        narrow,
                        "Connected Apps & Sleep Teardown",
                        &format!(
                            "Cloak Incognito on localhost:{} · {}",
                            prefs.door_port,
                            if sess.apps_paused {
                                "Apps paused"
                            } else {
                                "Listening locally"
                            }
                        ),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(self.action_btn(
                                "settings-toggle-pause",
                                if sess.apps_paused {
                                    "Resume Connected Apps"
                                } else {
                                    "Pause Connected Apps"
                                },
                                BtnStyle::Default,
                                false,
                                |this, _, cx| {
                                    let next = !this.session.read(cx).apps_paused;
                                    let _ = this
                                        .service
                                        .handle_lifecycle_event(LifecycleEvent::DoorPaused(next));
                                    this.refresh_all_stores(cx);
                                    cx.notify();
                                },
                                cx,
                            ))
                            .child(self.action_btn(
                                "settings-sim-sleep",
                                "Simulate Sleep / Hard Lock",
                                BtnStyle::Danger,
                                false,
                                |this, _, cx| {
                                    let _ = this
                                        .service
                                        .handle_lifecycle_event(LifecycleEvent::SystemSleep);
                                    this.active_review = None;
                                    SettingsGlobal::on_hard_lock(cx);
                                    this.refresh_all_stores(cx);
                                    cx.notify();
                                },
                                cx,
                            )),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(section_header(
                "Software Updates & Tray Controls",
                Some(
                    "Signed updates verify post-quantum signatures and pause under Local only, Anonymous cloud, and Offline Session."
                        .into(),
                ),
                cx,
            ))
            .child(group_rows("settings-host-os-section", host_rows, cx))
            .child(section_header("Device, Launch & Locale", None, cx))
            .child(group_rows("settings-group-device", device_rows, cx))
            .child(section_header(
                "Wallet Backup Boundaries",
                Some("Keys remain strictly on this device with zero cloud sync.".into()),
                cx,
            ))
            .child(group_rows("settings-group-wallet-boundaries", wallet_rows, cx))
    }

    pub(super) fn render_tab_remote_hosts(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let break_mode = st.break_ui_mode;
        let hosts = effective_remote_hosts(break_mode, &prefs.remote_hosts);
        let host_count = hosts.len();
        let proto = st.host_proto_draft;
        let form_error = st.d.host_form_error.clone();
        let inputs = st.inputs.clone();
        let offline = sess.offline_session_enforced;
        let non_loopback_ok = !offline && sess.security_profile == SecurityProfile::PrivateCloud;

        let hosts_rc = Rc::new(hosts);
        let max_chars = if narrow { 24 } else { 52 };
        let hosts_panel: AnyElement = if host_count == 0 {
            settings_group("settings-group-remote-hosts", cx)
                .flex_shrink_0()
                .child(
                    v_flex()
                        .p_4()
                        .gap_1()
                        .items_center()
                        .child(div().text_sm().font_medium().child("No Remote Hosts"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Add an HTTP, HTTPS, or SSH-tunneled host below to reuse models across machines."),
                        ),
                )
                .into_any_element()
        } else if host_count > 25 {
            let list_data = Rc::clone(&hosts_rc);
            let live_removable = break_mode == BreakUiMode::Normal;
            settings_group("settings-group-remote-hosts", cx)
                .flex_shrink_0()
                .child(
                    uniform_list(
                        "settings-remote-hosts-virtual",
                        host_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|ix| {
                                    let h = &list_data[ix];
                                    let host_id = h.id.clone();
                                    let models_txt = h
                                        .detected_models
                                        .map(|n| human_plural(n, "model", "models"))
                                        .unwrap_or_else(|| "Unchecked".into());
                                    let blocked_tag = if !h.is_loopback() && !non_loopback_ok {
                                        if offline {
                                            " · Blocked (Offline)"
                                        } else {
                                            " · Private cloud only"
                                        }
                                    } else {
                                        ""
                                    };
                                    virtual_two_line_row(
                                        ("remote-host-vrow", ix),
                                        54.,
                                        middle_truncate(&h.name, max_chars),
                                        format!(
                                            "{}{blocked_tag}",
                                            middle_truncate(&h.address, max_chars)
                                        ),
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(quiet_value(
                                                format!("{} · {models_txt}", h.protocol.label()),
                                                cx,
                                            ))
                                            .when(live_removable, |el| {
                                                el.child(this.remove_host_btn(
                                                    format!("host-vremove-{host_id}"),
                                                    host_id,
                                                    false,
                                                    cx,
                                                ))
                                            }),
                                        cx,
                                    )
                                })
                                .collect()
                        }),
                    )
                    .h(px(320.)),
                )
                .into_any_element()
        } else {
            let live_removable = break_mode == BreakUiMode::Normal;
            let rows: Vec<AnyElement> = hosts_rc
                .iter()
                .map(|host| {
                    let host_id = host.id.clone();
                    let blocked = (!host.is_loopback() && !non_loopback_ok).then_some(if offline {
                        "Blocked while Offline Session is active (tunnel via 127.0.0.1)."
                    } else {
                        "Non-loopback hosts require Private cloud in Settings -> General."
                    });
                    let base = format!(
                        "{} · {}{}",
                        host.protocol.label(),
                        middle_truncate(&host.address, max_chars),
                        host.detected_models
                            .map(|n| format!(" · {}", human_plural(n, "model", "models")))
                            .unwrap_or_default()
                    );
                    let subtitle = match blocked
                        .map(str::to_owned)
                        .or_else(|| host.status_note.clone())
                    {
                        Some(note) => format!("{base} — {note}"),
                        None => base,
                    };
                    row(
                        narrow,
                        middle_truncate(&host.name, max_chars),
                        &subtitle,
                        self.remove_host_btn(
                            format!("host-remove-{host_id}"),
                            host_id,
                            !live_removable,
                            cx,
                        ),
                        cx,
                    )
                })
                .collect();
            group_rows("settings-group-remote-hosts", rows, cx).into_any_element()
        };

        let proto_btns = enum_seg_btns(
            RemoteHostProtocol::ALL,
            "host-proto-",
            RemoteHostProtocol::label,
            proto,
            cx,
            |this, p, _, cx| {
                this.update_settings_ui(cx, |s| {
                    s.host_proto_draft = p;
                    s.d.host_form_error = None;
                });
            },
        );

        settings_pane("settings-pane-remote-hosts")
            .child(section_header(
                format!(
                    "Configured Remote Hosts ({})",
                    human_plural(host_count, "host", "hosts")
                ),
                Some(
                    "Loopback tunnels (127.0.0.1) work in every profile; external LAN/HTTPS hosts require Private cloud."
                        .into(),
                ),
                cx,
            ))
            .child(hosts_panel)
            .child(section_header("Add Remote Host", None, cx))
            .child(group_rows(
                "settings-group-add-host",
                [
                    responsive_row(
                        narrow,
                        narrow,
                        "Label",
                        None,
                        self.native_input(
                            SettingsInputField::RemoteHostName,
                            inputs.as_ref(),
                            narrow,
                            cx,
                        ),
                        cx,
                    ),
                    row(narrow, "Protocol", "", proto_btns, cx),
                    self.input_submit_row(
                        InputSubmitSpec {
                            narrow,
                            stack_wide: true,
                            title: "Address",
                            subtitle: form_error.map(Into::into),
                            field: SettingsInputField::RemoteHostAddr,
                            btn_id: "settings-host-add-btn",
                            btn_label: "Add Host",
                            style: BtnStyle::Primary,
                        },
                        inputs.as_ref(),
                        |ui, p| ui.submit_remote_host(p),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(section_header("Other Devices", None, cx))
            .child(group_rows(
                "settings-group-other-devices",
                [row(
                    narrow,
                    "Install Cloak on Mac, Windows, or Linux",
                    "Requires explicit external browser confirmation (copy-only in Offline Session).",
                    self.action_btn(
                        "settings-remote-install-guide",
                        "Installation Guide ↗",
                        BtnStyle::Ghost,
                        false,
                        |this, window, cx| {
                            let off = this.session.read(cx).offline_session_enforced;
                            let _ = this.open_shared_external_browser_confirm(
                                ExternalConfirmOrigin::Settings,
                                "https://regents.sh/cloak/download",
                                off,
                                window,
                                cx,
                            );
                        },
                        cx,
                    ),
                    cx,
                )],
                cx,
            ))
    }

    pub(super) fn render_tab_interface(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let prefs = prefs.clone();
        let narrow_preview = st.d.narrow_preview_320;

        let scheme_btns = enum_seg_btns(
            ColorSchemePref::ALL,
            "iface-scheme-",
            ColorSchemePref::label,
            prefs.color_scheme,
            cx,
            |this, mode, window, cx| {
                if this.update_settings_prefs(cx, |p| p.color_scheme = mode) {
                    let next = match mode {
                        ColorSchemePref::Light => ThemeMode::Light,
                        ColorSchemePref::Dark => ThemeMode::Dark,
                        ColorSchemePref::Auto => ThemeMode::from(window.appearance()),
                    };
                    Theme::change(next, Some(window), cx);
                }
            },
        );
        let style_btns = enum_seg_btns(
            InterfaceStylePref::ALL,
            "iface-style-",
            InterfaceStylePref::label,
            prefs.interface_style,
            cx,
            |this, style, _, cx| {
                this.update_settings_prefs(cx, |p| p.interface_style = style);
            },
        );
        let density_btns = enum_seg_btns(
            PaneDensityPref::ALL,
            "iface-density-",
            PaneDensityPref::label,
            prefs.pane_density,
            cx,
            |this, d, _, cx| {
                this.update_settings_prefs(cx, |p| p.pane_density = d);
            },
        );

        let sphere_rows: Vec<AnyElement> = CloakSphere::ALL
            .iter()
            .copied()
            .map(|sphere| {
                let key = sphere.id().to_owned();
                let always_on = matches!(sphere, CloakSphere::Chat | CloakSphere::Settings);
                let visible = always_on || !prefs.hidden_spheres.contains(&key);
                let k = key.clone();
                responsive_row(
                    narrow,
                    false,
                    sphere.full_title(),
                    always_on.then(|| "Always visible".into()),
                    self.pref_switch(
                        format!("sidebar-vis-{key}"),
                        visible,
                        always_on,
                        format!("Show {}", sphere.full_title()),
                        move |p, show| {
                            if show {
                                p.hidden_spheres.remove(&k);
                            } else {
                                p.hidden_spheres.insert(k.clone());
                            }
                        },
                        cx,
                    ),
                    cx,
                )
            })
            .collect();

        settings_pane("settings-pane-interface")
            .child(section_header("Appearance & Chrome", None, cx))
            .child(group_rows(
                "settings-group-appearance",
                [
                    row(
                        narrow,
                        "Color Scheme",
                        "Switches live Light and Dark tokens across the entire desktop shell.",
                        scheme_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "Interface Style",
                        "Choose crisp opaque Classic surfaces or translucent Glass accents.",
                        style_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "Pane Density",
                        "Compact tightens vertical rhythm for split-screen coding.",
                        density_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "Compact 320px Narrow Layout Mode",
                        "Collapses Settings into a stacked single-column layout for 320px panes.",
                        self.ui_switch(
                            "iface-narrow-320",
                            narrow_preview,
                            "Compact 320px narrow layout",
                            |s, v| s.d.narrow_preview_320 = v,
                            cx,
                        ),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(section_header(
                "Customize Sidebar Workspaces",
                Some("Chat and Settings stay visible; hide spheres you do not use.".into()),
                cx,
            ))
            .child(group_rows(
                "settings-group-sidebar-spheres",
                sphere_rows,
                cx,
            ))
    }

    pub(super) fn render_tab_themes(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (_, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let prefs = prefs.clone();
        let is_dark = cx.theme().is_dark();

        let mut pane = settings_pane("settings-pane-themes");
        for (title, id, opts, selected, dark_target) in [
            (
                if is_dark {
                    "Light Mode Palette"
                } else {
                    "Light Mode Palette — Active"
                },
                "settings-themes-light",
                &SurfaceTheme::LIGHT_OPTIONS[..],
                prefs.light_theme,
                false,
            ),
            (
                if is_dark {
                    "Dark Mode Palette — Active"
                } else {
                    "Dark Mode Palette"
                },
                "settings-themes-dark",
                &SurfaceTheme::DARK_OPTIONS[..],
                prefs.dark_theme,
                true,
            ),
        ] {
            pane = pane
                .child(section_header(title, None, cx))
                .child(self.render_theme_palette_group(id, opts, selected, dark_target, cx));
        }
        pane.child(group_rows(
            "settings-themes-tint",
            [row(
                narrow,
                "Tint Controls with Active Theme",
                "Applies subtle palette accents while keeping neutral 90% surface discipline.",
                self.pref_switch(
                    "settings-tint-theme",
                    prefs.tint_with_theme,
                    false,
                    "Tint controls with active theme",
                    |p, v| p.tint_with_theme = v,
                    cx,
                ),
                cx,
            )],
            cx,
        ))
    }

    fn render_theme_palette_group(
        &self,
        id: &'static str,
        options: &[SurfaceTheme],
        selected: SurfaceTheme,
        dark_target: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tag = if dark_target { "d" } else { "l" };
        let text_col = if dark_target {
            rgb(0xF5F5F7)
        } else {
            rgb(0x1C1C1E)
        };
        settings_group(id, cx).flex_shrink_0().child(
            h_flex()
                .w_full()
                .p_3()
                .gap_2()
                .flex_wrap()
                .children(options.iter().copied().map(|theme| {
                    let is_selected = theme == selected;
                    v_flex()
                        .id(format!("theme-opt-{tag}-{}", theme.label()))
                        .p_2()
                        .gap_1p5()
                        .w(px(124.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if is_selected {
                            cx.theme().primary
                        } else {
                            cx.theme().border
                        })
                        .child(
                            h_flex()
                                .h(px(36.))
                                .w_full()
                                .px_2()
                                .items_center()
                                .justify_between()
                                .rounded(px(6.))
                                .bg(rgb(theme.preview_hex(dark_target)))
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(text_col)
                                        .child("Aa"),
                                )
                                .child(div().text_xs().text_color(text_col).child("~/")),
                        )
                        .child(
                            Button::new(format!("theme-pick-{tag}-{}", theme.label()))
                                .xsmall()
                                .w_full()
                                .ghost()
                                .label(if is_selected {
                                    format!("✓ {}", theme.label())
                                } else {
                                    theme.label().to_owned()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_settings_prefs(cx, |p| {
                                        if dark_target {
                                            p.dark_theme = theme;
                                        } else {
                                            p.light_theme = theme;
                                        }
                                    });
                                })),
                        )
                })),
        )
    }

    pub(super) fn render_tab_shortcuts(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let shortcuts = prefs.shortcuts.clone();
        let recording = st.d.recording_shortcut_id.clone();
        let err = st.d.shortcut_error.clone();
        let focus_handle = st.focus_handle.clone();

        let global_rows: Vec<AnyElement> = shortcuts
            .iter()
            .map(|sc| {
                let action_id = sc.action_id.clone();
                let is_rec = recording.as_deref() == Some(action_id.as_str());
                let fh = focus_handle.clone();
                let (title, note) = match sc.action_id.as_str() {
                    "quick_bar" => (
                        "Quick Bar",
                        "Summon Cloak over any app for fast offline answers and clipboard scrub.",
                    ),
                    "command_wheel" => (
                        "6-Sector Apps Radial Command Wheel",
                        "Hold-flick or tap anywhere to jump across Ask, Local, Cloud, Private, Work, and Regents.",
                    ),
                    "pop_out_chat" => (
                        "Pop Out / Dock Conversation",
                        "Moves the active conversation into a floating window with single-stream Stop authority.",
                    ),
                    _ => (sc.action_id.as_str(), "Custom global shortcut."),
                };
                row(
                    narrow,
                    title,
                    note,
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded(px(6.))
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(if is_rec {
                                    cx.theme().primary
                                } else {
                                    cx.theme().border
                                })
                                .text_xs()
                                .font_semibold()
                                .child(if is_rec {
                                    "Press chord… (Esc cancels)".to_owned()
                                } else {
                                    sc.display_keys.clone()
                                }),
                        )
                        .child(self.action_btn(
                            format!("shortcut-rec-{action_id}"),
                            if is_rec { "Cancel" } else { "Record…" },
                            BtnStyle::Default,
                            false,
                            move |this, window, cx| {
                                let id = action_id.clone();
                                this.update_settings_ui(cx, |s| {
                                    s.d.recording_shortcut_id =
                                        if s.d.recording_shortcut_id.as_deref() == Some(id.as_str())
                                        {
                                            None
                                        } else {
                                            Some(id)
                                        };
                                    s.d.shortcut_error = None;
                                });
                                window.focus(&fh, cx);
                            },
                            cx,
                        )),
                    cx,
                )
            })
            .collect();

        let app_rows = kv_rows(narrow, APP_SHORTCUTS, cx);

        settings_pane("settings-pane-shortcuts")
            .when_some(err, |el, msg| {
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Shortcut Refused",
                    Some(msg.into()),
                    cx,
                ))
            })
            .child(section_header(
                "Global Shortcuts",
                Some(
                    "Global chords require at least one modifier key and reject reserved OS bindings."
                        .into(),
                ),
                cx,
            ))
            .child(group_rows("settings-group-global-shortcuts", global_rows, cx))
            .child(section_header("App & Navigation Shortcuts", None, cx))
            .child(group_rows("settings-group-app-shortcuts", app_rows, cx))
    }

    pub(super) fn render_tab_notifications(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let prefs = prefs.clone();
        let last_test = st.d.last_notification_test.clone();
        let enabled = prefs.allow_notifications;

        let mut cat_rows = self.toggle_rows(NOTIF_CATEGORIES, &prefs, narrow, !enabled, cx);
        cat_rows.push(responsive_row(
            narrow,
            false,
            "Test Redacted Banner",
            last_test.map(Into::into),
            self.action_btn(
                "notif-send-test",
                "Send Test Notification",
                BtnStyle::Default,
                !enabled,
                |this, _, cx| {
                    let db = this.service.db_path();
                    let label = SettingsGlobal::ensure(&this.window_id, &db, cx)
                        .1
                        .device_label
                        .clone();
                    let note = build_redacted_notification(
                        "sh.regents.cloak.test",
                        "general",
                        "Cloak Notifications Active",
                        &format!("Alerts are configured on {label}."),
                        false,
                    );
                    this.host_readonly.update(cx, |h, cx| {
                        h.last_notification = Some(note);
                        cx.notify();
                    });
                    this.update_settings_ui(cx, |s| {
                        s.d.last_notification_test = Some("Redacted test banner recorded.".into());
                    });
                },
                cx,
            ),
            cx,
        ));

        settings_pane("settings-pane-notifications")
            .child(section_header(
                "General Notifications",
                Some(
                    "All OS banners are redacted — secrets, addresses, and chat text never appear."
                        .into(),
                ),
                cx,
            ))
            .child(group_rows(
                "settings-group-notif-master",
                [
                    row(
                        narrow,
                        "Allow Notifications",
                        "Master switch for all desktop banners.",
                        self.pref_switch(
                            "notif-master",
                            enabled,
                            false,
                            "Allow notifications",
                            |p, v| p.allow_notifications = v,
                            cx,
                        ),
                        cx,
                    ),
                    row(
                        narrow,
                        "Play Notification Sound",
                        "Use the system chime when Cloak posts a banner.",
                        self.pref_switch(
                            "notif-sound",
                            prefs.play_notification_sound,
                            !enabled,
                            "Play notification sound",
                            |p, v| p.play_notification_sound = v,
                            cx,
                        ),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(section_header("Categories", None, cx))
            .child(group_rows("settings-group-notif-cats", cat_rows, cx))
    }

    fn remove_host_btn(
        &self,
        btn_id: String,
        host_id: String,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        self.action_btn(
            btn_id,
            "Remove",
            BtnStyle::Ghost,
            disabled,
            move |this, _, cx| {
                let id = host_id.clone();
                this.update_settings_prefs(cx, |p| {
                    p.remote_hosts.retain(|h| h.id != id);
                });
            },
            cx,
        )
    }
}

fn profile_summary(profile: SecurityProfile, offline: bool) -> &'static str {
    if offline {
        return "Offline Session overrides all profiles: zero network traffic permitted.";
    }
    match profile {
        SecurityProfile::LocalOnly => {
            "On-device models only; blocks cloud AI, wallets, and remote serving."
        }
        SecurityProfile::AnonCloud => {
            "Local models plus Anonymous cloud over Tor; clearnet updates paused."
        }
        SecurityProfile::PrivateCloud => {
            "Local models plus all configured cloud providers and signed updates."
        }
    }
}
