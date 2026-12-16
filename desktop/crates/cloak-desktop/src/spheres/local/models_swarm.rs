//! Pillar 1 (`Models` + `Benchmarks`) and Pillar 2 (`Swarm · OpenFace 10x Hub`) renderers.

use crate::spheres::local::break_ui::{apply_models_break_ui, swarm_rows_for_mode};
use crate::spheres::local::catalog::{
    LocalModelEntry, ModelCategoryTab, append_adopted_local_models, build_local_model_catalog,
    detect_host_hardware, inspect_kv_cache_readonly, scan_loopback_servers_sync,
};
use crate::spheres::local::model_download::{
    ActiveDownloadView, ActiveModelDownload, ModelDownloadEvent, ModelDownloadOutcome,
    ModelDownloadRequest, ModelDownloadStartError, delete_curated_model_on_disk,
    resolve_downloadable_model_spec, scan_local_models_dir_readonly, spawn_model_download,
    validate_model_download_request,
};
use crate::spheres::local::registry::{
    adaptive_row, blocked_download_reason, direct_downloads_allowed, local_boundary_pill,
    local_page_shell, render_empty_state, render_inline_mode_switch_bar, render_virtual_or_empty,
    render_virtual_rows, render_wrapped_url_row, vrow_line,
};
use crate::spheres::local::state::{StudioToolTab, SwarmTransportMode, local_ui_entity};
use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use cloak_core::encrypted_kv_cache::{
    DEFAULT_KV_CACHE_MAX_BYTES, EncryptedKvCache, KvCacheKeyMode,
};
use cloak_core::models::{CatalogModelSpec, default_models_dir, inspect_model_on_disk};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::default_data_dir;
use cloak_desktop_service::domains::model_share::{
    AdoptedSwarmModel, CommittedInstallRecord, CrossSeedMatchedFile, CrossSeedScanResult,
    DownloadTransportMode, HfCacheExportResult, LiveTransferStatus, OllamaExportResult,
    OpenFaceBrowseQuery, OpenFaceBrowseRow, OpenFaceSelection, PirateFaceHomeResponse,
    ShareRuntimeSnapshot, SwarmOpenFaceStartInput, SwarmPirateFaceStartInput, SwarmSeedStartInput,
    WeightDedupeReport, WorkerSandboxPosture, is_active_transfer_phase,
    sandbox_posture_short_label,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_row, btn, card_box, choice_btn,
    end_truncate, format_bytes, format_thousands, grouped_rows, human_plural, kv_sub, metrics_rows,
    middle_truncate, notice_banner, page_header, pick, quiet_value, section_card, section_header,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, button::Button, checkbox::Checkbox, h_flex, input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
enum PendingSwarmTarget {
    OpenFace {
        repo_id: String,
        selection: Box<OpenFaceSelection>,
    },
    PirateFace {
        repo_id: String,
        expected_revision: Option<String>,
        expected_infohash: Option<String>,
        license_hint: Option<String>,
    },
}

impl PendingSwarmTarget {
    fn repo_id(&self) -> &str {
        match self {
            Self::OpenFace { repo_id, .. } | Self::PirateFace { repo_id, .. } => repo_id,
        }
    }

    fn source_label(&self) -> &'static str {
        match self {
            Self::OpenFace { .. } => "OpenFace Ed25519 verified",
            Self::PirateFace { .. } => "PirateFace SHA-256 verified",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct SwarmTeardownEffect {
    sync_backend: bool,
    downgraded_active: bool,
}

/// Per-window live Swarm runtime state stored outside `LocalUiState` (`state.rs` stays untouched).
/// All disk/network reads populate this entity off-thread under independent generation tokens.
struct SwarmUiState {
    bound_window_id: Option<WindowId>,
    _window_close_sub: Option<Subscription>,
    initialized: bool,
    was_visible: bool,
    snapshot_gen: u64,
    snapshot_sync_gen: u64,
    pirateface_gen: u64,
    search_gen: u64,
    action_gen: u64,
    dedupe_gen: u64,
    cross_seed_gen: u64,
    export_gen: u64,
    adopt_gen: u64,
    poll_gen: u64,
    policy_sync_gen: u64,
    runtime_snapshot: Option<ShareRuntimeSnapshot>,
    sandbox_posture: Option<WorkerSandboxPosture>,
    offline_rows: Vec<OpenFaceBrowseRow>,
    offline_total: u64,
    last_search_query: String,
    pirateface_home: Option<PirateFaceHomeResponse>,
    pending_p2p_target: Option<PendingSwarmTarget>,
    poll_active: bool,
    teardown_in_flight: bool,
    syncing_snapshot: bool,
    fetching_pirateface: bool,
    running_dedupe: bool,
    running_cross_seed: bool,
    running_export: bool,
    running_adopt_id: Option<String>,
    last_dedupe_report: Option<WeightDedupeReport>,
    last_cross_seed_report: Option<CrossSeedScanResult>,
    last_hf_export: Option<HfCacheExportResult>,
    last_ollama_export: Option<OllamaExportResult>,
    last_adopted: Option<AdoptedSwarmModel>,
    last_policy_epoch: u64,
    last_online_allowed: bool,
}

impl Default for SwarmUiState {
    fn default() -> Self {
        Self {
            bound_window_id: None,
            _window_close_sub: None,
            initialized: false,
            was_visible: false,
            snapshot_gen: 1,
            snapshot_sync_gen: 1,
            pirateface_gen: 1,
            search_gen: 1,
            action_gen: 1,
            dedupe_gen: 1,
            cross_seed_gen: 1,
            export_gen: 1,
            adopt_gen: 1,
            poll_gen: 1,
            policy_sync_gen: 1,
            runtime_snapshot: None,
            sandbox_posture: None,
            offline_rows: Vec::new(),
            offline_total: 0,
            last_search_query: String::new(),
            pirateface_home: None,
            pending_p2p_target: None,
            poll_active: false,
            teardown_in_flight: false,
            syncing_snapshot: false,
            fetching_pirateface: false,
            running_dedupe: false,
            running_cross_seed: false,
            running_export: false,
            running_adopt_id: None,
            last_dedupe_report: None,
            last_cross_seed_report: None,
            last_hf_export: None,
            last_ollama_export: None,
            last_adopted: None,
            last_policy_epoch: 0,
            last_online_allowed: false,
        }
    }
}

impl SwarmUiState {
    fn enforce_policy_teardown(
        &mut self,
        policy_epoch: u64,
        profile: SecurityProfile,
        offline_enforced: bool,
    ) -> SwarmTeardownEffect {
        let online_ok = direct_downloads_allowed(profile, offline_enforced);
        let has_ui_online =
            self.pending_p2p_target.is_some() || self.syncing_snapshot || self.fetching_pirateface;
        let has_runtime_active = self.runtime_snapshot.as_ref().is_some_and(|s| {
            s.live_transfers
                .iter()
                .any(|t| is_active_transfer_phase(&t.phase))
        });
        let changed =
            self.last_policy_epoch != policy_epoch || self.last_online_allowed != online_ok;
        let needs_teardown = !online_ok
            && (self.last_online_allowed
                || changed
                || has_ui_online
                || (has_runtime_active && !self.teardown_in_flight));
        let downgraded_active = needs_teardown && (has_ui_online || has_runtime_active);
        self.last_policy_epoch = policy_epoch;
        self.last_online_allowed = online_ok;
        if online_ok {
            self.teardown_in_flight = false;
        }
        if needs_teardown {
            self.pending_p2p_target = None;
            self.syncing_snapshot = false;
            self.fetching_pirateface = false;
            self.teardown_in_flight = true;
            self.action_gen = self.action_gen.saturating_add(1);
            self.snapshot_sync_gen = self.snapshot_sync_gen.saturating_add(1);
            self.pirateface_gen = self.pirateface_gen.saturating_add(1);
        }
        SwarmTeardownEffect {
            sync_backend: needs_teardown || changed,
            downgraded_active,
        }
    }

    fn cancel_window_tasks(&mut self) {
        self.pending_p2p_target = None;
        self.poll_active = false;
        self.was_visible = false;
        self.teardown_in_flight = false;
        self.syncing_snapshot = false;
        self.fetching_pirateface = false;
        self.running_dedupe = false;
        self.running_cross_seed = false;
        self.running_export = false;
        self.running_adopt_id = None;
        self.snapshot_gen = self.snapshot_gen.saturating_add(1);
        self.snapshot_sync_gen = self.snapshot_sync_gen.saturating_add(1);
        self.pirateface_gen = self.pirateface_gen.saturating_add(1);
        self.search_gen = self.search_gen.saturating_add(1);
        self.action_gen = self.action_gen.saturating_add(1);
        self.dedupe_gen = self.dedupe_gen.saturating_add(1);
        self.cross_seed_gen = self.cross_seed_gen.saturating_add(1);
        self.export_gen = self.export_gen.saturating_add(1);
        self.adopt_gen = self.adopt_gen.saturating_add(1);
        self.poll_gen = self.poll_gen.saturating_add(1);
        self.policy_sync_gen = self.policy_sync_gen.saturating_add(1);
    }
}

#[derive(Default)]
struct SwarmUiGlobal {
    windows: BTreeMap<String, Entity<SwarmUiState>>,
}

impl Global for SwarmUiGlobal {}

fn swarm_ui_entity(window_id: &str, cx: &mut App) -> Entity<SwarmUiState> {
    if !cx.has_global::<SwarmUiGlobal>() {
        cx.set_global(SwarmUiGlobal::default());
    }
    if let Some(existing) = cx.global::<SwarmUiGlobal>().windows.get(window_id).cloned() {
        return existing;
    }
    let created = cx.new(|_| SwarmUiState::default());
    cx.global_mut::<SwarmUiGlobal>()
        .windows
        .insert(window_id.to_owned(), created.clone());
    created
}

fn bind_swarm_window_lifecycle(
    window_id: &str,
    live_win_id: Option<WindowId>,
    swarm_ent: &Entity<SwarmUiState>,
    cx: &mut App,
) {
    let Some(live_win) = live_win_id else {
        return;
    };
    let needs_bind = swarm_ent.update(cx, |sw, _| {
        if sw.bound_window_id.is_some_and(|prev| prev != live_win) {
            *sw = SwarmUiState::default();
        }
        sw.bound_window_id != Some(live_win) || sw._window_close_sub.is_none()
    });
    if !needs_bind {
        return;
    }
    let win_key = window_id.to_owned();
    let close_sub = cx.on_window_closed(move |cx, closed_id| {
        if closed_id == live_win
            && cx.has_global::<SwarmUiGlobal>()
            && cx
                .global::<SwarmUiGlobal>()
                .windows
                .get(&win_key)
                .is_some_and(|e| e.read(cx).bound_window_id == Some(closed_id))
            && let Some(ent) = cx.global_mut::<SwarmUiGlobal>().windows.remove(&win_key)
        {
            ent.update(cx, |st, _| st.cancel_window_tasks());
        }
    });
    swarm_ent.update(cx, |sw, _| {
        sw.bound_window_id = Some(live_win);
        sw._window_close_sub = Some(close_sub);
    });
}

impl WorkspaceWindow {
    /// Opens `Local -> Models` while preserving a cross-sphere return deep link (e.g. `cloak://work/antseed`).
    pub(crate) fn open_local_models_with_return(
        &mut self,
        return_label: &'static str,
        return_url: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ent = local_ui_entity(&self.window_id, cx);
        ent.update(cx, |st, cx| {
            st.return_deep_link = Some((return_label, return_url));
            cx.notify();
        });
        self.navigate_local_page(crate::spheres::local::registry::LocalPage::Models, cx);
        self.select_sphere(crate::state::CloakSphere::Local, window, cx);
    }

    /// Pillar 1, Page 1: `Local -> Models`.
    pub(crate) fn render_local_models_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        self.ensure_local_session_policy_observer(cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if !ui_ent.read(cx).local_models_dir_scanned {
            self.refresh_local_models_disk_status(cx);
        }
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, active_cat, active_studio) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.model_category,
            ui.studio_tab,
        );
        let blocked_label = ui.blocked_download_label.clone();
        let return_link = ui.return_deep_link;
        let active_dl = ui.active_download.as_ref().map(ActiveModelDownload::view);
        let observed_models = ui.observed_model_statuses.clone();
        let selected_model = ui.selected_model_id.clone();
        let (kv_sealed, kv_entries, kv_bytes) =
            (ui.kv_cache_sealed, ui.kv_cache_entries, ui.kv_cache_bytes);
        let (staged_decision, thinking_budget, rep_guard, spec_mode, lora_unfiltered) = (
            ui.staged_decision_enabled,
            ui.thinking_budget_tokens,
            ui.repetition_guard_enabled,
            ui.speculative_mode,
            ui.lora_unfiltered_enabled,
        );
        let (scanning_servers, discovered_servers, last_scan, models_scroll) = (
            ui.scanning_servers,
            ui.discovered_servers.clone(),
            ui.last_server_scan.clone(),
            ui.models_scroll.clone(),
        );

        let hw = detect_host_hardware();
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let picker_models = self.service.workspace_agent_snapshot().local_models;
        let mut live_models = build_local_model_catalog(&host.local_models, &observed_models, &hw);
        append_adopted_local_models(&mut live_models, &picker_models);
        let all_models = apply_models_break_ui(live_models, break_mode);
        let cat_models: Vec<LocalModelEntry> = all_models
            .iter()
            .filter(|m| m.category == active_cat)
            .cloned()
            .collect();
        let recommended = all_models
            .iter()
            .find(|m| m.recommended_for_host)
            .or_else(|| all_models.first())
            .cloned();
        let installed_count = all_models.iter().filter(|m| m.installed).count();

        local_page_shell("local-models-page")
            .child(page_header(
                "Local Models",
                Some(
                    format!(
                        "{} · {} GB RAM · {} · {} installed",
                        hw.gpu_backend,
                        hw.ram_gib,
                        hw.os_label,
                        human_plural(installed_count, "model", "models")
                    )
                    .into(),
                ),
                Some(
                    local_boundary_pill(
                        if online_ok { "Direct HTTPS downloads enabled" } else { "Zero external egress" },
                        if online_ok { PrivacyBadgeTone::PrivateCloud } else { PrivacyBadgeTone::LocalOnly },
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when_some(return_link, |el, (ret_label, ret_url)| {
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(quiet_value(
                            format!("Opened from {ret_label} · Return route: {ret_url}"),
                            cx,
                        ))
                        .child(act_btn(
                            "local-models-return-btn",
                            format!("← Return to {ret_label}"),
                            Btn::Primary,
                            cx.listener(move |this, _, window, cx| {
                                local_ui_entity(&this.window_id, cx).update(cx, |st, cx| {
                                    st.return_deep_link = None;
                                    cx.notify();
                                });
                                let _ = this.apply_deep_link(ret_url, window, cx);
                            }),
                        )),
                )
            })
            .when_some(recommended, |el, rec| {
                let rec_active = active_dl
                    .as_ref()
                    .filter(|a| a.matches_model(&rec.id, rec.pinned_catalog_id.as_deref()))
                    .cloned();
                let fits = hw.ram_gib >= rec.min_ram_gib;
                el.child(
                    section_card(
                        "local-models-recommended-card",
                        format!("Hardware-Matched Pick · {}", rec.display_name),
                        Some(rec.summary.clone().into()),
                        cx,
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .child(quiet_value(
                                format!(
                                    "{} · {:.1} GB download · {:.1} GB RAM · {} · {}",
                                    rec.engine,
                                    rec.download_gb,
                                    rec.working_memory_gb,
                                    if fits { "Fits this machine" } else { "Needs more RAM" },
                                    rec.license
                                ),
                                cx,
                            ))
                            .child(model_download_button("models-top-download-btn", &rec, rec_active.as_ref(), true, cx)),
                    )
                    .when_some(rec_active.clone(), |card, dl| card.child(render_active_download_progress(&dl, cx)))
                    .when_some(partial_download_hint(&rec, rec_active.is_some()), |card, msg| {
                        card.child(quiet_value(msg, cx))
                    })
                    .child(render_wrapped_url_row(
                        "recommended-model-url",
                        if rec.pinned_catalog_id.is_some() {
                            "Verified Hugging Face source"
                        } else {
                            "Hugging Face model repo (manual import)"
                        },
                        &rec.download_url,
                        cx,
                    ))
                    .when(!online_ok && !rec.installed, |card| {
                        let target = blocked_label.clone().unwrap_or_else(|| {
                            if rec.pinned_catalog_id.is_some() {
                                rec.display_name.clone()
                            } else {
                                "Local model downloads".to_owned()
                            }
                        });
                        card.child(render_inline_mode_switch_bar(
                            "models-top-mode-switch-bar",
                            &target,
                            sess.security_profile,
                            sess.offline_session_enforced,
                            cx,
                        ))
                    }),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(
                        h_flex()
                            .id("local-models-category-tabs")
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .flex_wrap()
                            .children(ModelCategoryTab::ALL.iter().copied().map(|cat| {
                                let count = all_models.iter().filter(|m| m.category == cat).count();
                                choice_btn(
                                    cat.id(),
                                    format!("{} ({})", cat.label(), format_thousands(count as u64)),
                                    cat == active_cat,
                                    cx.listener(move |this, _, _, cx| {
                                        this.update_local_ui(cx, |s| s.model_category = cat);
                                    }),
                                )
                            })),
                    )
                    .child(quiet_value(active_cat.subtitle(), cx)),
            )
            .child(if cat_models.is_empty() {
                render_empty_state(
                    "models-empty-state",
                    format!("No models in {}", active_cat.label()),
                    "Switch categories or import a local GGUF / MLX checkpoint in Model Studio below.",
                    None,
                    cx,
                )
                .into_any_element()
            } else if cat_models.len() > 12 || break_mode == BreakUiMode::Huge {
                let rows = Arc::new(cat_models);
                let row_count = rows.len();
                let active_dl_c = Arc::new(active_dl);
                let obs_c = Arc::new(observed_models.clone());
                let sel_c = selected_model.clone();
                let hw_ram = hw.ram_gib;
                render_virtual_rows(
                    "models-virtual-list",
                    row_count,
                    if narrow_320 { 384.0 } else { 280.0 },
                    380.0,
                    &models_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let m = &rows[ix];
                        let writable_installed = m
                            .pinned_catalog_id
                            .as_deref()
                            .and_then(|pid| obs_c.get(pid))
                            .is_some_and(|st| st.installed);
                        render_model_row_card(
                            m,
                            hw_ram,
                            active_dl_c.as_ref().as_ref(),
                            sel_c.as_deref(),
                            writable_installed,
                            cx,
                        )
                    },
                )
                .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .children(cat_models.iter().map(|m| {
                        let writable_installed = m
                            .pinned_catalog_id
                            .as_deref()
                            .and_then(|pid| observed_models.get(pid))
                            .is_some_and(|st| st.installed);
                        render_model_row_card(
                            m,
                            hw.ram_gib,
                            active_dl.as_ref(),
                            selected_model.as_deref(),
                            writable_installed,
                            cx,
                        )
                    }))
                    .into_any_element()
            })
            .child(section_header(
                "Model Studio, KV Cache & Local Servers",
                Some(
                    concat!(
                        "Inspect local GGUF/HF repos, configure adapters & speculative draft ",
                        "heads, shred KV cache, or scan loopback servers."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(
                h_flex()
                    .id("local-models-studio-tabs")
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .flex_wrap()
                    .children(StudioToolTab::ALL.iter().copied().map(|tab| {
                        choice_btn(
                            tab.id(),
                            tab.label(),
                            tab == active_studio,
                            cx.listener(move |this, _, _, cx| {
                                this.update_local_ui(cx, |s| s.studio_tab = tab);
                            }),
                        )
                    })),
            )
            .child(match active_studio {
                StudioToolTab::StudioInspector => grouped_rows(
                    "studio-inspector-group",
                    [
                        action_row(
                            "GGUF & Hugging Face Inspector",
                            "Bounded HTTP Range inspection when Cloud is allowed; local GGUF / MLX import works offline.",
                            ("studio-import-local-gguf", "Inspect Local GGUF", Btn::Ghost, false),
                            cx.listener(|this, _, _, cx| {
                                this.set_local_status_notice(
                                    "Local GGUF inspector ready: checks magic, quantization, context, and RAM fit offline.".into(),
                                    cx,
                                );
                            }),
                            cx,
                        ),
                        kv_sub(
                            "Pinned Version & SHA-256 Policy",
                            "Every built-in weight and draft head verifies pinned SHA-256 digests before loading.",
                            pick(online_ok, "HF Range allowed", "Offline import only"),
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element(),
                StudioToolTab::LoraSpeculative => grouped_rows(
                    "studio-lora-spec-group",
                    [
                        self.local_check_row(
                            "Unfiltered LoRA Adapter",
                            "Optional pinned LoRA splice at next model load (base weights untouched on disk).",
                            ("studio-lora-unfiltered-toggle", "Enable", lora_unfiltered, false),
                            |s, v| {
                                s.lora_unfiltered_enabled = v;
                                let msg = pick(
                                    v,
                                    "Unfiltered LoRA enabled for next start.",
                                    "Unfiltered LoRA disabled.",
                                );
                                s.status_notice = Some(msg.into());
                            },
                            cx,
                        ),
                        self.local_choice_row(
                            "Speculative Decoding & Draft Pairing",
                            format!("Active strategy: {spec_mode} · Tokenizer-exact pairing with A/B tok/s gate."),
                            (
                                "spec-mode",
                                &[("DFlash 2 / MTP", "DFlash 2 / MTP"), ("External Draft", "External Draft"), ("Off", "Off")],
                                spec_mode,
                            ),
                            |s, lbl| s.speculative_mode = lbl,
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element(),
                StudioToolTab::KvCache => grouped_rows(
                    "studio-kv-cache-group",
                    [adaptive_row(
                        "Encrypted KV Prefix Cache (XChaCha20-Poly1305)",
                        Some(
                            format!(
                                "Mode: {} · {} cached ({} / 2.0 GB LRU cap) · HMAC-SHA256 filenames.",
                                pick(kv_sealed, "Sealed (persists across restarts)", "Ephemeral session key"),
                                human_plural(kv_entries, "prefix", "prefixes"),
                                format_bytes(kv_bytes)
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(act_btn(
                                "kv-cache-toggle-persist",
                                pick(kv_sealed, "Switch to Ephemeral", "Persist (Sealed)"),
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.update_local_ui(cx, |s| {
                                        s.kv_cache_sealed = !s.kv_cache_sealed;
                                        s.status_notice = Some(pick(
                                            s.kv_cache_sealed,
                                            "KV cache set to Sealed mode (owner-only encrypted at rest).",
                                            "KV cache set to Ephemeral session key (wiped on exit).",
                                        ).into());
                                    });
                                }),
                            ))
                            .child(btn(
                                "kv-cache-shred-all",
                                "Shred KV Cache",
                                Btn::Danger,
                                kv_entries == 0 && kv_bytes == 0,
                                cx.listener(|this, _, _, cx| {
                                    let mut disk_removed = 0usize;
                                    if let Some(dir) = this.service.db_path().parent() {
                                        let kv_dir = EncryptedKvCache::default_dir(dir);
                                        let mode = KvCacheKeyMode::Ephemeral;
                                        if kv_dir.is_dir()
                                            && let Ok(cache) = EncryptedKvCache::open(
                                                kv_dir,
                                                DEFAULT_KV_CACHE_MAX_BYTES,
                                                mode,
                                            )
                                        {
                                            disk_removed = cache.shred_all().unwrap_or(0);
                                        }
                                    }
                                    this.update_local_ui(cx, |s| {
                                        s.kv_cache_entries = 0;
                                        s.kv_cache_bytes = 0;
                                        s.kv_cache_sealed = false;
                                        s.status_notice = Some(format!(
                                            "Shredded encrypted KV cache ({}) and rotated session key.",
                                            human_plural(disk_removed, "disk blob", "disk blobs")
                                        ));
                                    });
                                }),
                            )),
                        cx,
                    )
                    .into_any_element()],
                    cx,
                )
                .into_any_element(),
                StudioToolTab::PowerTools => grouped_rows(
                    "studio-power-tools-group",
                    [
                        self.local_choice_row(
                            "Thinking Budget Cap",
                            format!("Max reasoning tokens per turn: {thinking_budget} (0 disables hidden thinking)."),
                            (
                                "think-cap",
                                &[(0u32, "Off"), (1024, "1024"), (2048, "2048"), (4096, "4096")],
                                thinking_budget,
                            ),
                            |s, cap| s.thinking_budget_tokens = cap,
                            cx,
                        ),
                        self.local_check_row(
                            "Repetition-Loop Circuit Breaker",
                            "Trims runaway local completions with >=3x repeated lines or >=4x echoed phrases.",
                            ("power-repetition-guard", "Active", rep_guard, false),
                            |s, v| s.repetition_guard_enabled = v,
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element(),
                StudioToolTab::StagedDecision => grouped_rows(
                    "studio-staged-decision-group",
                    [self.local_check_row(
                        "Staged Decision Model (NVIDIA Nemotron-3.5-Decision-8B-NVFP4)",
                        "Pre-screens local tool routing, JSON classification, and safe-scope decisions on-device.",
                        ("staged-decision-toggle", "Enabled", staged_decision, false),
                        |s, v| {
                            s.staged_decision_enabled = v;
                            s.status_notice = Some(pick(v, "Staged Decision Model enabled.", "Staged Decision Model disabled.").into());
                        },
                        cx,
                    )],
                    cx,
                )
                .into_any_element(),
                StudioToolTab::LocalServers => {
                    let mut rows: Vec<AnyElement> = vec![action_row(
                        "Loopback Inference Servers Scanner",
                        format!(
                            "Probes 127.0.0.1 for Ollama, LM Studio, llama-server, vLLM, SGLang, Splash, Jan. {}",
                            last_scan.as_deref().unwrap_or("Not scanned yet.")
                        ),
                        ("local-servers-scan-btn", pick(scanning_servers, "Scanning…", "Scan Loopback"), Btn::Primary, scanning_servers),
                        cx.listener(|this, _, _, cx| this.trigger_loopback_server_scan(cx)),
                        cx,
                    )];
                    rows.extend(discovered_servers.into_iter().map(|srv| {
                        div()
                            .id(format!("loopback-srv-{}", srv.port))
                            .child(kv_sub(
                                format!("{} · {}", srv.name, srv.endpoint),
                                srv.note,
                                pick(srv.reachable, "Reachable", "Not running"),
                                cx,
                            ))
                            .into_any_element()
                    }));
                    grouped_rows("studio-local-servers-group", rows, cx).into_any_element()
                }
            })
    }

    /// Pillar 2, Page 3: `Local -> Swarm` (OpenFace 10x Hub / PirateFace).
    pub(crate) fn render_local_swarm_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        self.ensure_local_session_policy_observer(cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);

        let live_bound_win = ui_ent.read(cx).bound_window_id;
        bind_swarm_window_lifecycle(&self.window_id, live_bound_win, &swarm_ent, cx);
        let (need_refresh, policy_effect) = swarm_ent.update(cx, |sw, _| {
            let need_refresh = !sw.initialized || !sw.was_visible;
            sw.was_visible = true;
            let effect = sw.enforce_policy_teardown(
                sess.policy_epoch,
                sess.security_profile,
                sess.offline_session_enforced,
            );
            (need_refresh, effect)
        });
        if need_refresh {
            self.refresh_swarm_runtime_async(cx);
        }
        if policy_effect.sync_backend {
            self.sync_swarm_policy_and_refresh_async(policy_effect.downgraded_active, cx);
        }

        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, transport, seeding_on, upload_kib, cow_cross_seed) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.swarm_transport,
            ui.swarm_seeding_enabled,
            ui.swarm_upload_kib_s,
            ui.swarm_cow_cross_seed,
        );
        let (swarm_scroll, filter_input) = (ui.swarm_scroll.clone(), ui.swarm_filter_input.clone());
        let query = filter_input
            .as_ref()
            .map(|inp| inp.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();

        if break_mode == BreakUiMode::Normal {
            let should_search = {
                let sw = swarm_ent.read(cx);
                sw.initialized && sw.last_search_query != query
            };
            if should_search {
                self.search_swarm_offline_catalog_async(query.clone(), cx);
            }
        }

        let sw = swarm_ent.read(cx);
        let runtime_snap = sw.runtime_snapshot.clone();
        let posture = sw.sandbox_posture.clone();
        let offline_rows = sw.offline_rows.clone();
        let offline_total = sw.offline_total;
        let pirateface_home = sw.pirateface_home.clone();
        let pending_p2p = sw.pending_p2p_target.clone();
        let syncing_snapshot = sw.syncing_snapshot;
        let fetching_pirateface = sw.fetching_pirateface;
        let running_dedupe = sw.running_dedupe;
        let running_cross_seed = sw.running_cross_seed;
        let running_export = sw.running_export;
        let running_adopt_id = sw.running_adopt_id.clone();
        let last_dedupe_report = sw.last_dedupe_report.clone();
        let last_cross_seed_report = sw.last_cross_seed_report.clone();
        let last_hf_export = sw.last_hf_export.clone();
        let last_ollama_export = sw.last_ollama_export.clone();
        let last_adopted = sw.last_adopted.clone();

        let posture_p2p_allowed = posture
            .as_ref()
            .is_some_and(WorkerSandboxPosture::p2p_allowed);
        let posture_label = posture
            .as_ref()
            .map(sandbox_posture_short_label)
            .unwrap_or("Probing sandbox…");
        let worker_bin_ready = runtime_snap
            .as_ref()
            .is_some_and(|s| s.worker_binary_available);
        let posture_sub = match &posture {
            Some(p) if !p.sandbox_enforced => end_truncate(&p.detail, 54),
            Some(_) if worker_bin_ready => "cloak-share-worker ready".into(),
            Some(_) => "HTTPS ready · worker binary absent".into(),
            None => "Checking OS confinement".into(),
        };

        let live_transfers: Vec<LiveTransferStatus> = runtime_snap
            .as_ref()
            .map(|s| s.live_transfers.clone())
            .unwrap_or_default();
        let active_transfer_count = live_transfers
            .iter()
            .filter(|t| is_active_transfer_phase(&t.phase))
            .count();
        let active_seed_count = live_transfers
            .iter()
            .filter(|t| t.kind == "seed" && is_active_transfer_phase(&t.phase))
            .count();
        let committed_installs: Vec<CommittedInstallRecord> = runtime_snap
            .as_ref()
            .map(|s| s.coordinator.installs.values().cloned().collect())
            .unwrap_or_default();
        let seed_blocks: BTreeMap<String, &'static str> = runtime_snap
            .as_ref()
            .map(|s| s.seed_blocks.clone())
            .unwrap_or_default();
        let snapshot_sub = runtime_snap
            .as_ref()
            .and_then(|s| s.snapshot_info.as_ref())
            .map(|info| {
                format!(
                    "{} verified · {}",
                    format_thousands(info.verified_entries as u64),
                    info.fetched_at.format("%Y-%m-%d %H:%M UTC")
                )
            })
            .unwrap_or_else(|| "No cached snapshot on disk".into());

        let filtered_real: Vec<OpenFaceBrowseRow> = offline_rows
            .into_iter()
            .filter(|r| {
                query.is_empty()
                    || r.item.repo_id.to_ascii_lowercase().contains(&query)
                    || r.item.revision.to_ascii_lowercase().contains(&query)
                    || r.item.summary.to_ascii_lowercase().contains(&query)
            })
            .collect();
        let filtered_stress = if break_mode == BreakUiMode::Normal {
            Vec::new()
        } else {
            swarm_rows_for_mode(break_mode)
                .into_iter()
                .filter(|r| {
                    query.is_empty()
                        || r.repo_id.to_ascii_lowercase().contains(&query)
                        || r.revision.to_ascii_lowercase().contains(&query)
                })
                .collect()
        };
        let catalog_count = if break_mode == BreakUiMode::Normal {
            offline_total.max(filtered_real.len() as u64)
        } else {
            filtered_stress.len() as u64
        };
        let pill_text = if active_seed_count > 0 {
            "P2P Seeding Active"
        } else if seeding_on {
            "Seeding Armed · Opt-in"
        } else {
            "Seeding OFF · Confined Swarm"
        };
        let pill_tone = if active_seed_count > 0 || seeding_on {
            PrivacyBadgeTone::Caution
        } else {
            PrivacyBadgeTone::LocalOnly
        };

        local_page_shell("local-swarm-page")
            .child(page_header(
                "Swarm · OpenFace 10x Hub & PirateFace",
                Some(
                    concat!(
                        "Verify Ed25519-witnessed snapshots locally, download via 8x ",
                        "parallel HTTPS or confined P2P, adopt bundles into Chat, and ",
                        "deduplicate weights."
                    )
                    .into(),
                ),
                Some(local_boundary_pill(pill_text, pill_tone, cx).into_any_element()),
                cx,
            ))
            .when(!online_ok, |el| {
                el.child(render_inline_mode_switch_bar(
                    "swarm-mode-switch-bar",
                    "OpenFace / PirateFace weight transfers",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .child(metrics_rows(
                [
                    ("Worker Sandbox", posture_label.to_owned(), posture_sub),
                    (
                        "Witness Catalog",
                        format_thousands(catalog_count),
                        snapshot_sub,
                    ),
                    (
                        "Committed Bundles",
                        format_thousands(committed_installs.len() as u64),
                        format!("{} active", human_plural(active_transfer_count, "transfer", "transfers")),
                    ),
                    (
                        "Upload Cap",
                        format!("{upload_kib} KiB/s"),
                        if active_seed_count > 0 {
                            format!("{} active", human_plural(active_seed_count, "seed", "seeds"))
                        } else if seeding_on {
                            "Opt-in armed".into()
                        } else {
                            "Seeding off".into()
                        },
                    ),
                ],
                cx,
            ))
            .child(grouped_rows(
                "swarm-transport-group",
                [
                    self.local_choice_row(
                        "Transfer Transport",
                        if posture_p2p_allowed {
                            "8x HTTPS is default; Confined P2P requires explicit IP-disclosure consent inside OS confinement."
                        } else {
                            "8x HTTPS is active; Confined P2P stays disabled until OS worker confinement is available."
                        },
                        (
                            "swarm-transport",
                            &[
                                (SwarmTransportMode::ParallelHttps8x, "8x Parallel HTTPS"),
                                (SwarmTransportMode::ConfinedP2p, "Confined P2P"),
                            ],
                            transport,
                        ),
                        |s, m| s.swarm_transport = m,
                        cx,
                    ),
                    adaptive_row(
                        "Confined P2P Seeding & Upload Limit",
                        Some(
                            concat!(
                                "Seeding is off by default, requires permissive redistribution ",
                                "rights, and stops immediately on Local only or Offline Session."
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .child(
                                Checkbox::new("swarm-seeding-toggle")
                                    .label("Allow seeding")
                                    .checked(seeding_on)
                                    .disabled(!online_ok || !posture_p2p_allowed)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let live = this.session.read(cx).clone();
                                        let allowed = direct_downloads_allowed(
                                            live.security_profile,
                                            live.offline_session_enforced,
                                        );
                                        let v = *checked;
                                        this.update_local_ui(cx, |s| {
                                            if v && !allowed {
                                                s.swarm_seeding_enabled = false;
                                                s.status_notice = Some(blocked_download_reason(
                                                    live.security_profile,
                                                    live.offline_session_enforced,
                                                ));
                                            } else {
                                                s.swarm_seeding_enabled = v;
                                            }
                                        });
                                        if !v {
                                            this.stop_active_swarm_seeds_async(cx);
                                        }
                                    })),
                            )
                            .child(act_btn(
                                "swarm-cap-down",
                                "-256 KiB/s",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.update_local_ui(cx, |s| {
                                        s.swarm_upload_kib_s =
                                            s.swarm_upload_kib_s.saturating_sub(256).max(128)
                                    });
                                }),
                            ))
                            .child(act_btn(
                                "swarm-cap-up",
                                "+256 KiB/s",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.update_local_ui(cx, |s| {
                                        s.swarm_upload_kib_s =
                                            (s.swarm_upload_kib_s + 256).min(16_384)
                                    });
                                }),
                            )),
                        cx,
                    )
                    .into_any_element(),
                    adaptive_row(
                        "Catalog Sync, CoW Dedupe & External Export",
                        Some(
                            concat!(
                                "Sync offline Ed25519 snapshots, inspect PirateFace Spotlight, ",
                                "scan duplicate weights, or export verified bundles via CoW."
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(btn(
                                "swarm-sync-snapshot-btn",
                                pick(syncing_snapshot, "Syncing…", "Sync OpenFace Snapshot"),
                                Btn::Primary,
                                !online_ok || syncing_snapshot,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_openface_snapshot_sync(cx);
                                }),
                            ))
                            .child(btn(
                                "swarm-pirateface-load-btn",
                                pick(fetching_pirateface, "Loading…", "PirateFace Spotlight"),
                                Btn::Ghost,
                                !online_ok || fetching_pirateface,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_pirateface_home_fetch(cx);
                                }),
                            ))
                            .child(
                                Checkbox::new("swarm-cow-toggle")
                                    .label("OS CoW")
                                    .checked(cow_cross_seed)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let v = *checked;
                                        this.update_local_ui(cx, |s| s.swarm_cow_cross_seed = v);
                                    })),
                            )
                            .child(btn(
                                "swarm-cache-dedupe",
                                pick(running_dedupe, "Scanning…", "Dedupe Cache"),
                                Btn::Ghost,
                                running_dedupe,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_swarm_dedupe(false, cx);
                                }),
                            ))
                            .child(btn(
                                "swarm-cross-seed-scan",
                                pick(running_cross_seed, "Scanning…", "Cross-Seed Scan"),
                                Btn::Ghost,
                                running_cross_seed,
                                cx.listener(|this, _, _, cx| {
                                    this.trigger_swarm_cross_seed_scan(cx);
                                }),
                            ))
                            .child(act_btn(
                                "swarm-refresh-btn",
                                "Refresh",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.refresh_swarm_runtime_async(cx);
                                }),
                            )),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .when_some(pending_p2p, |el, target| {
                let target_go = target.clone();
                el.child(
                    section_card(
                        "swarm-p2p-confirm-card",
                        format!(
                            "Confirm Confined P2P Download · {} ({})",
                            target.repo_id(),
                            target.source_label()
                        ),
                        Some(
                            concat!(
                                "Confined P2P downloads run with uploads disabled inside OS ",
                                "confinement, but still expose your IP address to public ",
                                "trackers and peers. Seeding remains OFF unless separately enabled."
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(btn(
                                "swarm-p2p-confirm-go",
                                "Download via Confined P2P",
                                Btn::Primary,
                                !online_ok || !posture_p2p_allowed,
                                cx.listener(move |this, _, _, cx| {
                                    this.start_swarm_download_target(
                                        target_go.clone(),
                                        DownloadTransportMode::P2pConfined,
                                        true,
                                        cx,
                                    );
                                }),
                            ))
                            .child(act_btn(
                                "swarm-p2p-confirm-cancel",
                                "Cancel",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    swarm_ui_entity(&this.window_id, cx).update(cx, |s, cx| {
                                        s.pending_p2p_target = None;
                                        cx.notify();
                                    });
                                    this.update_local_ui(cx, |s| s.swarm_pending_p2p_repo = None);
                                }),
                            )),
                    ),
                )
            })
            .when_some(last_adopted, |el, adopted| {
                let adopted_open = adopted.clone();
                el.child(
                    section_card(
                        "swarm-adopted-chat-card",
                        format!("Ready for Local Chat · {}", adopted.display_name),
                        Some(
                            format!(
                                "model_id: {} · file: {} · format: {} · {}",
                                adopted.model_id,
                                adopted.filename,
                                adopted.format.to_uppercase(),
                                format_bytes(adopted.total_bytes)
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(act_btn(
                                "swarm-open-adopted-chat",
                                "Use in Chat",
                                Btn::Primary,
                                cx.listener(move |this, _, window, cx| {
                                    let _ = this.service.model_share_use_adopted_in_chat(&adopted_open);
                                    this.select_sphere(CloakSphere::Chat, window, cx);
                                }),
                            ))
                            .child(act_btn(
                                "swarm-view-in-local-models",
                                "View in Local Models",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.navigate_local_page(
                                        crate::spheres::local::registry::LocalPage::Models,
                                        cx,
                                    );
                                }),
                            )),
                    ),
                )
            })
            .when(!live_transfers.is_empty(), |el| {
                let mut rows: Vec<AnyElement> = Vec::new();
                if active_transfer_count > 0 {
                    rows.push(action_row(
                        "Active Swarm Transfers",
                        format!(
                            "{} running inside Cloak's transfer boundary.",
                            human_plural(active_transfer_count, "transfer", "transfers")
                        ),
                        ("swarm-stop-all-btn", "Stop All Transfers", Btn::Danger, false),
                        cx.listener(|this, _, _, cx| {
                            this.stop_swarm_transfers_async(None, cx);
                        }),
                        cx,
                    ));
                }
                for tr in live_transfers.iter().take(8) {
                    rows.push(render_live_transfer_row(tr, cx).into_any_element());
                }
                el.child(grouped_rows("swarm-live-transfers-group", rows, cx))
            })
            .when_some(last_dedupe_report, |el, rep| {
                let has_dups = rep.dry_run && rep.duplicate_files > 0 && !running_dedupe;
                el.child(
                    section_card(
                        "swarm-dedupe-report-card",
                        format!(
                            "Weight Cache Dedupe · {} scanned · {} duplicate(s)",
                            format_thousands(rep.files_scanned as u64),
                            format_thousands(rep.duplicate_files as u64)
                        ),
                        Some(
                            format!(
                                "Reclaimable: {} · Reclaimed: {} · {}",
                                format_bytes(rep.reclaimable_bytes),
                                format_bytes(rep.reclaimed_bytes),
                                rep.note
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .when(has_dups, |card| {
                        card.child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .items_center()
                                .child(btn(
                                    "swarm-cache-dedupe-apply",
                                    format!(
                                        "Apply OS CoW Dedupe ({})",
                                        format_bytes(rep.reclaimable_bytes)
                                    ),
                                    Btn::Primary,
                                    !cow_cross_seed,
                                    cx.listener(|this, _, _, cx| {
                                        this.trigger_swarm_dedupe(true, cx);
                                    }),
                                ))
                                .when(!cow_cross_seed, |row| {
                                    row.child(quiet_value(
                                        "Enable OS CoW above to apply Copy-on-Write deduplication.",
                                        cx,
                                    ))
                                }),
                        )
                    }),
                )
            })
            .when_some(last_cross_seed_report, |el, cs| {
                let ingestable: Vec<_> = cs
                    .matches
                    .iter()
                    .filter(|m| m.full_match && m.seeding_eligible && !m.already_installed)
                    .take(4)
                    .cloned()
                    .collect();
                el.child(
                    section_card(
                        "swarm-cross-seed-report-card",
                        format!(
                            "Local Cross-Seed Scan · {} repo match(es) · {} full",
                            format_thousands(cs.stats.matched_repos as u64),
                            format_thousands(cs.stats.full_repos as u64)
                        ),
                        Some(
                            format!(
                                "Visited {} file(s) across {} cache dir(s); {} matched.",
                                format_thousands(cs.stats.files_visited as u64),
                                cs.scanned_dirs.len(),
                                format_bytes(cs.stats.matched_bytes)
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .children(ingestable.into_iter().map(|m| {
                        let v2 = m.infohash_v2.clone();
                        let repo = m.repo_id.clone();
                        let files = m.matched_files.clone();
                        adaptive_row(
                            middle_truncate(&m.repo_id, 52),
                            Some(
                                format!(
                                    "{} · {} · permissive license ready for isolated CoW ingest",
                                    format_bytes(m.matched_bytes),
                                    m.license.as_deref().unwrap_or("SPDX verified")
                                )
                                .into(),
                            ),
                            btn(
                                format!("swarm-cross-seed-ingest-{}", &m.infohash_v2[..12.min(m.infohash_v2.len())]),
                                "CoW Ingest",
                                Btn::Primary,
                                !cow_cross_seed || running_cross_seed,
                                cx.listener(move |this, _, _, cx| {
                                    this.trigger_swarm_cross_seed_ingest(
                                        repo.clone(),
                                        v2.clone(),
                                        files.clone(),
                                        cx,
                                    );
                                }),
                            ),
                            cx,
                        )
                    })),
                )
            })
            .when_some(last_hf_export, |el, hf| {
                el.child(section_card(
                    "swarm-hf-export-card",
                    format!("Exported to Hugging Face Cache · {}", hf.repo_id),
                    Some(
                        format!(
                            "{} ({}) · {} CoW clone(s), {} atomic copy(ies) · {}",
                            human_plural(hf.files_written, "file", "files"),
                            format_bytes(hf.total_bytes),
                            hf.cow_clones,
                            hf.atomic_copies,
                            middle_truncate(&hf.repo_cache_dir, 64)
                        )
                        .into(),
                    ),
                    cx,
                ))
            })
            .when_some(last_ollama_export, |el, ol| {
                let cmd = ol.command_hint.clone();
                el.child(
                    section_card(
                        "swarm-ollama-export-card",
                        format!("Prepared Ollama Modelfile · {}", ol.model_name),
                        Some(
                            format!(
                                "Isolated GGUF + owner-only Modelfile ready: {}",
                                middle_truncate(&ol.command_hint, 80)
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .child(act_btn(
                        "swarm-ollama-copy-cmd",
                        "Copy ollama create command",
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd.clone()));
                            this.set_local_status_notice(
                                format!("Copied Ollama command: {cmd}"),
                                cx,
                            );
                        }),
                    )),
                )
            })
            .when(break_mode == BreakUiMode::Normal && !committed_installs.is_empty(), |el| {
                let rows: Vec<AnyElement> = committed_installs
                    .iter()
                    .map(|inst| {
                        let block_reason = seed_blocks.get(&inst.install_id).copied();
                        let flags = CommittedInstallRowFlags {
                            seed_block: block_reason,
                            online_ok,
                            posture_p2p_allowed,
                            seeding_on,
                            adopting: running_adopt_id.as_deref()
                                == Some(inst.install_id.as_str()),
                            running_export,
                        };
                        render_committed_install_row(inst, flags, cx).into_any_element()
                    })
                    .collect();
                el.child(section_header(
                    "Committed Verified Swarm Bundles",
                    Some(
                        concat!(
                            "SHA-256 verified installs ready to adopt into Local Chat, ",
                            "export to HF/Ollama, or seed when permitted."
                        )
                        .into(),
                    ),
                    cx,
                ))
                .child(grouped_rows("swarm-committed-installs-group", rows, cx))
            })
            .when_some(
                (break_mode == BreakUiMode::Normal).then_some(pirateface_home).flatten(),
                |el, pf| {
                    let mut rows: Vec<AnyElement> = Vec::new();
                    for sp in pf.spotlights.iter().take(6) {
                        let repo = sp.repo_id.clone();
                        let ih = (!sp.infohash.is_empty()).then(|| sp.infohash.clone());
                        let lic = sp.license.clone();
                        rows.push(
                            vrow_line(
                                format!("swarm-pf-spot-{}", sp.repo_id),
                                format!("Spotlight · {}", middle_truncate(&sp.repo_id, 56)),
                                format!(
                                    "{} · {} · {} · {}",
                                    format_bytes(sp.size_bytes),
                                    human_plural(sp.seeders as usize, "seeder", "seeders"),
                                    sp.license.as_deref().unwrap_or("license unspecified"),
                                    pick(
                                        sp.openface_witness_verified,
                                        "Cross-verified in OpenFace snapshot",
                                        "PirateFace SHA-256 verified"
                                    )
                                ),
                                btn(
                                    format!("swarm-pf-dl-{}", sp.repo_id),
                                    if transport == SwarmTransportMode::ConfinedP2p {
                                        "P2P"
                                    } else {
                                        "HTTPS 8x"
                                    },
                                    Btn::Primary,
                                    !online_ok
                                        || (transport == SwarmTransportMode::ConfinedP2p
                                            && !posture_p2p_allowed),
                                    cx.listener(move |this, _, _, cx| {
                                        this.handle_swarm_download_click(
                                            PendingSwarmTarget::PirateFace {
                                                repo_id: repo.clone(),
                                                expected_revision: None,
                                                expected_infohash: ih.clone(),
                                                license_hint: lic.clone(),
                                            },
                                            true,
                                            cx,
                                        );
                                    }),
                                ),
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                    if rows.is_empty() {
                        el
                    } else {
                        el.child(section_header(
                            "PirateFace Spotlight",
                            Some(pf.note.into()),
                            cx,
                        ))
                        .child(grouped_rows("swarm-pirateface-group", rows, cx))
                    }
                },
            )
            .when_some(filter_input, |el, inp| {
                el.child(Input::new(&inp).id("swarm-catalog-search").w_full())
            })
            .child(if break_mode == BreakUiMode::Normal {
                render_virtual_or_empty(
                    filtered_real,
                    (
                        "swarm-empty-state",
                        "No cached OpenFace snapshot entries on this device",
                        concat!(
                            "Click Sync OpenFace Snapshot in Private cloud to download the ",
                            "Ed25519-verified offline catalog, or load PirateFace Spotlight."
                        ),
                        None,
                    ),
                    "swarm-catalog-virtual",
                    (if narrow_320 { 116.0 } else { 88.0 }, 340.0),
                    &swarm_scroll,
                    cx,
                    move |_this, row, _ix, _win, cx| {
                        let it = &row.item;
                        let witness_ok = it.locally_verified_witnesses > 0;
                        let sel = row.selection.clone();
                        let repo_id = it.repo_id.clone();
                        let url = if it.upstream_url.is_empty() {
                            format!("https://huggingface.co/{}", it.repo_id)
                        } else {
                            it.upstream_url.clone()
                        };
                        let mut warnings = Vec::new();
                        if let Some(target) = &it.typosquat_of {
                            warnings.push(format!("Possible typosquat of {target}"));
                        }
                        if !it.pickle_warning_files.is_empty() {
                            warnings.push(format!(
                                "Pickle warning ({})",
                                human_plural(it.pickle_warning_files.len(), "file", "files")
                            ));
                        }
                        if it.has_python_code {
                            warnings.push("Contains Python code".into());
                        }
                        if let Some(issue) = &row.download_issue {
                            warnings.push(issue.clone());
                        }
                        let warn_suffix = if warnings.is_empty() {
                            String::new()
                        } else {
                            format!(" · ⚠ {}", warnings.join(" · "))
                        };
                        vrow_line(
                            format!("swarm-row-{}", sel.id),
                            middle_truncate(&it.repo_id, 64),
                            format!(
                                "rev {} · {} · {} · {} · {} · {}{warn_suffix}",
                                middle_truncate(&it.revision, 14),
                                format_bytes(it.total_size_bytes),
                                human_plural(it.seeder_count as usize, "peer", "peers"),
                                it.health,
                                if witness_ok {
                                    format!(
                                        "{} Ed25519 verified",
                                        human_plural(
                                            it.locally_verified_witnesses,
                                            "witness",
                                            "witnesses"
                                        )
                                    )
                                } else {
                                    "Unverified witness (P2P blocked)".into()
                                },
                                middle_truncate(&url, 44)
                            ),
                            btn(
                                format!("swarm-dl-{}", sel.id),
                                if transport == SwarmTransportMode::ConfinedP2p {
                                    "P2P"
                                } else {
                                    "HTTPS 8x"
                                },
                                Btn::Primary,
                                !online_ok
                                    || row.download_issue.is_some()
                                    || (transport == SwarmTransportMode::ConfinedP2p
                                        && (!witness_ok || !posture_p2p_allowed)),
                                cx.listener(move |this, _, _, cx| {
                                    this.handle_swarm_download_click(
                                        PendingSwarmTarget::OpenFace {
                                            repo_id: repo_id.clone(),
                                            selection: Box::new(sel.clone()),
                                        },
                                        witness_ok,
                                        cx,
                                    );
                                }),
                            ),
                            cx,
                        )
                    },
                )
            } else {
                render_virtual_or_empty(
                    filtered_stress,
                    (
                        "swarm-empty-state",
                        "No OpenFace witness entries match",
                        "Clear the search filter or switch /break-ui mode.",
                        None,
                    ),
                    "swarm-catalog-virtual",
                    (if narrow_320 { 116.0 } else { 86.0 }, 340.0),
                    &swarm_scroll,
                    cx,
                    move |_this, item, _ix, _win, cx| {
                        let (repo_for_dl, witness_ok) =
                            (item.repo_id.clone(), item.witness_verified);
                        vrow_line(
                            format!("swarm-row-{}", item.id),
                            middle_truncate(&item.repo_id, 64),
                            format!(
                                "rev {} · {} · {} · {} · {} · {}",
                                middle_truncate(&item.revision, 14),
                                item.size_label,
                                human_plural(item.seeders as usize, "peer", "peers"),
                                item.health_label,
                                if witness_ok {
                                    "OpenFace Ed25519 verified"
                                } else {
                                    "Unverified witness (P2P blocked)"
                                },
                                middle_truncate(&item.source_url, 48)
                            ),
                            btn(
                                format!("swarm-dl-{}", item.id),
                                if transport == SwarmTransportMode::ConfinedP2p {
                                    "P2P"
                                } else {
                                    "HTTPS 8x"
                                },
                                Btn::Primary,
                                !online_ok
                                    || (transport == SwarmTransportMode::ConfinedP2p && !witness_ok),
                                cx.listener(move |this, _, _, cx| {
                                    if !this.require_local_downloads_allowed(cx) {
                                        return;
                                    }
                                    let repo_c = repo_for_dl.clone();
                                    this.set_local_status_notice(
                                        format!(
                                            concat!(
                                                "Stress fixture row '{}' is synthetic ",
                                                "(/break-ui mode; switch to Normal for live transfers)."
                                            ),
                                            repo_c
                                        ),
                                        cx,
                                    );
                                }),
                            ),
                            cx,
                        )
                    },
                )
            })
    }

    /// Resolves the isolated writable `models/` directory for this desktop service instance
    /// (never writes into any attached `--readonly-host-dir`).
    pub(crate) fn local_models_dir(&self) -> PathBuf {
        let data_dir = self
            .service
            .db_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_data_dir);
        default_models_dir(&data_dir)
    }

    /// Attaches one per-window observer to `self.session` so any policy downgrade (`Local only`,
    /// `Anonymous cloud`, or `Offline Session`) immediately cancels & aborts in-flight model
    /// downloads AND stops confined Swarm transfers/seeding even while viewing another sphere
    /// (State-Machine Invariant #5).
    fn ensure_local_session_policy_observer(&self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        if ent.read(cx)._session_policy_sub.is_some() {
            return;
        }
        let sub = cx.observe(&self.session, |this, session, cx| {
            let live = session.read(cx).clone();
            let ui_ent = local_ui_entity(&this.window_id, cx);
            let aborted = ui_ent.update(cx, |s, cx| {
                let aborted = s.enforce_policy_teardown(
                    live.policy_epoch,
                    live.security_profile,
                    live.offline_session_enforced,
                );
                cx.notify();
                aborted
            });
            let existing_swarm = cx
                .has_global::<SwarmUiGlobal>()
                .then(|| {
                    cx.global::<SwarmUiGlobal>()
                        .windows
                        .get(&this.window_id)
                        .cloned()
                })
                .flatten();
            let swarm_effect = if let Some(swarm_ent) = existing_swarm.as_ref() {
                swarm_ent.update(cx, |sw, cx| {
                    let effect = sw.enforce_policy_teardown(
                        live.policy_epoch,
                        live.security_profile,
                        live.offline_session_enforced,
                    );
                    cx.notify();
                    effect
                })
            } else {
                SwarmTeardownEffect::default()
            };
            if existing_swarm.is_some()
                && (swarm_effect.sync_backend
                    || !direct_downloads_allowed(
                        live.security_profile,
                        live.offline_session_enforced,
                    ))
            {
                this.sync_swarm_policy_and_refresh_async(swarm_effect.downgraded_active, cx);
            } else if !direct_downloads_allowed(
                live.security_profile,
                live.offline_session_enforced,
            ) {
                this.service.model_share_enforce_policy_teardown_async(
                    live.security_profile,
                    live.offline_session_enforced,
                );
            }
            if let Some((spec, models_dir)) = aborted {
                this.inspect_aborted_model_on_disk_async(spec, models_dir, cx);
            }
            cx.notify();
        });
        ent.update(cx, |s, _| {
            if s._session_policy_sub.is_none() {
                s._session_policy_sub = Some(sub);
            }
        });
    }

    /// Strictly read-only, generation-fenced background inspection of a single aborted or
    /// superseded model so saved partial bytes remain visible on its card for resume.
    pub(crate) fn inspect_aborted_model_on_disk_async(
        &self,
        spec: CatalogModelSpec,
        models_dir: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_scan_gen = ent.read(cx).model_disk_scan_gen;
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let status = cx
                .background_executor()
                .spawn(async move {
                    if !models_dir.is_dir() {
                        return None;
                    }
                    Some(inspect_model_on_disk(&models_dir, spec))
                })
                .await;
            let Some(status) = status else {
                return;
            };
            let _ = weak_ent.update(cx, |s, cx| {
                if s.model_disk_scan_gen != captured_scan_gen {
                    return;
                }
                if s.active_download
                    .as_ref()
                    .is_some_and(|dl| dl.spec.id == status.spec.id)
                {
                    return;
                }
                if status.installed || status.has_partials || status.installed_bytes > 0 {
                    s.observed_model_statuses
                        .insert(status.spec.id.clone(), status);
                } else {
                    s.observed_model_statuses.remove(&status.spec.id);
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Generation-token guarded, strictly read-only background scan of `local_models_dir()`,
    /// encrypted KV cache metadata, and previously adopted Swarm pins (zero disk I/O in `render()`).
    pub(crate) fn refresh_local_models_disk_status(&self, cx: &mut Context<Self>) {
        let models_dir = self.local_models_dir();
        let data_dir = self.service.data_dir();
        let svc_bg = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let (captured_gen, tracked_specs) = ent.update(cx, |s, _| {
            s.model_disk_scan_gen = s.model_disk_scan_gen.saturating_add(1);
            s.local_models_dir_scanned = true;
            let specs: Vec<CatalogModelSpec> = s
                .observed_model_statuses
                .values()
                .map(|st| st.spec.clone())
                .collect();
            (s.model_disk_scan_gen, specs)
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let (scanned, kv_entries, kv_bytes) = cx
                .background_executor()
                .spawn(async move {
                    let mut found = scan_local_models_dir_readonly(&models_dir);
                    if models_dir.is_dir() {
                        for spec in tracked_specs {
                            if !found.contains_key(&spec.id) {
                                let st = inspect_model_on_disk(&models_dir, spec);
                                if st.installed || st.has_partials || st.installed_bytes > 0 {
                                    found.insert(st.spec.id.clone(), st);
                                }
                            }
                        }
                    }
                    let (kv_n, kv_b) = inspect_kv_cache_readonly(&data_dir);
                    let _ = svc_bg.model_share_sync_pinned_adopted_models();
                    (found, kv_n, kv_b)
                })
                .await;
            let mut disk_status_changed = false;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.model_disk_scan_gen != captured_gen {
                    return;
                }
                disk_status_changed = s.observed_model_statuses.len() != scanned.len()
                    || s.observed_model_statuses.iter().any(|(k, prev)| {
                        scanned
                            .get(k)
                            .is_none_or(|cur| cur.installed != prev.installed)
                    });
                s.observed_model_statuses = scanned;
                s.kv_cache_entries = kv_entries;
                s.kv_cache_bytes = kv_bytes;
                cx.notify();
            });
            let _ = weak_self.update(cx, |this, cx| {
                if disk_status_changed {
                    this.refresh_local_models_cache_async(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Refreshes Wave 2A's off-lock `Arc<[LocalPickerModel]>` cache on GPUI's background
    /// executor so UI rendering never stalls and `WorkspaceWindow`'s event-driven wakeup loop
    /// stays deterministic under `#[gpui_kit::test]` (avoids waking GPUI's `TestScheduler`
    /// from a foreign Tokio thread via `broadcast_workspace_update`).
    fn refresh_local_models_cache_async(&self, cx: &mut Context<Self>) {
        let svc = self.service.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = svc.workspace_refresh_local_models();
            })
            .detach();
    }

    /// Generation-token guarded deletion of an installed curated model in `local_models_dir()`,
    /// preserving shared `mmproj`/draft sidecars and immediately refreshing Chat's off-lock
    /// `Arc<[LocalPickerModel]>` cache on GPUI's background executor.
    pub(crate) fn delete_installed_local_model(
        &mut self,
        model_id: &str,
        display_name: &str,
        cx: &mut Context<Self>,
    ) {
        let ent = local_ui_entity(&self.window_id, cx);
        let pinned_id = resolve_downloadable_model_spec(model_id).map(|s| s.id);
        let target_id = pinned_id.clone().unwrap_or_else(|| model_id.to_owned());
        let is_downloading = ent
            .read(cx)
            .active_download
            .as_ref()
            .is_some_and(|dl| dl.matches_model(model_id, pinned_id.as_deref()));
        if is_downloading {
            self.set_local_status_notice(
                format!("Cancel the active download for {display_name} before deleting it."),
                cx,
            );
            return;
        }
        let models_dir = self.local_models_dir();
        let captured_gen = ent.update(cx, |s, cx| {
            s.model_disk_scan_gen = s.model_disk_scan_gen.saturating_add(1);
            s.status_notice = Some(format!("Removing {display_name} from local disk…"));
            cx.notify();
            s.model_disk_scan_gen
        });
        let weak_ent = ent.downgrade();
        let req_id = model_id.to_owned();
        let del_id = target_id.clone();
        let name_for_task = display_name.to_owned();
        cx.spawn(async move |weak_self, cx| {
            let del_res = cx
                .background_executor()
                .spawn(async move { delete_curated_model_on_disk(&models_dir, &del_id) })
                .await;
            let mut deleted_ok = false;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.model_disk_scan_gen != captured_gen {
                    return;
                }
                match del_res {
                    Ok(out) => {
                        deleted_ok = true;
                        s.observed_model_statuses.remove(&target_id);
                        s.observed_model_statuses.remove(&req_id);
                        if s.selected_model_id.as_deref() == Some(req_id.as_str())
                            || s.selected_model_id.as_deref() == Some(target_id.as_str())
                        {
                            s.selected_model_id = None;
                        }
                        let note = if out.removed_files.is_empty() && !out.removed_dir {
                            format!("{name_for_task} was already absent from disk.")
                        } else if out.preserved_sidecars.is_empty() {
                            format!(
                                "Deleted {name_for_task} ({}).",
                                human_plural(out.removed_files.len(), "file", "files")
                            )
                        } else {
                            format!(
                                "Deleted {name_for_task} ({}; preserved {} shared sidecar).",
                                human_plural(out.removed_files.len(), "file", "files"),
                                out.preserved_sidecars.len()
                            )
                        };
                        s.status_notice = Some(note);
                    }
                    Err(err) => {
                        s.status_notice = Some(format!("Could not delete {name_for_task}: {err}"));
                    }
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |this, cx| {
                if deleted_ok {
                    this.refresh_local_models_cache_async(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Generation-token guarded real model download / cancel handler backed by
    /// `cloak_core::models` + `RuntimeBridge`.
    ///
    /// Never announces a started or cancelled download unless a real `cloak_core::models`
    /// download task was genuinely spawned or cancelled.
    pub(crate) fn handle_model_download_click(
        &mut self,
        model_id: &str,
        display_name: &str,
        cx: &mut Context<Self>,
    ) {
        let pinned_spec = resolve_downloadable_model_spec(model_id);
        let pinned_id = pinned_spec.as_ref().map(|s| s.id.as_str());
        let ent = local_ui_entity(&self.window_id, cx);

        // 1. Clicking an already-running download requests real cooperative cancellation.
        let is_active_target = ent
            .read(cx)
            .active_download
            .as_ref()
            .is_some_and(|dl| dl.matches_model(model_id, pinned_id));
        if is_active_target {
            self.cancel_active_model_download(cx);
            return;
        }

        // 2. Refuse to fake a download (or prompt weakening privacy mode!) for preview/reference
        //    entries that do not have a pinned direct-download manifest in cloak-core.
        let Some(spec) = pinned_spec else {
            ent.update(cx, |s, cx| {
                s.blocked_download_label = None;
                s.status_notice = Some(format!(
                    concat!(
                        "{} does not have an active direct-download manifest in cloak-core yet ",
                        "(preview only — no network bytes downloaded). Copy the Hugging Face URL ",
                        "or import local GGUF / MLX files in Model Studio."
                    ),
                    display_name
                ));
                cx.notify();
            });
            cx.notify();
            return;
        };

        // 3. Re-validate live privacy/offline policy before touching network sockets.
        let sess = self.session.read(cx).clone();
        if !direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced) {
            let reason =
                blocked_download_reason(sess.security_profile, sess.offline_session_enforced);
            let aborted = ent.update(cx, |s, cx| {
                let aborted = s.enforce_policy_teardown(
                    sess.policy_epoch,
                    sess.security_profile,
                    sess.offline_session_enforced,
                );
                s.blocked_download_label = Some(display_name.to_owned());
                s.status_notice = Some(reason);
                cx.notify();
                aborted
            });
            if let Some((aborted_spec, aborted_dir)) = aborted {
                self.inspect_aborted_model_on_disk_async(aborted_spec, aborted_dir, cx);
            }
            cx.notify();
            return;
        }

        // 4. Avoid redundant multi-GB re-hash if already observed installed on disk.
        let already_installed = ent
            .read(cx)
            .observed_model_statuses
            .get(&spec.id)
            .is_some_and(|st| st.installed);
        if already_installed {
            ent.update(cx, |s, cx| {
                s.status_notice = Some(format!(
                    "{display_name} is already installed and verified on disk."
                ));
                cx.notify();
            });
            cx.notify();
            return;
        }

        let req = ModelDownloadRequest::for_curated_spec(
            model_id,
            display_name,
            spec,
            self.local_models_dir(),
            sess.security_profile,
            sess.offline_session_enforced,
        );
        self.start_model_download_request(req, cx);
    }

    /// Requests real cooperative cancellation of the currently running `cloak_core::models` task,
    /// with a short grace watchdog that aborts hung connect-phase sockets cleanly.
    fn cancel_active_model_download(&mut self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        let cancel_info = ent.update(cx, |s, cx| {
            let dl = s.active_download.as_mut()?;
            if dl.cancelling {
                return None;
            }
            dl.request_cancel();
            let gen_id = dl.generation;
            let name = dl.display_name.clone();
            let spec = dl.spec.clone();
            let models_dir = dl.models_dir.clone();
            s.status_notice = Some(format!("Cancelling download for {name}…"));
            cx.notify();
            Some((gen_id, name, spec, models_dir))
        });
        cx.notify();

        let Some((cancel_gen, display_name, spec, models_dir)) = cancel_info else {
            return;
        };
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            // If the Tokio worker is still blocked in connect/headers after 500ms, abort it now.
            let abort_gen = weak_ent
                .update(cx, |s, _| {
                    let still_same = s.download_gen == cancel_gen
                        && s.active_download
                            .as_ref()
                            .is_some_and(|dl| dl.generation == cancel_gen && dl.cancelling);
                    if !still_same {
                        return None;
                    }
                    if let Some(mut dl) = s.active_download.take() {
                        dl.cancel_and_abort();
                    }
                    s.download_gen = s.download_gen.saturating_add(1);
                    Some(s.download_gen)
                })
                .ok()
                .flatten();
            let Some(abort_gen) = abort_gen else {
                return;
            };
            let status = cx
                .background_executor()
                .spawn(async move { inspect_model_on_disk(&models_dir, spec) })
                .await;
            let notice = format_cancelled_download_notice(&display_name, &status);
            let _ = weak_ent.update(cx, |s, cx| {
                if s.download_gen != abort_gen {
                    return;
                }
                s.observed_model_statuses
                    .insert(status.spec.id.clone(), status);
                s.status_notice = Some(notice);
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Spawns a real `cloak_core::models` download on `self.service.runtime_bridge()` and streams
    /// real progress, errors, and final `InstalledModelStatus` back into `LocalUiState`.
    pub(crate) fn start_model_download_request(
        &mut self,
        req: ModelDownloadRequest,
        cx: &mut Context<Self>,
    ) {
        self.ensure_local_session_policy_observer(cx);
        let ent = local_ui_entity(&self.window_id, cx);
        let display_name = req.display_name.clone();

        if let Err(err) = validate_model_download_request(&req) {
            match err {
                ModelDownloadStartError::PolicyBlocked(reason) => {
                    let aborted = ent.update(cx, |s, cx| {
                        let aborted = s.enforce_policy_teardown(
                            s.last_policy_epoch,
                            req.security_profile,
                            req.offline_session_enforced,
                        );
                        s.blocked_download_label = Some(display_name);
                        s.status_notice = Some(reason);
                        cx.notify();
                        aborted
                    });
                    if let Some((aborted_spec, aborted_dir)) = aborted {
                        self.inspect_aborted_model_on_disk_async(aborted_spec, aborted_dir, cx);
                    }
                    cx.notify();
                    return;
                }
                ModelDownloadStartError::InvalidManifest(reason) => {
                    ent.update(cx, |s, cx| {
                        s.status_notice = Some(reason);
                        cx.notify();
                    });
                    cx.notify();
                    return;
                }
            }
        }

        // Cancel and abort any previous active download BEFORE spawning its replacement so two
        // downloads never overlap and the superseded model's partial bytes stay visible on disk.
        let new_spec_id = req.spec.id.clone();
        let (next_gen, superseded_model) = ent.update(cx, |s, _| {
            let prev = s.active_download.take().and_then(|mut old| {
                old.cancel_and_abort();
                (old.spec.id != new_spec_id).then_some((old.spec.clone(), old.models_dir.clone()))
            });
            s.download_gen = s.download_gen.saturating_add(1);
            (s.download_gen, prev)
        });
        if let Some((prev_spec, prev_dir)) = superseded_model {
            self.inspect_aborted_model_on_disk_async(prev_spec, prev_dir, cx);
        }

        let (active, rx) = match spawn_model_download(self.service.runtime_bridge(), next_gen, req)
        {
            Ok(pair) => pair,
            Err(ModelDownloadStartError::PolicyBlocked(reason)) => {
                ent.update(cx, |s, cx| {
                    s.blocked_download_label = Some(display_name);
                    s.status_notice = Some(reason);
                    cx.notify();
                });
                cx.notify();
                return;
            }
            Err(ModelDownloadStartError::InvalidManifest(reason)) => {
                ent.update(cx, |s, cx| {
                    s.status_notice = Some(reason);
                    cx.notify();
                });
                cx.notify();
                return;
            }
        };

        let total_bytes = active.total_bytes;
        let total_files = active.total_files;
        let spec_for_disconnect = active.spec.clone();
        let models_dir_for_disconnect = active.models_dir.clone();
        ent.update(cx, |s, cx| {
            s.blocked_download_label = None;
            s.active_download = Some(active);
            s.status_notice = Some(format!(
                "Connecting to download {display_name} ({} across {}, SHA-256 verified)…",
                format_bytes(total_bytes),
                human_plural(total_files, "file", "files")
            ));
            cx.notify();
        });
        cx.notify();

        let weak_ent = ent.downgrade();
        let name_for_task = display_name;
        cx.spawn(async move |weak_self, cx| {
            loop {
                let mut latest_progress = None;
                let mut finished_outcome = None;
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(ModelDownloadEvent::Progress(prog)) => {
                            latest_progress = Some(prog);
                        }
                        Ok(ModelDownloadEvent::Finished(outcome)) => {
                            finished_outcome = Some(*outcome);
                            break;
                        }
                        Err(smol::channel::TryRecvError::Empty) => break,
                        Err(smol::channel::TryRecvError::Closed) => {
                            disconnected = true;
                            break;
                        }
                    }
                }

                if let Some(prog) = latest_progress {
                    let total = prog.overall_total_bytes.max(prog.overall_bytes_downloaded);
                    let pct = if total > 0 {
                        (((prog.overall_bytes_downloaded as u128) * 100) / (total as u128)).min(100)
                            as u64
                    } else {
                        0
                    };
                    let reused_tag = if prog.reused {
                        " (reused from local cache)"
                    } else {
                        ""
                    };
                    let progress_notice = if total > 0 && prog.overall_bytes_downloaded >= total {
                        format!(
                            "Verifying SHA-256 for {name_for_task} ({} / {} · file {}/{}){reused_tag}…",
                            format_bytes(prog.overall_bytes_downloaded),
                            format_bytes(total),
                            prog.file_index.saturating_add(1),
                            prog.total_files.max(1),
                        )
                    } else {
                        format!(
                            "Downloading {name_for_task}: {} / {} ({pct}%) · file {}/{}{reused_tag}",
                            format_bytes(prog.overall_bytes_downloaded),
                            format_bytes(total),
                            prog.file_index.saturating_add(1),
                            prog.total_files.max(1),
                        )
                    };
                    let keep = weak_ent
                        .update(cx, |s, cx| {
                            if s.download_gen != next_gen {
                                return false;
                            }
                            if let Some(dl) = s.active_download.as_mut()
                                && dl.generation == next_gen
                            {
                                dl.last_progress = Some(prog);
                                if !dl.cancelling {
                                    s.status_notice = Some(progress_notice);
                                }
                                cx.notify();
                                return true;
                            }
                            false
                        })
                        .unwrap_or(false);
                    let _ = weak_self.update(cx, |_, cx| cx.notify());
                    if !keep && finished_outcome.is_none() {
                        break;
                    }
                }

                if let Some(outcome) = finished_outcome {
                    let mut should_refresh_picker = false;
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.download_gen != next_gen {
                            return;
                        }
                        if let Some(mut dl) = s.active_download.take() {
                            dl.mark_finished();
                        }
                        match outcome {
                            ModelDownloadOutcome::Completed { receipt, status } => {
                                should_refresh_picker = true;
                                let notice = if status.installed {
                                    format!(
                                        "Installed and verified {name_for_task} ({} across {}, SHA-256 receipt {}).",
                                        format_bytes(receipt.total_bytes),
                                        human_plural(receipt.files.len(), "file", "files"),
                                        receipt.receipt_id
                                    )
                                } else {
                                    format!(
                                        "Verification incomplete for {name_for_task} ({} on disk). Try downloading again.",
                                        format_bytes(status.installed_bytes)
                                    )
                                };
                                s.observed_model_statuses
                                    .insert(status.spec.id.clone(), status);
                                s.status_notice = Some(notice);
                            }
                            ModelDownloadOutcome::Cancelled { status } => {
                                let notice =
                                    format_cancelled_download_notice(&name_for_task, &status);
                                s.observed_model_statuses
                                    .insert(status.spec.id.clone(), status);
                                s.status_notice = Some(notice);
                            }
                            ModelDownloadOutcome::Failed { message, status } => {
                                s.observed_model_statuses
                                    .insert(status.spec.id.clone(), status);
                                s.status_notice = Some(format!(
                                    "Download failed for {name_for_task}: {message}"
                                ));
                            }
                        }
                        cx.notify();
                    });
                    let _ = weak_self.update(cx, |this, cx| {
                        if should_refresh_picker {
                            this.refresh_local_models_cache_async(cx);
                        }
                        cx.notify();
                    });
                    break;
                }

                if disconnected {
                    // Never leave `active_download` stuck if the worker exited unexpectedly
                    // without sending `Finished`.
                    let unexpected_gen = weak_ent
                        .update(cx, |s, cx| {
                            if s.download_gen != next_gen || s.active_download.is_none() {
                                return None;
                            }
                            if let Some(mut dl) = s.active_download.take() {
                                dl.cancel_and_abort();
                            }
                            s.download_gen = s.download_gen.saturating_add(1);
                            s.status_notice = Some(format!(
                                "Download stopped unexpectedly for {name_for_task}. Inspecting saved files on disk…"
                            ));
                            cx.notify();
                            Some(s.download_gen)
                        })
                        .ok()
                        .flatten();
                    let _ = weak_self.update(cx, |_, cx| cx.notify());
                    if let Some(err_gen) = unexpected_gen {
                        let status = cx
                            .background_executor()
                            .spawn(async move {
                                inspect_model_on_disk(
                                    &models_dir_for_disconnect,
                                    spec_for_disconnect,
                                )
                            })
                            .await;
                        let was_installed = status.installed;
                        let saved = status.installed_bytes.saturating_add(status.partial_bytes);
                        let final_notice = if status.installed {
                            format!(
                                "Installed and verified {name_for_task} ({} on disk).",
                                format_bytes(status.installed_bytes)
                            )
                        } else if saved > 0 {
                            format!(
                                "Download stopped unexpectedly for {name_for_task}. Saved {} on disk for resume.",
                                format_bytes(saved)
                            )
                        } else {
                            format!(
                                "Download stopped unexpectedly for {name_for_task}. Try downloading again."
                            )
                        };
                        let _ = weak_ent.update(cx, |s, cx| {
                            if s.download_gen != err_gen {
                                return;
                            }
                            s.observed_model_statuses
                                .insert(status.spec.id.clone(), status);
                            s.status_notice = Some(final_notice);
                            cx.notify();
                        });
                        let _ = weak_self.update(cx, |this, cx| {
                            if was_installed {
                                this.refresh_local_models_cache_async(cx);
                            }
                            cx.notify();
                        });
                    }
                    break;
                }

                let still_current = weak_ent
                    .read_with(cx, |s, _| {
                        s.download_gen == next_gen && s.active_download.is_some()
                    })
                    .unwrap_or(false);
                if !still_current {
                    break;
                }

                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
        })
        .detach();
    }

    /// Generation-token guarded strictly-loopback (`127.0.0.1`) server scan on background executor.
    pub(crate) fn trigger_loopback_server_scan(&mut self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.scan_gen = s.scan_gen.saturating_add(1);
            s.scanning_servers = true;
            cx.notify();
            s.scan_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { scan_loopback_servers_sync() })
                .await;
            let reachable = results.iter().filter(|s| s.reachable).count();
            let ts = chrono::Utc::now().format("%H:%M:%S UTC").to_string();
            let _ = weak_ent.update(cx, |s, cx| {
                // Generation check (Invariant #2): drop stale scan results cleanly.
                if s.scan_gen != captured_gen {
                    return;
                }
                s.scanning_servers = false;
                s.discovered_servers = results;
                s.last_server_scan = Some(format!(
                    "Scanned 7 loopback ports at {ts} ({} reachable).",
                    reachable
                ));
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn is_swarm_visible(&self, cx: &App) -> bool {
        self.active_sphere == CloakSphere::Local
            && cx.has_global::<crate::spheres::local::state::LocalWorkspaceGlobal>()
            && cx
                .global::<crate::spheres::local::state::LocalWorkspaceGlobal>()
                .windows
                .get(&self.window_id)
                .is_some_and(|e| {
                    e.read(cx).active_page == crate::spheres::local::registry::LocalPage::Swarm
                })
    }

    /// Serialized, generation-fenced policy sync & teardown (`sync_policy` + `stop_transfers`)
    /// that atomically refreshes `SwarmUiState::runtime_snapshot` before clearing
    /// `teardown_in_flight` so stopped transfers never linger stale or re-trigger teardown.
    fn sync_swarm_policy_and_refresh_async(&self, downgraded_active: bool, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let live_bound_win = local_ui_entity(&self.window_id, cx)
            .read(cx)
            .bound_window_id;
        bind_swarm_window_lifecycle(&self.window_id, live_bound_win, &swarm_ent, cx);
        let captured_gen = swarm_ent.update(cx, |s, _| {
            s.policy_sync_gen = s.policy_sync_gen.saturating_add(1);
            s.policy_sync_gen
        });
        let svc = self.service.clone();
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            let outcome = svc.model_share_sync_live_policy().await;
            let snap = svc.model_share_snapshot().ok();
            (outcome, snap)
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = recv_tokio_oneshot(rx, cx.background_executor()).await;
            let (outcome, fresh_snap) = match res {
                Some(pair) => pair,
                None => (Err("policy sync interrupted".into()), None),
            };
            let current = weak_sw
                .update(cx, |s, cx| {
                    if s.policy_sync_gen != captured_gen {
                        return false;
                    }
                    if let Some(snap) = fresh_snap {
                        s.runtime_snapshot = Some(snap);
                    }
                    s.teardown_in_flight = false;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !current {
                return;
            }
            if let Ok(outcome) = outcome {
                if outcome.stopped_live > 0 {
                    let _ = weak_ui.update(cx, |u, cx| {
                        u.status_notice = Some(format!(
                            "Privacy mode tightened: stopped {} active Swarm {}.",
                            outcome.stopped_live,
                            if outcome.stopped_live == 1 {
                                "transfer"
                            } else {
                                "transfers"
                            }
                        ));
                        cx.notify();
                    });
                } else if downgraded_active {
                    let _ = weak_ui.update(cx, |u, cx| {
                        let already_policy_msg = u
                            .status_notice
                            .as_deref()
                            .is_some_and(|m| m.contains("Privacy mode tightened"));
                        if !already_policy_msg {
                            u.status_notice = Some(
                                "Privacy mode tightened: paused external Swarm sync and P2P actions."
                                    .into(),
                            );
                        }
                        cx.notify();
                    });
                }
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Off-thread, generation-fenced SQLite FTS5 search over the verified offline OpenFace
    /// snapshot (`<2 ms` local query with zero search egress).
    fn search_swarm_offline_catalog_async(&self, query: String, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, _| {
            s.search_gen = s.search_gen.saturating_add(1);
            s.last_search_query = query.clone();
            s.search_gen
        });
        let svc = self.service.clone();
        let weak_sw = swarm_ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let q = OpenFaceBrowseQuery {
                        query,
                        limit: Some(100),
                        ..OpenFaceBrowseQuery::default()
                    };
                    svc.model_share_search_offline_catalog(&q)
                })
                .await;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.search_gen != captured_gen {
                    return;
                }
                if let Ok(resp) = res {
                    s.offline_total = resp.total;
                    s.offline_rows = resp.items;
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Off-thread, generation-fenced refresh of `ShareRuntimeManager::snapshot`, OS sandbox
    /// posture, and locally verified offline OpenFace snapshot rows (zero disk I/O in `render()`).
    pub(crate) fn refresh_swarm_runtime_async(&self, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let (captured_gen, active_query) = swarm_ent.update(cx, |s, _| {
            s.initialized = true;
            s.snapshot_gen = s.snapshot_gen.saturating_add(1);
            (s.snapshot_gen, s.last_search_query.clone())
        });
        let svc = self.service.clone();
        let weak_sw = swarm_ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let (posture, snap_res, offline_resp) = cx
                .background_executor()
                .spawn(async move {
                    let posture = svc.model_share_sandbox_posture();
                    let snap = svc.model_share_snapshot();
                    let _ = svc.model_share_sync_pinned_adopted_models();
                    let q = OpenFaceBrowseQuery {
                        query: active_query,
                        limit: Some(100),
                        ..OpenFaceBrowseQuery::default()
                    };
                    let resp = svc.model_share_search_offline_catalog(&q).ok();
                    (posture, snap, resp)
                })
                .await;
            let has_active = snap_res.as_ref().is_ok_and(|s| {
                s.live_transfers
                    .iter()
                    .any(|t| is_active_transfer_phase(&t.phase))
            });
            let _ = weak_sw.update(cx, |s, cx| {
                if s.snapshot_gen != captured_gen {
                    return;
                }
                s.sandbox_posture = Some(posture);
                if let Ok(snap) = snap_res {
                    s.runtime_snapshot = Some(snap);
                }
                if let Some(resp) = offline_resp {
                    s.offline_total = resp.total;
                    s.offline_rows = resp.items;
                } else {
                    s.offline_total = 0;
                    s.offline_rows.clear();
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |this, cx| {
                if has_active && this.is_swarm_visible(cx) {
                    this.ensure_swarm_transfer_poller(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Visibility-aware, generation-fenced on-demand poller active ONLY while `Local -> Swarm` is
    /// visible AND `ShareRuntimeManager` has an in-flight transfer or seed session; pauses cleanly
    /// when leaving Swarm (Invariant #5) and resumes on return.
    fn ensure_swarm_transfer_poller(&self, cx: &mut Context<Self>) {
        if !self.is_swarm_visible(cx) {
            return;
        }
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let Some(captured_poll_gen) = swarm_ent.update(cx, |s, _| {
            if s.poll_active {
                None
            } else {
                s.poll_active = true;
                s.poll_gen = s.poll_gen.saturating_add(1);
                Some(s.poll_gen)
            }
        }) else {
            return;
        };
        let svc = self.service.clone();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let mut consecutive_errs = 0u8;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let visible = weak_self
                    .read_with(cx, |this, cx| this.is_swarm_visible(cx))
                    .unwrap_or(false);
                if !visible {
                    let _ = weak_sw.update(cx, |s, _| {
                        if s.poll_gen == captured_poll_gen {
                            s.poll_active = false;
                            s.was_visible = false;
                        }
                    });
                    break;
                }
                let still_owner = weak_sw
                    .read_with(cx, |s, _| s.poll_active && s.poll_gen == captured_poll_gen)
                    .unwrap_or(false);
                if !still_owner {
                    break;
                }
                let svc_bg = svc.clone();
                let snap = cx
                    .background_executor()
                    .spawn(async move { svc_bg.model_share_snapshot() })
                    .await;
                let mut still_active = false;
                let mut newly_completed_repo: Option<String> = None;
                let keep_polling = weak_sw
                    .update(cx, |s, cx| {
                        if !s.poll_active || s.poll_gen != captured_poll_gen {
                            return false;
                        }
                        match snap {
                            Ok(snap_ok) => {
                                consecutive_errs = 0;
                                let prev_active_ids: std::collections::BTreeSet<String> = s
                                    .runtime_snapshot
                                    .as_ref()
                                    .map(|prev| {
                                        prev.live_transfers
                                            .iter()
                                            .filter(|t| {
                                                t.kind != "seed"
                                                    && is_active_transfer_phase(&t.phase)
                                            })
                                            .map(|t| t.id.clone())
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                for tr in &snap_ok.live_transfers {
                                    if tr.phase == "completed"
                                        && tr.kind != "seed"
                                        && prev_active_ids.contains(&tr.id)
                                    {
                                        newly_completed_repo = Some(tr.repo_id.clone());
                                    }
                                }
                                still_active = snap_ok
                                    .live_transfers
                                    .iter()
                                    .any(|t| is_active_transfer_phase(&t.phase));
                                s.runtime_snapshot = Some(snap_ok);
                                if !still_active {
                                    s.poll_active = false;
                                }
                                cx.notify();
                                still_active
                            }
                            Err(_) => {
                                consecutive_errs = consecutive_errs.saturating_add(1);
                                if consecutive_errs >= 3 {
                                    s.poll_active = false;
                                    false
                                } else {
                                    true
                                }
                            }
                        }
                    })
                    .unwrap_or(false);
                if let Some(repo) = newly_completed_repo {
                    let _ = weak_ui.update(cx, |u, cx| {
                        u.status_notice = Some(format!(
                            "Verified Swarm download for {repo} committed — click Adopt & Use in Chat below."
                        ));
                        cx.notify();
                    });
                }
                let alive = weak_self.update(cx, |_, cx| cx.notify()).is_ok();
                if !alive || !keep_polling {
                    let _ = weak_sw.update(cx, |s, _| {
                        if s.poll_gen == captured_poll_gen {
                            s.poll_active = false;
                        }
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn trigger_openface_snapshot_sync(&mut self, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let (captured_gen, active_query) = swarm_ent.update(cx, |s, cx| {
            s.snapshot_sync_gen = s.snapshot_sync_gen.saturating_add(1);
            s.syncing_snapshot = true;
            cx.notify();
            (s.snapshot_sync_gen, s.last_search_query.clone())
        });
        let share = self.service.model_share_service();
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            let sync = share
                .sync_offline_snapshot(None, false, false, profile, offline)
                .await?;
            let q = OpenFaceBrowseQuery {
                query: active_query,
                limit: Some(100),
                ..OpenFaceBrowseQuery::default()
            };
            let resp = share.search_offline_catalog(&q).ok();
            Ok::<_, cloak_desktop_service::domains::model_share::OpenFaceError>((sync, resp))
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                let _ = weak_sw.update(cx, |s, cx| {
                    if s.snapshot_sync_gen == captured_gen {
                        s.syncing_snapshot = false;
                        cx.notify();
                    }
                });
                return;
            };
            let mut notice = None;
            let mut stale = true;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.snapshot_sync_gen != captured_gen {
                    return;
                }
                stale = false;
                s.syncing_snapshot = false;
                match res {
                    Ok((sync, resp)) => {
                        let (total, rows) = resp.map(|r| (r.total, r.items)).unwrap_or_default();
                        s.offline_total = total;
                        s.offline_rows = rows;
                        notice = Some(format!(
                            "Synced OpenFace snapshot ({} verified entries; {} ready offline).",
                            format_thousands(sync.verified_entries as u64),
                            format_thousands(total)
                        ));
                    }
                    Err(err) => {
                        notice = Some(format!("OpenFace snapshot sync failed: {err}"));
                    }
                }
                cx.notify();
            });
            if !stale {
                if let Some(msg) = notice {
                    let _ = weak_ui.update(cx, |u, cx| {
                        u.status_notice = Some(msg);
                        cx.notify();
                    });
                }
                let _ = weak_self.update(cx, |this, cx| {
                    this.refresh_swarm_runtime_async(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn trigger_pirateface_home_fetch(&mut self, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.pirateface_gen = s.pirateface_gen.saturating_add(1);
            s.fetching_pirateface = true;
            cx.notify();
            s.pirateface_gen
        });
        let share = self.service.model_share_service();
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            share.fetch_pirateface_home(None, profile, offline).await
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                let _ = weak_sw.update(cx, |s, cx| {
                    if s.pirateface_gen == captured_gen {
                        s.fetching_pirateface = false;
                        cx.notify();
                    }
                });
                return;
            };
            let mut notice = None;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.pirateface_gen != captured_gen {
                    return;
                }
                s.fetching_pirateface = false;
                match res {
                    Ok(home) => {
                        let n = home.spotlights.len();
                        s.pirateface_home = Some(home);
                        notice = Some(format!(
                            "Loaded {} PirateFace Spotlight listing(s).",
                            format_thousands(n as u64)
                        ));
                    }
                    Err(err) => {
                        notice = Some(format!("PirateFace Spotlight lookup failed: {err}"));
                    }
                }
                cx.notify();
            });
            if let Some(msg) = notice {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn handle_swarm_download_click(
        &mut self,
        target: PendingSwarmTarget,
        witness_ok: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let transport = local_ui_entity(&self.window_id, cx)
            .read(cx)
            .swarm_transport;
        if transport == SwarmTransportMode::ConfinedP2p {
            if !witness_ok {
                self.set_local_status_notice(
                    "Refused Confined P2P: OpenFace Ed25519 witness attestation missing.".into(),
                    cx,
                );
                return;
            }
            let posture = self.service.model_share_sandbox_posture();
            if !posture.p2p_allowed() {
                self.set_local_status_notice(
                    format!("Confined P2P unavailable: {}", posture.detail),
                    cx,
                );
                return;
            }
            let repo_label = target.repo_id().to_owned();
            swarm_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
                s.pending_p2p_target = Some(target);
                cx.notify();
            });
            self.update_local_ui(cx, |s| s.swarm_pending_p2p_repo = Some(repo_label));
        } else {
            self.start_swarm_download_target(target, DownloadTransportMode::HttpsOnly, false, cx);
        }
    }

    fn start_swarm_download_target(
        &mut self,
        target: PendingSwarmTarget,
        transport_mode: DownloadTransportMode,
        explicit_p2p_consent: bool,
        cx: &mut Context<Self>,
    ) {
        self.ensure_local_session_policy_observer(cx);
        if !self.require_local_downloads_allowed(cx) {
            swarm_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
                s.pending_p2p_target = None;
                cx.notify();
            });
            self.update_local_ui(cx, |s| s.swarm_pending_p2p_repo = None);
            return;
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let repo_label = target.repo_id().to_owned();
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.action_gen = s.action_gen.saturating_add(1);
            s.pending_p2p_target = None;
            cx.notify();
            s.action_gen
        });
        self.update_local_ui(cx, |s| {
            s.swarm_pending_p2p_repo = None;
            s.status_notice = Some(format!(
                "Starting {} transfer for {repo_label}…",
                if matches!(transport_mode, DownloadTransportMode::P2pConfined) {
                    "confined P2P"
                } else {
                    "8x parallel HTTPS"
                }
            ));
        });

        let share = self.service.model_share_service();
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            match target {
                PendingSwarmTarget::OpenFace { selection, .. } => {
                    share
                        .start_openface_download(
                            SwarmOpenFaceStartInput {
                                selection: *selection,
                                include_patterns: Vec::new(),
                                transport_mode,
                                allow_dht: false,
                                explicit_p2p_consent,
                            },
                            profile,
                            offline,
                        )
                        .await
                }
                PendingSwarmTarget::PirateFace {
                    repo_id,
                    expected_revision,
                    expected_infohash,
                    license_hint,
                } => {
                    share
                        .start_pirateface_download(
                            SwarmPirateFaceStartInput {
                                api_base: None,
                                repo_id,
                                quant: None,
                                include_patterns: Vec::new(),
                                license_hint,
                                expected_revision,
                                expected_infohash,
                                expected_manifest_fingerprint: None,
                                transport_mode,
                                allow_dht: false,
                                explicit_p2p_consent,
                            },
                            profile,
                            offline,
                        )
                        .await
                }
            }
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                return;
            };
            let stale = weak_sw
                .read_with(cx, |s, _| s.action_gen != captured_gen)
                .unwrap_or(true);
            if stale {
                if res.is_ok() {
                    let _ = weak_self.update(cx, |this, cx| {
                        let (live_p, live_off) = this.service.model_share_live_policy();
                        if !direct_downloads_allowed(live_p, live_off) {
                            this.sync_swarm_policy_and_refresh_async(true, cx);
                        } else {
                            this.refresh_swarm_runtime_async(cx);
                            this.ensure_swarm_transfer_poller(cx);
                        }
                    });
                }
                return;
            }
            let (msg, started) = match res {
                Ok(st) => (
                    format!(
                        "Started {} transfer for {} (job {}, {}).",
                        st.kind,
                        st.repo_id,
                        st.id,
                        format_bytes(st.total_bytes)
                    ),
                    true,
                ),
                Err(err) => (
                    format!("Could not start Swarm transfer for {repo_label}: {err}"),
                    false,
                ),
            };
            let _ = weak_ui.update(cx, |u, cx| {
                u.status_notice = Some(msg);
                cx.notify();
            });
            let _ = weak_self.update(cx, |this, cx| {
                this.refresh_swarm_runtime_async(cx);
                if started {
                    this.ensure_swarm_transfer_poller(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_swarm_transfers_async(&mut self, target_id: Option<String>, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, _| {
            s.action_gen = s.action_gen.saturating_add(1);
            s.action_gen
        });
        let share = self.service.model_share_service();
        let label = target_id
            .clone()
            .unwrap_or_else(|| "all active Swarm transfers".into());
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            share.stop_transfers(target_id.as_deref()).await
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                return;
            };
            let stale = weak_sw
                .read_with(cx, |s, _| s.action_gen != captured_gen)
                .unwrap_or(true);
            if stale {
                return;
            }
            let msg = match res {
                Ok(n) => format!(
                    "Stopped {} ({label}).",
                    human_plural(n, "Swarm transfer", "Swarm transfers")
                ),
                Err(err) => format!("Stop warning ({label}): {err}"),
            };
            let _ = weak_ui.update(cx, |u, cx| {
                u.status_notice = Some(msg);
                cx.notify();
            });
            let _ = weak_self.update(cx, |this, cx| {
                this.refresh_swarm_runtime_async(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_active_swarm_seeds_async(&mut self, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, _| {
            s.action_gen = s.action_gen.saturating_add(1);
            s.action_gen
        });
        let share = self.service.model_share_service();
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            share.stop_active_seeds().await
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                return;
            };
            let stale = weak_sw
                .read_with(cx, |s, _| s.action_gen != captured_gen)
                .unwrap_or(true);
            if stale {
                return;
            }
            match res {
                Ok(n) if n > 0 => {
                    let _ = weak_ui.update(cx, |u, cx| {
                        u.status_notice = Some(format!(
                            "Stopped {} after disabling seeding.",
                            human_plural(n, "active seed", "active seeds")
                        ));
                        cx.notify();
                    });
                }
                Err(err) => {
                    let _ = weak_ui.update(cx, |u, cx| {
                        u.status_notice = Some(format!("Seed stop warning: {err}"));
                        cx.notify();
                    });
                }
                Ok(_) => {}
            }
            let _ = weak_self.update(cx, |this, cx| {
                this.refresh_swarm_runtime_async(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn start_swarm_seed_async(&mut self, install_id: String, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let (seeding_on, upload_kib) = {
            let u = local_ui_entity(&self.window_id, cx).read(cx);
            (u.swarm_seeding_enabled, u.swarm_upload_kib_s)
        };
        if !seeding_on {
            self.set_local_status_notice(
                "Enable 'Allow seeding' first (seeding stays off by default).".into(),
                cx,
            );
            return;
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, _| {
            s.action_gen = s.action_gen.saturating_add(1);
            s.action_gen
        });
        let share = self.service.model_share_service();
        let id_c = install_id.clone();
        let cap_bps = (upload_kib as u64).saturating_mul(1024);
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            share
                .start_seed_for_install(
                    SwarmSeedStartInput {
                        install_id: id_c,
                        upload_cap_bps: Some(cap_bps),
                        allow_dht: false,
                        explicit_seed_consent: true,
                    },
                    profile,
                    offline,
                )
                .await
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                return;
            };
            let stale = weak_sw
                .read_with(cx, |s, _| s.action_gen != captured_gen)
                .unwrap_or(true);
            let seeding_still_enabled = weak_ui
                .read_with(cx, |u, _| u.swarm_seeding_enabled)
                .unwrap_or(false);
            if stale || !seeding_still_enabled {
                if let Ok(st) = res {
                    let _ = weak_self.update(cx, |this, cx| {
                        let (live_p, live_off) = this.service.model_share_live_policy();
                        if !direct_downloads_allowed(live_p, live_off) {
                            this.sync_swarm_policy_and_refresh_async(true, cx);
                        } else if !seeding_still_enabled {
                            this.stop_swarm_transfers_async(Some(st.id), cx);
                        } else {
                            this.refresh_swarm_runtime_async(cx);
                            this.ensure_swarm_transfer_poller(cx);
                        }
                    });
                }
                return;
            }
            let (msg, started) = match res {
                Ok(st) => (
                    format!(
                        "Started confined read-only seeding for {} (cap {upload_kib} KiB/s).",
                        st.repo_id
                    ),
                    true,
                ),
                Err(err) => (format!("Seeding refused for {install_id}: {err}"), false),
            };
            let _ = weak_ui.update(cx, |u, cx| {
                u.status_notice = Some(msg);
                cx.notify();
            });
            let _ = weak_self.update(cx, |this, cx| {
                this.refresh_swarm_runtime_async(cx);
                if started {
                    this.ensure_swarm_transfer_poller(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adopts a committed Swarm bundle via `adopt_install_for_local_chat`, refreshes Wave 2A's
    /// off-lock `Arc<[LocalPickerModel]>` cache on GPUI's background executor, and updates Local
    /// Chat selection so the exact `model_id` / filename is immediately usable.
    pub(crate) fn adopt_swarm_install_async(&mut self, install_id: String, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.adopt_gen = s.adopt_gen.saturating_add(1);
            s.running_adopt_id = Some(install_id.clone());
            cx.notify();
            s.adopt_gen
        });
        let svc = self.service.clone();
        let id_bg = install_id.clone();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.model_share_adopt_install_for_chat(&id_bg, true) })
                .await;
            let mut adopted_ok: Option<AdoptedSwarmModel> = None;
            let mut err_msg: Option<String> = None;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.adopt_gen != captured_gen {
                    return;
                }
                s.running_adopt_id = None;
                match res {
                    Ok(adopted) => {
                        s.last_adopted = Some(adopted.clone());
                        adopted_ok = Some(adopted);
                    }
                    Err(err) => {
                        err_msg = Some(format!(
                            "Could not adopt Swarm bundle '{install_id}': {err}"
                        ));
                    }
                }
                cx.notify();
            });
            if let Some(adopted) = adopted_ok {
                let mid = adopted.model_id.clone();
                let mut route_lock_prompt: Option<String> = None;
                let _ = weak_self.update(cx, |this, cx| {
                    let ws_snap = this.service.model_share_use_adopted_in_chat(&adopted);
                    route_lock_prompt = ws_snap
                        .active_thread
                        .as_deref()
                        .and_then(|t| t.route_change_prompt.clone());
                    cx.notify();
                });
                let msg = if let Some(prompt) = route_lock_prompt {
                    format!(
                        "Adopted {} ({} · {}) for Local Chat & Local Models. {prompt}",
                        adopted.display_name, adopted.filename, adopted.model_id
                    )
                } else {
                    format!(
                        "Adopted {} ({} · {}) and selected for Local Chat.",
                        adopted.display_name, adopted.filename, adopted.model_id
                    )
                };
                let _ = weak_ui.update(cx, |u, cx| {
                    u.selected_model_id = Some(mid);
                    u.status_notice = Some(msg);
                    cx.notify();
                });
                let _ = weak_self.update(cx, |_, cx| cx.notify());
            } else if let Some(msg) = err_msg {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
                let _ = weak_self.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn trigger_swarm_dedupe(&mut self, apply_cow: bool, cx: &mut Context<Self>) {
        if apply_cow
            && !local_ui_entity(&self.window_id, cx)
                .read(cx)
                .swarm_cow_cross_seed
        {
            self.set_local_status_notice(
                "Enable OS CoW before applying Copy-on-Write cache deduplication.".into(),
                cx,
            );
            return;
        }
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.dedupe_gen = s.dedupe_gen.saturating_add(1);
            s.running_dedupe = true;
            cx.notify();
            s.dedupe_gen
        });
        let share = self.service.model_share_service();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share.dedupe_local_weights(&[], apply_cow) })
                .await;
            let mut notice = None;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.dedupe_gen != captured_gen {
                    return;
                }
                s.running_dedupe = false;
                match res {
                    Ok(rep) => {
                        notice = Some(if apply_cow {
                            format!(
                                "CoW dedupe finished: {} file(s) deduplicated, {} reclaimed.",
                                rep.files_deduped,
                                format_bytes(rep.reclaimed_bytes)
                            )
                        } else {
                            format!(
                                "Dedupe dry-run scanned {} file(s): {} duplicate(s), {} reclaimable.",
                                format_thousands(rep.files_scanned as u64),
                                format_thousands(rep.duplicate_files as u64),
                                format_bytes(rep.reclaimable_bytes)
                            )
                        });
                        s.last_dedupe_report = Some(rep);
                    }
                    Err(err) => {
                        notice = Some(format!("Weight cache dedupe failed: {err}"));
                    }
                }
                cx.notify();
            });
            if let Some(msg) = notice {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_swarm_cross_seed_scan(&mut self, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.cross_seed_gen = s.cross_seed_gen.saturating_add(1);
            s.running_cross_seed = true;
            cx.notify();
            s.cross_seed_gen
        });
        let share = self.service.model_share_service();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let dirs: Vec<PathBuf> = share
                        .discover_model_cache_dirs()
                        .into_iter()
                        .map(|r| PathBuf::from(r.path))
                        .collect();
                    if dirs.is_empty() {
                        return Err(
                            "No external model cache directories found (HF, LM Studio, Ollama, llama.cpp)."
                                .to_owned(),
                        );
                    }
                    share.scan_cross_seed_dirs(&dirs).map_err(|e| e.to_string())
                })
                .await;
            let mut notice = None;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.cross_seed_gen != captured_gen {
                    return;
                }
                s.running_cross_seed = false;
                match res {
                    Ok(rep) => {
                        notice = Some(format!(
                            "Cross-seed scan visited {} file(s): {} repo match(es) ({} full).",
                            format_thousands(rep.stats.files_visited as u64),
                            format_thousands(rep.stats.matched_repos as u64),
                            format_thousands(rep.stats.full_repos as u64),
                        ));
                        s.last_cross_seed_report = Some(rep);
                    }
                    Err(err) => {
                        notice = Some(format!("Cross-seed scan unavailable: {err}"));
                    }
                }
                cx.notify();
            });
            if let Some(msg) = notice {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_swarm_cross_seed_ingest(
        &mut self,
        repo_id: String,
        infohash_v2: String,
        matched_files: Vec<CrossSeedMatchedFile>,
        cx: &mut Context<Self>,
    ) {
        if !local_ui_entity(&self.window_id, cx)
            .read(cx)
            .swarm_cow_cross_seed
        {
            self.set_local_status_notice(
                "Enable OS CoW before ingesting local weights into Cloak's isolated Swarm store."
                    .into(),
                cx,
            );
            return;
        }
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.cross_seed_gen = s.cross_seed_gen.saturating_add(1);
            s.running_cross_seed = true;
            cx.notify();
            s.cross_seed_gen
        });
        let share = self.service.model_share_service();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share.ingest_cross_seed_repo(&infohash_v2, &matched_files) })
                .await;
            let mut notice = None;
            let mut ingested_ok = false;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.cross_seed_gen != captured_gen {
                    return;
                }
                s.running_cross_seed = false;
                match res {
                    Ok(ing) => {
                        ingested_ok = true;
                        notice = Some(format!(
                            "CoW-ingested {} ({}, {} clone(s), {} copy(ies)) as verified bundle {}.",
                            ing.repo_id,
                            format_bytes(ing.total_bytes),
                            ing.cow_clones,
                            ing.atomic_copies,
                            ing.install_id
                        ));
                    }
                    Err(err) => {
                        notice = Some(format!("CoW ingest refused for {repo_id}: {err}"));
                    }
                }
                cx.notify();
            });
            if let Some(msg) = notice {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
            }
            let _ = weak_self.update(cx, |this, cx| {
                if ingested_ok {
                    this.refresh_swarm_runtime_async(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_swarm_hf_export(&mut self, install_id: String, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.export_gen = s.export_gen.saturating_add(1);
            s.running_export = true;
            cx.notify();
            s.export_gen
        });
        let share = self.service.model_share_service();
        let id_bg = install_id.clone();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share.export_install_to_hf_cache(&id_bg, None, true) })
                .await;
            let mut notice = None;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.export_gen != captured_gen {
                    return;
                }
                s.running_export = false;
                match res {
                    Ok(hf) => {
                        notice = Some(format!(
                            "Exported {} to Hugging Face cache ({}, {} CoW clones).",
                            hf.repo_id,
                            format_bytes(hf.total_bytes),
                            hf.cow_clones
                        ));
                        s.last_hf_export = Some(hf);
                    }
                    Err(err) => {
                        notice = Some(format!("HF cache export failed for {install_id}: {err}"));
                    }
                }
                cx.notify();
            });
            if let Some(msg) = notice {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_swarm_ollama_export(&mut self, install_id: String, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            s.export_gen = s.export_gen.saturating_add(1);
            s.running_export = true;
            cx.notify();
            s.export_gen
        });
        let share = self.service.model_share_service();
        let id_bg = install_id.clone();
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share.export_install_to_ollama(&id_bg, None, false) })
                .await;
            let mut notice = None;
            let _ = weak_sw.update(cx, |s, cx| {
                if s.export_gen != captured_gen {
                    return;
                }
                s.running_export = false;
                match res {
                    Ok(ol) => {
                        notice = Some(format!(
                            "Prepared Ollama Modelfile for {} ({}).",
                            ol.model_name, ol.modelfile_path
                        ));
                        s.last_ollama_export = Some(ol);
                    }
                    Err(err) => {
                        notice = Some(format!("Ollama export failed for {install_id}: {err}"));
                    }
                }
                cx.notify();
            });
            if let Some(msg) = notice {
                let _ = weak_ui.update(cx, |u, cx| {
                    u.status_notice = Some(msg);
                    cx.notify();
                });
            }
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

fn bridge_tokio_oneshot<T, F>(
    bridge: &cloak_desktop_service::RuntimeBridge,
    fut: F,
) -> std::sync::mpsc::Receiver<T>
where
    T: Send + 'static,
    F: std::future::Future<Output = T> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    drop(bridge.spawn(async move {
        let _ = tx.send(fut.await);
    }));
    rx
}

async fn recv_tokio_oneshot<T>(
    rx: std::sync::mpsc::Receiver<T>,
    bg: &BackgroundExecutor,
) -> Option<T> {
    loop {
        match rx.try_recv() {
            Ok(v) => return Some(v),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                bg.timer(Duration::from_millis(25)).await;
            }
        }
    }
}

fn render_live_transfer_row(tr: &LiveTransferStatus, cx: &mut Context<WorkspaceWindow>) -> Div {
    let active = is_active_transfer_phase(&tr.phase);
    let total = tr.total_bytes.max(tr.downloaded_bytes);
    let pct = if total > 0 {
        (((tr.downloaded_bytes as u128) * 100) / (total as u128)).min(100) as u64
    } else {
        0
    };
    let speed_str = if tr.kind == "seed" {
        format!("{}/s up", format_bytes(tr.upload_speed_bps))
    } else {
        format!("{}/s", format_bytes(tr.download_speed_bps))
    };
    let detail = if let Some(err) = &tr.error {
        format!(
            "{} · {} · error: {}",
            tr.kind,
            tr.phase,
            end_truncate(err, 96)
        )
    } else if tr.kind == "seed" {
        format!(
            "seed · {} · uploaded {} · {} · {}",
            tr.phase,
            format_bytes(tr.uploaded_bytes),
            speed_str,
            human_plural(tr.live_peers, "peer", "peers")
        )
    } else {
        format!(
            "{} · {} · {} / {} ({pct}%) · {} · {}",
            tr.kind,
            tr.phase,
            format_bytes(tr.downloaded_bytes),
            format_bytes(total),
            speed_str,
            human_plural(tr.live_peers, "peer", "peers")
        )
    };
    let stop_id = tr.id.clone();
    let right = if active {
        btn(
            format!("swarm-stop-transfer-{}", tr.id),
            "Cancel",
            Btn::Danger,
            tr.phase == "stopping",
            cx.listener(move |this, _, _, cx| {
                this.stop_swarm_transfers_async(Some(stop_id.clone()), cx);
            }),
        )
        .into_any_element()
    } else {
        quiet_value(tr.phase.clone(), cx).into_any_element()
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(adaptive_row(
            middle_truncate(&tr.repo_id, 56),
            Some(detail.into()),
            right,
            cx,
        ))
        .when(active && tr.kind != "seed" && total > 0, |el| {
            el.child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(cx.theme().border)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative((pct.min(100) as f32) / 100.0))
                            .rounded_full()
                            .bg(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark()))),
                    ),
            )
        })
}

struct CommittedInstallRowFlags {
    seed_block: Option<&'static str>,
    online_ok: bool,
    posture_p2p_allowed: bool,
    seeding_on: bool,
    adopting: bool,
    running_export: bool,
}

fn render_committed_install_row(
    inst: &CommittedInstallRecord,
    flags: CommittedInstallRowFlags,
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    let title = inst
        .repo_id
        .as_deref()
        .unwrap_or(inst.install_id.as_str())
        .to_owned();
    let seed_note = flags
        .seed_block
        .unwrap_or("Eligible for opt-in seeding (off by default)");
    let sub = format!(
        "{} · {} · {} · {seed_note}",
        format_bytes(inst.total_bytes),
        human_plural(inst.files.len(), "file", "files"),
        inst.license_spdx
            .as_deref()
            .unwrap_or("license unspecified"),
    );
    let id_adopt = inst.install_id.clone();
    let id_hf = inst.install_id.clone();
    let id_ol = inst.install_id.clone();
    let id_seed = inst.install_id.clone();
    let can_seed = flags.online_ok
        && flags.posture_p2p_allowed
        && flags.seeding_on
        && flags.seed_block.is_none();

    adaptive_row(
        middle_truncate(&title, 56),
        Some(sub.into()),
        h_flex()
            .gap_1p5()
            .flex_wrap()
            .child(btn(
                format!("swarm-adopt-{}", inst.install_id),
                pick(flags.adopting, "Adopting…", "Adopt & Use in Chat"),
                Btn::Primary,
                flags.adopting,
                cx.listener(move |this, _, _, cx| {
                    this.adopt_swarm_install_async(id_adopt.clone(), cx);
                }),
            ))
            .child(btn(
                format!("swarm-export-hf-{}", inst.install_id),
                "Export HF",
                Btn::Ghost,
                flags.running_export,
                cx.listener(move |this, _, _, cx| {
                    this.trigger_swarm_hf_export(id_hf.clone(), cx);
                }),
            ))
            .child(btn(
                format!("swarm-export-ollama-{}", inst.install_id),
                "Export Ollama",
                Btn::Ghost,
                flags.running_export,
                cx.listener(move |this, _, _, cx| {
                    this.trigger_swarm_ollama_export(id_ol.clone(), cx);
                }),
            ))
            .child(btn(
                format!("swarm-seed-{}", inst.install_id),
                "Seed",
                Btn::Ghost,
                !can_seed,
                cx.listener(move |this, _, _, cx| {
                    this.start_swarm_seed_async(id_seed.clone(), cx);
                }),
            )),
        cx,
    )
}

fn format_cancelled_download_notice(
    display_name: &str,
    status: &cloak_core::models::InstalledModelStatus,
) -> String {
    if status.installed {
        return format!(
            "Download for {display_name} already completed and verified on disk ({}).",
            format_bytes(status.installed_bytes)
        );
    }
    let saved = status.installed_bytes.saturating_add(status.partial_bytes);
    if saved > 0 {
        format!(
            "Cancelled download for {display_name}. Saved {} on disk for resume.",
            format_bytes(saved)
        )
    } else {
        format!("Cancelled download for {display_name}. No partial bytes retained on disk.")
    }
}

fn render_active_download_progress(dl: &ActiveDownloadView, cx: &App) -> Div {
    let pct = dl.progress_percent().unwrap_or(0);
    let status_line = if let Some(prog) = &dl.last_progress {
        let total = prog.overall_total_bytes.max(prog.overall_bytes_downloaded);
        let action = if dl.cancelling {
            "Cancelling"
        } else if total > 0 && prog.overall_bytes_downloaded >= total {
            "Verifying SHA-256"
        } else {
            "Downloading"
        };
        let reused_note = if prog.reused {
            " · reused from local cache"
        } else {
            ""
        };
        format!(
            "{action} {} / {} ({pct}%) · file {}/{}: {}{reused_note}",
            format_bytes(prog.overall_bytes_downloaded),
            format_bytes(total),
            prog.file_index.saturating_add(1),
            prog.total_files.max(1),
            middle_truncate(&prog.file_path, 36),
        )
    } else if dl.cancelling {
        "Cancelling active download…".to_owned()
    } else {
        format!(
            "Connecting to verified source ({} across {})…",
            format_bytes(dl.total_bytes),
            human_plural(dl.total_files, "file", "files")
        )
    };
    let fill_ratio = (pct.min(100) as f32) / 100.0;

    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(quiet_value(status_line, cx))
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded_full()
                .bg(cx.theme().border)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(fill_ratio))
                        .rounded_full()
                        .bg(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark()))),
                ),
        )
}

fn model_download_button(
    id: impl Into<ElementId>,
    m: &LocalModelEntry,
    active: Option<&ActiveDownloadView>,
    long_labels: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> Button {
    let (model_id, display_name) = (m.id.clone(), m.display_name.clone());
    let is_downloading = active.is_some();
    let is_cancelling = active.is_some_and(|a| a.cancelling);
    let label = if m.installed {
        "Installed"
    } else if is_cancelling {
        "Cancelling…"
    } else if is_downloading {
        if long_labels {
            "Cancel download"
        } else {
            "Cancel"
        }
    } else if m.pinned_catalog_id.is_none() {
        "Manual import"
    } else if m.has_partials {
        if long_labels {
            "Resume download"
        } else {
            "Resume"
        }
    } else {
        "Download"
    };
    btn(
        id,
        label,
        Btn::Primary,
        m.installed || is_cancelling,
        cx.listener(move |this, _, _, cx| {
            this.handle_model_download_click(&model_id, &display_name, cx);
        }),
    )
}

fn partial_download_hint(m: &LocalModelEntry, is_downloading: bool) -> Option<String> {
    if is_downloading || m.installed || !m.has_partials || m.partial_bytes == 0 {
        return None;
    }
    let hint = if m.pinned_catalog_id.is_some() {
        "click Resume to continue SHA-256 verification"
    } else {
        "import or verify local files in Model Studio"
    };
    Some(format!(
        "Partial download on disk: {} saved ({hint}).",
        format_bytes(m.partial_bytes)
    ))
}

fn render_model_row_card(
    m: &LocalModelEntry,
    host_ram_gib: u32,
    active_download: Option<&ActiveDownloadView>,
    selected_model_id: Option<&str>,
    writable_installed: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let (model_id_select, display_name_select) = (m.id.clone(), m.display_name.clone());
    let chat_id_select = m.pinned_catalog_id.clone().unwrap_or_else(|| m.id.clone());
    let (model_id_delete, display_name_delete) = (m.id.clone(), m.display_name.clone());
    let can_delete_curated = writable_installed && m.pinned_catalog_id.is_some();
    let is_selected = selected_model_id == Some(m.id.as_str());
    let fits = host_ram_gib >= m.min_ram_gib;
    let row_active =
        active_download.filter(|a| a.matches_model(&m.id, m.pinned_catalog_id.as_deref()));
    let mut caps = Vec::new();
    if m.supports_vision {
        caps.push("Vision");
    }
    if m.supports_tools {
        caps.push("Tools");
    }
    if m.opt_in_large {
        caps.push("64 GB+ Opt-in");
    }
    if let Some(tag) = &m.highlight_tag {
        caps.push(tag.as_str());
    }
    let meta = format!(
        "{} · {:.1} GB download · {:.1} GB RAM · {} ctx · {}{}",
        m.engine,
        m.download_gb,
        m.working_memory_gb,
        format_thousands(m.context_tokens as u64),
        if fits { "Fits RAM" } else { "Exceeds host RAM" },
        if caps.is_empty() {
            String::new()
        } else {
            format!(" · {}", caps.join(" · "))
        }
    );

    card_box(format!("model-card-{}", m.id), cx)
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .flex_wrap()
                .items_start()
                .justify_between()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(160.))
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(m.display_name.clone()),
                        )
                        .child(quiet_value(meta, cx)),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1p5()
                        .when(m.installed, |el| {
                            el.child(btn(
                                format!("model-select-{}", m.id),
                                if is_selected { "Active" } else { "Select" },
                                Btn::Ghost,
                                is_selected,
                                cx.listener(move |this, _, _, cx| {
                                    let (mid, cid, dname) = (
                                        model_id_select.clone(),
                                        chat_id_select.clone(),
                                        display_name_select.clone(),
                                    );
                                    let ws_snap =
                                        this.service.workspace_request_route_change_with_id(
                                            "local",
                                            Some(&cid),
                                            &dname,
                                            false,
                                        );
                                    let locked_prompt = ws_snap
                                        .active_thread
                                        .as_deref()
                                        .and_then(|t| t.route_change_prompt.clone());
                                    this.update_local_ui(cx, |s| {
                                        if let Some(prompt) = locked_prompt {
                                            s.status_notice = Some(prompt);
                                        } else {
                                            s.selected_model_id = Some(mid);
                                            s.status_notice =
                                                Some(format!("Selected {dname} for Local Chat."));
                                        }
                                    });
                                }),
                            ))
                        })
                        .when(can_delete_curated && row_active.is_none(), |el| {
                            el.child(btn(
                                format!("model-delete-{}", m.id),
                                "Delete",
                                Btn::Danger,
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.delete_installed_local_model(
                                        &model_id_delete,
                                        &display_name_delete,
                                        cx,
                                    );
                                }),
                            ))
                        })
                        .child(model_download_button(
                            format!("model-dl-{}", m.id),
                            m,
                            row_active,
                            false,
                            cx,
                        )),
                ),
        )
        .when_some(row_active, |card, dl| {
            card.child(render_active_download_progress(dl, cx))
        })
        .when_some(
            partial_download_hint(m, row_active.is_some()),
            |card, msg| card.child(quiet_value(msg, cx)),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(end_truncate(&m.summary, 180)),
        )
        .child(render_wrapped_url_row(
            format!("model-url-{}", m.id),
            &format!(
                "Repo: {} · rev {} · {}",
                middle_truncate(&m.repo, 44),
                middle_truncate(&m.revision, 12),
                m.license
            ),
            &m.download_url,
            cx,
        ))
        .when(m.opt_in_large && !fits, |el| {
            el.child(notice_banner(
                NoticeTone::Neutral,
                format!("Opt-in large model (requires >= {} GB RAM)", m.min_ram_gib),
                Some("SSD-streamed Engram / large MoE model stays strictly opt-in.".into()),
                cx,
            ))
        })
}

#[cfg(test)]
mod tests {
    use crate::spheres::local::model_download::ModelDownloadRequest;
    use crate::spheres::local::state::local_ui_entity;
    use crate::state::CloakSphere;
    use crate::workspace::WorkspaceWindow;
    use cloak_core::models::{CatalogModelSpec, ModelFileSpec, ModelRole};
    use cloak_core::security_profile::SecurityProfile;
    use cloak_desktop_service::{DesktopService, LifecycleEvent};
    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext, Window};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use tempfile::TempDir;

    const TEST_CHUNK: &[u8] = b"cloak-desktop-live-model-download-test-payload-";
    const TEST_REPEATS: usize = 512;
    const TEST_PAYLOAD_SHA256: &str =
        "91628db8b8b53697cb7618e0cc2f3402dd1cd93b7146fa8a4478f4f573194a6c";

    fn open_test_workspace(
        cx: &mut TestAppContext,
        svc: DesktopService,
    ) -> (VisualTestContext, Entity<WorkspaceWindow>) {
        cx.update(|cx| {
            gpui_kit::init(cx);
        });
        let mut holder: Option<Entity<WorkspaceWindow>> = None;
        let window = cx.add_window(|window: &mut Window, cx| {
            let view = cx.new(|cx| WorkspaceWindow::new(svc, "models-test-win", window, cx));
            holder = Some(view.clone());
            Root::new(view, window, cx)
        });
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, cx| {
            window.render_frame(cx);
        });
        (vcx, holder.expect("view initialized"))
    }

    fn make_test_spec(id: &str, size: u64, sha256: &str) -> CatalogModelSpec {
        CatalogModelSpec {
            id: id.into(),
            manifest_name: id.into(),
            display_name: "Loopback Verified Test Model".into(),
            role: ModelRole::FastSmall,
            role_title: "Fast & small".into(),
            catalog_category: Default::default(),
            summary: "Test model".into(),
            repo: "regents/test-model".into(),
            revision: "deadbeef0123456789abcdef0123456789abcdef".into(),
            license: "mit".into(),
            declared_license: Some("mit".into()),
            engine: "llama.cpp".into(),
            is_gguf: true,
            has_mmproj: false,
            total_bytes: size,
            memory_gib: 1.0,
            context_tokens: 4096,
            files: vec![ModelFileSpec {
                path: "weights.gguf".into(),
                remote_path: "weights.gguf".into(),
                source_repo: "regents/test-model".into(),
                source_revision: "deadbeef0123456789abcdef0123456789abcdef".into(),
                size,
                sha256: sha256.into(),
            }],
            unfiltered_lora: None,
            min_engine_build: None,
            drafters: Vec::new(),
        }
    }

    fn spawn_loopback_server(
        payload: Vec<u8>,
        chunk_delay: Option<Duration>,
        hang_headers: bool,
    ) -> (String, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_bg = Arc::clone(&hits);
        let stop_bg = Arc::clone(&stop);

        std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        hits_bg.fetch_add(1, Ordering::SeqCst);
                        let body = payload.clone();
                        let stop_conn = Arc::clone(&stop_bg);
                        std::thread::spawn(move || {
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            let mut buf = [0u8; 1024];
                            let _ = stream.read(&mut buf);
                            if hang_headers {
                                while !stop_conn.load(Ordering::Relaxed) {
                                    std::thread::sleep(Duration::from_millis(20));
                                }
                                return;
                            }
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            if stream.write_all(hdr.as_bytes()).is_err() {
                                return;
                            }
                            if let Some(delay) = chunk_delay {
                                for chunk in body.chunks(256) {
                                    if stop_conn.load(Ordering::Relaxed)
                                        || stream.write_all(chunk).is_err()
                                    {
                                        return;
                                    }
                                    let _ = stream.flush();
                                    std::thread::sleep(delay);
                                }
                            } else {
                                let _ = stream.write_all(&body);
                                let _ = stream.flush();
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        (format!("http://{addr}"), hits, stop)
    }

    fn read_local_ui<R>(
        vcx: &mut VisualTestContext,
        f: impl FnOnce(&crate::spheres::local::state::LocalUiState) -> R,
    ) -> R {
        vcx.update(|_, cx| {
            let ui = local_ui_entity("models-test-win", cx);
            f(ui.read(cx))
        })
    }

    fn wait_until<F>(vcx: &mut VisualTestContext, timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut(&mut VisualTestContext) -> bool,
    {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            vcx.run_until_parked();
            if pred(vcx) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
            vcx.background_executor
                .advance_clock(Duration::from_millis(50));
        }
        vcx.run_until_parked();
        pred(vcx)
    }

    #[gpui_kit::test]
    fn model_download_click_never_fakes_success_when_blocked_or_unpinned(cx: &mut TestAppContext) {
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let (mut vcx, view) = open_test_workspace(cx, svc.clone());

        // 1. Default LocalOnly mode: clicking Download MUST block with zero active download.
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.handle_model_download_click("smollm2-360m-instruct", "SmolLM2 360M", cx);
            });
            window.render_frame(cx);
        });
        let (active_none, notice) = read_local_ui(&mut vcx, |s| {
            (s.active_download.is_none(), s.status_notice.clone())
        });
        assert!(active_none);
        let msg = notice.expect("blocked notice");
        assert!(msg.contains("Local only"));
        assert!(!msg.contains("Started verified SHA-256 download"));

        // 2. Switch to PrivateCloud and click an unpinned preview model:
        //    MUST NOT set active_download or fake a started download!
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.refresh_all_stores(cx);
                v.handle_model_download_click(
                    "unpinned-manual-preview",
                    "Unpinned Manual Preview Model",
                    cx,
                );
            });
            window.render_frame(cx);
        });
        let (active_none2, notice2) = read_local_ui(&mut vcx, |s| {
            (s.active_download.is_none(), s.status_notice.clone())
        });
        assert!(active_none2);
        let msg2 = notice2.expect("unpinned notice");
        assert!(msg2.contains("no network bytes downloaded"));
        assert!(!msg2.contains("Started verified SHA-256 download"));
    }

    #[gpui_kit::test]
    fn real_model_download_streams_verifies_sha256_and_records_installed_status(
        cx: &mut TestAppContext,
    ) {
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let (mut vcx, view) = open_test_workspace(cx, svc);

        let payload = TEST_CHUNK.repeat(TEST_REPEATS);
        let (base_url, hits, stop) = spawn_loopback_server(payload.clone(), None, false);
        let spec = make_test_spec("gpui-live-model", payload.len() as u64, TEST_PAYLOAD_SHA256);

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let models_dir = v.local_models_dir();
                let req = ModelDownloadRequest {
                    catalog_key: spec.id.clone(),
                    display_name: spec.display_name.clone(),
                    spec: spec.clone(),
                    models_dir,
                    base_url: base_url.clone(),
                    reuse_roots: Vec::new(),
                    parallel_threshold: u64::MAX,
                    security_profile: SecurityProfile::PrivateCloud,
                    offline_session_enforced: false,
                };
                v.start_model_download_request(req, cx);
            });
            window.render_frame(cx);
        });

        let finished = wait_until(&mut vcx, Duration::from_secs(5), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download.is_none()
                    && s.observed_model_statuses.contains_key("gpui-live-model")
            })
        });
        assert!(finished, "expected real download to complete cleanly");
        assert!(hits.load(Ordering::SeqCst) >= 1);

        let (installed, bytes, notice) = read_local_ui(&mut vcx, |s| {
            let st = s
                .observed_model_statuses
                .get("gpui-live-model")
                .expect("observed status");
            (st.installed, st.installed_bytes, s.status_notice.clone())
        });
        assert!(installed);
        assert_eq!(bytes, payload.len() as u64);
        let notice = notice.expect("completion notice");
        assert!(notice.contains("Installed and verified"));
        assert!(notice.contains("SHA-256 receipt rcpt-"));
        stop.store(true, Ordering::Relaxed);
    }

    #[gpui_kit::test]
    fn real_download_cancel_and_cross_sphere_policy_downgrade_teardown(cx: &mut TestAppContext) {
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let (mut vcx, view) = open_test_workspace(cx, svc.clone());

        // Case 1: Mid-stream cooperative cancel via `handle_model_download_click`.
        let payload = TEST_CHUNK.repeat(TEST_REPEATS);
        let (slow_url, _, stop_slow) =
            spawn_loopback_server(payload.clone(), Some(Duration::from_millis(15)), false);
        let spec_cancel = make_test_spec(
            "gpui-cancel-model",
            payload.len() as u64,
            TEST_PAYLOAD_SHA256,
        );

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let req = ModelDownloadRequest {
                    catalog_key: spec_cancel.id.clone(),
                    display_name: spec_cancel.display_name.clone(),
                    spec: spec_cancel.clone(),
                    models_dir: v.local_models_dir(),
                    base_url: slow_url.clone(),
                    reuse_roots: Vec::new(),
                    parallel_threshold: u64::MAX,
                    security_profile: SecurityProfile::PrivateCloud,
                    offline_session_enforced: false,
                };
                v.start_model_download_request(req, cx);
            });
            window.render_frame(cx);
        });

        let got_progress = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download
                    .as_ref()
                    .and_then(|d| d.last_progress.as_ref())
                    .is_some_and(|p| p.overall_bytes_downloaded > 0)
            })
        });
        assert!(got_progress, "expected observed bytes before cancel");

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.handle_model_download_click(
                    "gpui-cancel-model",
                    "Loopback Verified Test Model",
                    cx,
                );
            });
            window.render_frame(cx);
        });

        let cancelled = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download.is_none()
                    && s.observed_model_statuses.contains_key("gpui-cancel-model")
            })
        });
        assert!(cancelled, "expected cooperative cancel to settle cleanly");
        let (has_partials, partial_bytes, notice) = read_local_ui(&mut vcx, |s| {
            let st = s.observed_model_statuses.get("gpui-cancel-model").unwrap();
            (st.has_partials, st.partial_bytes, s.status_notice.clone())
        });
        assert!(has_partials);
        assert!(partial_bytes > 0);
        assert!(
            notice
                .as_deref()
                .is_some_and(|n| n.contains("Cancelled download for"))
        );
        stop_slow.store(true, Ordering::Relaxed);

        // Case 2: Policy downgrade to LocalOnly while viewing Settings sphere MUST immediately
        // tear down & abort an active download via live `session` observer AND refresh saved
        // partial bytes on disk into `observed_model_statuses`!
        let (slow_down_url, _, stop_slow_down) =
            spawn_loopback_server(payload.clone(), Some(Duration::from_millis(15)), false);
        let spec_hang =
            make_test_spec("gpui-hang-model", payload.len() as u64, TEST_PAYLOAD_SHA256);

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let req = ModelDownloadRequest {
                    catalog_key: spec_hang.id.clone(),
                    display_name: spec_hang.display_name.clone(),
                    spec: spec_hang.clone(),
                    models_dir: v.local_models_dir(),
                    base_url: slow_down_url.clone(),
                    reuse_roots: Vec::new(),
                    parallel_threshold: u64::MAX,
                    security_profile: SecurityProfile::PrivateCloud,
                    offline_session_enforced: false,
                };
                v.start_model_download_request(req, cx);
            });
            // Leave Local sphere for Settings while download is in flight.
            window.click("sphere-settings", cx);
            window.render_frame(cx);
        });
        assert_eq!(
            vcx.read(|cx| view.read(cx).active_sphere()),
            CloakSphere::Settings
        );

        let streamed = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download
                    .as_ref()
                    .and_then(|d| d.last_progress.as_ref())
                    .is_some_and(|p| p.overall_bytes_downloaded > 0)
            })
        });
        assert!(
            streamed,
            "expected partial bytes written before policy downgrade"
        );

        let gen_before = read_local_ui(&mut vcx, |s| s.download_gen);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::LocalOnly,
        ));
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| v.refresh_all_stores(cx));
            window.render_frame(cx);
        });

        let (active_after, gen_after, notice_after) = read_local_ui(&mut vcx, |s| {
            (
                s.active_download.is_none(),
                s.download_gen,
                s.status_notice.clone(),
            )
        });
        assert!(
            active_after,
            "policy downgrade must abort active download immediately"
        );
        assert!(
            gen_after > gen_before,
            "download_gen must advance on teardown"
        );
        assert!(
            notice_after
                .as_deref()
                .is_some_and(|n| n.contains("Privacy mode tightened"))
        );
        let partials_refreshed = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.observed_model_statuses
                    .get("gpui-hang-model")
                    .is_some_and(|st| st.has_partials && st.partial_bytes > 0)
            })
        });
        assert!(
            partials_refreshed,
            "policy downgrade must asynchronously refresh aborted model's partial bytes on disk"
        );
        stop_slow_down.store(true, Ordering::Relaxed);
    }

    #[gpui_kit::test]
    fn real_download_checksum_mismatch_and_hung_connect_cancel_watchdog(cx: &mut TestAppContext) {
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let (mut vcx, view) = open_test_workspace(cx, svc);

        // 1. Tampered payload fails SHA-256 verification honestly and leaves installed=false.
        let payload = TEST_CHUNK.repeat(TEST_REPEATS);
        let (ok_url, _, stop_ok) = spawn_loopback_server(payload.clone(), None, false);
        let bad_spec = make_test_spec("gpui-bad-sha", payload.len() as u64, &"0".repeat(64));

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let req = ModelDownloadRequest {
                    catalog_key: bad_spec.id.clone(),
                    display_name: bad_spec.display_name.clone(),
                    spec: bad_spec.clone(),
                    models_dir: v.local_models_dir(),
                    base_url: ok_url.clone(),
                    reuse_roots: Vec::new(),
                    parallel_threshold: u64::MAX,
                    security_profile: SecurityProfile::PrivateCloud,
                    offline_session_enforced: false,
                };
                v.start_model_download_request(req, cx);
            });
            window.render_frame(cx);
        });

        let failed = wait_until(&mut vcx, Duration::from_secs(5), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download.is_none()
                    && s.observed_model_statuses.contains_key("gpui-bad-sha")
            })
        });
        assert!(failed, "expected checksum mismatch to finish with Failed");
        let (installed, notice) = read_local_ui(&mut vcx, |s| {
            (
                s.observed_model_statuses["gpui-bad-sha"].installed,
                s.status_notice.clone(),
            )
        });
        assert!(!installed);
        assert!(
            notice
                .as_deref()
                .is_some_and(|n| n.contains("Download failed for"))
        );
        stop_ok.store(true, Ordering::Relaxed);

        // 2. Hung connect/headers cancel triggers 500ms watchdog abort cleanly.
        let (hang_url, hang_hits, stop_hang) = spawn_loopback_server(payload.clone(), None, true);
        let hang_spec = make_test_spec(
            "gpui-hung-cancel",
            payload.len() as u64,
            TEST_PAYLOAD_SHA256,
        );

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let req = ModelDownloadRequest {
                    catalog_key: hang_spec.id.clone(),
                    display_name: hang_spec.display_name.clone(),
                    spec: hang_spec.clone(),
                    models_dir: v.local_models_dir(),
                    base_url: hang_url.clone(),
                    reuse_roots: Vec::new(),
                    parallel_threshold: u64::MAX,
                    security_profile: SecurityProfile::PrivateCloud,
                    offline_session_enforced: false,
                };
                v.start_model_download_request(req, cx);
            });
            window.render_frame(cx);
        });
        assert!(wait_until(&mut vcx, Duration::from_secs(2), |_| {
            hang_hits.load(Ordering::SeqCst) >= 1
        }));

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.handle_model_download_click(
                    "gpui-hung-cancel",
                    "Loopback Verified Test Model",
                    cx,
                );
            });
            window.render_frame(cx);
        });
        // Advance GPUI simulated test clock past the 500ms cancel grace watchdog.
        vcx.background_executor
            .advance_clock(Duration::from_millis(600));
        let watchdog_cancelled = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download.is_none()
                    && s.observed_model_statuses.contains_key("gpui-hung-cancel")
            })
        });
        assert!(
            watchdog_cancelled,
            "expected 500ms cancel watchdog to abort hung task"
        );
        let notice2 = read_local_ui(&mut vcx, |s| s.status_notice.clone());
        assert!(
            notice2
                .as_deref()
                .is_some_and(|n| n.contains("Cancelled download for"))
        );
        stop_hang.store(true, Ordering::Relaxed);
    }

    #[gpui_kit::test]
    fn unpinned_manual_import_in_local_only_never_prompts_privacy_downgrade(
        cx: &mut TestAppContext,
    ) {
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let (mut vcx, view) = open_test_workspace(cx, svc);

        // Default profile is LocalOnly. Clicking an unpinned manual-import model MUST NOT tell
        // the user to switch to PrivateCloud (since it can't be downloaded directly there either).
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.handle_model_download_click(
                    "unpinned-manual-preview",
                    "Unpinned Manual Preview Model",
                    cx,
                );
            });
            window.render_frame(cx);
        });
        let (blocked_label, active_none, notice) = read_local_ui(&mut vcx, |s| {
            (
                s.blocked_download_label.clone(),
                s.active_download.is_none(),
                s.status_notice.clone(),
            )
        });
        assert!(active_none);
        assert!(
            blocked_label.is_none(),
            "unpinned manual-import click must not set blocked_download_label"
        );
        let msg = notice.expect("manual-import notice");
        assert!(msg.contains("no network bytes downloaded"));
        assert!(!msg.contains("Switch to Private cloud"));
    }

    #[gpui_kit::test]
    fn model_a_to_b_switch_preserves_a_partials_fences_gen_and_clears_deleted_models(
        cx: &mut TestAppContext,
    ) {
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let (mut vcx, view) = open_test_workspace(cx, svc);

        let payload = TEST_CHUNK.repeat(TEST_REPEATS);
        let (slow_url, _, stop_slow) =
            spawn_loopback_server(payload.clone(), Some(Duration::from_millis(15)), false);
        let (fast_url, _, stop_fast) = spawn_loopback_server(payload.clone(), None, false);
        let spec_a = make_test_spec("gpui-switch-a", payload.len() as u64, TEST_PAYLOAD_SHA256);
        let mut spec_b = make_test_spec("gpui-switch-b", payload.len() as u64, TEST_PAYLOAD_SHA256);
        spec_b.display_name = "Loopback Model B".into();

        // Start Model A and wait for live partial bytes on disk.
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.start_model_download_request(
                    ModelDownloadRequest {
                        catalog_key: spec_a.id.clone(),
                        display_name: spec_a.display_name.clone(),
                        spec: spec_a.clone(),
                        models_dir: v.local_models_dir(),
                        base_url: slow_url.clone(),
                        reuse_roots: Vec::new(),
                        parallel_threshold: u64::MAX,
                        security_profile: SecurityProfile::PrivateCloud,
                        offline_session_enforced: false,
                    },
                    cx,
                );
            });
            window.render_frame(cx);
        });
        assert!(wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download
                    .as_ref()
                    .and_then(|d| d.last_progress.as_ref())
                    .is_some_and(|p| p.overall_bytes_downloaded > 0)
            })
        }));
        let gen_a = read_local_ui(&mut vcx, |s| s.download_gen);

        // Immediately switch mid-stream to Model B: Model A must abort cleanly, its partial bytes
        // must be recorded in `observed_model_statuses`, and Model B must complete verified!
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.start_model_download_request(
                    ModelDownloadRequest {
                        catalog_key: spec_b.id.clone(),
                        display_name: spec_b.display_name.clone(),
                        spec: spec_b.clone(),
                        models_dir: v.local_models_dir(),
                        base_url: fast_url.clone(),
                        reuse_roots: Vec::new(),
                        parallel_threshold: u64::MAX,
                        security_profile: SecurityProfile::PrivateCloud,
                        offline_session_enforced: false,
                    },
                    cx,
                );
            });
            window.render_frame(cx);
        });

        let settled = wait_until(&mut vcx, Duration::from_secs(5), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download.is_none()
                    && s.observed_model_statuses
                        .get("gpui-switch-b")
                        .is_some_and(|st| st.installed)
                    && s.observed_model_statuses
                        .get("gpui-switch-a")
                        .is_some_and(|st| st.has_partials && st.partial_bytes > 0)
            })
        });
        assert!(
            settled,
            "switching A -> B must finish B and keep A's real partial bytes visible"
        );
        let gen_b = read_local_ui(&mut vcx, |s| s.download_gen);
        assert!(gen_b > gen_a);
        stop_slow.store(true, Ordering::Relaxed);
        stop_fast.store(true, Ordering::Relaxed);

        // Externally deleting Model B and calling `refresh_local_models_disk_status` MUST remove
        // the stale installed entry from `observed_model_statuses`.
        let model_b_dir = vcx.read(|cx| view.read(cx).local_models_dir().join("gpui-switch-b"));
        std::fs::remove_dir_all(&model_b_dir).expect("delete model B externally");
        vcx.update(|_, cx| {
            view.update(cx, |v, cx| v.refresh_local_models_disk_status(cx));
        });
        let cleared = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                !s.observed_model_statuses.contains_key("gpui-switch-b")
            })
        });
        assert!(
            cleared,
            "disk refresh must clear externally deleted models instead of keeping stale installed=true"
        );
    }

    #[gpui_kit::test]
    fn window_close_synchronously_aborts_hung_download_and_clears_global_state(
        cx: &mut TestAppContext,
    ) {
        use crate::spheres::local::state::LocalWorkspaceGlobal;

        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let (mut vcx, view) = open_test_workspace(cx, svc);

        // Navigate into Local sphere so `ensure_local_inputs` binds `on_window_closed`.
        vcx.update(|window, cx| {
            window.click("sphere-local", cx);
            window.render_frame(cx);
        });

        let payload = TEST_CHUNK.repeat(TEST_REPEATS);
        let (hang_url, hang_hits, stop_hang) = spawn_loopback_server(payload.clone(), None, true);
        let spec_hang = make_test_spec(
            "gpui-window-close",
            payload.len() as u64,
            TEST_PAYLOAD_SHA256,
        );

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.start_model_download_request(
                    ModelDownloadRequest {
                        catalog_key: spec_hang.id.clone(),
                        display_name: spec_hang.display_name.clone(),
                        spec: spec_hang.clone(),
                        models_dir: v.local_models_dir(),
                        base_url: hang_url.clone(),
                        reuse_roots: Vec::new(),
                        parallel_threshold: u64::MAX,
                        security_profile: SecurityProfile::PrivateCloud,
                        offline_session_enforced: false,
                    },
                    cx,
                );
            });
            window.render_frame(cx);
        });
        assert!(wait_until(&mut vcx, Duration::from_secs(2), |_| {
            hang_hits.load(Ordering::SeqCst) >= 1
        }));

        // Close the window while the hung HTTP download is in flight.
        vcx.update(|window, _| {
            window.remove_window();
        });
        vcx.run_until_parked();

        // Global state for the closed window must be pruned cleanly (with active_download aborted).
        let still_registered = cx.read(|cx| {
            cx.has_global::<LocalWorkspaceGlobal>()
                && cx
                    .global::<LocalWorkspaceGlobal>()
                    .windows
                    .contains_key("models-test-win")
        });
        assert!(
            !still_registered,
            "on_window_closed must prune LocalUiState and abort its active download"
        );
        stop_hang.store(true, Ordering::Relaxed);
    }

    #[gpui_kit::test]
    fn unexpected_worker_disconnect_clears_active_download_and_cancelled_notice_handles_installed_and_multifile(
        cx: &mut TestAppContext,
    ) {
        use super::format_cancelled_download_notice;
        use cloak_core::models::InstalledModelStatus;

        // 1. Verify `format_cancelled_download_notice` never lies when installed or multi-file saved.
        let spec = make_test_spec("notice-check", 2048, TEST_PAYLOAD_SHA256);
        let installed_status = InstalledModelStatus {
            spec: spec.clone(),
            installed: true,
            installed_bytes: 2048,
            partial_bytes: 0,
            has_partials: false,
            weights_path: None,
            mmproj_path: None,
            unfiltered: None,
        };
        let msg_inst = format_cancelled_download_notice("Demo Model", &installed_status);
        assert!(msg_inst.contains("already completed and verified on disk"));
        assert!(!msg_inst.contains("No partial bytes retained"));

        let multifile_between = InstalledModelStatus {
            spec: spec.clone(),
            installed: false,
            installed_bytes: 1024,
            partial_bytes: 0,
            has_partials: false,
            weights_path: None,
            mmproj_path: None,
            unfiltered: None,
        };
        let msg_multi = format_cancelled_download_notice("Demo Model", &multifile_between);
        assert!(msg_multi.contains("Saved 1.0 KB on disk for resume"));

        // 2. Verify level-triggered policy teardown even if `last_online_allowed == false` and
        //    `last_policy_epoch == 0` (init lag regression check), AND unexpected channel disconnect
        //    recovery when a worker task aborts without bumping `download_gen`.
        let dir = TempDir::new().unwrap();
        let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let (mut vcx, view) = open_test_workspace(cx, svc);

        let payload = TEST_CHUNK.repeat(TEST_REPEATS);
        let (hang_url, hang_hits, stop_hang) = spawn_loopback_server(payload.clone(), None, true);
        let spec_disc =
            make_test_spec("gpui-disconnect", payload.len() as u64, TEST_PAYLOAD_SHA256);

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.start_model_download_request(
                    ModelDownloadRequest {
                        catalog_key: spec_disc.id.clone(),
                        display_name: spec_disc.display_name.clone(),
                        spec: spec_disc.clone(),
                        models_dir: v.local_models_dir(),
                        base_url: hang_url.clone(),
                        reuse_roots: Vec::new(),
                        parallel_threshold: u64::MAX,
                        security_profile: SecurityProfile::PrivateCloud,
                        offline_session_enforced: false,
                    },
                    cx,
                );
            });
            window.render_frame(cx);
        });
        assert!(wait_until(&mut vcx, Duration::from_secs(2), |_| {
            hang_hits.load(Ordering::SeqCst) >= 1
        }));

        // Simulate unexpected Tokio worker abort WITHOUT bumping `download_gen` or clearing
        // `active_download`: GPUI poller must observe channel close and clear `active_download`!
        vcx.update(|_, cx| {
            let ui = local_ui_entity("models-test-win", cx);
            ui.update(cx, |s, _| {
                if let Some(dl) = s.active_download.as_mut() {
                    dl.cancel_and_abort();
                }
            });
        });
        let recovered = wait_until(&mut vcx, Duration::from_secs(3), |vcx| {
            read_local_ui(vcx, |s| {
                s.active_download.is_none()
                    && s.status_notice
                        .as_deref()
                        .is_some_and(|n| n.contains("stopped unexpectedly"))
            })
        });
        assert!(
            recovered,
            "unexpected channel close must clear active_download instead of sticking forever"
        );

        // Now verify level-triggered `enforce_policy_teardown` with default init values (epoch=0,
        // last_online_allowed=false) still aborts any active download when policy is LocalOnly!
        vcx.update(|_, cx| {
            let ui = local_ui_entity("models-test-win", cx);
            view.update(cx, |v, cx| {
                v.start_model_download_request(
                    ModelDownloadRequest {
                        catalog_key: spec_disc.id.clone(),
                        display_name: spec_disc.display_name.clone(),
                        spec: spec_disc.clone(),
                        models_dir: v.local_models_dir(),
                        base_url: hang_url.clone(),
                        reuse_roots: Vec::new(),
                        parallel_threshold: u64::MAX,
                        security_profile: SecurityProfile::PrivateCloud,
                        offline_session_enforced: false,
                    },
                    cx,
                );
            });
            let aborted = ui.update(cx, |s, _| {
                s.last_online_allowed = false;
                s.last_policy_epoch = 0;
                s.enforce_policy_teardown(0, SecurityProfile::LocalOnly, false)
            });
            assert!(
                aborted.is_some(),
                "level-triggered teardown must abort active_download even when last_online_allowed=false and epoch unchanged"
            );
            assert!(ui.read(cx).active_download.is_none());
        });
        stop_hang.store(true, Ordering::Relaxed);
    }
}
