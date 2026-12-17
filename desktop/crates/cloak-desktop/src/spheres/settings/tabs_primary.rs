//! Primary Settings tabs (1–6): General, Remote Hosts, Interface, Themes, Shortcuts, Notifications.

use super::schema::{
    ColorSchemePref, ExternalConfirmOrigin, InterfaceStylePref, PaneDensityPref, RemoteHostEntry,
    RemoteHostProtocol, SettingsGlobal, SettingsInputField, SettingsTab, SurfaceTheme,
    effective_remote_hosts, profile_wire_str,
};
use super::{
    BoolPrefRow, BtnStyle, InputSubmitSpec, enum_seg_btns, group_rows, kv_rows, responsive_row,
    row, seg_btns, settings_pane, text_note_row, virtual_two_line_row, wide_row,
};
use crate::state::CloakSphere;
use crate::updater::{
    RELEASES_PAGE_URL, UpdateChannel, UpdaterState, cancel_active_update, current_bundle_identity,
    set_updater_channel, updater_snapshot,
};
use crate::workspace::{WorkspaceWindow, is_headless_cli_probe, native_tray_status};
use cloak_core::FirewallRewriteMode;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::door_gateway::{DoorGatewayConfig, DoorGatewaySnapshot};
use cloak_desktop_service::domains::voice::VoicePackState;
use cloak_desktop_service::{LifecycleEvent, TrayMenuAction, build_redacted_notification};
use cloak_platform::chrome::{
    AppsSubRoute, CloakDestination, CloudSubRoute, LocalSubRoute, PrivateFundsSubRoute,
    SettingsSubRoute, WorkSubRoute,
};
use cloak_platform::{PlatformCapabilities, TrayStatus, evaluate_signed_updater_gate};
use cloak_ui_kit::{
    BreakUiMode, LucideIcon, NoticeTone, banner, btn_pair, col, format_bytes, human_plural,
    middle_truncate, pick, quiet_value, row_wrap, section_header, section_sub, settings_group,
    settings_squircle_spec, squircle_icon, v_choice,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Theme, ThemeMode, button::Button, h_flex, switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::rc::Rc;
use wallet_clear_sign_core::DisplayLocale;

/// Cross-sphere search entry matching Cloak Stable's `SettingsSearchIndex`.
pub(crate) struct CrossSphereSearchEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub sphere_label: &'static str,
    pub squircle: (LucideIcon, u32, u32),
    pub pinned_in_general: bool,
    pub destination: fn() -> CloakDestination,
}

/// Cross-sphere jump targets matching `SettingsSearchIndex` in `SettingsChrome.swift`.
pub(crate) const CROSS_SPHERE_SEARCH_TARGETS: &[CrossSphereSearchEntry] = &[
    CrossSphereSearchEntry {
        id: "cross-local-swarm",
        title: "Local · Swarm",
        subtitle: "Offline witnessed model catalog, 8x HTTPS vs confined P2P, and cache export",
        sphere_label: "Local",
        squircle: (LucideIcon::GitBranch, 0x34C759, 0x30B0C7),
        pinned_in_general: true,
        destination: || CloakDestination::Local {
            sub: LocalSubRoute::Swarm,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-local-models",
        title: "Local · Models",
        subtitle: "Install, verify, and run on-device GGUF and MLX models privately",
        sphere_label: "Local",
        squircle: (LucideIcon::Cpu, 0x34C759, 0x248A3D),
        pinned_in_general: false,
        destination: || CloakDestination::Local {
            sub: LocalSubRoute::Models,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-local-voice",
        title: "Local · Voice & Dictation",
        subtitle: "On-device Supertonic 3 read-aloud and private dictation controls",
        sphere_label: "Local",
        squircle: (LucideIcon::AudioWaveform, 0x007AFF, 0x30B0C7),
        pinned_in_general: false,
        destination: || CloakDestination::Local {
            sub: LocalSubRoute::Voice,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-cloud-zkapi",
        title: "Cloud · Anon Inference",
        subtitle: "Unlinkable one-time tickets over Tor via Sealed VM",
        sphere_label: "Cloud AI",
        squircle: (LucideIcon::Cloud, 0xAF52DE, 0x5856D6),
        pinned_in_general: true,
        destination: || CloakDestination::Cloud {
            sub: CloudSubRoute::ZkApi,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-cloud-near",
        title: "Cloud · NEAR AI",
        subtitle: "Whole-body E2EE with hardware TDX/GPU attestation and signed receipts",
        sphere_label: "Cloud AI",
        squircle: (LucideIcon::ShieldCheck, 0x007AFF, 0x5856D6),
        pinned_in_general: true,
        destination: || CloakDestination::Cloud {
            sub: CloudSubRoute::Near,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-cloud-phala",
        title: "Cloud · Phala",
        subtitle: "Encrypted GPU TEE inference with hardware attestation",
        sphere_label: "Cloud AI",
        squircle: (LucideIcon::ShieldCheck, 0x34C759, 0x007AFF),
        pinned_in_general: false,
        destination: || CloakDestination::Cloud {
            sub: CloudSubRoute::Phala,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-cloud-venice",
        title: "Cloud · Venice",
        subtitle: "Zero-retention private inference with API key or credits",
        sphere_label: "Cloud AI",
        squircle: (LucideIcon::Cloud, 0xFF9500, 0xFF3B30),
        pinned_in_general: false,
        destination: || CloakDestination::Cloud {
            sub: CloudSubRoute::Venice,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-cloud-boundless",
        title: "Cloud · Boundless",
        subtitle: "Per-call Tempo MPP inference over Tor with zero account signup",
        sphere_label: "Cloud AI",
        squircle: (LucideIcon::Sparkles, 0xAF52DE, 0x30B0C7),
        pinned_in_general: false,
        destination: || CloakDestination::Cloud {
            sub: CloudSubRoute::Boundless,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-private-ppv2",
        title: "Private Funds · Privacy Pools v2",
        subtitle: "Shielded deposits and relayed withdrawals over isolated Tor",
        sphere_label: "Private Funds",
        squircle: (LucideIcon::Shield, 0xFF9500, 0xFF6B00),
        pinned_in_general: true,
        destination: || CloakDestination::PrivateFunds {
            sub: PrivateFundsSubRoute::PrivacyPools,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-private-railgun",
        title: "Private Funds · RAILGUN",
        subtitle: "0zk shielded transfers with self-linkability checks over Tor",
        sphere_label: "Private Funds",
        squircle: (LucideIcon::Shield, 0x5856D6, 0xAF52DE),
        pinned_in_general: false,
        destination: || CloakDestination::PrivateFunds {
            sub: PrivateFundsSubRoute::Railgun,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-private-zcash",
        title: "Private Funds · Zcash",
        subtitle: "Orchard shielded ZEC with dedicated 24-word local recovery seed",
        sphere_label: "Private Funds",
        squircle: (LucideIcon::ShieldCheck, 0xFF9500, 0xE67E00),
        pinned_in_general: false,
        destination: || CloakDestination::PrivateFunds {
            sub: PrivateFundsSubRoute::Zcash,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-private-pqai",
        title: "Private Funds · PQAI Ethereum",
        subtitle: "Post-quantum hegota-devnet-0 and EIP-8182 preview rail",
        sphere_label: "Private Funds",
        squircle: (LucideIcon::Atom, 0x30B0C7, 0x007AFF),
        pinned_in_general: false,
        destination: || CloakDestination::PrivateFunds {
            sub: PrivateFundsSubRoute::PqaiEthereum,
        },
    },
    CrossSphereSearchEntry {
        id: "cross-work-taskmarket",
        title: "Work · Taskmarket & Idle Compute",
        subtitle: "Confined work tabs, bounties, and compute scheduling",
        sphere_label: "Work",
        squircle: (LucideIcon::Briefcase, 0x007AFF, 0x32ADE6),
        pinned_in_general: true,
        destination: || CloakDestination::work(WorkSubRoute::Taskmarket),
    },
    CrossSphereSearchEntry {
        id: "cross-work-darkbloom",
        title: "Work · Darkbloom",
        subtitle: "Idle compute provider scheduling and local payout controls",
        sphere_label: "Work",
        squircle: (LucideIcon::Zap, 0xAF52DE, 0xFF2D55),
        pinned_in_general: false,
        destination: || CloakDestination::work(WorkSubRoute::Darkbloom),
    },
    CrossSphereSearchEntry {
        id: "cross-work-yukon",
        title: "Work · Yukon",
        subtitle: "Local benchmark evaluation runs and trace export",
        sphere_label: "Work",
        squircle: (LucideIcon::Compass, 0x30B0C7, 0x34C759),
        pinned_in_general: false,
        destination: || CloakDestination::work(WorkSubRoute::Yukon),
    },
    CrossSphereSearchEntry {
        id: "cross-apps-firewall",
        title: "Apps · Firewall & Secret Rules",
        subtitle: "Per-app routing, secret masking rules, and Agent Home permissions",
        sphere_label: "Connected Apps",
        squircle: (LucideIcon::Cable, 0x70859E, 0x4D5C73),
        pinned_in_general: false,
        destination: || CloakDestination::Apps {
            sub: AppsSubRoute::AppsAndRules,
        },
    },
];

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

pub(super) fn door_gateway_short_status(door: &DoorGatewaySnapshot) -> &'static str {
    if door.running {
        "Listening"
    } else if door.offline_session_enforced {
        "Stopped · Offline"
    } else if door.suspended {
        "Suspended · Locked"
    } else if door.paused {
        "Paused"
    } else if door.last_error.is_some() {
        "Error"
    } else {
        "Stopped"
    }
}

pub(super) fn settings_section(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    sub: Option<SharedString>,
    rows: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    col()
        .child(section_header(title, sub, cx))
        .child(group_rows(id, rows, cx))
}

/// Renders a compact Stable-style squircle status strip inside each Settings pane without
/// duplicating the `page_header` title/subtitle rendered above by `spheres/settings.rs`.
pub(super) fn settings_pane_squircle_header(
    tab_id: &'static str,
    card_title: impl Into<SharedString>,
    live_summary: impl Into<SharedString>,
    trailing_badge: Option<SharedString>,
    cx: &App,
) -> Div {
    let (icon, top_rgb, bottom_rgb) = settings_squircle_spec(tab_id);
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2()
        .gap_2p5()
        .items_center()
        .justify_between()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2p5()
                .items_center()
                .child(squircle_icon(icon, top_rgb, bottom_rgb, 26.0))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().font_semibold().child(card_title.into()))
                        .child(quiet_value(live_summary.into(), cx)),
                ),
        )
        .when_some(trailing_badge, |el, badge| el.child(quiet_value(badge, cx)))
}

const HOST_ROW_HEIGHT: f32 = 54.;

#[derive(IntoElement)]
struct RemoteHostList {
    list: UniformList,
    narrow: bool,
}

impl RenderOnce for RemoteHostList {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let rows = (f32::from(window.viewport_size().height) * 0.4 / HOST_ROW_HEIGHT).floor();
        self.list.h(px(
            rows.clamp(1., if self.narrow { 4. } else { 6. }) * HOST_ROW_HEIGHT
        ))
    }
}

impl WorkspaceWindow {
    /// Returns `true` while Settings -> Shortcuts is actively recording a key chord so
    /// `WorkspaceWindow::capture_key_down` does not intercept the chord before the recorder runs.
    pub(crate) fn is_settings_recording_shortcut(&self, cx: &mut App) -> bool {
        if self.active_sphere != CloakSphere::Settings
            || self.help_open
            || !cx.has_global::<SettingsGlobal>()
        {
            return false;
        }
        let db_path = self.service.db_path();
        let st = SettingsGlobal::ensure(&self.window_id, &db_path, cx).0;
        st.active_tab == SettingsTab::Shortcuts && st.d.recording_shortcut_id.is_some()
    }

    pub(crate) fn settings_hidden_spheres(&self, cx: &mut App) -> BTreeSet<String> {
        let db_path = self.service.db_path();
        SettingsGlobal::ensure(&self.window_id, &db_path, cx)
            .1
            .hidden_spheres
            .clone()
    }

    pub(crate) fn settings_pane_density_compact(&self, cx: &mut App) -> bool {
        let db_path = self.service.db_path();
        SettingsGlobal::ensure(&self.window_id, &db_path, cx)
            .1
            .pane_density
            == PaneDensityPref::Compact
    }

    pub(crate) fn settings_door_port(&self, cx: &mut App) -> u16 {
        let db_path = self.service.db_path();
        SettingsGlobal::ensure(&self.window_id, &db_path, cx)
            .1
            .door_port
    }

    pub(crate) fn on_settings_break_ui_mode_changed(&self, cx: &mut App) {
        SettingsGlobal::on_break_ui_mode_changed_if_present(&self.window_id, cx);
        if SettingsGlobal::is_recording_shortcut(&self.window_id, cx) {
            SettingsGlobal::mutate_ui(&self.window_id, &self.service.db_path(), cx, |ui| {
                ui.d.recording_shortcut_id = None;
            });
        }
    }

    fn primary_settings_action_allowed(&self, cx: &App) -> bool {
        !self.session.read(cx).locked
            && !self.is_any_break_ui_active(cx)
            && self.service.snapshot().is_ok_and(|s| !s.locked)
    }

    pub(crate) fn settings_notification_allowed(
        &self,
        category: &str,
        ignore_category_toggle: bool,
        cx: &mut App,
    ) -> bool {
        let db_path = self.service.db_path();
        let prefs = SettingsGlobal::ensure(&self.window_id, &db_path, cx).1;
        if !prefs.allow_notifications {
            return false;
        }
        if ignore_category_toggle {
            return true;
        }
        match category {
            "security" => prefs.notify_security,
            "downloads" | "updates" => prefs.notify_downloads,
            "chat" => prefs.notify_chat_replies,
            "work" => prefs.notify_work,
            _ => true,
        }
    }

    pub(crate) fn settings_play_notification_sound(&self, cx: &mut App) -> bool {
        let db_path = self.service.db_path();
        SettingsGlobal::ensure(&self.window_id, &db_path, cx)
            .1
            .play_notification_sound
    }

    pub(crate) fn settings_door_bootstrap_prefs(
        window_id: &str,
        db_path: &std::path::Path,
        cx: &mut App,
    ) -> (u16, bool, u64, u64, u64, FirewallRewriteMode) {
        let prefs = SettingsGlobal::ensure(window_id, db_path, cx).1;
        (
            prefs.door_port,
            prefs.spend_guard_enabled,
            prefs.daily_cap_micro_usd,
            prefs.monthly_cap_micro_usd,
            prefs.per_call_cap_micro_usd,
            prefs.rewrite_mode,
        )
    }

    pub(crate) fn persist_settings_door_toggles(
        &self,
        cover_traffic: Option<bool>,
        rewrite_mode: Option<FirewallRewriteMode>,
        spend_guard_enabled: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.update_settings_prefs(cx, |p| {
            if let Some(v) = cover_traffic {
                p.cover_traffic = v;
            }
            if let Some(v) = rewrite_mode {
                p.rewrite_mode = v;
            }
            if let Some(v) = spend_guard_enabled {
                p.spend_guard_enabled = v;
            }
        });
    }

    pub(crate) fn notify_settings_posture_change(
        profile: SecurityProfile,
        offline: bool,
        cx: &mut App,
    ) {
        SettingsGlobal::on_posture_change(profile_wire_str(profile), offline, cx);
    }

    pub(crate) fn sync_settings_door_banner(&self, msg: String, cx: &mut Context<Self>) {
        self.update_settings_ui(cx, |ui| ui.d.status_banner = Some(msg));
    }

    pub(crate) fn apply_door_port_from_settings(&mut self, port: u16, cx: &mut Context<Self>) {
        if self.is_any_break_ui_active(cx) {
            self.sync_settings_door_banner(
                "BreakUI preview active — real CloakDoor port unchanged.".into(),
                cx,
            );
            return;
        }
        self.apply_door_config_from_ui(
            DoorGatewayConfig {
                port: Some(port),
                ..DoorGatewayConfig::default()
            },
            Some(format!("CloakDoor port updated to localhost:{port}.")),
            cx,
        );
    }

    pub(crate) fn apply_daily_spend_from_settings(&mut self, daily: u64, cx: &mut Context<Self>) {
        if self.is_any_break_ui_active(cx) {
            self.sync_settings_door_banner(
                "BreakUI preview active — real Spend Guard cap unchanged.".into(),
                cx,
            );
            return;
        }
        self.apply_door_config_from_ui(
            DoorGatewayConfig {
                daily_cap_micro_usd: Some(daily),
                ..DoorGatewayConfig::default()
            },
            None,
            cx,
        );
    }

    pub(crate) fn settings_sidebar_auto_collapse(&self, cx: &mut App) -> bool {
        let db_path = self.service.db_path();
        SettingsGlobal::ensure(&self.window_id, &db_path, cx)
            .1
            .sidebar_auto_collapse
    }

    pub(crate) fn set_sidebar_auto_collapse(&self, auto_collapse: bool, cx: &mut Context<Self>) {
        self.update_settings_prefs(cx, |p| p.sidebar_auto_collapse = auto_collapse);
    }
    pub(super) fn ext_link_row(
        &self,
        narrow: bool,
        link: (&'static str, &'static str, &str, &'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, title, subtitle, btn_label, url) = link;
        row(
            narrow,
            title,
            subtitle,
            self.action_btn(
                id,
                btn_label,
                BtnStyle::Ghost,
                false,
                move |this, window, cx| {
                    let off = this.session.read(cx).offline_session_enforced;
                    let _ = this.open_shared_external_browser_confirm(
                        ExternalConfirmOrigin::Settings,
                        url,
                        off,
                        window,
                        cx,
                    );
                },
                cx,
            ),
            cx,
        )
    }

    pub(super) fn render_tab_general(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let store = self.host_readonly.read(cx).clone();
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (prefs, inputs) = (prefs.clone(), st.inputs.clone());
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
        let door = self.service.door_gateway_snapshot();
        let in_break_ui = break_mode != BreakUiMode::Normal;
        let disabled = sess.locked || in_break_ui;
        let profile_locked = door.paranoid.enabled || sess.offline_session_enforced || disabled;
        let profile_btns = h_flex().gap_1().flex_wrap().children(
            [
                (
                    SecurityProfile::LocalOnly,
                    "settings-prof-local",
                    "Local only",
                ),
                (
                    SecurityProfile::AnonCloud,
                    "settings-prof-anon",
                    "Anonymous cloud",
                ),
                (
                    SecurityProfile::PrivateCloud,
                    "settings-prof-private",
                    "Private cloud",
                ),
            ]
            .into_iter()
            .map(|(prof, id, label)| {
                v_choice(
                    id,
                    label,
                    sess.security_profile == prof,
                    move |this, cx| this.set_security_profile_from_ui(prof, cx),
                    cx,
                )
                .disabled(profile_locked)
            }),
        );
        let locale_btns = h_flex().gap_1().flex_wrap().children(
            [
                (DisplayLocale::EnUs, "settings-loc-en", "en-US (25.000001)"),
                (DisplayLocale::DeDe, "settings-loc-de", "de-DE (25,000001)"),
                (DisplayLocale::FrFr, "settings-loc-fr", "fr-FR (25,000001)"),
            ]
            .into_iter()
            .map(|(loc, id, label)| {
                v_choice(
                    id,
                    label,
                    sess.display_locale == loc,
                    move |this, cx| {
                        if !this.primary_settings_action_allowed(cx) {
                            return;
                        }
                        this.session.update(cx, |s, cx| {
                            s.display_locale = loc;
                            cx.notify();
                        });
                        cx.notify();
                    },
                    cx,
                )
                .disabled(disabled)
            }),
        );

        let update_sub = gate.paused_reason.as_deref().unwrap_or(pick(
            gate.auto_check_effective,
            "Signed update checks enabled (automatic).",
            "Signed update checks allowed on request.",
        ));
        let identity = current_bundle_identity(cx);
        let upd_snap = updater_snapshot(cx);
        let upd_blocked = !gate.check_allowed
            || sess.locked
            || in_break_ui
            || self.service.is_fixture_mode()
            || is_headless_cli_probe();
        let channel_btns = h_flex().gap_1().flex_wrap().children(
            [
                (UpdateChannel::Stable, "settings-upd-ch-stable", "Stable"),
                (UpdateChannel::Beta, "settings-upd-ch-beta", "Beta"),
            ]
            .into_iter()
            .map(|(ch, id, lbl)| {
                v_choice(
                    id,
                    lbl,
                    upd_snap.channel == ch,
                    move |this, cx| {
                        if !this.primary_settings_action_allowed(cx)
                            || updater_snapshot(cx).state.is_busy()
                        {
                            return;
                        }
                        set_updater_channel(ch, cx);
                        this.sync_native_tray_state(cx);
                        cx.notify();
                    },
                    cx,
                )
                .disabled(disabled || upd_snap.state.is_busy())
            }),
        );
        let installed_short = if identity.is_dev {
            format!(
                "{} · {} (isolated dev build; production app untouched)",
                identity.display_version(),
                identity.display_name
            )
        } else {
            identity.display_version()
        };
        let (upd_status_line, upd_controls) = match &upd_snap.state {
            UpdaterState::Idle => (
                "Verifies pinned Ed25519 / Minisign signatures before staging any installer."
                    .to_owned(),
                row_wrap().gap_1().child(self.action_btn(
                    "updater-check-now",
                    "Check for Updates",
                    BtnStyle::Primary,
                    upd_blocked,
                    |this, _, cx| this.trigger_live_update_check(cx),
                    cx,
                )),
            ),
            UpdaterState::Checking => (
                format!("Checking {} signed release feed…", upd_snap.channel.label()),
                row_wrap().gap_1().child(self.action_btn(
                    "updater-cancel",
                    "Cancel",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| {
                        cancel_active_update(Some("Update check cancelled.".into()), cx);
                        this.sync_native_tray_state(cx);
                        cx.notify();
                    },
                    cx,
                )),
            ),
            UpdaterState::UpToDate { installed, latest } => (
                format!(
                    "Up to date — installed {installed}; latest {}: {latest}.",
                    upd_snap.channel.label()
                ),
                row_wrap().gap_1().child(self.action_btn(
                    "updater-check-now",
                    "Check for Updates",
                    BtnStyle::Default,
                    upd_blocked,
                    |this, _, cx| this.trigger_live_update_check(cx),
                    cx,
                )),
            ),
            UpdaterState::UpdateAvailable(rel) => {
                let rel_dl = rel.clone();
                let notes_url = rel
                    .notes_url
                    .clone()
                    .unwrap_or_else(|| RELEASES_PAGE_URL.to_owned());
                let size_part = rel
                    .expected_bytes
                    .map(|n| format!(" · {}", format_bytes(n)))
                    .unwrap_or_default();
                (
                    format!("Update available: v{}{size_part}", rel.display_version()),
                    row_wrap()
                        .gap_1()
                        .child(self.action_btn(
                            "updater-download-verify",
                            "Download & Verify",
                            BtnStyle::Primary,
                            upd_blocked,
                            move |this, _, cx| {
                                this.trigger_update_download_and_verify(rel_dl.clone(), cx);
                            },
                            cx,
                        ))
                        .child(self.action_btn(
                            "updater-release-notes",
                            "Release Notes",
                            BtnStyle::Ghost,
                            sess.locked || in_break_ui,
                            move |this, window, cx| {
                                let off = this.session.read(cx).offline_session_enforced;
                                let _ = this.open_shared_external_browser_confirm(
                                    ExternalConfirmOrigin::Settings,
                                    &notes_url,
                                    off,
                                    window,
                                    cx,
                                );
                            },
                            cx,
                        )),
                )
            }
            UpdaterState::Downloading {
                release,
                bytes_done,
                total_bytes,
            } => {
                let progress = if *total_bytes > 0 {
                    format!(
                        "Downloading v{}… {} / {}",
                        release.display_version(),
                        format_bytes(*bytes_done),
                        format_bytes(*total_bytes)
                    )
                } else {
                    format!(
                        "Downloading v{}… {}",
                        release.display_version(),
                        format_bytes(*bytes_done)
                    )
                };
                (
                    progress,
                    row_wrap().gap_1().child(self.action_btn(
                        "updater-cancel",
                        "Cancel",
                        BtnStyle::Ghost,
                        false,
                        |this, _, cx| {
                            cancel_active_update(Some("Update download cancelled.".into()), cx);
                            this.sync_native_tray_state(cx);
                            cx.notify();
                        },
                        cx,
                    )),
                )
            }
            UpdaterState::Verifying { release } => (
                format!(
                    "Verifying signature & SHA-256 for v{}…",
                    release.display_version()
                ),
                row_wrap().gap_1().child(self.action_btn(
                    "updater-cancel",
                    "Cancel",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| {
                        cancel_active_update(Some("Update verification cancelled.".into()), cx);
                        this.sync_native_tray_state(cx);
                        cx.notify();
                    },
                    cx,
                )),
            ),
            UpdaterState::Verified {
                release,
                path,
                sha256,
            } => {
                let prefix: String = sha256.chars().take(12).collect();
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("installer");
                (
                    format!(
                        "Verified v{} (sha256:{prefix}…) · staged as {fname}",
                        release.display_version()
                    ),
                    row_wrap()
                        .gap_1()
                        .child(self.action_btn(
                            "updater-install-verified",
                            if identity.is_dev {
                                "Show Verified Installer Path"
                            } else {
                                "Install / Open Verified Installer"
                            },
                            BtnStyle::Primary,
                            sess.locked || in_break_ui || self.service.is_fixture_mode(),
                            |this, _, cx| this.install_verified_update(cx),
                            cx,
                        ))
                        .child(self.action_btn(
                            "updater-check-again",
                            "Check Again",
                            BtnStyle::Ghost,
                            upd_blocked,
                            |this, _, cx| this.trigger_live_update_check(cx),
                            cx,
                        )),
                )
            }
            UpdaterState::Error(msg) => (
                msg.clone(),
                row_wrap().gap_1().child(self.action_btn(
                    "updater-check-now",
                    "Check for Updates",
                    BtnStyle::Default,
                    upd_blocked,
                    |this, _, cx| this.trigger_live_update_check(cx),
                    cx,
                )),
            ),
        };
        let native_tray_note = match native_tray_status(cx) {
            Some(TrayStatus::Attached { detail, .. }) => format!("OS tray: {detail}"),
            Some(TrayStatus::Unavailable { reason }) => format!("OS tray unavailable: {reason}"),
            None if self.service.has_external_readonly_host() => {
                "OS tray: inactive (read-only host mode)".into()
            }
            None if std::env::var_os("CLOAK_DISABLE_NATIVE_TRAY").is_some() => {
                "OS tray: inactive (disabled via CLOAK_DISABLE_NATIVE_TRAY)".into()
            }
            None => "OS tray: inactive (probe/fixture mode)".into(),
        };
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
                row_wrap()
                    .gap_1()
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
            wide_row(
                narrow,
                "Signed App Update",
                &format!("{installed_short} — {upd_status_line} · {native_tray_note}"),
                row_wrap().gap_1().child(channel_btns).child(upd_controls),
                cx,
            ),
        ];
        if let Some(notice) = upd_snap.status_notice
            && notice != upd_status_line
        {
            host_rows.push(text_note_row("settings-updater-notice", notice, true, cx));
        }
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
        for spec in GENERAL_TOGGLES {
            if spec.id == "settings-save-history" && door.paranoid.enabled {
                device_rows.push(row(
                    narrow,
                    spec.title,
                    "Locked off while Paranoid Mode is on (new chats stay ephemeral).",
                    Switch::new(spec.id)
                        .checked(false)
                        .disabled(true)
                        .accessibility_label(spec.a11y),
                    cx,
                ));
            } else {
                device_rows.push(row(
                    narrow,
                    spec.title,
                    spec.subtitle,
                    self.pref_switch(
                        spec.id,
                        (spec.get)(&prefs),
                        in_break_ui,
                        spec.a11y,
                        spec.set,
                        cx,
                    ),
                    cx,
                ));
            }
        }

        let caps = PlatformCapabilities::current();
        let voice_snap = self.service.voice_snapshot();
        let tts_status = match &voice_snap.pack_state {
            VoicePackState::Ready { loaded: true } => "Supertonic 3 verified & resident",
            VoicePackState::Ready { loaded: false } => "Supertonic 3 verified on device",
            VoicePackState::Downloading { .. } => "Supertonic 3 downloading…",
            VoicePackState::Paused { .. } => "Supertonic 3 download paused",
            VoicePackState::Failed { .. } => "Supertonic 3 needs re-verification",
            VoicePackState::NotInstalled => "Supertonic 3 not installed yet",
        };
        let voice_input_status = if voice_snap.dictation_capability.live_mic_available {
            format!("{} ready", voice_snap.dictation_capability.engine_name)
        } else if voice_snap.dictation_capability.local_wav_import_available {
            format!(
                "{} (WAV import ready; live mic helper not staged)",
                voice_snap.dictation_capability.engine_name
            )
        } else {
            voice_snap.dictation_capability.engine_name.clone()
        };

        let cross_sphere_rows: Vec<AnyElement> = CROSS_SPHERE_SEARCH_TARGETS
            .iter()
            .filter(|entry| entry.pinned_in_general)
            .map(|entry| {
                let dest_fn = entry.destination;
                let (sq_icon, top_rgb, bottom_rgb) = entry.squircle;
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .gap_2p5()
                    .items_center()
                    .justify_between()
                    .when(narrow, |el| el.flex_wrap())
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2p5()
                            .items_center()
                            .child(squircle_icon(sq_icon, top_rgb, bottom_rgb, 22.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(div().text_sm().font_medium().child(entry.title))
                                    .child(quiet_value(entry.subtitle, cx)),
                            ),
                    )
                    .child(self.action_btn(
                        entry.id,
                        format!("{} ›", entry.sphere_label),
                        BtnStyle::Ghost,
                        false,
                        move |this, w, cx| {
                            this.navigate_with_return(
                                "Settings",
                                CloakDestination::Settings {
                                    sub: SettingsSubRoute::General,
                                },
                                dest_fn(),
                                w,
                                cx,
                            );
                        },
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();

        let engine_posture = if door.paranoid.enabled && sess.offline_session_enforced {
            "Paranoid · Offline"
        } else if door.paranoid.enabled {
            "Paranoid"
        } else if sess.offline_session_enforced {
            "Offline"
        } else {
            match eff {
                SecurityProfile::LocalOnly => "Local",
                SecurityProfile::AnonCloud => "Anon",
                SecurityProfile::PrivateCloud => "All",
            }
        };
        let active_port = door.bound_port.unwrap_or(door.configured_port);
        let door_label = door_gateway_short_status(&door);
        let door_toggle_label = if door.running {
            "Pause Connected Apps"
        } else if door.paused {
            "Resume Connected Apps"
        } else {
            "Start CloakDoor"
        };
        let mut profile_rows = vec![wide_row(
            narrow,
            "Security Profile",
            profile_summary(eff, sess.offline_session_enforced),
            profile_btns,
            cx,
        )];
        if door.paranoid.enabled {
            profile_rows.push(text_note_row(
                "settings-paranoid-lock-note",
                if sess.offline_session_enforced {
                    "Strict Offline Session is active — network connections stay off while Paranoid Mode is armed."
                        .into()
                } else {
                    "Locked to Anonymous cloud (Tor) while Paranoid Mode is on. Turn off Paranoid Mode first to switch."
                        .into()
                },
                true,
                cx,
            ));
        }
        profile_rows.push(row(
            narrow,
            "Paranoid Mode",
            concat!(
                "One-click posture locking Anonymous cloud (Tor), Cover Traffic, ",
                "Prompt Rewriting (Review), and ephemeral chat history. ",
                "Restores previous settings when turned off.",
            ),
            Switch::new("settings-paranoid-mode")
                .checked(door.paranoid.enabled)
                .disabled(in_break_ui || sess.locked)
                .accessibility_label(if sess.locked {
                    "Unlock Cloak to change Paranoid Mode"
                } else {
                    "Paranoid Mode"
                })
                .tooltip(if sess.locked {
                    "Unlock Cloak to change Paranoid Mode"
                } else if in_break_ui {
                    "Disabled while BreakUI preview is active"
                } else if door.paranoid.enabled {
                    "Turn off Paranoid Mode and restore previous posture"
                } else {
                    "Enable 1-click Paranoid Mode (Anonymous cloud, Tor cover traffic, prompt rewriting)"
                })
                .on_click(cx.listener(|this, val: &bool, _, cx| {
                    if this.session.read(cx).locked || this.is_any_break_ui_active(cx) {
                        return;
                    }
                    this.toggle_paranoid_mode_from_ui(*val, cx);
                })),
            cx,
        ));
        if door.paranoid.enabled {
            let prereq_detail = door
                .paranoid
                .status
                .missing_prerequisite
                .as_deref()
                .unwrap_or(&door.paranoid.status.reason);
            let checks = format!(
                "{} · Local model: {} · Tor SOCKS5: {} · Rewriter: {} · zkAPI: {} — {}",
                door.paranoid.status.pill_label,
                pick(door.paranoid.local_model_ready, "ready", "missing"),
                pick(door.paranoid.tor_ready, "connected", "not running"),
                pick(door.paranoid.rewriter_ready, "ready", "not installed"),
                pick(door.paranoid.zkapi_ready, "ready", "not connected"),
                prereq_detail,
            );
            profile_rows.push(text_note_row(
                "settings-paranoid-prereqs",
                checks,
                false,
                cx,
            ));
        }
        profile_rows.extend([
            row(
                narrow,
                "Offline Session",
                "Pauses all cloud routes, signed updates, CloakDoor, and remote hosts immediately.",
                self.action_btn(
                    "settings-toggle-offline",
                    pick(
                        sess.offline_session_enforced,
                        "Disable Offline Session",
                        "Enforce Offline Session",
                    ),
                    BtnStyle::Default,
                    in_break_ui || sess.locked,
                    |this, _, cx| {
                        if this.is_any_break_ui_active(cx) || this.session.read(cx).locked {
                            return;
                        }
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
                    "CloakDoor on localhost:{active_port} · {door_label} · {} handled",
                    human_plural(door.requests_handled as usize, "request", "requests"),
                ),
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(self.render_door_toggle_and_restart(
                        "settings-toggle-pause",
                        door_toggle_label,
                        BtnStyle::Default,
                        "settings-door-restart",
                        disabled || sess.offline_session_enforced || door.suspended,
                        cx,
                    ))
                    .child(self.action_btn(
                        "settings-sim-sleep",
                        "Simulate Sleep / Hard Lock",
                        BtnStyle::Danger,
                        disabled,
                        |this, _, cx| {
                            if !this.primary_settings_action_allowed(cx) {
                                return;
                            }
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
            row(
                narrow,
                "Firewall & Connected Apps",
                "Inspect per-app routing, secret masking rules, and pending Agent Home requests.",
                self.action_btn(
                    "settings-jump-firewall",
                    "Apps & Rules ›",
                    BtnStyle::Ghost,
                    false,
                    |this, w, cx| {
                        this.navigate_with_return(
                            "Settings",
                            CloakDestination::Settings {
                                sub: SettingsSubRoute::General,
                            },
                            CloakDestination::Apps {
                                sub: AppsSubRoute::AppsAndRules,
                            },
                            w,
                            cx,
                        );
                    },
                    cx,
                ),
                cx,
            ),
            responsive_row(
                narrow,
                false,
                "Client Info",
                Some(
                    format!(
                        "OS {}/{} · Loopback localhost:{active_port} · Catalog rev {}",
                        caps.os, caps.arch, store.host.catalog_revision
                    )
                    .into(),
                ),
                quiet_value("GPUI 1.0", cx),
                cx,
            ),
        ]);
        if let Some(err) = door.last_error.as_ref().or(door.policy_error.as_ref()) {
            profile_rows.push(text_note_row(
                "settings-general-door-error",
                format!("CloakDoor error: {err}"),
                false,
                cx,
            ));
        } else if let Some(reason) = door.suspend_reason.as_ref() {
            profile_rows.push(text_note_row(
                "settings-general-door-suspended",
                reason.clone(),
                true,
                cx,
            ));
        }

        settings_pane("settings-pane-general")
            .child(settings_pane_squircle_header(
                "settings-tab-general",
                "Cloak Engine",
                format!(
                    "localhost:{active_port} · {door_label} · {} installed",
                    human_plural(store.tray.installed_model_count, "model", "models"),
                ),
                Some(engine_posture.into()),
                cx,
            ))
            .child(settings_section(
                "settings-group-profile",
                "Connections & Global Security Profile",
                Some("One global control governs every workspace, download, and update check.".into()),
                profile_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-voice",
                "Voice",
                Some("On-device read-aloud and dictation stay completely local on your computer.".into()),
                [
                    responsive_row(
                        narrow,
                        false,
                        "Speech Output & Dictation Status",
                        Some(format!("{tts_status} · Input: {voice_input_status}").into()),
                        self.action_btn(
                            "settings-jump-voice",
                            "Local → Voice ›",
                            BtnStyle::Ghost,
                            false,
                            |this, w, cx| {
                                this.navigate_with_return(
                                    "Settings",
                                    CloakDestination::Settings {
                                        sub: SettingsSubRoute::General,
                                    },
                                    CloakDestination::Local {
                                        sub: LocalSubRoute::Voice,
                                    },
                                    w,
                                    cx,
                                );
                            },
                            cx,
                        ),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(settings_section(
                "settings-host-os-section",
                "Software Updates & Tray Controls",
                Some(
                    concat!(
                        "Signed updates verify pinned Ed25519 / Minisign signatures and pause ",
                        "under Local only, Anonymous cloud, and Offline Session.",
                    )
                        .into(),
                ),
                host_rows,
                cx,
            ))
            .child(settings_section("settings-group-device", "Device, Launch & Locale", None, device_rows, cx))
            .child(settings_section(
                "settings-group-wallet-boundaries",
                "Wallet Backup Boundaries",
                Some("Keys remain strictly on this device with zero cloud sync.".into()),
                kv_rows(narrow, WALLET_BOUNDARIES, cx),
                cx,
            ))
            .child(settings_section(
                "settings-group-cross-sphere-jumps",
                "Other Workspace Controls",
                Some("Jump directly to Local, Cloud, Private Funds, and Work controls with one-click Return.".into()),
                cross_sphere_rows,
                cx,
            ))
    }

    fn render_remote_hosts_panel(
        &self,
        hosts: Vec<RemoteHostEntry>,
        narrow: bool,
        offline: bool,
        non_loopback_ok: bool,
        live_removable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let host_count = hosts.len();
        let max_chars = if narrow { 24 } else { 52 };
        if host_count == 0 {
            return settings_group("settings-group-remote-hosts", cx)
                .flex_shrink_0()
                .child(
                    v_flex()
                        .p_4()
                        .gap_1()
                        .items_center()
                        .child(div().text_sm().font_medium().child("No Remote Hosts"))
                        .child(quiet_value(
                            "Add an HTTP, HTTPS, or SSH-tunneled host below to reuse models across machines.",
                            cx,
                        )),
                )
                .into_any_element();
        }
        if host_count > 25 {
            let list_data = Rc::new(hosts);
            return settings_group("settings-group-remote-hosts", cx)
                .flex_shrink_0()
                .child(RemoteHostList {
                    narrow,
                    list: uniform_list(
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
                                        pick(
                                            offline,
                                            " · Blocked (Offline)",
                                            " · Private cloud only",
                                        )
                                    } else {
                                        ""
                                    };
                                    virtual_two_line_row(
                                        ("remote-host-vrow", ix),
                                        HOST_ROW_HEIGHT,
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
                    ),
                })
                .into_any_element();
        }
        let rows: Vec<AnyElement> = hosts
            .iter()
            .map(|host| {
                let host_id = host.id.clone();
                let blocked = (!host.is_loopback() && !non_loopback_ok).then_some(pick(
                    offline,
                    "Blocked while Offline Session is active (tunnel via 127.0.0.1).",
                    "Non-loopback hosts require Private cloud in Settings -> General.",
                ));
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
    }

    pub(super) fn render_tab_remote_hosts(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (proto, form_error, inputs) = (
            st.host_proto_draft,
            st.d.host_form_error.clone(),
            st.inputs.clone(),
        );
        let hosts = effective_remote_hosts(break_mode, &prefs.remote_hosts);
        let host_count = hosts.len();
        let offline = sess.offline_session_enforced;
        let non_loopback_ok = !offline && sess.security_profile == SecurityProfile::PrivateCloud;
        let hosts_panel = self.render_remote_hosts_panel(
            hosts,
            narrow,
            offline,
            non_loopback_ok,
            break_mode == BreakUiMode::Normal,
            cx,
        );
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
            .child(settings_pane_squircle_header(
                "settings-tab-remote-hosts",
                "Remote Inference Mesh",
                format!(
                    "{} configured · {}",
                    human_plural(host_count, "host", "hosts"),
                    pick(
                        non_loopback_ok,
                        "LAN & HTTPS allowed",
                        "Loopback tunnels only",
                    )
                ),
                None,
                cx,
            ))
            .child(section_sub(
                format!(
                    "Configured Remote Hosts ({})",
                    human_plural(host_count, "host", "hosts")
                ),
                "Loopback tunnels (127.0.0.1) work in every profile; external LAN/HTTPS hosts require Private cloud.",
                cx,
            ))
            .child(hosts_panel)
            .child(settings_section(
                "settings-group-add-host",
                "Add Remote Host",
                None,
                [
                    responsive_row(
                        narrow,
                        narrow,
                        "Label",
                        None,
                        self.native_input(SettingsInputField::RemoteHostName, inputs.as_ref(), narrow, cx),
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
            .child(settings_section(
                "settings-group-other-devices",
                "Other Devices",
                None,
                [self.ext_link_row(
                    narrow,
                    (
                        "settings-remote-install-guide",
                        "Install Cloak on Mac, Windows, or Linux",
                        "Requires explicit external browser confirmation (copy-only in Offline Session).",
                        "Installation Guide ↗",
                        "https://regents.sh/cloak/download",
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
        let (prefs, narrow_preview) = (prefs.clone(), st.d.narrow_preview_320);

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
        let sidebar_auto = self.settings_sidebar_auto_collapse(cx);
        let sidebar_btns = seg_btns(
            [
                (true, "iface-sidebar-auto".into(), "Auto-collapse"),
                (false, "iface-sidebar-always".into(), "Always visible"),
            ],
            sidebar_auto,
            cx,
            |this, auto, _, cx| {
                this.set_sidebar_auto_collapse(auto, cx);
                if !auto {
                    this.rail_peek_open = false;
                }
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
        const WORKSPACE_SPHERES: &[CloakSphere] = &[
            CloakSphere::Chat,
            CloakSphere::Local,
            CloakSphere::Cloud,
            CloakSphere::Apps,
            CloakSphere::PrivateFunds,
            CloakSphere::Work,
            CloakSphere::Regents,
        ];
        let sphere_rows: Vec<AnyElement> = WORKSPACE_SPHERES
            .iter()
            .copied()
            .map(|sphere| {
                let key = sphere.id().to_owned();
                let always_on = sphere == CloakSphere::Chat;
                let visible = always_on || !prefs.hidden_spheres.contains(&key);
                let k = key.clone();
                responsive_row(
                    narrow,
                    false,
                    sphere.full_title(),
                    always_on.then(|| "Always visible".into()),
                    Switch::new(format!("sidebar-vis-{key}"))
                        .checked(visible)
                        .disabled(always_on)
                        .accessibility_label(format!("Show {}", sphere.full_title()))
                        .on_click(cx.listener(move |this, val: &bool, _, cx| {
                            let show = *val;
                            let saved = this.update_settings_prefs(cx, |p| {
                                if show {
                                    p.hidden_spheres.remove(&k);
                                } else {
                                    p.hidden_spheres.insert(k.clone());
                                }
                            });
                            if saved && !show {
                                this.on_sphere_hidden(sphere, cx);
                            }
                        })),
                    cx,
                )
            })
            .collect();

        let visible_sphere_count = WORKSPACE_SPHERES
            .iter()
            .filter(|s| **s == CloakSphere::Chat || !prefs.hidden_spheres.contains(s.id()))
            .count();
        settings_pane("settings-pane-interface")
            .child(settings_pane_squircle_header(
                "settings-tab-interface",
                "Workspace Shell",
                format!(
                    "{} · {} · {} density · {visible_sphere_count}/{} spheres visible",
                    prefs.color_scheme.label(),
                    prefs.interface_style.label(),
                    prefs.pane_density.label(),
                    WORKSPACE_SPHERES.len(),
                ),
                Some(pick(sidebar_auto, "Auto-collapse", "Pinned rail").into()),
                cx,
            ))
            .child(settings_section(
                "settings-group-appearance",
                "Appearance & Chrome",
                None,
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
                        "Sidebar",
                        "Auto-collapse tucks the left rail behind a peek button below 940px width.",
                        sidebar_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "Pane Density",
                        "Compact tightens the app rail (64px) and vertical rhythm for split-screen coding.",
                        density_btns,
                        cx,
                    ),
                    row(
                        narrow,
                        "Tint Accent with Theme",
                        "Applies subtle palette accents while keeping neutral 90% surface discipline.",
                        self.pref_switch(
                            "iface-tint-theme",
                            prefs.tint_with_theme,
                            false,
                            "Tint accent with theme",
                            |p, v| p.tint_with_theme = v,
                            cx,
                        ),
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
            .child(settings_section(
                "settings-group-sidebar-spheres",
                "Visible Spheres",
                Some(
                    "Chat stays visible and Settings stays pinned at the bottom; hide workspaces you do not use."
                        .into(),
                ),
                sphere_rows,
                cx,
            ))
    }

    pub(super) fn render_tab_themes(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (_, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let prefs = prefs.clone();
        let is_dark = cx.theme().is_dark();

        let mut pane = settings_pane("settings-pane-themes").child(settings_pane_squircle_header(
            "settings-tab-themes",
            "Active Reading Palette",
            format!(
                "Light: {} · Dark: {} · Accent tint {}",
                prefs.light_theme.label(),
                prefs.dark_theme.label(),
                pick(prefs.tint_with_theme, "on", "off"),
            ),
            Some(pick(is_dark, "Dark", "Light").into()),
            cx,
        ));
        for (title, id, opts, selected, dark_target) in [
            (
                pick(is_dark, "Light Mode Palette", "Light Mode Palette — Active"),
                "settings-themes-light",
                &SurfaceTheme::LIGHT_OPTIONS[..],
                prefs.light_theme,
                false,
            ),
            (
                pick(is_dark, "Dark Mode Palette — Active", "Dark Mode Palette"),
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
        let tag = pick(dark_target, "d", "l");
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
                            self.action_btn(
                                format!("theme-pick-{tag}-{}", theme.label()),
                                if is_selected {
                                    format!("✓ {}", theme.label())
                                } else {
                                    theme.label().to_owned()
                                },
                                BtnStyle::Ghost,
                                self.session.read(cx).locked || self.is_any_break_ui_active(cx),
                                move |this, _, cx| {
                                    this.update_settings_prefs(cx, |p| {
                                        if dark_target {
                                            p.dark_theme = theme;
                                        } else {
                                            p.light_theme = theme;
                                        }
                                    });
                                },
                                cx,
                            )
                            .w_full()
                            .aria_selected(is_selected),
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
        let (shortcuts, recording, err, focus_handle) = (
            prefs.shortcuts.clone(),
            st.d.recording_shortcut_id.clone(),
            st.d.shortcut_error.clone(),
            st.focus_handle.clone(),
        );

        let disabled = self.session.read(cx).locked
            || self.is_any_break_ui_active(cx)
            || self.service.has_external_readonly_host();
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
                    btn_pair(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(if is_rec { cx.theme().primary } else { cx.theme().border })
                            .text_xs()
                            .font_semibold()
                            .child(if is_rec {
                                "Press chord… (Esc cancels)".to_owned()
                            } else {
                                sc.display_keys.clone()
                            }),
                        self.action_btn(
                            format!("shortcut-rec-{action_id}"),
                            pick(is_rec, "Cancel", "Record…"),
                            BtnStyle::Default,
                            disabled,
                            move |this, window, cx| {
                                if !this.primary_settings_action_allowed(cx) || this.service.has_external_readonly_host() {
                                    return;
                                }
                                let id = action_id.clone();
                                this.update_settings_ui(cx, |s| {
                                    s.d.recording_shortcut_id =
                                        (s.d.recording_shortcut_id.as_deref() != Some(id.as_str()))
                                            .then_some(id);
                                    s.d.shortcut_error = None;
                                });
                                window.focus(&fh, cx);
                            },
                            cx,
                        ),
                    )
                    .gap_2(),
                    cx,
                )
            })
            .collect();

        let live_popout_keys = shortcuts
            .iter()
            .find(|s| s.action_id == "pop_out_chat")
            .map(|s| s.display_keys.as_str())
            .unwrap_or("⌘⇧P / Ctrl+Shift+P");
        let app_shortcut_rows: Vec<AnyElement> = APP_SHORTCUTS
            .iter()
            .map(|&(title, sub, default_keys)| {
                let display_keys = if title == "Pop Out / Dock Active Chat" {
                    live_popout_keys
                } else {
                    default_keys
                };
                responsive_row(
                    narrow,
                    false,
                    title,
                    sub.map(Into::into),
                    quiet_value(display_keys, cx),
                    cx,
                )
            })
            .collect();

        settings_pane("settings-pane-shortcuts")
            .child(settings_pane_squircle_header(
                "settings-tab-shortcuts",
                "Global Hotkey Recorder",
                format!(
                    "{} configurable · {} app shortcuts",
                    human_plural(shortcuts.len(), "global chord", "global chords"),
                    APP_SHORTCUTS.len(),
                ),
                recording.as_ref().map(|_| "Recording…".into()),
                cx,
            ))
            .when_some(err, |el, msg| {
                el.child(banner(NoticeTone::SecurityOrange, "Shortcut Refused", msg, cx))
            })
            .child(settings_section(
                "settings-group-global-shortcuts",
                "Global Shortcuts",
                Some(
                    "Global chords require at least one modifier key and reject reserved OS bindings."
                        .into(),
                ),
                global_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-app-shortcuts",
                "App & Navigation Shortcuts",
                None,
                app_shortcut_rows,
                cx,
            ))
    }

    pub(super) fn render_tab_notifications(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (prefs, last_test) = (prefs.clone(), st.d.last_notification_test.clone());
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
                !enabled || self.session.read(cx).locked || self.is_any_break_ui_active(cx) || self.service.has_external_readonly_host(),
                |this, _, cx| {
                    if !this.primary_settings_action_allowed(cx) || this.service.has_external_readonly_host() {
                        return;
                    }
                    let db = this.service.db_path();
                    let prefs = SettingsGlobal::ensure(&this.window_id, &db, cx).1;
                    if !prefs.allow_notifications {
                        return;
                    }
                    let label = &prefs.device_label;
                    let note = build_redacted_notification(
                        "sh.regents.cloak.test",
                        "general",
                        "Cloak Notifications Active",
                        &format!("Alerts are configured on {label}."),
                        false,
                    );
                    let task = this.spawn_redacted_os_notification(
                        "sh.regents.cloak.test",
                        "general",
                        "Cloak",
                        "Notifications are active on this device.",
                        true,
                        cx,
                    );
                    this.host_readonly.update(cx, |h, cx| {
                        h.last_notification = Some(note);
                        cx.notify();
                    });
                    if let Some(task) = task {
                        let mut seq = 0u64;
                        this.update_settings_ui(cx, |s| {
                            s.d.test_notif_seq = s.d.test_notif_seq.saturating_add(1);
                            seq = s.d.test_notif_seq;
                            s.d.last_notification_test =
                                Some("Sending redacted test notification to OS…".into());
                        });
                        cx.spawn(async move |weak, cx| {
                            let res = task.await;
                            let _ = weak.update(cx, |this, cx| {
                                let cur_seq =
                                    SettingsGlobal::test_notif_seq(&this.window_id, cx);
                                if cur_seq != Some(seq)
                                    || !this.service.snapshot().is_ok_and(|s| !s.locked)
                                {
                                    return;
                                }
                                let msg = match res {
                                    Ok(()) => "Redacted test notification sent to OS and recorded."
                                        .into(),
                                    Err(err) => {
                                        let safe = cloak_core::diagnostics::redact_diagnostic_text(
                                            &err.to_string(),
                                        );
                                        format!(
                                            "Redacted test banner recorded (OS delivery failed: {safe})."
                                        )
                                    }
                                };
                                this.update_settings_ui(cx, |s| {
                                    s.d.last_notification_test = Some(msg);
                                });
                                cx.notify();
                            });
                        })
                        .detach();
                    } else {
                        this.update_settings_ui(cx, |s| {
                            s.d.last_notification_test = Some(
                                "Redacted test banner recorded (OS delivery suppressed in current mode)."
                                    .into(),
                            );
                        });
                    }
                },
                cx,
            ),
            cx,
        ));

        settings_pane("settings-pane-notifications")
            .child(settings_pane_squircle_header(
                "settings-tab-notifications",
                "Redacted OS Alerts",
                format!(
                    "Master {} · Sound {}",
                    pick(enabled, "on", "off"),
                    pick(prefs.play_notification_sound && enabled, "on", "off"),
                ),
                Some(pick(enabled, "Enabled", "Muted").into()),
                cx,
            ))
            .child(settings_section(
                "settings-group-notif-master",
                "General Notifications",
                Some(
                    "All OS banners are redacted — secrets, addresses, and chat text never appear."
                        .into(),
                ),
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
            .child(settings_section(
                "settings-group-notif-cats",
                "Categories",
                None,
                cat_rows,
                cx,
            ))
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
                this.update_settings_prefs(cx, |p| p.remote_hosts.retain(|h| h.id != id));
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
