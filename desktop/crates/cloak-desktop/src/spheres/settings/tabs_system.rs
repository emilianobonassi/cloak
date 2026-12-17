//! System Settings tabs (7–10): Status & Proofs, Advanced, Developer, Feedback.

use super::schema::{
    RUNTIME_PACK_CATALOG, RuntimePackGroup, SettingsGlobal, SettingsInputField,
    effective_formal_spec_rows, profile_wire_str, receipt_schema_version_label,
};
use super::tabs_primary::{
    door_gateway_short_status, settings_pane_squircle_header, settings_section,
};
use super::{
    BoolPrefRow, BtnStyle, enum_seg_btns, md_preview_row, responsive_row, row, seg_btns,
    settings_pane, text_note_row, virtual_two_line_row, wide_row,
};
use crate::router::from_core_profile;
use crate::runtime_packs::{
    PackPolicy, RuntimePackGroup as SharedPackGroup, RuntimePackSpec as SharedPackSpec,
    RuntimePackStatus, RuntimePacksGlobal, pack_action_view,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::FirewallRewriteMode;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::trust_bundle::formal_verification_catalog;
use cloak_desktop_service::domains::door_gateway::DoorGatewayConfig;
use cloak_desktop_service::domains::kv_cache::{KvCacheMode, KvCacheRuntimeSnapshot};
use cloak_platform::chrome::{
    CommandWheelContext, DoorStatusKind, LocalModelTraySlot, RadialCommandWheelSnapshot,
    ShellCommand, TransientSurfaceKind, TrayPanelInput, TrayPanelModel, TripwireDecision,
    TripwirePrompt, WheelPlatform, WheelSector,
};
use cloak_platform::linux::{LinuxConfinementAdapter, LinuxKsniTrayModel};
use cloak_platform::macos::{
    MACOS_APP_INTENTS, MACOS_APPLESCRIPT_COMMANDS, MacOsConfinementAdapter,
};
use cloak_platform::migration::LegacySourcePlatform;
use cloak_platform::windows::WindowsConfinementAdapter;
use cloak_platform::{ConfinementAdapter, PlatformCapabilities};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, banner, btn_pair, col, format_bytes, format_usd_micros,
    human_plural, metrics_rows, middle_truncate, pick, quiet_value, row_wrap, section_heading_xs,
    section_sub, settings_group, wrap_bar,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Theme, ThemeMode,
    button::{Button, ButtonVariants as _},
    h_flex,
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Default)]
struct SettingsKvToggleGlobal {
    gen_by_window: BTreeMap<String, u64>,
    pending_by_window: BTreeMap<String, bool>,
}

impl Global for SettingsKvToggleGlobal {}

impl SettingsKvToggleGlobal {
    fn bump_gen_and_mark_pending(window_id: &str, cx: &mut App) -> u64 {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.update_global::<Self, _>(|g, _| {
            let next = g
                .gen_by_window
                .get(window_id)
                .copied()
                .unwrap_or(0)
                .saturating_add(1);
            g.gen_by_window.insert(window_id.to_owned(), next);
            g.pending_by_window.insert(window_id.to_owned(), true);
            next
        })
    }

    fn clear_pending_if_current(window_id: &str, expected: u64, cx: &mut App) -> bool {
        if !cx.has_global::<Self>() {
            return false;
        }
        cx.update_global::<Self, _>(|g, _| {
            if g.gen_by_window.get(window_id).copied() != Some(expected) {
                return false;
            }
            g.pending_by_window.insert(window_id.to_owned(), false);
            true
        })
    }

    fn is_pending(window_id: &str, cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|g| g.pending_by_window.get(window_id).copied())
            .unwrap_or(false)
    }

    pub(super) fn evict_window(window_id: &str, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.update_global::<Self, _>(|g, _| {
                g.gen_by_window.remove(window_id);
                g.pending_by_window.remove(window_id);
            });
        }
    }
}

pub(super) fn evict_kv_toggle_state(window_id: &str, cx: &mut App) {
    SettingsKvToggleGlobal::evict_window(window_id, cx);
}

fn sync_local_kv_snapshot(window_id: &str, snap: KvCacheRuntimeSnapshot, cx: &mut App) {
    let ent = crate::spheres::local::local_ui_entity(window_id, cx);
    ent.update(cx, |s, cx| {
        s.kv_cache_gen = s.kv_cache_gen.saturating_add(1);
        s.kv_cache_entries = snap.entry_count;
        s.kv_cache_bytes = snap.used_bytes;
        s.kv_cache_sealed = snap.active_mode == KvCacheMode::Sealed;
        s.kv_cache_snapshot = Some(snap);
        s.kv_cache_busy = false;
        cx.notify();
    });
}

const fn map_pack_group(group: RuntimePackGroup) -> SharedPackGroup {
    match group {
        RuntimePackGroup::LocalAi => SharedPackGroup::LocalAi,
        RuntimePackGroup::PrivateCloudSandbox => SharedPackGroup::PrivateCloudSandbox,
        RuntimePackGroup::PrivateMoney => SharedPackGroup::PrivateMoney,
    }
}

const fn map_pack_spec(s: super::schema::RuntimePackSpec) -> SharedPackSpec {
    SharedPackSpec {
        id: s.id,
        title: s.title,
        group: map_pack_group(s.group),
        size_bytes: s.size_bytes,
        requires_tor: s.requires_tor,
        note: s.note,
    }
}

const SHARED_RUNTIME_PACK_CATALOG: [SharedPackSpec; RUNTIME_PACK_CATALOG.len()] = {
    let mut out = [map_pack_spec(RUNTIME_PACK_CATALOG[0]); RUNTIME_PACK_CATALOG.len()];
    let mut i = 1;
    while i < RUNTIME_PACK_CATALOG.len() {
        out[i] = map_pack_spec(RUNTIME_PACK_CATALOG[i]);
        i += 1;
    }
    out
};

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
    "👩🏽‍💻 Priya · Đặng Thị Ngọc Hân · <script>alert(1)</script> **bold**\nLine two — ",
    "Contact bartholomew.fitzgerald@northwind-industries-holdings.example.com ",
    "with sk-ant-api03-secret1234567890abcdef1234567890abcdef"
);

const ADV_PRIVACY_TOGGLES: &[BoolPrefRow] = &[BoolPrefRow {
    id: "settings-show-agent-tooltips",
    title: "Show Agent Tooltips",
    subtitle: concat!(
        "Reveals hover tooltips and copyable Element IDs, MCP tools, CLI commands, and ",
        "endpoints for coding agents (off by default)."
    ),
    a11y: "Show Agent Tooltips",
    get: |p| p.show_agent_tooltips,
    set: |p, v| p.show_agent_tooltips = v,
}];

const DEV_HELPER_SPECS: &[(&str, &str)] = &[
    ("cloak-agent", "Confined local project agent worker"),
    ("cloak-share-worker", "Local share & export helper"),
    ("cloak-dictate", "On-device speech dictation helper"),
    ("cloak-handoff", "Phone Companion pairing & handoff sidecar"),
    ("cloak-web", "Offline website Markdown capture helper"),
];

#[derive(Default)]
struct DevHelperProbeGlobal {
    probed: bool,
    entries: Vec<(&'static str, &'static str, Option<String>)>,
}

impl Global for DevHelperProbeGlobal {}

fn run_dev_helper_probe() -> Vec<(&'static str, &'static str, Option<String>)> {
    let exe = std::env::current_exe().ok();
    DEV_HELPER_SPECS
        .iter()
        .map(|&(bin_name, desc)| {
            let platform_name = if cfg!(windows) {
                format!("{bin_name}.exe")
            } else {
                bin_name.to_owned()
            };
            let found = exe.as_ref().and_then(|e| {
                cloak_core::sidecar_integrity::resolve_sidecar_path(
                    Some(e),
                    None,
                    None,
                    None,
                    &[platform_name.as_str()],
                    &[
                        ".",
                        "../Helpers",
                        "../Resources/web-tools",
                        "binaries",
                        "web-tools",
                        "../lib/regents-cloak",
                        "../lib/regents-cloak/web-tools",
                    ],
                    &[],
                    false,
                    false,
                )
            });
            (bin_name, desc, found.map(|p| p.display().to_string()))
        })
        .collect()
}

impl WorkspaceWindow {
    pub(crate) fn bind_settings_window_eviction(
        window_id: &str,
        db_path: &std::path::Path,
        parent: WeakEntity<WorkspaceWindow>,
        window: &mut Window,
        cx: &mut App,
    ) {
        SettingsGlobal::bind_window_close_eviction(window_id, db_path, window, cx);
        SettingsGlobal::attach_parent_if_missing(window_id, parent, cx);
    }

    pub(crate) fn settings_show_agent_tooltips_for(
        window_id: &str,
        db_path: &std::path::Path,
        cx: &mut App,
    ) -> bool {
        SettingsGlobal::ensure(window_id, db_path, cx)
            .1
            .show_agent_tooltips
    }

    pub(crate) fn settings_show_agent_tooltips(&self, cx: &mut App) -> bool {
        let db_path = self.service.db_path();
        Self::settings_show_agent_tooltips_for(&self.window_id, &db_path, cx)
    }

    pub(crate) fn settings_onboarding_state_for(
        window_id: &str,
        db_path: &std::path::Path,
        cx: &mut App,
    ) -> (bool, bool, bool, bool) {
        let (_, prefs) = SettingsGlobal::ensure(window_id, db_path, cx);
        let completed = prefs.onboarding_completed;
        let dismissed = prefs.tour_dismissed;
        let break_ui = cloak_ui_kit::break_ui_mode_for(window_id, cx) != BreakUiMode::Normal;
        let load_err = SettingsGlobal::has_load_error(db_path, cx);
        (completed, dismissed, break_ui, load_err)
    }

    pub(crate) fn persist_onboarding_flags(
        &self,
        completed: Option<bool>,
        tour_dismissed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.persist_onboarding_flags_inner(completed, tour_dismissed, false, cx);
    }

    pub(crate) fn persist_onboarding_flags_inner(
        &self,
        completed: Option<bool>,
        tour_dismissed: Option<bool>,
        allow_post_profile_lock: bool,
        cx: &mut Context<Self>,
    ) {
        let db_path = self.service.db_path();
        if self.service.has_external_readonly_host()
            || self.is_any_break_ui_active(cx)
            || (!allow_post_profile_lock && self.session.read(cx).locked)
            || SettingsGlobal::has_load_error(&db_path, cx)
        {
            return;
        }
        let _ = SettingsGlobal::mutate_both_checked(&self.window_id, &db_path, cx, |_, prefs| {
            let mut dirty = false;
            if let Some(done) = completed
                && prefs.onboarding_completed != done
            {
                prefs.onboarding_completed = done;
                dirty = true;
            }
            if let Some(dismissed) = tour_dismissed
                && prefs.tour_dismissed != dismissed
            {
                prefs.tour_dismissed = dismissed;
                dirty = true;
            }
            ((), dirty)
        });
    }

    pub(crate) const fn runtime_pack_catalog() -> &'static [SharedPackSpec] {
        &SHARED_RUNTIME_PACK_CATALOG
    }

    fn set_kv_cache_persist_from_settings(&mut self, persist: bool, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let win_id = self.window_id.clone();
        let my_gen = SettingsKvToggleGlobal::bump_gen_and_mark_pending(&win_id, cx);
        let svc = self.service.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.kv_cache_set_sealed_persist(persist) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if !SettingsKvToggleGlobal::clear_pending_if_current(&win_id, my_gen, cx) {
                    return;
                }
                match res {
                    Ok(snap) => {
                        let req = snap.requested_sealed_persist;
                        let mode_lbl = snap.active_mode.label();
                        sync_local_kv_snapshot(&win_id, snap, cx);
                        this.update_settings_prefs(cx, |p| p.persist_kv_cache = req);
                        this.update_settings_ui(cx, |ui| {
                            ui.d.status_banner = Some(format!(
                                "Encrypted KV cache updated: {mode_lbl} ({}).",
                                pick(req, "sealed persistence on", "ephemeral default")
                            ));
                        });
                    }
                    Err(err) => {
                        let snap = this.service.kv_cache_snapshot();
                        let req = snap.requested_sealed_persist;
                        sync_local_kv_snapshot(&win_id, snap, cx);
                        this.update_settings_prefs(cx, |p| p.persist_kv_cache = req);
                        this.update_settings_ui(cx, |ui| {
                            ui.d.status_banner = Some(err);
                        });
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn render_tab_status_proofs(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, _) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let bundle = st.d.verified_bundle.clone();
        let door = self.service.door_gateway_snapshot();
        let port = door.bound_port.unwrap_or(door.configured_port);
        let door_label = door_gateway_short_status(&door);
        let caps = PlatformCapabilities::current();
        let catalog = formal_verification_catalog();
        let (formal_headline, spec_rows) = effective_formal_spec_rows(break_mode);
        let confinement = match caps.os {
            "macos" => MacOsConfinementAdapter.probe_status(),
            "windows" => WindowsConfinementAdapter.probe_status(),
            _ => LinuxConfinementAdapter.probe_status(),
        };

        let specs_body = if spec_rows.is_empty() {
            v_flex().p_4().items_center().child(quiet_value(
                "No formal verification entries in this dataset.",
                cx,
            ))
        } else {
            let count = spec_rows.len();
            let data = Rc::new(spec_rows);
            let (title_cap, sum_cap) = if narrow { (24, 30) } else { (54, 78) };
            v_flex().w_full().child(
                uniform_list("settings-formal-specs-list", count, move |range, _, cx| {
                    range
                        .map(|ix| {
                            let r = &data[ix];
                            virtual_two_line_row(
                                ("formal-spec-row", ix),
                                58.,
                                middle_truncate(&r.title, title_cap),
                                middle_truncate(&r.summary, sum_cap),
                                quiet_value(format!("{} · {}", r.engine, r.scope), cx),
                                cx,
                            )
                        })
                        .collect()
                })
                .h(px(260.)),
            )
        };

        let mut bundle_rows = vec![row(
            narrow,
            "Export & Verify Canonical Receipt Bundle",
            "Builds a redacted observation bundle and checks its canonical SHA-256 digest.",
            self.action_btn(
                "settings-verify-trust-bundle",
                "Build & Verify Bundle",
                BtnStyle::Primary,
                false,
                |this, _, cx| {
                    let prof = this.session.read(cx).security_profile;
                    this.update_settings_ui(cx, |s| s.generate_and_verify_trust_bundle(prof));
                },
                cx,
            ),
            cx,
        )];
        if let Some(b) = bundle {
            bundle_rows.extend([
                row(
                    narrow,
                    pick(
                        b.check.is_intact(),
                        "Integrity digest matches (unkeyed SHA-256)",
                        "Verification flagged mismatch",
                    ),
                    &format!(
                        "{} · SHA-256 {} · {}",
                        human_plural(b.entry_count, "entry", "entries"),
                        middle_truncate(&b.bundle_sha256, 32),
                        b.check.honesty_summary()
                    ),
                    quiet_value(receipt_schema_version_label(), cx),
                    cx,
                ),
                md_preview_row(
                    "trust-bundle-preview",
                    format!("```json\n{}\n```", b.pretty_preview),
                ),
            ]);
        }

        settings_pane("settings-pane-status-proofs")
            .child(settings_pane_squircle_header(
                "settings-tab-status-proofs",
                "Verification & Confinement",
                format!(
                    "{} · {} · {}",
                    confinement.vm_hypervisor_label,
                    receipt_schema_version_label(),
                    door_label,
                ),
                Some(pick(confinement.available, "Ready", "Degraded").into()),
                cx,
            ))
            .child(metrics_rows(
                [
                    (
                        "CloakDoor Loopback",
                        format!("localhost:{port}"),
                        door_label.to_owned(),
                    ),
                    (
                        "Policy Epoch / Gen",
                        format!("{} / {}", sess.policy_epoch, sess.service_generation),
                        format!("OS: {} ({})", caps.os, caps.arch),
                    ),
                    (
                        "Confinement",
                        pick(confinement.available, "Ready", "Degraded").to_owned(),
                        confinement.vm_hypervisor_label.to_owned(),
                    ),
                ],
                cx,
            ))
            .child(settings_section(
                "settings-group-trust-bundle",
                "Trust & Proofs Bundle",
                Some(
                    format!(
                        "Canonical ReceiptBundle {} verified byte-for-byte across macOS, Windows, and Linux.",
                        receipt_schema_version_label()
                    )
                    .into(),
                ),
                bundle_rows,
                cx,
            ))
            .child(section_sub(
                "Formal Verification Catalog (Dynamic from cloak-core)",
                formal_headline,
                cx,
            ))
            .child(banner(
                NoticeTone::Neutral,
                "Scope Boundary (Design-Time Verification)",
                catalog.scope_disclaimer,
                cx,
            ))
            .child(
                settings_group("settings-group-formal-catalog", cx)
                    .flex_shrink_0()
                    .child(specs_body),
            )
    }

    fn render_runtime_packs_col(
        &self,
        narrow: bool,
        break_mode: BreakUiMode,
        policy: PackPolicy,
        cx: &mut Context<Self>,
    ) -> Div {
        let data_dir = self.service.data_dir();
        let snap = RuntimePacksGlobal::sync_and_snapshot(&self.window_id, &data_dir, policy, cx);
        let mut packs_col = col()
            .gap_3()
            .child(self.mount_runtime_packs_lifecycle_hook(cx));
        if break_mode == BreakUiMode::Empty {
            return packs_col.child(banner(
                NoticeTone::Neutral,
                "No Optional Runtime Packs",
                "BreakUI Empty dataset active.",
                cx,
            ));
        }
        packs_col = packs_col.child(
            wrap_bar()
                .justify_between()
                .child(section_sub(
                    "Optional Runtime Packs",
                    "Read-only status from Cloak data directory (`runtime-packs/` and `runtimes/`).",
                    cx,
                ))
                .child(self.action_btn(
                    "pack-rescan-disk",
                    "Rescan Disk",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| this.rescan_runtime_packs_on_disk(cx),
                    cx,
                )),
        );
        let max_packs = if break_mode == BreakUiMode::One {
            1
        } else {
            usize::MAX
        };
        let mut emitted = 0usize;
        for schema_group in RuntimePackGroup::ALL {
            if emitted >= max_packs {
                break;
            }
            let (title, subtitle) = schema_group.meta();
            let group = map_pack_group(schema_group);
            let rows: Vec<AnyElement> = crate::runtime_packs::catalog()
                .iter()
                .filter(|p| p.group == group)
                .take(max_packs - emitted)
                .map(|&pack| {
                    emitted += 1;
                    let st = snap
                        .statuses
                        .get(pack.id)
                        .cloned()
                        .unwrap_or(RuntimePackStatus::NotInstalled);
                    let view = pack_action_view(pack, &st, policy);
                    let control = Self::render_runtime_pack_action_btn(
                        pack,
                        &view,
                        "pack-btn",
                        Btn::Ghost,
                        cx,
                    );
                    row(narrow, pack.title, &view.detail, control, cx)
                })
                .collect();
            if !rows.is_empty() {
                packs_col = packs_col.child(settings_section(
                    format!("pack-group-{title}"),
                    title,
                    Some(subtitle.into()),
                    rows,
                    cx,
                ));
            }
        }
        packs_col
    }

    pub(super) fn render_tab_advanced(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let store = self.host_readonly.read(cx).clone();
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (prefs, inputs) = (prefs.clone(), st.inputs.clone());
        let in_break_ui = break_mode != BreakUiMode::Normal;
        let door = self.service.door_gateway_snapshot();
        let active_port = door.bound_port.unwrap_or(door.configured_port);
        let door_label = door_gateway_short_status(&door);
        let (port_err, spend_err, restore_open, diag_snap, legacy_notice) = (
            st.d.door_port_error.clone(),
            st.d.spend_error.clone(),
            st.d.restore_confirm_open,
            st.d.diagnostics_snapshot.clone(),
            st.d.pack_notice.clone(),
        );
        let pack_notice = RuntimePacksGlobal::notice(&self.window_id, cx).or(legacy_notice);
        let policy = PackPolicy::from_session(&sess);
        let eff_daily = match break_mode {
            BreakUiMode::WorstCase => 999_999_990_000u64,
            BreakUiMode::Empty => 0,
            BreakUiMode::One => 1_000_000,
            _ => prefs.daily_cap_micro_usd,
        };

        let mut diag_rows = vec![row(
            narrow,
            "Redacted Runtime Diagnostics",
            &format!(
                "Catalog {} · {} · zero keys or prompts included.",
                store.host.catalog_revision,
                human_plural(store.host.provider_count, "provider", "providers")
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
                    this.update_settings_ui(cx, |s| s.d.diagnostics_snapshot = Some(text));
                },
                cx,
            ),
            cx,
        )];
        if let Some(txt) = diag_snap {
            diag_rows.push(md_preview_row("adv-diag-view", format!("```\n{txt}\n```")));
        }
        let restore_ctrl = if restore_open {
            btn_pair(
                self.action_btn(
                    "settings-restore-confirm",
                    "Confirm Reset",
                    BtnStyle::Danger,
                    false,
                    |this, window, cx| {
                        if this.is_any_break_ui_active(cx) {
                            this.sync_settings_door_banner(
                                "BreakUI preview active — defaults reset skipped.".into(),
                                cx,
                            );
                            return;
                        }
                        let default_save_history =
                            super::schema::PersistedSettings::default().save_chat_history;
                        let (_, saved) = this
                            .update_settings_both_checked(cx, |ui, p| ((), ui.restore_defaults(p)));
                        if saved {
                            if this.service.kv_cache_snapshot().requested_sealed_persist
                                || SettingsKvToggleGlobal::is_pending(&this.window_id, cx)
                            {
                                this.set_kv_cache_persist_from_settings(false, cx);
                            }
                            let svc_reset = this.service.clone();
                            let win_gen = this.bump_door_action_gen();
                            cx.spawn(async move |weak, cx| {
                                let snap = cx
                                    .background_executor()
                                    .spawn(async move {
                                        if svc_reset.door_gateway_snapshot().paranoid.enabled {
                                            let _ = svc_reset.door_gateway_set_paranoid_mode(false);
                                            let _ = svc_reset.workspace_set_default_save_history(
                                                default_save_history,
                                            );
                                        }
                                        svc_reset.door_gateway_apply_config(DoorGatewayConfig {
                                            port: Some(cloak_core::DEFAULT_DOOR_PORT),
                                            cover_traffic: Some(true),
                                            rewrite_mode: Some(FirewallRewriteMode::Review),
                                            spend_guard_enabled: Some(true),
                                            daily_cap_micro_usd: Some(10_000_000),
                                            ..DoorGatewayConfig::default()
                                        })
                                    })
                                    .await;
                                let _ = weak.update(cx, |this, cx| {
                                    this.finish_door_action_from_ui(win_gen, snap, None, cx);
                                });
                            })
                            .detach();
                            Theme::change(ThemeMode::from(window.appearance()), Some(window), cx);
                        }
                    },
                    cx,
                ),
                self.action_btn(
                    "settings-restore-cancel",
                    "Cancel",
                    BtnStyle::Ghost,
                    false,
                    |this, _, cx| this.update_settings_ui(cx, |s| s.d.restore_confirm_open = false),
                    cx,
                ),
            )
            .gap_1()
        } else {
            h_flex().child(self.action_btn(
                "settings-restore-trigger",
                "Restore Defaults…",
                BtnStyle::Ghost,
                false,
                |this, _, cx| this.update_settings_ui(cx, |s| s.d.restore_confirm_open = true),
                cx,
            ))
        };
        diag_rows.push(row(
            narrow,
            "Restore Settings Defaults",
            "Keeps wallets, provider keys, chats, and local models intact.",
            restore_ctrl,
            cx,
        ));

        let mut privacy_rows = self.toggle_rows(ADV_PRIVACY_TOGGLES, &prefs, narrow, false, cx);
        let kv_snap = self.service.kv_cache_snapshot();
        let kv_busy =
            kv_snap.shred_in_flight || SettingsKvToggleGlobal::is_pending(&self.window_id, cx);
        let kv_subtitle = if kv_snap.shred_in_flight {
            "Shredding encrypted KV cache blobs…".to_owned()
        } else if let Some(err) = &kv_snap.last_error {
            format!("Active: {} · {err}", kv_snap.active_mode.label())
        } else if kv_snap.requested_sealed_persist && kv_snap.active_mode == KvCacheMode::Sealed {
            format!(
                "Active: {} · {} cached ({}) · synced with Local -> Models -> KV Cache.",
                kv_snap.active_mode.label(),
                human_plural(kv_snap.entry_count, "prefix", "prefixes"),
                format_bytes(kv_snap.used_bytes),
            )
        } else if kv_snap.requested_sealed_persist {
            format!(
                "Sealed persistence requested · currently active: {} until initialized.",
                kv_snap.active_mode.label()
            )
        } else {
            "Off by default; active with an ephemeral session key shredded on quit and lock."
                .to_owned()
        };
        privacy_rows.push(row(
            narrow,
            "Persist Encrypted KV Cache",
            &kv_subtitle,
            Switch::new("settings-persist-kv")
                .checked(kv_snap.requested_sealed_persist)
                .disabled(sess.locked || kv_busy)
                .accessibility_label("Persist encrypted KV cache")
                .on_click(cx.listener(|this, val: &bool, _, cx| {
                    this.set_kv_cache_persist_from_settings(*val, cx);
                })),
            cx,
        ));
        let cover = &door.cover_traffic;
        let cover_locked = in_break_ui
            || door.paranoid.enabled
            || policy.offline
            || sess.security_profile != SecurityProfile::PrivateCloud;
        let cover_sub = if door.paranoid.enabled {
            "Locked on while Paranoid Mode is on."
        } else if policy.offline {
            "Paused while Offline Session is active."
        } else {
            match sess.security_profile {
                SecurityProfile::LocalOnly => "Off while Local only is active.",
                SecurityProfile::AnonCloud => "Required under Anonymous cloud (Tor).",
                SecurityProfile::PrivateCloud => {
                    "Periodically fetches allow-listed public web pages over isolated Tor circuits."
                }
            }
        };
        let cover_checked = !policy.offline
            && (door.paranoid.enabled
                || sess.security_profile == SecurityProfile::AnonCloud
                || (cover.configured_enabled
                    && sess.security_profile == SecurityProfile::PrivateCloud));
        let cover_stats = format!(
            "Status: {} · Tor SOCKS5: {} · Session: {}/{} requests ({} / {}, {} failed) — {}",
            cover.status_label,
            pick(cover.tor_available, "connected", "not running"),
            cover.total_requests,
            cover.max_requests_per_session,
            format_bytes(cover.total_bytes),
            format_bytes(cover.max_bytes_per_session),
            cover.failed_requests,
            cover.detail,
        );
        let cover_rows = vec![
            row(
                narrow,
                "Tor Cover Traffic",
                cover_sub,
                Switch::new("settings-cover-traffic")
                    .checked(cover_checked)
                    .disabled(cover_locked)
                    .accessibility_label("Tor cover traffic")
                    .on_click(cx.listener(|this, val: &bool, _, cx| {
                        let next = *val;
                        if this.is_any_break_ui_active(cx) {
                            return;
                        }
                        this.apply_door_config_with_pref_sync(
                            DoorGatewayConfig {
                                cover_traffic: Some(next),
                                ..DoorGatewayConfig::default()
                            },
                            Some(next),
                            None,
                            None,
                            None,
                            cx,
                        );
                    })),
                cx,
            ),
            text_note_row("settings-cover-traffic-honesty", cover_stats, false, cx),
        ];

        let eff = if policy.offline {
            SecurityProfile::LocalOnly
        } else {
            sess.security_profile
        };
        let rw = &door.rewrite;
        let rw_toggle_disabled =
            in_break_ui || rw.locked_by_paranoid || eff.enforces_prompt_rewriting();
        let rw_mode_btns = h_flex().gap_1().flex_wrap().children(
            [
                (
                    FirewallRewriteMode::Review,
                    "settings-rewrite-review",
                    "Review",
                ),
                (
                    FirewallRewriteMode::Automatic,
                    "settings-rewrite-auto",
                    "Automatic",
                ),
                (FirewallRewriteMode::Off, "settings-rewrite-off", "Off"),
            ]
            .into_iter()
            .map(|(mode, id, label)| {
                let dis = in_break_ui
                    || (rw.locked_by_paranoid && mode != FirewallRewriteMode::Review)
                    || (eff.enforces_prompt_rewriting() && mode == FirewallRewriteMode::Off);
                let btn = Button::new(id)
                    .xsmall()
                    .disabled(dis)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.is_any_break_ui_active(cx) {
                            return;
                        }
                        this.apply_door_config_with_pref_sync(
                            DoorGatewayConfig {
                                rewrite_mode: Some(mode),
                                ..DoorGatewayConfig::default()
                            },
                            None,
                            Some(mode),
                            None,
                            None,
                            cx,
                        );
                    }));
                if rw.mode == mode {
                    btn.primary()
                } else {
                    btn.ghost()
                }
            }),
        );
        let rw_sub = if rw.locked_by_paranoid {
            "Locked to Review before sending while Paranoid Mode is on."
        } else if eff.enforces_prompt_rewriting() {
            "Required under Anonymous cloud (Tor); choose Review or Automatic."
        } else {
            "Rewords outbound cloud prompts locally with a grammar-constrained model."
        };
        let rewriter_rows = vec![
            row(
                narrow,
                "Enable Prompt Rewriter",
                rw_sub,
                Switch::new("settings-rewrite-toggle")
                    .checked(rw.enabled)
                    .disabled(rw_toggle_disabled)
                    .accessibility_label("Enable prompt rewriter")
                    .on_click(cx.listener(|this, val: &bool, _, cx| {
                        if this.is_any_break_ui_active(cx) {
                            return;
                        }
                        let mode = if *val {
                            FirewallRewriteMode::Review
                        } else {
                            FirewallRewriteMode::Off
                        };
                        this.apply_door_config_with_pref_sync(
                            DoorGatewayConfig {
                                rewrite_mode: Some(mode),
                                ..DoorGatewayConfig::default()
                            },
                            None,
                            Some(mode),
                            None,
                            None,
                            cx,
                        );
                    })),
                cx,
            ),
            wide_row(
                narrow,
                "Rewriting Mode",
                "Review lets you inspect the reworded prompt before sending; Automatic rewords inline.",
                rw_mode_btns,
                cx,
            ),
            text_note_row(
                "settings-rewrite-status",
                format!(
                    "Status: {} · Model: {} ({}) · llama-server: {} — {}",
                    rw.status_label,
                    rw.model_label,
                    pick(rw.model_installed, "installed", "not installed"),
                    pick(rw.binary_available, "available", "missing"),
                    rw.detail,
                ),
                false,
                cx,
            ),
        ];

        let door_toggle_label = if door.running {
            "Pause"
        } else if door.paused {
            "Resume"
        } else {
            "Start"
        };
        let mut door_spend_rows = vec![
            wide_row(
                narrow,
                "CloakDoor Gateway",
                &format!(
                    "localhost:{active_port} · {door_label} · {} handled (loopback 127.0.0.1 only).",
                    human_plural(door.requests_handled as usize, "request", "requests"),
                ),
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.action_btn(
                        "settings-adv-door-toggle",
                        door_toggle_label,
                        if door.running {
                            BtnStyle::Default
                        } else {
                            BtnStyle::Primary
                        },
                        in_break_ui || policy.offline || door.suspended,
                        |this, _, cx| {
                            if this.is_any_break_ui_active(cx) {
                                return;
                            }
                            let snap = this.service.door_gateway_snapshot();
                            let cfg = if snap.running {
                                DoorGatewayConfig {
                                    paused: Some(true),
                                    ..DoorGatewayConfig::default()
                                }
                            } else {
                                DoorGatewayConfig {
                                    enabled: Some(true),
                                    paused: Some(false),
                                    port: Some(this.settings_door_port(cx)),
                                    ..DoorGatewayConfig::default()
                                }
                            };
                            this.apply_door_config_from_ui(cfg, None, cx);
                        },
                        cx,
                    ))
                    .child(self.action_btn(
                        "settings-adv-door-restart",
                        "Restart",
                        BtnStyle::Ghost,
                        in_break_ui || policy.offline || door.suspended,
                        |this, _, cx| {
                            if this.is_any_break_ui_active(cx) {
                                return;
                            }
                            let port = this.settings_door_port(cx);
                            this.apply_door_config_from_ui(
                                DoorGatewayConfig {
                                    enabled: Some(true),
                                    paused: Some(false),
                                    port: Some(port),
                                    restart: true,
                                    ..DoorGatewayConfig::default()
                                },
                                Some(format!("Restarted CloakDoor on localhost:{port}.")),
                                cx,
                            );
                        },
                        cx,
                    )),
                cx,
            ),
            responsive_row(
                narrow,
                narrow,
                "CloakDoor Localhost Port",
                Some(
                    port_err
                        .unwrap_or_else(|| {
                            format!(
                                "Connected Apps address: localhost:{} (1024–65535, loopback only).",
                                prefs.door_port
                            )
                        })
                        .into(),
                ),
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(self.native_input(
                        SettingsInputField::DoorPort,
                        inputs.as_ref(),
                        narrow,
                        cx,
                    ))
                    .child(self.action_btn(
                        "settings-door-port-save",
                        "Save",
                        BtnStyle::Default,
                        in_break_ui,
                        |this, _, cx| {
                            if this.is_any_break_ui_active(cx) {
                                this.sync_settings_door_banner(
                                    "BreakUI preview active — real CloakDoor port unchanged."
                                        .into(),
                                    cx,
                                );
                                return;
                            }
                            let (applied, saved) =
                                this.update_settings_both_checked(cx, |ui, p| {
                                    let ok = ui.save_door_port(p);
                                    (ok.then_some(p.door_port), ok)
                                });
                            if saved && let Some(port) = applied {
                                this.apply_door_port_from_settings(port, cx);
                            }
                        },
                        cx,
                    )),
                cx,
            ),
        ];
        if let Some(err) = door.last_error.as_ref().or(door.policy_error.as_ref()) {
            door_spend_rows.push(
                div()
                    .id("settings-door-error-banner")
                    .w_full()
                    .p_2()
                    .child(banner(
                        NoticeTone::ErrorRed,
                        "CloakDoor Error",
                        err.clone(),
                        cx,
                    ))
                    .into_any_element(),
            );
        } else if let Some(reason) = door.suspend_reason.as_ref() {
            door_spend_rows.push(text_note_row(
                "settings-door-suspended-note",
                reason.clone(),
                true,
                cx,
            ));
        }
        door_spend_rows.extend([
            row(
                narrow,
                "Enable Spend Guard",
                &format!(
                    "Daily cap: {} · Monthly: {} · Per-call: {}",
                    format_usd_micros(eff_daily),
                    format_usd_micros(prefs.monthly_cap_micro_usd),
                    format_usd_micros(prefs.per_call_cap_micro_usd),
                ),
                Switch::new("settings-spend-guard-toggle")
                    .checked(prefs.spend_guard_enabled)
                    .disabled(in_break_ui)
                    .accessibility_label("Enable Spend Guard")
                    .on_click(cx.listener(|this, val: &bool, _, cx| {
                        if this.is_any_break_ui_active(cx) {
                            return;
                        }
                        let next = *val;
                        this.apply_door_config_with_pref_sync(
                            DoorGatewayConfig {
                                spend_guard_enabled: Some(next),
                                ..DoorGatewayConfig::default()
                            },
                            None,
                            None,
                            Some(next),
                            None,
                            cx,
                        );
                    })),
                cx,
            ),
            responsive_row(
                narrow,
                narrow,
                "Daily Spend Cap (USD)",
                spend_err.map(Into::into),
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(self.native_input(
                        SettingsInputField::DailySpendUsd,
                        inputs.as_ref(),
                        narrow,
                        cx,
                    ))
                    .child(self.action_btn(
                        "settings-daily-spend-save",
                        "Apply Cap",
                        BtnStyle::Default,
                        in_break_ui,
                        |this, _, cx| {
                            if this.is_any_break_ui_active(cx) {
                                this.sync_settings_door_banner(
                                    "BreakUI preview active — real Spend Guard cap unchanged."
                                        .into(),
                                    cx,
                                );
                                return;
                            }
                            let (cap, saved) = this.update_settings_both_checked(cx, |ui, p| {
                                let ok = ui.save_daily_spend_cap(p);
                                (ok.then_some(p.daily_cap_micro_usd), ok)
                            });
                            if saved && let Some(daily) = cap {
                                this.apply_daily_spend_from_settings(daily, cx);
                            }
                        },
                        cx,
                    )),
                cx,
            ),
        ]);

        settings_pane("settings-pane-advanced")
            .child(settings_pane_squircle_header(
                "settings-tab-advanced",
                "Engine & Privacy Controls",
                format!(
                    "localhost:{active_port} ({door_label}) · Cover: {} · Rewriter: {}",
                    cover.status_label, rw.status_label,
                ),
                None,
                cx,
            ))
            .child(settings_section(
                "settings-group-door-spend",
                "CloakDoor Port & Spend Guard",
                None,
                door_spend_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-cover-traffic",
                "Cover Traffic",
                Some("Bounded single-worker Tor cover traffic (never uses clearnet).".into()),
                cover_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-prompt-rewriter",
                "Prompt Rewriter",
                Some("Local grammar-constrained rewording via cloak-door.".into()),
                rewriter_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-agent-tooltips",
                "Agent Inspection & Privacy Controls",
                None,
                privacy_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-onboarding",
                "Onboarding & Guided Tour",
                None,
                vec![row(
                    narrow,
                    "Welcome Walkthrough & Route Tour",
                    "Reopen the 3-step Welcome to Cloak guide and interactive sphere tour strip.",
                    self.action_btn(
                        "settings-replay-onboarding",
                        "Replay Onboarding & Tour",
                        BtnStyle::Default,
                        sess.locked,
                        |this, window, cx| this.replay_onboarding_and_tour(window, cx),
                        cx,
                    )
                    .tooltip(if sess.locked {
                        "Unlock Cloak to replay onboarding"
                    } else {
                        "Reopen the Welcome to Cloak guide and Route Tour"
                    }),
                    cx,
                )],
                cx,
            ))
            .when_some(pack_notice, |el, msg| {
                el.child(self.render_runtime_pack_notice_banner(
                    "settings-pack-notice-dismiss",
                    msg,
                    cx,
                ))
            })
            .child(self.render_runtime_packs_col(narrow, break_mode, policy, cx))
            .child(settings_section(
                "settings-group-diagnostics",
                "Diagnostics & Reset",
                None,
                diag_rows,
                cx,
            ))
    }

    fn render_developer_migration_rows(
        &self,
        narrow: bool,
        mig_platform: LegacySourcePlatform,
        flags: (bool, bool, bool),
        mig_report: Option<cloak_platform::migration::MigrationRunReport>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (mig_dev_ns, mig_locked, mig_simulated) = flags;
        let mig_plat_btns = enum_seg_btns(
            &[
                LegacySourcePlatform::MacOs,
                LegacySourcePlatform::Windows,
                LegacySourcePlatform::Linux,
            ],
            "mig-plat-",
            LegacySourcePlatform::label,
            mig_platform,
            cx,
            |this, plat, _, cx| this.update_settings_ui(cx, |s| s.migration_platform = plat),
        );
        let dry_run_btns: Vec<_> = [
            (
                "mig-run-dry-run",
                "Simulated Preview (Synthetic Vault)",
                BtnStyle::Primary,
                true,
            ),
            (
                "mig-run-host-dry-run",
                "Read-Only Host Vault Check",
                BtnStyle::Ghost,
                false,
            ),
        ]
        .into_iter()
        .map(|(id, label, style, simulated)| {
            self.action_btn(
                id,
                label,
                style,
                false,
                move |this, _, cx| {
                    let db = this.service.db_path();
                    let base = db
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                        .to_path_buf();
                    this.update_settings_ui(cx, |s| {
                        if simulated {
                            s.run_simulated_migration_preview(&base);
                        } else {
                            let legacy = cloak_core::storage::default_data_dir();
                            s.run_real_host_dry_run(&legacy);
                        }
                    });
                },
                cx,
            )
        })
        .collect();
        let mut mig_rows = vec![
            row(narrow, "Legacy Source Platform", "", mig_plat_btns, cx),
            row(
                narrow,
                "Simulate Locked Keychain / Secret Service",
                "Verifies the migrator halts safely without ever generating a replacement key.",
                self.ui_switch(
                    "mig-sim-locked",
                    mig_locked,
                    "Simulate locked keychain",
                    |s, v| s.d.migration_sim_locked = v,
                    cx,
                ),
                cx,
            ),
            wide_row(
                narrow,
                "Migration Dry-Run & Preview",
                &format!(
                    "Namespace: {} · Simulated preview uses a synthetic vault; Live OS check probes real OS secrets read-only.",
                    pick(mig_dev_ns, "dev-isolated", "standard")
                ),
                row_wrap().gap_1().children(dry_run_btns),
                cx,
            ),
        ];
        if let Some(rep) = mig_report {
            let mode_badge = pick(
                mig_simulated,
                "Simulated migration preview (synthetic vault — no host files touched)",
                "Read-only host vault dry-run (live OS store — zero bytes written)",
            );
            mig_rows.push(row(
                narrow,
                format!(
                    "{mode_badge} · {} ({})",
                    rep.phase.label(),
                    rep.inventory.platform.label()
                ),
                &format!(
                    "{} · {} provider keys · {} vault refs · {} unreadable · source untouched={}",
                    rep.summary,
                    rep.inventory.provider_key_count,
                    rep.inventory.vault_reference_count,
                    rep.preserved_unreadable_count,
                    rep.source_preserved_untouched
                ),
                quiet_value(
                    pick(rep.inventory.safe_to_proceed, "Safe", "Halted safely"),
                    cx,
                ),
                cx,
            ));
        }
        mig_rows
    }

    fn render_developer_chrome_rows(
        &self,
        flags: (bool, bool),
        tray_preview: &TrayPanelModel,
        wheel_snapshot: &RadialCommandWheelSnapshot,
        tripwire: (Option<TripwirePrompt>, u64),
        chrome_slots: &[cloak_platform::chrome::CachedWindowSlot],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ((narrow, locked), (tripwire_active, tripwire_gen)) = (flags, tripwire);
        let mut chrome_rows = vec![wide_row(
            narrow,
            format!(
                "Tray Hero: Cloak Incognito {} ({})",
                pick(tray_preview.hero.is_on, "On", "Off"),
                tray_preview.hero.status_label
            ),
            &format!(
                "Host: {} (never truncated) · External Apps pill: {}",
                tray_preview.hero.host_display,
                tray_preview
                    .external_apps_pill
                    .as_ref()
                    .map(|(l, _)| l.as_str())
                    .unwrap_or("none (zero duplicate Paused pill)")
            ),
            btn_pair(
                self.action_btn(
                    "chrome-cycle-10x",
                    "Run 10× Handle Reuse Cycle",
                    BtnStyle::Default,
                    false,
                    |this, _, cx| {
                        this.update_settings_ui(cx, |s| {
                            for _ in 0..10 {
                                let g = s
                                    .d
                                    .chrome_manager
                                    .show(TransientSurfaceKind::CommandWheel, true);
                                s.d.chrome_manager
                                    .hide(TransientSurfaceKind::CommandWheel, Some(g));
                            }
                            if let Some(slot) =
                                s.d.chrome_manager.slot(TransientSurfaceKind::CommandWheel)
                            {
                                s.d.chrome_preview_notice = Some(format!(
                                    "CommandWheel cached handle: allocs={}, reuses={}, hide_purges={}, sensitive={}",
                                    slot.alloc_count,
                                    slot.reuse_count,
                                    slot.hide_purge_count,
                                    slot.has_sensitive_state
                                ));
                            }
                        });
                    },
                    cx,
                ),
                self.action_btn(
                    "chrome-preview-tripwire",
                    pick(locked, "Tripwire HUD (Locked)", "Preview Tripwire HUD"),
                    BtnStyle::Ghost,
                    locked,
                    |this, _, cx| {
                        if this.session.read(cx).locked {
                            return;
                        }
                        this.update_settings_ui(cx, |s| {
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
                    },
                    cx,
                ),
            )
            .gap_1(),
            cx,
        )];
        if let Some(tp) = tripwire_active {
            let resolve_btns = [
                (
                    "tripwire-block",
                    "Block",
                    BtnStyle::Danger,
                    TripwireDecision::Block,
                    "Tripwire resolved: Blocked safely.",
                ),
                (
                    "tripwire-scrub",
                    "Scrub & Send",
                    BtnStyle::Default,
                    TripwireDecision::ScrubAndSend,
                    "Tripwire resolved: Scrub & Send.",
                ),
            ]
            .into_iter()
            .map(|(id, lbl, style, dec, msg)| {
                self.action_btn(
                    id,
                    lbl,
                    style,
                    false,
                    move |this, _, cx| {
                        this.update_settings_ui(cx, |s| {
                            let _ = s.d.tripwire_hud.resolve(
                                tripwire_gen,
                                dec,
                                &mut s.d.chrome_manager,
                            );
                            s.d.chrome_preview_notice = Some(msg.into());
                        });
                    },
                    cx,
                )
            });
            chrome_rows.push(row(
                narrow,
                format!("Tripwire HUD — {} -> {}", tp.app_name, tp.destination),
                &format!("Detected: {}", tp.secret_kinds.join(", ")),
                h_flex().gap_1().children(resolve_btns),
                cx,
            ));
        }
        let shell_toggles: Vec<_> = [
            (
                "dev-toggle-command-wheel",
                "Command Wheel",
                BtnStyle::Default,
                ShellCommand::ToggleCommandWheel,
            ),
            (
                "dev-toggle-quick-bar",
                "Quick Bar",
                BtnStyle::Ghost,
                ShellCommand::ToggleQuickBar,
            ),
        ]
        .into_iter()
        .map(|(id, lbl, style, cmd)| {
            self.action_btn(
                id,
                lbl,
                style,
                false,
                move |this, w, cx| {
                    let _ = this.dispatch_shell_command(cmd.clone(), w, cx);
                },
                cx,
            )
        })
        .collect();
        chrome_rows.push(
            v_flex()
                .p_3()
                .gap_2()
                .child(
                    wrap_bar()
                        .justify_between()
                        .child(section_heading_xs(format!(
                            "6-Sector Apps Radial Command Wheel · Hub: {} ({})",
                            wheel_snapshot.hub_title, wheel_snapshot.hub_subtitle
                        )))
                        .child(h_flex().gap_1().children(shell_toggles)),
                )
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
                            .child(section_heading_xs(format!(
                                "{} ({}/{})",
                                sector.title(),
                                enabled_cnt,
                                items.len()
                            )))
                            .children(items.into_iter().map(|it| {
                                let cmd = it.command.clone();
                                self.action_btn(
                                    format!("wheel-preview-{}", it.id),
                                    if it.enabled {
                                        it.title
                                    } else {
                                        format!("{} (gated)", it.title)
                                    },
                                    BtnStyle::Ghost,
                                    !it.enabled,
                                    move |this, w, cx| {
                                        let _ = this.dispatch_shell_command(cmd.clone(), w, cx);
                                    },
                                    cx,
                                )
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
            chrome_rows.push(text_note_row(
                "settings-chrome-handles",
                format!("Cached Handles: {}", summary.join(" · ")),
                true,
                cx,
            ));
        }
        chrome_rows
    }

    pub(super) fn render_tab_developer(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sess = self.session.read(cx).clone();
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, prefs) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (narrow_preview, mig_platform, mig_dev_ns) = (
            st.d.narrow_preview_320,
            st.migration_platform,
            st.migration_dev_namespace,
        );
        let (mig_locked, mig_simulated, mig_report, chrome_slots, chrome_notice) = (
            st.d.migration_sim_locked,
            st.d.migration_report_is_simulated,
            st.d.migration_report.clone(),
            st.d.chrome_manager.all_slots(),
            st.d.chrome_preview_notice.clone(),
        );
        let tripwire = (
            (!sess.locked)
                .then(|| st.d.tripwire_hud.active().cloned())
                .flatten(),
            st.d.tripwire_hud.generation(),
        );
        let door = self.service.door_gateway_snapshot();
        let door_port = door.bound_port.unwrap_or(door.configured_port);
        let hidden_spheres = prefs.hidden_spheres.clone();
        let door_status = if door.running {
            DoorStatusKind::Open
        } else if let Some(err) = door.last_error {
            DoorStatusKind::Refused(err)
        } else {
            DoorStatusKind::Closed
        };

        let pending_proposals = self.inbox.read(cx).pending_count();
        let tray_preview = TrayPanelModel::build(TrayPanelInput {
            door_paused: door.paused,
            door_status,
            port: door_port,
            tor_running: door.cover_traffic.tor_available,
            tor_starting: false,
            needs_attention: sess.locked,
            live_grant_count: usize::from(break_mode == BreakUiMode::One),
            offline_session_enforced: sess.offline_session_enforced,
            pending_proposals,
            local_model: LocalModelTraySlot::Loaded {
                name: pick(
                    break_mode == BreakUiMode::WorstCase,
                    "DeepSeek-V4.1-Flash-1214-UD-IQ1_M (64GB+ Workstation Quant)",
                    "Qwen3-8B-Q4",
                )
                .into(),
                detail: "~5.4 GB in memory".into(),
            },
        });
        let wheel_platform = WheelPlatform::current();
        let wheel_snapshot = RadialCommandWheelSnapshot::build(
            &CommandWheelContext {
                profile: from_core_profile(sess.security_profile),
                offline_session_enforced: sess.offline_session_enforced,
                local_ready: !self.service.workspace_agent_snapshot().missing_local_model,
                connected_apps_count: if break_mode == BreakUiMode::One { 1 } else { 3 },
                apps_paused: sess.apps_paused,
                pending_proposals_count: pending_proposals,
                platform: wheel_platform,
                pinned_sphere_apps: self.command_wheel_state(cx).pinned_sphere_apps,
                darkbloom_available: wheel_platform == WheelPlatform::MacOs,
                ..CommandWheelContext::default()
            }
            .with_hidden_spheres(&hidden_spheres),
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
            |this, mode, _, cx| this.set_break_ui_mode(mode, cx),
        );
        let mig_rows = self.render_developer_migration_rows(
            narrow,
            mig_platform,
            (mig_dev_ns, mig_locked, mig_simulated),
            mig_report,
            cx,
        );
        let chrome_rows = self.render_developer_chrome_rows(
            (narrow, sess.locked),
            &tray_preview,
            &wheel_snapshot,
            tripwire,
            &chrome_slots,
            cx,
        );

        let chat_chunks = self.chat.read(cx).replay.total_chunks_emitted;
        let host_store = self.host_readonly.read(cx).clone();
        let ws_agent = self.service.workspace_agent_snapshot();
        let live_diag_rows = vec![
            row(
                narrow,
                "Policy Epoch · Service Gen · Accounting Rev",
                "Live service counters moved out of permanent sidebar chrome.",
                quiet_value(
                    format!(
                        "Epoch {} · Gen {} · Rev {}",
                        sess.policy_epoch, sess.service_generation, sess.accounting_revision
                    ),
                    cx,
                ),
                cx,
            ),
            row(
                narrow,
                "Chat Stream Chunks & Thread State",
                &format!(
                    "Window {} · {} saved threads · active sphere {}",
                    self.window_id,
                    ws_agent.thread_summaries.len(),
                    self.active_sphere.full_title()
                ),
                quiet_value(
                    cloak_ui_kit::human_plural(chat_chunks as usize, "chunk", "chunks"),
                    cx,
                ),
                cx,
            ),
        ];

        let probed_helpers = {
            let g = cx.default_global::<DevHelperProbeGlobal>();
            if !g.probed {
                g.entries = run_dev_helper_probe();
                g.probed = true;
            }
            g.entries.clone()
        };
        let staged_count = probed_helpers
            .iter()
            .filter(|(_, _, p)| p.is_some())
            .count();
        let mut helper_rows: Vec<AnyElement> = vec![row(
            narrow,
            "Bundled Helper Probe",
            &format!(
                "{staged_count}/{} local helper binaries staged",
                probed_helpers.len()
            ),
            self.action_btn(
                "dev-reprobe-helpers",
                "Re-probe Helpers",
                BtnStyle::Ghost,
                false,
                |_, _, cx| {
                    let entries = run_dev_helper_probe();
                    cx.set_global(DevHelperProbeGlobal {
                        probed: true,
                        entries,
                    });
                    cx.notify();
                },
                cx,
            ),
            cx,
        )];
        helper_rows.extend(probed_helpers.into_iter().map(|(bin_name, desc, found)| {
            let status_txt = match found {
                Some(p) => format!("Staged ({})", middle_truncate(&p, 34)),
                None => "Not staged in this build".into(),
            };
            row(narrow, bin_name, desc, quiet_value(status_txt, cx), cx)
        }));

        let mut session_log_lines = vec![format!(
            "posture={} offline={} locked={} tor={} door=127.0.0.1:{} epoch={} gen={} rev={}",
            profile_wire_str(sess.security_profile),
            sess.offline_session_enforced,
            sess.locked,
            sess.tor_available,
            door_port,
            sess.policy_epoch,
            sess.service_generation,
            sess.accounting_revision,
        )];
        if let Some(ref note) = sess.last_notice {
            session_log_lines.push(format!("notice: {note}"));
        }
        if !sess.last_announcement.trim().is_empty() {
            session_log_lines.push(format!("announcement: {}", sess.last_announcement));
        }
        if let Some(ref dl) = host_store.last_deep_link {
            session_log_lines.push(format!("deep_link: {dl}"));
        }
        if let Some(ref n) = host_store.last_notification {
            session_log_lines.push(format!("notification [{}]: {}", n.category, n.title));
        }
        let redacted_session_log = redact_diagnostic_text(&session_log_lines.join("\n"));
        let copy_log = redacted_session_log.clone();
        let session_log_rows = vec![
            row(
                narrow,
                "Redacted Live Session Log",
                "Strips secrets, bearer tokens, and keys locally before display or copy.",
                self.action_btn(
                    "dev-copy-session-log",
                    "Copy Redacted Log",
                    BtnStyle::Ghost,
                    false,
                    move |this, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_log.clone()));
                        this.update_settings_ui(cx, |s| {
                            s.d.status_banner = Some("Copied redacted session log.".into());
                        });
                    },
                    cx,
                ),
                cx,
            ),
            md_preview_row(
                "dev-session-log-preview",
                format!("```\n{redacted_session_log}\n```"),
            ),
        ];

        settings_pane("settings-pane-developer")
            .child(settings_pane_squircle_header(
                "settings-tab-developer",
                "Runtime Diagnostics",
                format!(
                    "Epoch {} · Gen {} · Rev {} · {} · {staged_count}/{} helpers",
                    sess.policy_epoch,
                    sess.service_generation,
                    sess.accounting_revision,
                    cloak_ui_kit::human_plural(chat_chunks as usize, "chunk", "chunks"),
                    DEV_HELPER_SPECS.len(),
                ),
                cloak_ui_kit::SHOW_BREAK_UI.then(|| break_mode.label().into()),
                cx,
            ))
            .child(settings_section(
                "settings-group-live-diagnostics",
                "Live Epoch, Generation & Stream Diagnostics",
                Some("Diagnostic counters kept out of normal workspace chrome.".into()),
                live_diag_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-spawned-commands",
                "Spawned Commands & Bundled Helpers",
                Some("Honest read-only probe of local helper binaries and active worker state.".into()),
                helper_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-session-log",
                "Session Log",
                Some("Redacted in-memory lifecycle and routing trace for this window.".into()),
                session_log_rows,
                cx,
            ))
            .when(cloak_ui_kit::SHOW_BREAK_UI, |el| {
                el.child(settings_section(
                    "settings-group-break-ui",
                    "BreakUI Worst-Case Stress Mode (Dev-Only)",
                    Some(
                        "Swaps realistic worst-case, empty, singular, and 1,050-row virtualized datasets at the data boundary."
                            .into(),
                    ),
                    [
                        wide_row(
                            narrow,
                            "Active Dataset Fixture",
                            &format!("Current mode: {}", break_mode.label()),
                            break_btns,
                            cx,
                        ),
                        row(
                            narrow,
                            "320px Narrow Pane Stress Preview",
                            "Tests worst-case stacked layout without clipping or horizontal scroll.",
                            self.ui_switch(
                                "dev-narrow-320",
                                narrow_preview,
                                "320px narrow pane stress preview",
                                |s, v| s.d.narrow_preview_320 = v,
                                cx,
                            ),
                            cx,
                        ),
                    ],
                    cx,
                ))
            })
            .child(settings_section(
                "settings-group-migration",
                "Lossless Legacy Migration Dry-Run Inspector",
                Some(
                    "Read-only scan across macOS (.conversation + 14 Keychain services + vaults) \
                     and Windows/Linux (chat-history.sqlite3)."
                        .into(),
                ),
                mig_rows,
                cx,
            ))
            .child(section_sub(
                "Shell Chrome, 6-Sector Command Wheel & Cached Transient Handles",
                format!(
                    "macOS bridges: {} App Intents + {} AppleScript verbs · Linux ksni zero-GTK3={}",
                    MACOS_APP_INTENTS.len(),
                    MACOS_APPLESCRIPT_COMMANDS.len(),
                    ksni_tray.requires_zero_gtk3
                ),
                cx,
            ))
            .when_some(chrome_notice, |el, msg| {
                el.child(banner(NoticeTone::InfoBlue, "Chrome Lifecycle", msg, cx))
            })
            .child(super::group_rows("settings-group-chrome-preview", chrome_rows, cx))
    }

    pub(super) fn render_tab_feedback(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let db_path = self.service.db_path();
        let break_mode = self.break_ui_mode(cx);
        let (st, _) = SettingsGlobal::ensure(&self.window_id, &db_path, cx);
        let (inputs, scrubbed) = (st.inputs.clone(), st.d.feedback_scrubbed.clone());
        let fixture_draft: Option<&'static str> = match break_mode {
            BreakUiMode::WorstCase => Some(WORST_CASE_FEEDBACK),
            BreakUiMode::Empty => Some(""),
            BreakUiMode::One => Some("Single-line feedback check."),
            _ => None,
        };
        let draft = fixture_draft
            .map(str::to_owned)
            .unwrap_or_else(|| st.draft(SettingsInputField::FeedbackBody).to_owned());
        let input_el: AnyElement = if break_mode == BreakUiMode::Normal {
            self.native_input(SettingsInputField::FeedbackBody, inputs.as_ref(), true, cx)
        } else {
            quiet_value(
                if draft.is_empty() {
                    "Empty feedback draft (BreakUI Empty)".to_owned()
                } else {
                    middle_truncate(&draft, if narrow { 32 } else { 72 })
                },
                cx,
            )
            .into_any_element()
        };

        let mut form_rows = vec![wide_row(
            narrow,
            "Report Draft",
            "Type or paste your report; click Scrub Preview to strip secrets locally.",
            wrap_bar().child(input_el).child(self.action_btn(
                "settings-feedback-scrub",
                "Scrub Preview",
                BtnStyle::Primary,
                false,
                move |this, _, cx| {
                    let db = this.service.db_path();
                    SettingsGlobal::scrub_live_feedback(&this.window_id, &db, fixture_draft, cx);
                    cx.notify();
                },
                cx,
            )),
            cx,
        )];
        if let Some((clean, hit_count)) = scrubbed {
            let copy_clean = clean.clone();
            let heading = if hit_count == 0 {
                "No secrets detected in draft".into()
            } else {
                format!(
                    "Scrubbed {} locally",
                    human_plural(hit_count, "secret", "secrets")
                )
            };
            form_rows.extend([
                row(
                    narrow,
                    heading,
                    "Safe preview (never sent automatically; copy and review first).",
                    btn_pair(
                        quiet_value("Local Privacy Shield", cx),
                        self.action_btn(
                            "settings-feedback-copy-scrubbed",
                            "Copy Scrubbed",
                            BtnStyle::Default,
                            false,
                            move |this, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_clean.clone(),
                                ));
                                this.update_settings_ui(cx, |s| {
                                    s.d.status_banner =
                                        Some("Copied scrubbed feedback to clipboard.".into());
                                });
                            },
                            cx,
                        ),
                    )
                    .gap_2(),
                    cx,
                ),
                md_preview_row("feedback-scrubbed-preview", clean),
            ]);
        }

        let link_rows: Vec<AnyElement> = SUPPORT_LINKS
            .iter()
            .map(|&spec| self.ext_link_row(narrow, spec, cx))
            .collect();

        settings_pane("settings-pane-feedback")
            .child(settings_pane_squircle_header(
                "settings-tab-feedback",
                "Local Privacy Scrubbing",
                "Reports stay on your device until you explicitly scrub, copy, and post them.",
                None,
                cx,
            ))
            .child(settings_section(
                "settings-group-feedback-form",
                "Secret-Scrubbed Feedback & Bug Report",
                Some(
                    "Cloak scrubs API keys, private keys, and paths locally before you copy or post."
                        .into(),
                ),
                form_rows,
                cx,
            ))
            .child(settings_section(
                "settings-group-feedback-links",
                "Public Support Channels",
                None,
                link_rows,
                cx,
            ))
            .child(banner(
                NoticeTone::Neutral,
                "Public Channels Notice",
                "Patchbay and GitHub are public. Leave out recovery phrases, keys, wallet addresses, and chat transcripts.",
                cx,
            ))
    }
}
