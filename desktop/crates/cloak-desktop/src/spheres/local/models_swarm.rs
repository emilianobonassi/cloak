//! Pillar 1 (`Models` + `Benchmarks`) and Pillar 2 (`Swarm · OpenFace 10x Hub`) renderers.

use crate::spheres::local::break_ui::{apply_models_break_ui, swarm_rows_for_mode};
use crate::spheres::local::catalog::{
    LocalModelEntry, ModelCategoryTab, append_adopted_local_models, build_local_model_catalog,
    detect_host_hardware, inspect_kv_cache_readonly,
};
use crate::spheres::local::content_tools::{read_input_trimmed, ws_cb};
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
use crate::spheres::local::state::{
    LocalUiState, StudioTaskAbort, StudioToolTab, SwarmTransportMode, local_ui_entity,
};
use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use cloak_core::local_models_studio::{
    CompatibilityVerdict, HfInspectConfig, HfMlxInspection, HfRepoInspection, HfSearchResponse,
    ModelArtifact, inspect_hf_gguf_repo, inspect_hf_mlx_repo, is_apple_silicon_host,
    normalize_hf_repo_id, search_hf_gguf_repos, search_hf_mlx_repos,
};
use cloak_core::models::{
    CatalogModelSpec, default_models_dir, detect_system_memory_gib, inspect_model_on_disk,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::default_data_dir;
use cloak_desktop_service::domains::model_share::{
    AdoptedSwarmModel, CommittedInstallRecord, CrossSeedMatchedFile, CrossSeedScanResult,
    DownloadTransportMode, HfCacheExportResult, LiveTransferStatus, OllamaExportResult,
    OpenFaceBrowseQuery, OpenFaceBrowseRow, OpenFaceSelection, PirateFaceHomeResponse,
    ShareRuntimeSnapshot, SwarmOpenFaceStartInput, SwarmPirateFaceStartInput, SwarmSeedStartInput,
    WeightDedupeReport, WorkerSandboxPosture, available_volume_bytes, is_active_transfer_phase,
    sandbox_posture_short_label,
};
use cloak_desktop_service::{
    KvCacheMode, KvCacheRuntimeSnapshot, LocalInferencePolicy, LocalSpeculativeStrategy,
    PersistedImportedModel,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_group, action_row, banner, btn,
    btn_pair, card_box, choice_btn, col, end_truncate, format_bytes, format_thousands,
    grouped_rows, human_plural, input_bar, kv_sub, labeled_checkbox, metrics_rows, middle_truncate,
    page_header, pick, progress_bar, quiet_value, row_sub, row_wrap, section_card,
    section_heading_sm, section_sub, selectable_mono, v_btn, v_ghost, wrap_bar,
};
use gpui_kit::component::{ActiveTheme as _, button::Button, h_flex, input::Input, v_flex};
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

#[derive(Clone, Copy)]
#[repr(usize)]
enum SwarmGen {
    Snapshot = 0,
    SnapshotSync = 1,
    PirateFace = 2,
    Search = 3,
    Action = 4,
    Dedupe = 5,
    CrossSeed = 6,
    Export = 7,
    Adopt = 8,
    Poll = 9,
    PolicySync = 10,
}

/// Per-window live Swarm runtime state stored outside `LocalUiState` (`state.rs` stays untouched).
/// All disk/network reads populate this entity off-thread under independent generation tokens.
#[derive(Default)]
struct SwarmUiState {
    bound_window_id: Option<WindowId>,
    _window_close_sub: Option<Subscription>,
    initialized: bool,
    was_visible: bool,
    gens: [u64; 11],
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

impl SwarmUiState {
    fn bump(&mut self, slot: SwarmGen) -> u64 {
        let cell = &mut self.gens[slot as usize];
        *cell = cell.saturating_add(1);
        *cell
    }

    fn is_gen(&self, slot: SwarmGen, expected: u64) -> bool {
        self.gens[slot as usize] == expected
    }

    fn enforce_policy_teardown(
        &mut self,
        policy_epoch: u64,
        profile: SecurityProfile,
        offline_enforced: bool,
        locked: bool,
    ) -> SwarmTeardownEffect {
        let online_ok = !locked && direct_downloads_allowed(profile, offline_enforced);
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
            for slot in [
                SwarmGen::Action,
                SwarmGen::SnapshotSync,
                SwarmGen::PirateFace,
            ] {
                self.bump(slot);
            }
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
        for g in &mut self.gens {
            *g = g.saturating_add(1);
        }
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
        let break_mode = self.break_ui_mode(cx);
        let ui = ui_ent.read(cx);
        let (narrow_320, active_cat, active_studio) =
            (ui.narrow_320_preview, ui.model_category, ui.studio_tab);
        let blocked_label = ui.blocked_download_label.clone();
        let return_link = ui.return_deep_link;
        let active_dl = ui.active_download.as_ref().map(ActiveModelDownload::view);
        let observed_models = ui.observed_model_statuses.clone();
        let selected_model = ui.selected_model_id.clone();
        let models_scroll = ui.models_scroll.clone();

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
                        pick(online_ok, "Direct HTTPS downloads enabled", "Zero external egress"),
                        if online_ok {
                            PrivacyBadgeTone::PrivateCloud
                        } else {
                            PrivacyBadgeTone::LocalOnly
                        },
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when_some(return_link, |el, (ret_label, ret_url)| {
                el.child(render_models_return_bar(ret_label, ret_url, cx))
            })
            .when_some(recommended, |el, rec| {
                el.child(render_recommended_model_card(
                    RecommendedModelCtx {
                        rec: &rec,
                        host_ram_gib: hw.ram_gib,
                        active_dl: active_dl.as_ref(),
                        online_ok,
                        blocked_label: blocked_label.as_deref(),
                        profile: sess.security_profile,
                        offline_enforced: sess.offline_session_enforced,
                    },
                    cx,
                ))
            })
            .child(
                col()
                    .child(
                        wrap_bar()
                            .id("local-models-category-tabs")
                            .gap_1p5()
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
                let obs_c = Arc::new(observed_models);
                let sel_c = selected_model;
                let hw_ram = hw.ram_gib;
                render_virtual_rows(
                    "models-virtual-list",
                    row_count,
                    if narrow_320 { 384.0 } else { 280.0 },
                    380.0,
                    &models_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        render_model_card_for(
                            &rows[ix],
                            &obs_c,
                            hw_ram,
                            active_dl_c.as_ref().as_ref(),
                            sel_c.as_deref(),
                            cx,
                        )
                    },
                )
                .into_any_element()
            } else {
                col()
                    .children(cat_models.iter().map(|m| {
                        render_model_card_for(
                            m,
                            &observed_models,
                            hw.ram_gib,
                            active_dl.as_ref(),
                            selected_model.as_deref(),
                            cx,
                        )
                    }))
                    .into_any_element()
            })
            .child(section_sub(
                "Model Studio, KV Cache & Local Engines",
                "Inspect local GGUF/HF repos, fine-tune LoRA adapters, shred KV cache, manage \
                 Apple Silicon MLX runtimes, or scan loopback servers.",
                cx,
            ))
            .child(
                wrap_bar()
                    .id("local-models-studio-tabs")
                    .gap_1p5()
                    .children(StudioToolTab::ALL.iter().copied().map(|tab| {
                        choice_btn(
                            tab.id(),
                            tab.label(),
                            tab == active_studio,
                            cx.listener(move |this, _, _, cx| {
                                this.select_models_studio_tab(tab, cx);
                            }),
                        )
                    })),
            )
            .child(self.render_models_studio_tab_body(active_studio, online_ok, cx))
    }

    fn render_models_studio_tab_body(
        &self,
        active_studio: StudioToolTab,
        online_ok: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sess = self.session.read(cx).clone();
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let (kv_sealed, kv_entries, kv_bytes, kv_snap, kv_busy) = (
            ui.kv_cache_sealed,
            ui.kv_cache_entries,
            ui.kv_cache_bytes,
            ui.kv_cache_snapshot.clone(),
            ui.kv_cache_busy,
        );
        let (staged_decision, thinking_budget, rep_guard, spec_mode, lora_unfiltered) = (
            ui.staged_decision_enabled,
            ui.thinking_budget_tokens,
            ui.repetition_guard_enabled,
            ui.speculative_mode,
            ui.lora_unfiltered_enabled,
        );
        let nemotron_installed = ui
            .observed_model_statuses
            .values()
            .any(|st| st.installed && st.spec.id.to_ascii_lowercase().contains("nemotron"));

        if active_studio == StudioToolTab::StudioInspector {
            return self.render_studio_inspector_panel(online_ok, &sess, cx);
        }
        if active_studio == StudioToolTab::LocalServers {
            return self.render_local_engines_panel(cx);
        }

        let (gid, rows): (&'static str, Vec<AnyElement>) = match active_studio {
            StudioToolTab::StudioInspector => unreachable!(),
            StudioToolTab::LoraSpeculative => (
                "studio-lora-spec-group",
                vec![
                    row_sub(
                        "Unfiltered LoRA Adapter (Backend-Dependent · Next Load)",
                        format!(
                            "Status: {} · Saved on DesktopService local inference policy. Requires \
                             an installed pinned LoRA adapter and engine restart to apply (no live \
                             weight splice).",
                            pick(lora_unfiltered, "Enabled for next load", "Disabled")
                        ),
                        act_btn(
                            "studio-lora-unfiltered-toggle",
                            pick(lora_unfiltered, "Disable LoRA Pref", "Enable LoRA Pref"),
                            if lora_unfiltered {
                                Btn::Primary
                            } else {
                                Btn::Ghost
                            },
                            cx.listener(move |this, _, _, cx| {
                                let next = !lora_unfiltered;
                                this.update_inference_policy_async(
                                    move |p| p.lora_unfiltered_enabled = next,
                                    pick(
                                        next,
                                        "Saved Unfiltered LoRA preference (backend-dependent; applies on next model load).",
                                        "Disabled Unfiltered LoRA preference in local inference policy.",
                                    ),
                                    cx,
                                );
                            }),
                        ),
                        cx,
                    ),
                    row_sub(
                        "Speculative Decoding & Draft Pairing (Backend-Dependent)",
                        format!(
                            "Stored preference: {spec_mode} · Saved to local-inference-policy.json. \
                             Only activates when a tokenizer-matched draft head is loaded at next server start."
                        ),
                        wrap_bar().gap_1().children(
                            [
                                ("DFlash 2 / MTP", LocalSpeculativeStrategy::DflashMtp),
                                ("External Draft", LocalSpeculativeStrategy::ExternalDraft),
                                ("Off", LocalSpeculativeStrategy::Off),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(ix, (lbl, strat))| {
                                choice_btn(
                                    format!("spec-mode-{ix}"),
                                    lbl,
                                    spec_mode == lbl,
                                    cx.listener(move |this, _, _, cx| {
                                        this.update_inference_policy_async(
                                            move |p| p.speculative_mode = strat,
                                            format!(
                                                "Saved speculative decoding preference '{lbl}' \
                                                 (backend-dependent; applies at next server start with a compatible draft head)."
                                            ),
                                            cx,
                                        );
                                    }),
                                )
                            }),
                        ),
                        cx,
                    ),
                ],
            ),
            StudioToolTab::KvCache => {
                let req_sealed = kv_snap
                    .as_ref()
                    .map_or(kv_sealed, |s| s.requested_sealed_persist);
                let active_mode = kv_snap
                    .as_ref()
                    .map_or(KvCacheMode::Ephemeral, |s| s.active_mode);
                let live_entries = kv_snap.as_ref().map_or(kv_entries, |s| s.entry_count);
                let live_bytes = kv_snap.as_ref().map_or(kv_bytes, |s| s.used_bytes);
                let key_gen = kv_snap
                    .as_ref()
                    .map_or(1, |s| s.session_key_generation);
                let shredding = kv_busy || kv_snap.as_ref().is_some_and(|s| s.shred_in_flight);
                let last_err = kv_snap.as_ref().and_then(|s| s.last_error.clone());
                let pending_sealed_activation = req_sealed && active_mode == KvCacheMode::Ephemeral;
                let mode_detail = if pending_sealed_activation {
                    "Requested: Sealed · Active: Ephemeral (sealed key not yet activated in this \
                     session)"
                        .to_owned()
                } else {
                    format!(
                        "Active: {} · Requested: {}",
                        active_mode.label(),
                        pick(req_sealed, "Sealed", "Ephemeral")
                    )
                };
                let kv_controls = row_wrap()
                    .when(pending_sealed_activation, |bar| {
                        bar.child(btn(
                            "kv-cache-activate-sealed",
                            pick(shredding, "Working…", "Activate Sealed Key"),
                            Btn::Primary,
                            shredding || sess.locked,
                            cx.listener(|this, _, _, cx| {
                                this.trigger_kv_cache_mode_toggle(true, cx);
                            }),
                        ))
                    })
                    .child(btn(
                        "kv-cache-toggle-persist",
                        pick(
                            shredding,
                            "Working…",
                            pick(req_sealed, "Switch to Ephemeral", "Persist (Sealed)"),
                        ),
                        Btn::Ghost,
                        shredding || sess.locked,
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_kv_cache_mode_toggle(!req_sealed, cx);
                        }),
                    ))
                    .child(btn(
                        "kv-cache-shred-all",
                        pick(shredding, "Shredding…", "Shred KV Cache"),
                        Btn::Danger,
                        sess.locked
                            || shredding
                            || (live_entries == 0
                                && live_bytes == 0
                                && active_mode == KvCacheMode::Ephemeral
                                && !req_sealed),
                        cx.listener(|this, _, _, cx| {
                            this.trigger_kv_cache_shred_async(cx);
                        }),
                    ));
                let mut kv_rows = vec![row_sub(
                    "Encrypted KV Prefix Cache (XChaCha20-Poly1305)",
                    format!(
                        "{mode_detail} · Key gen {key_gen} · {} cached ({} / 2.0 GB LRU cap) · \
                         HMAC-SHA256 filenames.",
                        human_plural(live_entries, "prefix", "prefixes"),
                        format_bytes(live_bytes)
                    ),
                    kv_controls,
                    cx,
                )];
                if let Some(err) = last_err {
                    kv_rows.push(
                        kv_sub(
                            "Last KV Cache Runtime Error",
                            err,
                            "Action needed",
                            cx,
                        ),
                    );
                }
                ("studio-kv-cache-group", kv_rows)
            }
            StudioToolTab::PowerTools => (
                "studio-power-tools-group",
                vec![
                    row_sub(
                        "Thinking Budget Cap (DesktopService Request Policy)",
                        format!(
                            "Saved policy: {} · Persisted to local-inference-policy.json and \
                             exposed via DesktopService::apply_local_inference_request_policy for \
                             cloak-door / local chat runtime callers (model adherence depends on \
                             local backend).",
                            if thinking_budget == 0 {
                                "Off (0 tokens)".into()
                            } else {
                                cloak_ui_kit::human_plural(
                                    thinking_budget as usize,
                                    "token",
                                    "tokens",
                                )
                            }
                        ),
                        wrap_bar().gap_1().children(
                            [(0u32, "Off"), (1024, "1024"), (2048, "2048"), (4096, "4096")]
                                .into_iter()
                                .enumerate()
                                .map(|(ix, (cap, lbl))| {
                                    choice_btn(
                                        format!("think-cap-{ix}"),
                                        lbl,
                                        thinking_budget == cap,
                                        cx.listener(move |this, _, _, cx| {
                                            this.update_inference_policy_async(
                                                move |p| p.thinking_budget_tokens = cap,
                                                format!(
                                                    "Saved thinking budget cap ({lbl}) on DesktopService local inference policy."
                                                ),
                                                cx,
                                            );
                                        }),
                                    )
                                }),
                        ),
                        cx,
                    ),
                    row_sub(
                        "Repetition-Loop Circuit Breaker (DesktopService Post-Response Policy)",
                        format!(
                            "Saved policy: {} · Persisted to local-inference-policy.json and \
                             exposed via DesktopService::guard_local_completion_text / \
                             guard_local_completion_json for local chat runtime callers.",
                            pick(rep_guard, "Enabled", "Disabled")
                        ),
                        act_btn(
                            "power-repetition-guard",
                            pick(rep_guard, "Disable Guard", "Enable Guard"),
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                let next = !rep_guard;
                                this.update_inference_policy_async(
                                    move |p| p.repetition_guard_enabled = next,
                                    pick(
                                        next,
                                        "Saved Repetition-Loop Circuit Breaker (enabled) on DesktopService local inference policy.",
                                        "Saved Repetition-Loop Circuit Breaker (disabled) on DesktopService local inference policy.",
                                    ),
                                    cx,
                                );
                            }),
                        ),
                        cx,
                    ),
                ],
            ),
            StudioToolTab::StagedDecision => (
                "studio-staged-decision-group",
                vec![row_sub(
                    "Staged Decision Model (NVIDIA Nemotron-3.5-Decision-8B-NVFP4 · Backend-Dependent)",
                    if nemotron_installed {
                        "Weights detected on disk. Stored preference is enabled for staged local \
                         triage when a compatible local runner loads this model."
                    } else {
                        "Not installed on disk (preference only — no staged decision model is \
                         running until Nemotron-3.5-Decision-8B is installed)."
                    },
                    act_btn(
                        "staged-decision-toggle",
                        pick(staged_decision, "Disable Preference", "Enable Preference"),
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            let next = !staged_decision;
                            let note = if next && !nemotron_installed {
                                "Saved Staged Decision preference (inactive until Nemotron-3.5-Decision-8B is installed)."
                            } else if next {
                                "Saved Staged Decision preference (applies when staged runner is active)."
                            } else {
                                "Disabled Staged Decision preference in local inference policy."
                            };
                            this.update_inference_policy_async(
                                move |p| p.staged_decision_enabled = next,
                                note,
                                cx,
                            );
                        }),
                    ),
                    cx,
                )],
            ),
            StudioToolTab::LocalServers => unreachable!(),
        };
        let group = grouped_rows(gid, rows, cx);
        if active_studio == StudioToolTab::LoraSpeculative {
            col()
                .child(group)
                .child(self.render_lora_studio_panel(cx))
                .into_any_element()
        } else {
            group.into_any_element()
        }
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
                sess.locked,
            );
            (need_refresh, effect)
        });
        if need_refresh {
            self.refresh_swarm_runtime_async(cx);
        }
        if policy_effect.sync_backend {
            self.sync_swarm_policy_and_refresh_async(policy_effect.downgraded_active, cx);
        }

        let break_mode = self.break_ui_mode(cx);
        let ui = ui_ent.read(cx);
        let (narrow_320, transport, seeding_on, upload_kib, cow_cross_seed) = (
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
        if break_mode == BreakUiMode::Normal
            && swarm_ent.read(cx).initialized
            && swarm_ent.read(cx).last_search_query != query
        {
            self.search_swarm_offline_catalog_async(query.clone(), cx);
        }

        let sw = swarm_ent.read(cx);
        let (runtime_snap, posture, offline_rows, offline_total, pirateface_home) = (
            sw.runtime_snapshot.clone(),
            sw.sandbox_posture.clone(),
            sw.offline_rows.clone(),
            sw.offline_total,
            sw.pirateface_home.clone(),
        );
        let (pending_p2p, syncing_snapshot, fetching_pirateface, running_dedupe) = (
            sw.pending_p2p_target.clone(),
            sw.syncing_snapshot,
            sw.fetching_pirateface,
            sw.running_dedupe,
        );
        let (running_cross_seed, running_export, running_adopt_id) = (
            sw.running_cross_seed,
            sw.running_export,
            sw.running_adopt_id.clone(),
        );
        let reports = SwarmReportsSnapshot {
            dedupe: sw.last_dedupe_report.clone(),
            cross_seed: sw.last_cross_seed_report.clone(),
            hf_export: sw.last_hf_export.clone(),
            ollama_export: sw.last_ollama_export.clone(),
            adopted: sw.last_adopted.clone(),
        };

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
                    "Verify Ed25519-witnessed snapshots locally, download via 8x \
                     parallel HTTPS or confined P2P, adopt bundles into Chat, and \
                     deduplicate weights."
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
                        format!(
                            "{} active",
                            human_plural(active_transfer_count, "transfer", "transfers")
                        ),
                    ),
                    (
                        "Upload Cap",
                        format!("{upload_kib} KiB/s"),
                        if active_seed_count > 0 {
                            format!(
                                "{} active",
                                human_plural(active_seed_count, "seed", "seeds")
                            )
                        } else {
                            pick(seeding_on, "Opt-in armed", "Seeding off").into()
                        },
                    ),
                ],
                cx,
            ))
            .child(self.render_swarm_controls_group(
                SwarmControlsState {
                    online_ok,
                    posture_p2p_allowed,
                    transport,
                    seeding_on,
                    cow_cross_seed,
                    syncing_snapshot,
                    fetching_pirateface,
                    running_dedupe,
                    running_cross_seed,
                },
                cx,
            ))
            .when_some(pending_p2p, |el, target| {
                el.child(render_swarm_p2p_confirm_card(
                    target,
                    online_ok,
                    posture_p2p_allowed,
                    cx,
                ))
            })
            .child(render_swarm_reports_and_transfers(
                reports,
                &live_transfers,
                active_transfer_count,
                cow_cross_seed,
                running_dedupe,
                running_cross_seed,
                cx,
            ))
            .when(
                break_mode == BreakUiMode::Normal && !committed_installs.is_empty(),
                |el| {
                    let rows: Vec<_> = committed_installs
                        .iter()
                        .map(|inst| {
                            render_committed_install_row(
                                inst,
                                CommittedInstallRowFlags {
                                    seed_block: seed_blocks.get(&inst.install_id).copied(),
                                    online_ok,
                                    posture_p2p_allowed,
                                    seeding_on,
                                    adopting: running_adopt_id.as_deref()
                                        == Some(inst.install_id.as_str()),
                                    running_export,
                                },
                                cx,
                            )
                            .into_any_element()
                        })
                        .collect();
                    el.child(action_group(
                        "swarm-committed-installs-group",
                        "Committed Verified Swarm Bundles",
                        Some(
                            "SHA-256 verified installs ready to adopt into Local Chat, \
                         export to HF/Ollama, or seed when permitted."
                                .into(),
                        ),
                        rows,
                        cx,
                    ))
                },
            )
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then_some(pirateface_home)
                    .flatten(),
                |el, pf| {
                    el.child(render_swarm_pirateface_section(
                        pf,
                        transport,
                        online_ok,
                        posture_p2p_allowed,
                        cx,
                    ))
                },
            )
            .when_some(filter_input, |el, inp| {
                el.child(Input::new(&inp).id("swarm-catalog-search").w_full())
            })
            .child(render_swarm_catalog_section(
                SwarmCatalogCtx {
                    break_mode,
                    narrow_320,
                    transport,
                    online_ok,
                    posture_p2p_allowed,
                    filtered_real,
                    filtered_stress,
                    swarm_scroll: &swarm_scroll,
                },
                cx,
            ))
    }

    fn render_swarm_controls_group(
        &self,
        st: SwarmControlsState,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        grouped_rows(
            "swarm-transport-group",
            [
                self.local_choice_row(
                    "Transfer Transport",
                    pick(
                        st.posture_p2p_allowed,
                        "8x HTTPS is default; Confined P2P requires explicit IP-disclosure consent inside OS confinement.",
                        "8x HTTPS is active; Confined P2P stays disabled until OS worker confinement is available.",
                    ),
                    (
                        "swarm-transport",
                        &[
                            (SwarmTransportMode::ParallelHttps8x, "8x Parallel HTTPS"),
                            (SwarmTransportMode::ConfinedP2p, "Confined P2P"),
                        ],
                        st.transport,
                    ),
                    |s, m| s.swarm_transport = m,
                    cx,
                ),
                row_sub(
                    "Confined P2P Seeding & Upload Limit",
                    "Seeding is off by default, requires permissive redistribution \
                     rights, and stops immediately on Local only or Offline Session.",
                    row_wrap()
                        .gap_2()
                        .child(labeled_checkbox(
                            "swarm-seeding-toggle",
                            "Allow seeding",
                            st.seeding_on,
                            !st.online_ok || !st.posture_p2p_allowed,
                            cx.listener(|this, checked, _, cx| {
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
                            }),
                        ))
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
                                    s.swarm_upload_kib_s = (s.swarm_upload_kib_s + 256).min(16_384)
                                });
                            }),
                        )),
                    cx,
                ),
                row_sub(
                    "Catalog Sync, CoW Dedupe & External Export",
                    "Sync offline Ed25519 snapshots, inspect PirateFace Spotlight, \
                     scan duplicate weights, or export verified bundles via CoW.",
                    row_wrap()
                        .child(btn(
                            "swarm-sync-snapshot-btn",
                            pick(st.syncing_snapshot, "Syncing…", "Sync OpenFace Snapshot"),
                            Btn::Primary,
                            !st.online_ok || st.syncing_snapshot,
                            cx.listener(|this, _, _, cx| this.trigger_openface_snapshot_sync(cx)),
                        ))
                        .child(btn(
                            "swarm-pirateface-load-btn",
                            pick(st.fetching_pirateface, "Loading…", "PirateFace Spotlight"),
                            Btn::Ghost,
                            !st.online_ok || st.fetching_pirateface,
                            cx.listener(|this, _, _, cx| this.trigger_pirateface_home_fetch(cx)),
                        ))
                        .child(labeled_checkbox(
                            "swarm-cow-toggle",
                            "OS CoW",
                            st.cow_cross_seed,
                            false,
                            cx.listener(|this, checked, _, cx| {
                                let v = *checked;
                                this.update_local_ui(cx, |s| s.swarm_cow_cross_seed = v);
                            }),
                        ))
                        .child(btn(
                            "swarm-cache-dedupe",
                            pick(st.running_dedupe, "Scanning…", "Dedupe Cache"),
                            Btn::Ghost,
                            st.running_dedupe,
                            cx.listener(|this, _, _, cx| this.trigger_swarm_dedupe(false, cx)),
                        ))
                        .child(btn(
                            "swarm-cross-seed-scan",
                            pick(st.running_cross_seed, "Scanning…", "Cross-Seed Scan"),
                            Btn::Ghost,
                            st.running_cross_seed,
                            cx.listener(|this, _, _, cx| this.trigger_swarm_cross_seed_scan(cx)),
                        ))
                        .child(act_btn(
                            "swarm-refresh-btn",
                            "Refresh",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| this.refresh_swarm_runtime_async(cx)),
                        )),
                    cx,
                ),
            ],
            cx,
        )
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
    pub(super) fn ensure_local_session_policy_observer(&self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        if ent.read(cx)._session_policy_sub.is_some() {
            return;
        }
        let initial_svc_gen = self.session.read(cx).service_generation;
        let ws_entity = cx.entity();
        let sub = cx.observe(&self.session, |this, session, cx| {
            let live = session.read(cx).clone();
            let ui_ent = local_ui_entity(&this.window_id, cx);
            let aborted = ui_ent.update(cx, |s, cx| {
                let aborted = s.enforce_policy_teardown(
                    live.policy_epoch,
                    live.security_profile,
                    live.offline_session_enforced,
                );
                let prev_gen = s.engines.last_service_generation;
                let gen_changed = prev_gen != 0 && prev_gen != live.service_generation;
                if live.locked && (!s.last_locked || gen_changed) {
                    s.on_session_locked();
                } else if !live.locked && gen_changed {
                    s.engines.cancel_all(true);
                }
                s.last_locked = live.locked;
                s.engines.last_service_generation = live.service_generation;
                cx.notify();
                aborted
            });
            let stopped_broker = this.service.secrets_broker_enforce_policy_or_lock(
                live.locked,
                live.security_profile,
                live.offline_session_enforced,
            );
            if stopped_broker {
                ui_ent.update(cx, |s, cx| {
                    s.secrets_broker_running = false;
                    s.secrets_broker_busy = false;
                    if let Some(snap) = s.secrets_broker_snapshot.as_mut() {
                        snap.is_running = false;
                        snap.pid = None;
                        snap.active_approvals.clear();
                    }
                    s.status_notice = Some(
                        "Stopped Secrets & SSH Broker sockets and revoked timed approvals due to \
                         lock or privacy posture change."
                            .into(),
                    );
                    cx.notify();
                });
                this.refresh_secrets_broker_snapshot_async(cx);
            }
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
                    if live.locked {
                        sw.cancel_window_tasks();
                    }
                    let effect = sw.enforce_policy_teardown(
                        live.policy_epoch,
                        live.security_profile,
                        live.offline_session_enforced,
                        live.locked,
                    );
                    cx.notify();
                    effect
                })
            } else {
                SwarmTeardownEffect::default()
            };
            if existing_swarm.is_some()
                && (swarm_effect.sync_backend
                    || live.locked
                    || !direct_downloads_allowed(
                        live.security_profile,
                        live.offline_session_enforced,
                    ))
            {
                this.sync_swarm_policy_and_refresh_async(swarm_effect.downgraded_active, cx);
            } else if live.locked
                || !direct_downloads_allowed(live.security_profile, live.offline_session_enforced)
            {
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
        ent.update(cx, |s, ent_cx| {
            if s._session_policy_sub.is_none() {
                s._session_policy_sub = Some(sub);
                s.engines.last_service_generation = initial_svc_gen;
                if s.engines._workspace_sphere_sub.is_none() {
                    s.engines._workspace_sphere_sub =
                        Some(ent_cx.observe(&ws_entity, |st, ws, cx| {
                            if ws.read(cx).active_sphere != CloakSphere::Local
                                && st.engines.scanning_servers
                            {
                                st.engines.cancel_server_scan();
                            }
                        }));
                }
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
            let matched = weak_ent
                .update(cx, |s, cx| {
                    if s.model_disk_scan_gen != captured_scan_gen {
                        return false;
                    }
                    if s.active_download
                        .as_ref()
                        .is_some_and(|dl| dl.spec.id == status.spec.id)
                    {
                        return false;
                    }
                    if status.installed || status.has_partials || status.installed_bytes > 0 {
                        s.observed_model_statuses
                            .insert(status.spec.id.clone(), status);
                    } else {
                        s.observed_model_statuses.remove(&status.spec.id);
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if matched {
                let _ = weak_self.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Generation-token guarded, strictly read-only background scan of `local_models_dir()`,
    /// encrypted KV cache metadata, and previously adopted Swarm pins (zero disk I/O in `render()`).
    pub(crate) fn refresh_local_models_disk_status(&self, cx: &mut Context<Self>) {
        let models_dir = self.local_models_dir();
        let svc_bg = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let (captured_gen, captured_kv_gen, tracked_specs) = ent.update(cx, |s, _| {
            s.model_disk_scan_gen = s.model_disk_scan_gen.saturating_add(1);
            s.local_models_dir_scanned = true;
            let specs: Vec<CatalogModelSpec> = s
                .observed_model_statuses
                .values()
                .map(|st| st.spec.clone())
                .collect();
            (s.model_disk_scan_gen, s.kv_cache_gen, specs)
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let (scanned, kv_snap, inf_policy, imported_models, pinned_store) = cx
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
                    let mut kv_snap = svc_bg.kv_cache_snapshot();
                    let (disk_kv_n, disk_kv_b) = inspect_kv_cache_readonly(&svc_bg.data_dir());
                    if kv_snap.entry_count == 0 && disk_kv_n > 0 {
                        kv_snap.entry_count = disk_kv_n;
                        kv_snap.used_bytes = disk_kv_b;
                    }
                    let inf_policy = svc_bg.local_inference_policy();
                    let imported = svc_bg.studio_list_imported_models();
                    let pinned = svc_bg.studio_list_pinned_artifacts();
                    let _ = svc_bg.model_share_sync_pinned_adopted_models();
                    (found, kv_snap, inf_policy, imported, pinned)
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
                if s.kv_cache_gen == captured_kv_gen && !s.kv_cache_busy {
                    apply_kv_snapshot_to_ui(s, kv_snap);
                }
                if !s.inference_policy_loaded {
                    apply_inference_policy_to_ui(s, &inf_policy);
                    s.inference_policy_loaded = true;
                }
                s.studio_imported_models = imported_models;
                s.studio_pinned_store = pinned_store;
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
        if self.is_any_break_ui_active(cx) || !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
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

    fn handle_download_policy_blocked(
        &self,
        display_name: String,
        epoch: Option<u64>,
        profile: SecurityProfile,
        offline: bool,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        let ent = local_ui_entity(&self.window_id, cx);
        let aborted = ent.update(cx, |s, cx| {
            let aborted =
                s.enforce_policy_teardown(epoch.unwrap_or(s.last_policy_epoch), profile, offline);
            s.blocked_download_label = Some(display_name);
            s.status_notice = Some(reason);
            cx.notify();
            aborted
        });
        if let Some((aborted_spec, aborted_dir)) = aborted {
            self.inspect_aborted_model_on_disk_async(aborted_spec, aborted_dir, cx);
        }
        cx.notify();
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
        if ent
            .read(cx)
            .active_download
            .as_ref()
            .is_some_and(|dl| dl.matches_model(model_id, pinned_id))
        {
            return self.cancel_active_model_download(cx);
        }

        // 2. Refuse to fake a download (or prompt weakening privacy mode!) for preview/reference
        //    entries that do not have a pinned direct-download manifest in cloak-core.
        let Some(spec) = pinned_spec else {
            return self.update_local_ui(cx, |s| {
                s.blocked_download_label = None;
                s.status_notice = Some(format!(
                    "{display_name} does not have an active direct-download manifest in cloak-core yet \
                     (preview only — no network bytes downloaded). Copy the Hugging Face URL \
                     or import local GGUF / MLX files in Model Studio."
                ));
            });
        };

        // 3. Re-validate live privacy/offline policy before touching network sockets.
        let sess = self.session.read(cx).clone();
        if !direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced) {
            let reason =
                blocked_download_reason(sess.security_profile, sess.offline_session_enforced);
            return self.handle_download_policy_blocked(
                display_name.to_owned(),
                Some(sess.policy_epoch),
                sess.security_profile,
                sess.offline_session_enforced,
                reason,
                cx,
            );
        }

        // 4. Avoid redundant multi-GB re-hash if already observed installed on disk.
        if ent
            .read(cx)
            .observed_model_statuses
            .get(&spec.id)
            .is_some_and(|st| st.installed)
        {
            return self.set_local_status_notice(
                format!("{display_name} is already installed and verified on disk."),
                cx,
            );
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
            finish_aborted_download_inspect(
                (weak_ent, weak_self),
                (models_dir, spec),
                abort_gen,
                false,
                move |st| format_cancelled_download_notice(&display_name, st),
                cx,
            )
            .await;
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
        if self.is_any_break_ui_active(cx) || !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        self.ensure_local_session_policy_observer(cx);
        let ent = local_ui_entity(&self.window_id, cx);
        let display_name = req.display_name.clone();

        if let Err(err) = validate_model_download_request(&req) {
            return match err {
                ModelDownloadStartError::PolicyBlocked(reason) => self
                    .handle_download_policy_blocked(
                        display_name,
                        None,
                        req.security_profile,
                        req.offline_session_enforced,
                        reason,
                        cx,
                    ),
                ModelDownloadStartError::InvalidManifest(reason) => {
                    self.set_local_status_notice(reason, cx);
                }
            };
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
                return self.update_local_ui(cx, |s| {
                    s.blocked_download_label = Some(display_name);
                    s.status_notice = Some(reason);
                });
            }
            Err(ModelDownloadStartError::InvalidManifest(reason)) => {
                return self.set_local_status_notice(reason, cx);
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
                    let progress_notice = format_download_progress_notice(&name_for_task, &prog);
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
                            ModelDownloadOutcome::Failed {
                                kind,
                                message,
                                detail,
                                status,
                            } => {
                                eprintln!(
                                    "cloak-desktop: model download failed ({kind:?}): {detail}"
                                );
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
                        finish_aborted_download_inspect(
                            (weak_ent, weak_self),
                            (models_dir_for_disconnect, spec_for_disconnect),
                            err_gen,
                            true,
                            move |status| {
                                let saved =
                                    status.installed_bytes.saturating_add(status.partial_bytes);
                                if status.installed {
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
                                }
                            },
                            cx,
                        )
                        .await;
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

    fn is_swarm_visible(&self, cx: &App) -> bool {
        !self.session.read(cx).locked
            && self.active_sphere == CloakSphere::Local
            && cx.has_global::<crate::spheres::local::state::LocalWorkspaceGlobal>()
            && cx
                .global::<crate::spheres::local::state::LocalWorkspaceGlobal>()
                .windows
                .get(&self.window_id)
                .is_some_and(|e| {
                    e.read(cx).active_page == crate::spheres::local::registry::LocalPage::Swarm
                })
    }

    fn spawn_swarm_bg<T, Work, Done>(
        &self,
        slot: SwarmGen,
        prepare: impl FnOnce(&mut SwarmUiState),
        work: Work,
        done: Done,
        cx: &mut Context<Self>,
    ) where
        T: Send + 'static,
        Work: FnOnce() -> T + Send + 'static,
        Done: FnOnce(&mut SwarmUiState, T) -> (Option<String>, bool) + 'static,
    {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            let g = s.bump(slot);
            prepare(s);
            cx.notify();
            g
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx.background_executor().spawn(async move { work() }).await;
            apply_swarm_task_outcome(
                &weak_sw,
                &weak_ui,
                &weak_self,
                (slot, captured_gen),
                |s| done(s, res),
                cx,
            );
        })
        .detach();
    }

    fn spawn_swarm_tokio<T, Fut, Done>(
        &self,
        slot: SwarmGen,
        prepare: impl FnOnce(&mut SwarmUiState),
        fut: Fut,
        on_cancel: impl FnOnce(&mut SwarmUiState) + 'static,
        done: Done,
        cx: &mut Context<Self>,
    ) where
        T: Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        Done: FnOnce(&mut SwarmUiState, T) -> (Option<String>, bool) + 'static,
    {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            let g = s.bump(slot);
            prepare(s);
            cx.notify();
            g
        });
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), fut);
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                let _ = weak_sw.update(cx, |s, cx| {
                    if s.is_gen(slot, captured_gen) {
                        on_cancel(s);
                        cx.notify();
                    }
                });
                return;
            };
            apply_swarm_task_outcome(
                &weak_sw,
                &weak_ui,
                &weak_self,
                (slot, captured_gen),
                |s| done(s, res),
                cx,
            );
        })
        .detach();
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
        let captured_gen = swarm_ent.update(cx, |s, _| s.bump(SwarmGen::PolicySync));
        let svc = self.service.clone();
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), async move {
            let outcome = svc.model_share_sync_live_policy().await;
            let snap = svc.model_share_snapshot().ok();
            (outcome, snap)
        });
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let (outcome, fresh_snap) = recv_tokio_oneshot(rx, cx.background_executor())
                .await
                .unwrap_or_else(|| (Err("policy sync interrupted".into()), None));
            let current = weak_sw
                .update(cx, |s, cx| {
                    if !s.is_gen(SwarmGen::PolicySync, captured_gen) {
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
                    set_weak_ui_notice(
                        &weak_ui,
                        format!(
                            "Privacy mode tightened: stopped {} active Swarm {}.",
                            outcome.stopped_live,
                            pick(outcome.stopped_live == 1, "transfer", "transfers")
                        ),
                        cx,
                    );
                } else if downgraded_active {
                    let _ = weak_ui.update(cx, |u, cx| {
                        if !u
                            .status_notice
                            .as_deref()
                            .is_some_and(|m| m.contains("Privacy mode tightened"))
                        {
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
        let svc = self.service.clone();
        let q_store = query.clone();
        self.spawn_swarm_bg(
            SwarmGen::Search,
            move |s| s.last_search_query = q_store,
            move || {
                let q = OpenFaceBrowseQuery {
                    query,
                    limit: Some(100),
                    ..OpenFaceBrowseQuery::default()
                };
                svc.model_share_search_offline_catalog(&q)
            },
            |s, res| {
                if let Ok(resp) = res {
                    s.offline_total = resp.total;
                    s.offline_rows = resp.items;
                }
                (None, false)
            },
            cx,
        );
    }

    /// Off-thread, generation-fenced refresh of `ShareRuntimeManager::snapshot`, OS sandbox
    /// posture, and locally verified offline OpenFace snapshot rows (zero disk I/O in `render()`).
    pub(crate) fn refresh_swarm_runtime_async(&self, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let (captured_gen, active_query) = swarm_ent.update(cx, |s, _| {
            s.initialized = true;
            (s.bump(SwarmGen::Snapshot), s.last_search_query.clone())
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
                if !s.is_gen(SwarmGen::Snapshot, captured_gen) {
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
                Some(s.bump(SwarmGen::Poll))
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
                        if s.is_gen(SwarmGen::Poll, captured_poll_gen) {
                            s.poll_active = false;
                            s.was_visible = false;
                        }
                    });
                    break;
                }
                let still_owner = weak_sw
                    .read_with(cx, |s, _| {
                        s.poll_active && s.is_gen(SwarmGen::Poll, captured_poll_gen)
                    })
                    .unwrap_or(false);
                if !still_owner {
                    break;
                }
                let svc_bg = svc.clone();
                let snap = cx
                    .background_executor()
                    .spawn(async move { svc_bg.model_share_snapshot() })
                    .await;
                let mut newly_completed_repo: Option<String> = None;
                let keep_polling = weak_sw
                    .update(cx, |s, cx| {
                        if !s.poll_active || !s.is_gen(SwarmGen::Poll, captured_poll_gen) {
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
                                let still_active = snap_ok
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
                let unlocked = weak_self
                    .update(cx, |this, cx| {
                        let ok = this.service.snapshot().is_ok_and(|s| !s.locked);
                        if ok {
                            cx.notify();
                        }
                        ok
                    })
                    .unwrap_or(false);
                if unlocked && let Some(repo) = newly_completed_repo {
                    set_weak_ui_notice(
                        &weak_ui,
                        format!(
                            "Verified Swarm download for {repo} committed — click Adopt & Use in Chat below."
                        ),
                        cx,
                    );
                }
                if !unlocked || !keep_polling {
                    let _ = weak_sw.update(cx, |s, _| {
                        if s.is_gen(SwarmGen::Poll, captured_poll_gen) {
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
        let active_query = swarm_ui_entity(&self.window_id, cx)
            .read(cx)
            .last_search_query
            .clone();
        let share = self.service.model_share_service();
        self.spawn_swarm_tokio(
            SwarmGen::SnapshotSync,
            |s| s.syncing_snapshot = true,
            async move {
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
            },
            |s| s.syncing_snapshot = false,
            |s, res| {
                s.syncing_snapshot = false;
                let msg = match res {
                    Ok((sync, resp)) => {
                        let (total, rows) = resp.map(|r| (r.total, r.items)).unwrap_or_default();
                        s.offline_total = total;
                        s.offline_rows = rows;
                        format!(
                            "Synced OpenFace snapshot ({} verified entries; {} ready offline).",
                            format_thousands(sync.verified_entries as u64),
                            format_thousands(total)
                        )
                    }
                    Err(err) => format!("OpenFace snapshot sync failed: {err}"),
                };
                (Some(msg), true)
            },
            cx,
        );
    }

    fn trigger_pirateface_home_fetch(&mut self, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let share = self.service.model_share_service();
        self.spawn_swarm_tokio(
            SwarmGen::PirateFace,
            |s| s.fetching_pirateface = true,
            async move { share.fetch_pirateface_home(None, profile, offline).await },
            |s| s.fetching_pirateface = false,
            |s, res| {
                s.fetching_pirateface = false;
                let msg = match res {
                    Ok(home) => {
                        let n = home.spotlights.len();
                        s.pirateface_home = Some(home);
                        format!(
                            "Loaded {} PirateFace Spotlight listing(s).",
                            format_thousands(n as u64)
                        )
                    }
                    Err(err) => format!("PirateFace Spotlight lookup failed: {err}"),
                };
                (Some(msg), false)
            },
            cx,
        );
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
                return self.set_local_status_notice(
                    "Refused Confined P2P: OpenFace Ed25519 witness attestation missing.".into(),
                    cx,
                );
            }
            let posture = self.service.model_share_sandbox_posture();
            if !posture.p2p_allowed() {
                return self.set_local_status_notice(
                    format!("Confined P2P unavailable: {}", posture.detail),
                    cx,
                );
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

    fn spawn_swarm_transfer_start<E, Fut, OkMsg, ErrMsg>(
        &self,
        require_seeding_enabled: bool,
        prepare_sw: impl FnOnce(&mut SwarmUiState),
        fut: Fut,
        ok_msg: OkMsg,
        err_msg: ErrMsg,
        cx: &mut Context<Self>,
    ) where
        E: Send + 'static,
        Fut: std::future::Future<Output = Result<LiveTransferStatus, E>> + Send + 'static,
        OkMsg: FnOnce(&LiveTransferStatus) -> String + 'static,
        ErrMsg: FnOnce(E) -> String + 'static,
    {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            let g = s.bump(SwarmGen::Action);
            prepare_sw(s);
            cx.notify();
            g
        });
        let rx = bridge_tokio_oneshot(self.service.runtime_bridge(), fut);
        let weak_sw = swarm_ent.downgrade();
        let weak_ui = local_ui_entity(&self.window_id, cx).downgrade();
        cx.spawn(async move |weak_self, cx| {
            let Some(res) = recv_tokio_oneshot(rx, cx.background_executor()).await else {
                return;
            };
            let stale = weak_sw
                .read_with(cx, |s, _| !s.is_gen(SwarmGen::Action, captured_gen))
                .unwrap_or(true);
            let seed_still_on = !require_seeding_enabled
                || weak_ui
                    .read_with(cx, |u, _| u.swarm_seeding_enabled)
                    .unwrap_or(false);
            if stale || !seed_still_on {
                if let Ok(st) = res {
                    let _ = weak_self.update(cx, |this, cx| {
                        let (live_p, live_off) = this.service.model_share_live_policy();
                        let live_locked = !this.service.snapshot().is_ok_and(|s| !s.locked);
                        if live_locked || !direct_downloads_allowed(live_p, live_off) {
                            this.sync_swarm_policy_and_refresh_async(true, cx);
                        } else if !seed_still_on {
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
                Ok(st) => (ok_msg(&st), true),
                Err(err) => (err_msg(err), false),
            };
            set_weak_ui_notice(&weak_ui, msg, cx);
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
            return self.update_local_ui(cx, |s| s.swarm_pending_p2p_repo = None);
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let repo_label = target.repo_id().to_owned();
        self.update_local_ui(cx, |s| {
            s.swarm_pending_p2p_repo = None;
            s.status_notice = Some(format!(
                "Starting {} transfer for {repo_label}…",
                pick(
                    matches!(transport_mode, DownloadTransportMode::P2pConfined),
                    "confined P2P",
                    "8x parallel HTTPS",
                )
            ));
        });
        let share = self.service.model_share_service();
        self.spawn_swarm_transfer_start(
            false,
            |s| s.pending_p2p_target = None,
            async move {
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
            },
            |st| {
                format!(
                    "Started {} transfer for {} (job {}, {}).",
                    st.kind,
                    st.repo_id,
                    st.id,
                    format_bytes(st.total_bytes)
                )
            },
            move |err| format!("Could not start Swarm transfer for {repo_label}: {err}"),
            cx,
        );
    }

    fn stop_swarm_transfers_async(&mut self, target_id: Option<String>, cx: &mut Context<Self>) {
        let share = self.service.model_share_service();
        let label = target_id
            .clone()
            .unwrap_or_else(|| "all active Swarm transfers".into());
        self.spawn_swarm_tokio(
            SwarmGen::Action,
            |_| {},
            async move { share.stop_transfers(target_id.as_deref()).await },
            |_| {},
            move |_, res| {
                let msg = match res {
                    Ok(n) => format!(
                        "Stopped {} ({label}).",
                        human_plural(n, "Swarm transfer", "Swarm transfers")
                    ),
                    Err(err) => format!("Stop warning ({label}): {err}"),
                };
                (Some(msg), true)
            },
            cx,
        );
    }

    fn stop_active_swarm_seeds_async(&mut self, cx: &mut Context<Self>) {
        let share = self.service.model_share_service();
        self.spawn_swarm_tokio(
            SwarmGen::Action,
            |_| {},
            async move { share.stop_active_seeds().await },
            |_| {},
            |_, res| {
                let notice = match res {
                    Ok(n) if n > 0 => Some(format!(
                        "Stopped {} after disabling seeding.",
                        human_plural(n, "active seed", "active seeds")
                    )),
                    Err(err) => Some(format!("Seed stop warning: {err}")),
                    Ok(_) => None,
                };
                (notice, true)
            },
            cx,
        );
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
            return self.set_local_status_notice(
                "Enable 'Allow seeding' first (seeding stays off by default).".into(),
                cx,
            );
        }
        let (profile, offline) = self.service.model_share_live_policy();
        let share = self.service.model_share_service();
        let id_c = install_id.clone();
        let cap_bps = (upload_kib as u64).saturating_mul(1024);
        self.spawn_swarm_transfer_start(
            true,
            |_| {},
            async move {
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
            },
            move |st| {
                format!(
                    "Started confined read-only seeding for {} (cap {upload_kib} KiB/s).",
                    st.repo_id
                )
            },
            move |err| format!("Seeding refused for {install_id}: {err}"),
            cx,
        );
    }

    /// Adopts a committed Swarm bundle via `adopt_install_for_local_chat`, refreshes Wave 2A's
    /// off-lock `Arc<[LocalPickerModel]>` cache on GPUI's background executor, and updates Local
    /// Chat selection so the exact `model_id` / filename is immediately usable.
    pub(crate) fn adopt_swarm_install_async(&mut self, install_id: String, cx: &mut Context<Self>) {
        let swarm_ent = swarm_ui_entity(&self.window_id, cx);
        let captured_gen = swarm_ent.update(cx, |s, cx| {
            let g = s.bump(SwarmGen::Adopt);
            s.running_adopt_id = Some(install_id.clone());
            cx.notify();
            g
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
                if !s.is_gen(SwarmGen::Adopt, captured_gen) {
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
                let mut applied = false;
                let _ = weak_self.update(cx, |this, cx| {
                    if this.service.snapshot().map_or(true, |s| s.locked) {
                        return;
                    }
                    let ws_snap = this.service.model_share_use_adopted_in_chat(&adopted);
                    route_lock_prompt = ws_snap
                        .active_thread
                        .as_deref()
                        .and_then(|t| t.route_change_prompt.clone());
                    applied = true;
                    cx.notify();
                });
                if !applied {
                    return;
                }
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
                set_weak_ui_notice(&weak_ui, msg, cx);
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
            return self.set_local_status_notice(
                "Enable OS CoW before applying Copy-on-Write cache deduplication.".into(),
                cx,
            );
        }
        let share = self.service.model_share_service();
        self.spawn_swarm_bg(
            SwarmGen::Dedupe,
            |s| s.running_dedupe = true,
            move || share.dedupe_local_weights(&[], apply_cow),
            move |s, res| {
                s.running_dedupe = false;
                let msg = match res {
                    Ok(rep) => {
                        let m = if apply_cow {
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
                        };
                        s.last_dedupe_report = Some(rep);
                        m
                    }
                    Err(err) => format!("Weight cache dedupe failed: {err}"),
                };
                (Some(msg), false)
            },
            cx,
        );
    }

    fn trigger_swarm_cross_seed_scan(&mut self, cx: &mut Context<Self>) {
        let share = self.service.model_share_service();
        self.spawn_swarm_bg(
            SwarmGen::CrossSeed,
            |s| s.running_cross_seed = true,
            move || {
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
            },
            |s, res| {
                s.running_cross_seed = false;
                let msg = match res {
                    Ok(rep) => {
                        let m = format!(
                            "Cross-seed scan visited {} file(s): {} repo match(es) ({} full).",
                            format_thousands(rep.stats.files_visited as u64),
                            format_thousands(rep.stats.matched_repos as u64),
                            format_thousands(rep.stats.full_repos as u64),
                        );
                        s.last_cross_seed_report = Some(rep);
                        m
                    }
                    Err(err) => format!("Cross-seed scan unavailable: {err}"),
                };
                (Some(msg), false)
            },
            cx,
        );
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
            return self.set_local_status_notice(
                "Enable OS CoW before ingesting local weights into Cloak's isolated Swarm store."
                    .into(),
                cx,
            );
        }
        let share = self.service.model_share_service();
        self.spawn_swarm_bg(
            SwarmGen::CrossSeed,
            |s| s.running_cross_seed = true,
            move || share.ingest_cross_seed_repo(&infohash_v2, &matched_files),
            move |s, res| {
                s.running_cross_seed = false;
                match res {
                    Ok(ing) => (
                        Some(format!(
                            "CoW-ingested {} ({}, {} clone(s), {} copy(ies)) as verified bundle {}.",
                            ing.repo_id,
                            format_bytes(ing.total_bytes),
                            ing.cow_clones,
                            ing.atomic_copies,
                            ing.install_id
                        )),
                        true,
                    ),
                    Err(err) => (Some(format!("CoW ingest refused for {repo_id}: {err}")), false),
                }
            },
            cx,
        );
    }

    fn trigger_swarm_hf_export(&mut self, install_id: String, cx: &mut Context<Self>) {
        let share = self.service.model_share_service();
        let id_bg = install_id.clone();
        self.spawn_swarm_bg(
            SwarmGen::Export,
            |s| s.running_export = true,
            move || share.export_install_to_hf_cache(&id_bg, None, true),
            move |s, res| {
                s.running_export = false;
                let msg = match res {
                    Ok(hf) => {
                        let m = format!(
                            "Exported {} to Hugging Face cache ({}, {} CoW clones).",
                            hf.repo_id,
                            format_bytes(hf.total_bytes),
                            hf.cow_clones
                        );
                        s.last_hf_export = Some(hf);
                        m
                    }
                    Err(err) => format!("HF cache export failed for {install_id}: {err}"),
                };
                (Some(msg), false)
            },
            cx,
        );
    }

    fn trigger_swarm_ollama_export(&mut self, install_id: String, cx: &mut Context<Self>) {
        let share = self.service.model_share_service();
        let id_bg = install_id.clone();
        self.spawn_swarm_bg(
            SwarmGen::Export,
            |s| s.running_export = true,
            move || share.export_install_to_ollama(&id_bg, None, false),
            move |s, res| {
                s.running_export = false;
                let msg = match res {
                    Ok(ol) => {
                        let m = format!(
                            "Prepared Ollama Modelfile for {} ({}).",
                            ol.model_name, ol.modelfile_path
                        );
                        s.last_ollama_export = Some(ol);
                        m
                    }
                    Err(err) => format!("Ollama export failed for {install_id}: {err}"),
                };
                (Some(msg), false)
            },
            cx,
        );
    }
}

fn set_weak_ui_notice(weak_ui: &WeakEntity<LocalUiState>, msg: String, cx: &mut AsyncApp) {
    let _ = weak_ui.update(cx, |u, cx| {
        u.status_notice = Some(msg);
        cx.notify();
    });
}

fn apply_swarm_task_outcome(
    weak_sw: &WeakEntity<SwarmUiState>,
    weak_ui: &WeakEntity<LocalUiState>,
    weak_self: &WeakEntity<WorkspaceWindow>,
    fence: (SwarmGen, u64),
    done: impl FnOnce(&mut SwarmUiState) -> (Option<String>, bool),
    cx: &mut AsyncApp,
) {
    let unlocked = weak_self
        .update(cx, |this, _| {
            this.service.snapshot().is_ok_and(|s| !s.locked)
        })
        .unwrap_or(false);
    if !unlocked {
        return;
    }
    let mut outcome = None;
    let _ = weak_sw.update(cx, |s, cx| {
        if s.is_gen(fence.0, fence.1) {
            outcome = Some(done(s));
            cx.notify();
        }
    });
    if let Some((notice, refresh)) = outcome {
        if let Some(msg) = notice {
            set_weak_ui_notice(weak_ui, msg, cx);
        }
        let _ = weak_self.update(cx, |this, cx| {
            if refresh {
                this.refresh_swarm_runtime_async(cx);
            }
            cx.notify();
        });
    }
}

async fn finish_aborted_download_inspect(
    targets: (WeakEntity<LocalUiState>, WeakEntity<WorkspaceWindow>),
    disk: (PathBuf, CatalogModelSpec),
    expected_gen: u64,
    refresh_if_installed: bool,
    format_notice: impl FnOnce(&cloak_core::models::InstalledModelStatus) -> String,
    cx: &mut AsyncApp,
) {
    let ((weak_ent, weak_self), (models_dir, spec)) = (targets, disk);
    let status = cx
        .background_executor()
        .spawn(async move { inspect_model_on_disk(&models_dir, spec) })
        .await;
    let was_installed = status.installed;
    let notice = format_notice(&status);
    let matched = weak_ent
        .update(cx, |s, cx| {
            if s.download_gen != expected_gen {
                return false;
            }
            s.observed_model_statuses
                .insert(status.spec.id.clone(), status);
            s.status_notice = Some(notice);
            cx.notify();
            true
        })
        .unwrap_or(false);
    if matched {
        let _ = weak_self.update(cx, |this, cx| {
            if refresh_if_installed && was_installed {
                this.refresh_local_models_cache_async(cx);
            }
            cx.notify();
        });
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

fn bridge_tokio_oneshot_abortable<T, F>(
    bridge: &cloak_desktop_service::RuntimeBridge,
    fut: F,
) -> (std::sync::mpsc::Receiver<T>, StudioTaskAbort)
where
    T: Send + 'static,
    F: std::future::Future<Output = T> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let handle = bridge.spawn(async move {
        let _ = tx.send(fut.await);
    });
    let abort = StudioTaskAbort::new(move || handle.abort());
    (rx, abort)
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

fn percent_u64(done: u64, total: u64) -> u64 {
    if total > 0 {
        (((done as u128) * 100) / (total as u128)).min(100) as u64
    } else {
        0
    }
}

struct SwarmControlsState {
    online_ok: bool,
    posture_p2p_allowed: bool,
    transport: SwarmTransportMode,
    seeding_on: bool,
    cow_cross_seed: bool,
    syncing_snapshot: bool,
    fetching_pirateface: bool,
    running_dedupe: bool,
    running_cross_seed: bool,
}

struct SwarmReportsSnapshot {
    dedupe: Option<WeightDedupeReport>,
    cross_seed: Option<CrossSeedScanResult>,
    hf_export: Option<HfCacheExportResult>,
    ollama_export: Option<OllamaExportResult>,
    adopted: Option<AdoptedSwarmModel>,
}

fn render_models_return_bar(
    ret_label: &'static str,
    ret_url: &'static str,
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap_2()
        .items_center()
        .justify_between()
        .px_3()
        .py_1p5()
        .rounded(px(8.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(div().flex_1().min_w_0().child(quiet_value(
            format!("Opened from {ret_label} · Return route: {ret_url}"),
            cx,
        )))
        .child(
            act_btn(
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
            )
            .flex_shrink_0(),
        )
}

struct RecommendedModelCtx<'a> {
    rec: &'a LocalModelEntry,
    host_ram_gib: u32,
    active_dl: Option<&'a ActiveDownloadView>,
    online_ok: bool,
    blocked_label: Option<&'a str>,
    profile: SecurityProfile,
    offline_enforced: bool,
}

fn render_recommended_model_card(
    ctx: RecommendedModelCtx<'_>,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let RecommendedModelCtx {
        rec,
        host_ram_gib,
        active_dl,
        online_ok,
        blocked_label,
        profile,
        offline_enforced,
    } = ctx;
    let rec_active =
        active_dl.filter(|a| a.matches_model(&rec.id, rec.pinned_catalog_id.as_deref()));
    let fits = host_ram_gib >= rec.min_ram_gib;
    section_card(
        "local-models-recommended-card",
        format!("Hardware-Matched Pick · {}", rec.display_name),
        Some(rec.summary.clone().into()),
        cx,
    )
    .child(
        wrap_bar()
            .justify_between()
            .child(quiet_value(
                format!(
                    "{} · {:.1} GB download · {:.1} GB RAM · {} · {}",
                    rec.engine,
                    rec.download_gb,
                    rec.working_memory_gb,
                    pick(fits, "Fits this machine", "Needs more RAM"),
                    rec.license
                ),
                cx,
            ))
            .child(model_download_button(
                "models-top-download-btn",
                rec,
                rec_active,
                true,
                cx,
            )),
    )
    .when_some(rec_active, |card, dl| {
        card.child(render_active_download_progress(dl, cx))
    })
    .when_some(
        partial_download_hint(rec, rec_active.is_some()),
        |card, msg| card.child(quiet_value(msg, cx)),
    )
    .child(render_wrapped_url_row(
        "recommended-model-url",
        pick(
            rec.pinned_catalog_id.is_some(),
            "Verified Hugging Face source",
            "Hugging Face model repo (manual import)",
        ),
        &rec.download_url,
        cx,
    ))
    .when(!online_ok && !rec.installed, |card| {
        let target = blocked_label.map(str::to_owned).unwrap_or_else(|| {
            if rec.pinned_catalog_id.is_some() {
                rec.display_name.clone()
            } else {
                "Local model downloads".to_owned()
            }
        });
        card.child(render_inline_mode_switch_bar(
            "models-top-mode-switch-bar",
            &target,
            profile,
            offline_enforced,
            cx,
        ))
    })
}

fn render_model_card_for(
    m: &LocalModelEntry,
    observed: &BTreeMap<String, cloak_core::models::InstalledModelStatus>,
    host_ram_gib: u32,
    active_dl: Option<&ActiveDownloadView>,
    selected_model: Option<&str>,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let writable_installed = m
        .pinned_catalog_id
        .as_deref()
        .and_then(|pid| observed.get(pid))
        .is_some_and(|st| st.installed);
    render_model_row_card(
        m,
        host_ram_gib,
        active_dl,
        selected_model,
        writable_installed,
        cx,
    )
}

fn render_swarm_p2p_confirm_card(
    target: PendingSwarmTarget,
    online_ok: bool,
    posture_p2p_allowed: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let target_go = target.clone();
    section_card(
        "swarm-p2p-confirm-card",
        format!(
            "Confirm Confined P2P Download · {} ({})",
            target.repo_id(),
            target.source_label()
        ),
        Some(
            "Confined P2P downloads run with uploads disabled inside OS confinement, \
             but still expose your IP address to public trackers and peers. Seeding \
             remains OFF unless separately enabled."
                .into(),
        ),
        cx,
    )
    .child(btn_pair(
        btn(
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
        ),
        act_btn(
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
        ),
    ))
}

fn render_swarm_reports_and_transfers(
    rep: SwarmReportsSnapshot,
    live_transfers: &[LiveTransferStatus],
    active_transfer_count: usize,
    cow_cross_seed: bool,
    running_dedupe: bool,
    running_cross_seed: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    col()
        .when_some(rep.adopted, |el, adopted| {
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
                .child(btn_pair(
                    act_btn(
                        "swarm-open-adopted-chat",
                        "Use in Chat",
                        Btn::Primary,
                        cx.listener(move |this, _, window, cx| {
                            if this.service.snapshot().map_or(true, |s| s.locked) {
                                return;
                            }
                            let _ = this.service.model_share_use_adopted_in_chat(&adopted_open);
                            this.select_sphere(CloakSphere::Chat, window, cx);
                        }),
                    ),
                    act_btn(
                        "swarm-view-in-local-models",
                        "View in Local Models",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.navigate_local_page(
                                crate::spheres::local::registry::LocalPage::Models,
                                cx,
                            );
                        }),
                    ),
                )),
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
                    (
                        "swarm-stop-all-btn",
                        "Stop All Transfers",
                        Btn::Danger,
                        false,
                    ),
                    cx.listener(|this, _, _, cx| this.stop_swarm_transfers_async(None, cx)),
                    cx,
                ));
            }
            rows.extend(
                live_transfers
                    .iter()
                    .take(8)
                    .map(|tr| render_live_transfer_row(tr, cx).into_any_element()),
            );
            el.child(grouped_rows("swarm-live-transfers-group", rows, cx))
        })
        .when_some(rep.dedupe, |el, d| {
            let has_dups = d.dry_run && d.duplicate_files > 0 && !running_dedupe;
            el.child(
                section_card(
                    "swarm-dedupe-report-card",
                    format!(
                        "Weight Cache Dedupe · {} scanned · {} duplicate(s)",
                        format_thousands(d.files_scanned as u64),
                        format_thousands(d.duplicate_files as u64)
                    ),
                    Some(
                        format!(
                            "Reclaimable: {} · Reclaimed: {} · {}",
                            format_bytes(d.reclaimable_bytes),
                            format_bytes(d.reclaimed_bytes),
                            d.note
                        )
                        .into(),
                    ),
                    cx,
                )
                .when(has_dups, |card| {
                    card.child(
                        row_wrap()
                            .gap_2()
                            .child(btn(
                                "swarm-cache-dedupe-apply",
                                format!(
                                    "Apply OS CoW Dedupe ({})",
                                    format_bytes(d.reclaimable_bytes)
                                ),
                                Btn::Primary,
                                !cow_cross_seed,
                                cx.listener(|this, _, _, cx| this.trigger_swarm_dedupe(true, cx)),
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
        .when_some(rep.cross_seed, |el, cs| {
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
                    let (v2, repo, files) = (
                        m.infohash_v2.clone(),
                        m.repo_id.clone(),
                        m.matched_files.clone(),
                    );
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
                            format!(
                                "swarm-cross-seed-ingest-{}",
                                m.infohash_v2.chars().take(12).collect::<String>()
                            ),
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
        .when_some(rep.hf_export, |el, hf| {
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
        .when_some(rep.ollama_export, |el, ol| {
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
                        this.set_local_status_notice(format!("Copied Ollama command: {cmd}"), cx);
                    }),
                )),
            )
        })
}

fn render_swarm_pirateface_section(
    pf: PirateFaceHomeResponse,
    transport: SwarmTransportMode,
    online_ok: bool,
    posture_p2p_allowed: bool,
    cx: &mut Context<WorkspaceWindow>,
) -> Div {
    let dl_label = pick(
        transport == SwarmTransportMode::ConfinedP2p,
        "P2P",
        "HTTPS 8x",
    );
    let dl_disabled =
        !online_ok || (transport == SwarmTransportMode::ConfinedP2p && !posture_p2p_allowed);
    let rows: Vec<AnyElement> = pf
        .spotlights
        .iter()
        .take(6)
        .map(|sp| {
            let repo = sp.repo_id.clone();
            let ih = (!sp.infohash.is_empty()).then(|| sp.infohash.clone());
            let lic = sp.license.clone();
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
                    dl_label,
                    Btn::Primary,
                    dl_disabled,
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
            .into_any_element()
        })
        .collect();
    if rows.is_empty() {
        div()
    } else {
        action_group(
            "swarm-pirateface-group",
            "PirateFace Spotlight",
            Some(pf.note.into()),
            rows,
            cx,
        )
    }
}

struct SwarmCatalogCtx<'a> {
    break_mode: BreakUiMode,
    narrow_320: bool,
    transport: SwarmTransportMode,
    online_ok: bool,
    posture_p2p_allowed: bool,
    filtered_real: Vec<OpenFaceBrowseRow>,
    filtered_stress: Vec<crate::spheres::local::break_ui::SwarmCatalogRow>,
    swarm_scroll: &'a gpui_kit::component::VirtualListScrollHandle,
}

fn render_swarm_catalog_section(
    ctx: SwarmCatalogCtx<'_>,
    cx: &mut Context<WorkspaceWindow>,
) -> AnyElement {
    let SwarmCatalogCtx {
        break_mode,
        narrow_320,
        transport,
        online_ok,
        posture_p2p_allowed,
        filtered_real,
        filtered_stress,
        swarm_scroll,
    } = ctx;
    let dl_label = pick(
        transport == SwarmTransportMode::ConfinedP2p,
        "P2P",
        "HTTPS 8x",
    );
    if break_mode == BreakUiMode::Normal {
        render_virtual_or_empty(
            filtered_real,
            (
                "swarm-empty-state",
                "No cached OpenFace snapshot entries on this device",
                "Click Sync OpenFace Snapshot in Private cloud to download the \
                 Ed25519-verified offline catalog, or load PirateFace Spotlight.",
                None,
            ),
            "swarm-catalog-virtual",
            (if narrow_320 { 116.0 } else { 88.0 }, 340.0),
            swarm_scroll,
            cx,
            move |_this, row, _ix, _win, cx| {
                let it = &row.item;
                let witness_ok = it.locally_verified_witnesses > 0;
                let (sel, repo_id) = (row.selection.clone(), it.repo_id.clone());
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
                let witness_lbl = if witness_ok {
                    format!(
                        "{} Ed25519 verified",
                        human_plural(it.locally_verified_witnesses, "witness", "witnesses")
                    )
                } else {
                    "Unverified witness (P2P blocked)".into()
                };
                vrow_line(
                    format!("swarm-row-{}", sel.id),
                    middle_truncate(&it.repo_id, 64),
                    format!(
                        "rev {} · {} · {} · {} · {witness_lbl} · {}{warn_suffix}",
                        middle_truncate(&it.revision, 14),
                        format_bytes(it.total_size_bytes),
                        human_plural(it.seeder_count as usize, "peer", "peers"),
                        it.health,
                        middle_truncate(&url, 44)
                    ),
                    btn(
                        format!("swarm-dl-{}", sel.id),
                        dl_label,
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
            swarm_scroll,
            cx,
            move |_this, item, _ix, _win, cx| {
                let (repo_for_dl, witness_ok) = (item.repo_id.clone(), item.witness_verified);
                vrow_line(
                    format!("swarm-row-{}", item.id),
                    middle_truncate(&item.repo_id, 64),
                    format!(
                        "rev {} · {} · {} · {} · {} · {}",
                        middle_truncate(&item.revision, 14),
                        item.size_label,
                        human_plural(item.seeders as usize, "peer", "peers"),
                        item.health_label,
                        pick(
                            witness_ok,
                            "OpenFace Ed25519 verified",
                            "Unverified witness (P2P blocked)"
                        ),
                        middle_truncate(&item.source_url, 48)
                    ),
                    btn(
                        format!("swarm-dl-{}", item.id),
                        dl_label,
                        Btn::Primary,
                        !online_ok || (transport == SwarmTransportMode::ConfinedP2p && !witness_ok),
                        cx.listener(move |this, _, _, cx| {
                            if !this.require_local_downloads_allowed(cx) {
                                return;
                            }
                            let repo_c = repo_for_dl.clone();
                            this.set_local_status_notice(
                                format!(
                                    "Stress fixture row '{repo_c}' is synthetic \
                                     (/break-ui mode; switch to Normal for live transfers)."
                                ),
                                cx,
                            );
                        }),
                    ),
                    cx,
                )
            },
        )
    }
}

fn render_live_transfer_row(tr: &LiveTransferStatus, cx: &mut Context<WorkspaceWindow>) -> Div {
    let active = is_active_transfer_phase(&tr.phase);
    let total = tr.total_bytes.max(tr.downloaded_bytes);
    let pct = percent_u64(tr.downloaded_bytes, total);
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
            el.child(progress_bar(pct, cx))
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
    let can_seed = flags.online_ok
        && flags.posture_p2p_allowed
        && flags.seeding_on
        && flags.seed_block.is_none();
    type InstallActionFn = fn(&mut WorkspaceWindow, String, &mut Context<WorkspaceWindow>);
    let actions: [(&str, &str, Btn, bool, InstallActionFn); 4] = [
        (
            "swarm-adopt",
            pick(flags.adopting, "Adopting…", "Adopt & Use in Chat"),
            Btn::Primary,
            flags.adopting,
            WorkspaceWindow::adopt_swarm_install_async,
        ),
        (
            "swarm-export-hf",
            "Export HF",
            Btn::Ghost,
            flags.running_export,
            WorkspaceWindow::trigger_swarm_hf_export,
        ),
        (
            "swarm-export-ollama",
            "Export Ollama",
            Btn::Ghost,
            flags.running_export,
            WorkspaceWindow::trigger_swarm_ollama_export,
        ),
        (
            "swarm-seed",
            "Seed",
            Btn::Ghost,
            !can_seed,
            WorkspaceWindow::start_swarm_seed_async,
        ),
    ];

    adaptive_row(
        middle_truncate(&title, 56),
        Some(sub.into()),
        row_wrap().children(actions.into_iter().map(|(prefix, lbl, kind, dis, act)| {
            let id_c = inst.install_id.clone();
            btn(
                format!("{prefix}-{}", inst.install_id),
                lbl,
                kind,
                dis,
                cx.listener(move |this, _, _, cx| act(this, id_c.clone(), cx)),
            )
        })),
        cx,
    )
}

fn format_download_progress_notice(
    name: &str,
    prog: &cloak_core::models::ModelDownloadProgress,
) -> String {
    let total = prog.overall_total_bytes.max(prog.overall_bytes_downloaded);
    let pct = percent_u64(prog.overall_bytes_downloaded, total);
    let reused_tag = pick(prog.reused, " (reused from local cache)", "");
    let (done, tot, fi, tf) = (
        format_bytes(prog.overall_bytes_downloaded),
        format_bytes(total),
        prog.file_index.saturating_add(1),
        prog.total_files.max(1),
    );
    if total > 0 && prog.overall_bytes_downloaded >= total {
        format!("Verifying SHA-256 for {name} ({done} / {tot} · file {fi}/{tf}){reused_tag}…")
    } else {
        format!("Downloading {name}: {done} / {tot} ({pct}%) · file {fi}/{tf}{reused_tag}")
    }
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
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(quiet_value(status_line, cx))
        .child(progress_bar(pct, cx))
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
            wrap_bar()
                .items_start()
                .justify_between()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(160.))
                        .gap_0p5()
                        .child(
                            section_heading_sm(m.display_name.clone())
                                .text_color(cx.theme().foreground),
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
            el.child(banner(
                NoticeTone::Neutral,
                format!("Opt-in large model (requires >= {} GB RAM)", m.min_ram_gib),
                "SSD-streamed Engram / large MoE model stays strictly opt-in.",
                cx,
            ))
        })
}

fn apply_inference_policy_to_ui(s: &mut LocalUiState, policy: &LocalInferencePolicy) {
    s.thinking_budget_tokens = policy.thinking_budget_tokens;
    s.repetition_guard_enabled = policy.repetition_guard_enabled;
    s.speculative_mode = policy.speculative_mode.label();
    s.lora_unfiltered_enabled = policy.lora_unfiltered_enabled;
    s.staged_decision_enabled = policy.staged_decision_enabled;
}

fn apply_kv_snapshot_to_ui(s: &mut LocalUiState, snap: KvCacheRuntimeSnapshot) {
    s.kv_cache_entries = snap.entry_count;
    s.kv_cache_bytes = snap.used_bytes;
    s.kv_cache_sealed = snap.active_mode == KvCacheMode::Sealed;
    s.kv_cache_snapshot = Some(snap);
}

fn verdict_badge_tone(verdict: &CompatibilityVerdict) -> PrivacyBadgeTone {
    match verdict {
        CompatibilityVerdict::Supported => PrivacyBadgeTone::LocalOnly,
        CompatibilityVerdict::Experimental { .. }
        | CompatibilityVerdict::MetadataIncomplete { .. } => PrivacyBadgeTone::PrivateCloud,
        CompatibilityVerdict::Unsupported { .. } => PrivacyBadgeTone::Caution,
    }
}

fn verdict_reason_text(verdict: &CompatibilityVerdict) -> Option<&str> {
    match verdict {
        CompatibilityVerdict::Supported => None,
        CompatibilityVerdict::Experimental { reason }
        | CompatibilityVerdict::Unsupported { reason }
        | CompatibilityVerdict::MetadataIncomplete { reason } => Some(reason.as_str()),
    }
}

fn render_artifact_summary_lines(art: &ModelArtifact, cx: &App) -> Div {
    let arch = art
        .gguf_metadata
        .as_ref()
        .and_then(|m| m.architecture.as_deref())
        .or_else(|| {
            art.mlx_metadata
                .as_ref()
                .and_then(|m| m.model_type.as_deref())
        })
        .unwrap_or("unknown");
    let ctx = art
        .gguf_metadata
        .as_ref()
        .and_then(|m| m.context_length)
        .or_else(|| {
            art.mlx_metadata
                .as_ref()
                .and_then(|m| m.max_position_embeddings)
        });
    let enc = art
        .tensor_encoding
        .as_ref()
        .map(|e| e.canonical_tag())
        .unwrap_or_else(|| "unknown".into());
    let size_note = art
        .resource_estimate
        .download_bytes_known
        .map(format_bytes)
        .unwrap_or_else(|| "size unknown".into());
    let ctx_note = ctx
        .map(|c| format!("{} ctx", format_thousands(c as u64)))
        .unwrap_or_else(|| "ctx unknown".into());
    let mmproj_note = pick(art.has_mmproj_sibling, " · +mmproj vision", "");
    let shards_note = if art.split_shard_count > 1 {
        format!(" · {} shards", art.split_shard_count)
    } else {
        String::new()
    };
    col()
        .child(quiet_value(
            format!(
                "Arch: {arch} · Encoding: {enc} · {ctx_note} · {size_note}{shards_note}{mmproj_note}"
            ),
            cx,
        ))
        .child(quiet_value(art.resource_estimate.fit_summary.clone(), cx))
        .child(quiet_value(
            format!(
                "{} · RAM fit: {} · Performance: {}",
                art.badge_text,
                pick(
                    art.resource_estimate.fits_ram_conservatively,
                    "Fits host RAM",
                    "Exceeds conservative RAM cap",
                ),
                art.resource_estimate.performance_status,
            ),
            cx,
        ))
}

fn expand_user_local_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

impl WorkspaceWindow {
    fn update_inference_policy_async(
        &self,
        mutate: impl FnOnce(&mut LocalInferencePolicy) + Send + 'static,
        success_notice: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let svc = self.service.clone();
        let notice = success_notice.into();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, _| {
            s.inference_policy_gen = s.inference_policy_gen.saturating_add(1);
            s.inference_policy_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.update_local_inference_policy(mutate) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.inference_policy_gen != captured_gen {
                    return;
                }
                match res {
                    Ok(saved) => {
                        apply_inference_policy_to_ui(s, &saved);
                        s.inference_policy_loaded = true;
                        s.status_notice = Some(notice);
                    }
                    Err(err) => {
                        s.status_notice =
                            Some(format!("Could not save local inference policy: {err}"));
                    }
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_kv_cache_mode_toggle(&mut self, persist: bool, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.set_local_status_notice(
                "Unlock Cloak before changing KV cache sealing mode.".into(),
                cx,
            );
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.kv_cache_gen = s.kv_cache_gen.saturating_add(1);
            s.kv_cache_busy = true;
            s.status_notice = Some(
                pick(
                    persist,
                    "Activating sealed encrypted KV cache key…",
                    "Switching KV cache to ephemeral session key and shredding sealed key…",
                )
                .into(),
            );
            cx.notify();
            s.kv_cache_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let res = svc.kv_cache_set_sealed_persist(persist);
                    let snap = svc.kv_cache_snapshot();
                    (res, snap)
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.kv_cache_gen != captured_gen {
                    return;
                }
                s.kv_cache_busy = false;
                let (res, snap) = outcome;
                let active = snap.active_mode;
                let key_gen = snap.session_key_generation;
                apply_kv_snapshot_to_ui(s, snap);
                s.status_notice = Some(match res {
                    Ok(_) => format!(
                        "Encrypted KV cache active mode confirmed: {} (key gen {key_gen}).",
                        active.label()
                    ),
                    Err(err) => format!(
                        "KV cache mode update did not complete (active mode remains {}): {err}",
                        active.label()
                    ),
                });
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_kv_cache_shred_async(&self, cx: &mut Context<Self>) {
        if self.is_any_break_ui_active(cx) || !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.kv_cache_gen = s.kv_cache_gen.saturating_add(1);
            s.kv_cache_busy = true;
            s.status_notice = Some("Shredding encrypted KV cache blobs off UI thread…".into());
            cx.notify();
            s.kv_cache_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let res = svc.kv_cache_shred_all();
                    let snap = svc.kv_cache_snapshot();
                    (res, snap)
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.kv_cache_gen != captured_gen {
                    return;
                }
                s.kv_cache_busy = false;
                match outcome.0 {
                    Ok(shred) => {
                        let key_gen = shred.snapshot.session_key_generation;
                        apply_kv_snapshot_to_ui(s, shred.snapshot);
                        s.status_notice = Some(if shred.report.failed == 0 {
                            format!(
                                "Shredded encrypted KV cache ({}) and rotated session key \
                                 (gen {key_gen}; 0 entries remaining).",
                                human_plural(shred.report.removed, "disk blob", "disk blobs")
                            )
                        } else {
                            format!(
                                "KV cache shred incomplete: removed {}, failed {} ({} / {} \
                                 still on disk). Live key rotated to ephemeral (gen {key_gen}). \
                                 Error: {}",
                                shred.report.removed,
                                shred.report.failed,
                                human_plural(shred.report.remaining_entries, "entry", "entries"),
                                format_bytes(shred.report.remaining_bytes),
                                shred.report.first_error.as_deref().unwrap_or("I/O error"),
                            )
                        });
                    }
                    Err(err) => {
                        apply_kv_snapshot_to_ui(s, outcome.1);
                        s.status_notice = Some(format!("KV cache shred failed: {err}"));
                    }
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn prompt_and_inspect_local_model(
        &mut self,
        is_mlx: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let Some(svc_gen) = self
            .service
            .snapshot()
            .ok()
            .filter(|s| !s.locked)
            .map(|s| s.service_generation)
        else {
            return;
        };
        let prompt_title = pick(
            is_mlx,
            "Choose an Apple Silicon MLX Snapshot Folder",
            "Choose a Local GGUF Model File",
        );
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let (path_input, inspect_gen) = ui_ent.update(cx, |st, _| {
            st.studio_inspect_gen = st.studio_inspect_gen.saturating_add(1);
            (st.studio_local_path_input.clone(), st.studio_inspect_gen)
        });
        let win_handle = window.window_handle();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !is_mlx,
            directories: is_mlx,
            multiple: false,
            prompt: Some(prompt_title.into()),
        });
        cx.spawn(async move |weak, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            let Some(path) = picked.and_then(|mut v| v.pop()) else {
                return;
            };
            let display_path = path.to_string_lossy().into_owned();
            let _ = win_handle.update(cx, |_, window, cx| {
                let allowed = weak
                    .update(cx, |this, cx| {
                        let st = local_ui_entity(&this.window_id, cx).read(cx);
                        this.service
                            .snapshot()
                            .is_ok_and(|s| !s.locked && s.service_generation == svc_gen)
                            && st.studio_inspect_gen == inspect_gen
                            && st.studio_format_mlx == is_mlx
                            && !this.is_any_break_ui_active(cx)
                    })
                    .unwrap_or(false);
                if !allowed {
                    return;
                }
                if let Some(inp) = path_input.as_ref() {
                    inp.update(cx, |st, cx| st.set_value(display_path, window, cx));
                }
                let _ = weak.update(cx, |this, cx| {
                    this.trigger_studio_inspect_local_path(path, is_mlx, cx);
                });
            });
        })
        .detach();
    }

    fn trigger_studio_inspect_local_path(
        &self,
        path: PathBuf,
        is_mlx: bool,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            return;
        }
        if path.as_os_str().is_empty() {
            return self.update_local_ui(cx, |s| {
                s.studio_error = Some(
                    "Choose a local .gguf file or MLX folder, or paste its full path first.".into(),
                );
            });
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            if let Some(mut ab) = s.studio_inspect_abort.take() {
                ab.abort_now();
            }
            s.studio_inspect_gen = s.studio_inspect_gen.saturating_add(1);
            s.studio_inspecting = true;
            s.studio_error = None;
            s.studio_local_artifact = None;
            cx.notify();
            s.studio_inspect_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.studio_inspect_local_model(&path, is_mlx) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_inspect_gen != captured_gen {
                    return;
                }
                s.studio_inspecting = false;
                match res {
                    Ok(art) => {
                        s.studio_error = None;
                        s.status_notice = Some(format!(
                            "Inspected {} ({}) offline — review compatibility and click Import & \
                             Pin to add to Local Models.",
                            art.display_name,
                            art.compatibility.label()
                        ));
                        s.studio_local_artifact = Some(art);
                    }
                    Err(err) => {
                        s.studio_error = Some(err);
                    }
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_studio_import_local_artifact(&mut self, art: ModelArtifact, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.set_local_status_notice(
                "Unlock Cloak before importing a local model.".into(),
                cx,
            );
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.studio_import_gen = s.studio_import_gen.saturating_add(1);
            s.studio_importing = true;
            s.studio_error = None;
            cx.notify();
            s.studio_import_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let imported = svc.studio_import_local_artifact(&art)?;
                    let all_imported = svc.studio_list_imported_models();
                    let pinned = svc.studio_list_pinned_artifacts();
                    Ok::<_, String>((imported, all_imported, pinned))
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_import_gen != captured_gen {
                    return;
                }
                s.studio_importing = false;
                match res {
                    Ok((entry, all_imported, pinned)) => {
                        s.studio_imported_models = all_imported;
                        s.studio_pinned_store = pinned;
                        s.studio_error = None;
                        s.status_notice = Some(format!(
                            "Imported & pinned '{}' ({}) to imported-local-models.json. Active \
                             Chat conversation was left untouched.",
                            entry.display_name, entry.model_id
                        ));
                    }
                    Err(err) => {
                        s.studio_error = Some(err);
                    }
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_studio_remove_imported(&self, model_id: String, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.studio_import_gen = s.studio_import_gen.saturating_add(1);
            s.studio_importing = true;
            cx.notify();
            s.studio_import_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let removed = svc.studio_remove_imported_model(&model_id)?;
                    let all_imported = svc.studio_list_imported_models();
                    let pinned = svc.studio_list_pinned_artifacts();
                    Ok::<_, String>((removed, all_imported, pinned, model_id))
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_import_gen != captured_gen {
                    return;
                }
                s.studio_importing = false;
                match res {
                    Ok((removed, all_imported, pinned, mid)) => {
                        s.studio_imported_models = all_imported;
                        s.studio_pinned_store = pinned;
                        s.status_notice = Some(if removed {
                            format!(
                                "Removed imported pin '{mid}' from Cloak (original model files \
                                 stay untouched on disk)."
                            )
                        } else {
                            format!("Imported pin '{mid}' was already removed.")
                        });
                    }
                    Err(err) => s.studio_error = Some(err),
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_studio_pin_remote_artifact(&self, art: ModelArtifact, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let name = art.display_name.clone();
        let captured_gen = ent.update(cx, |s, cx| {
            s.studio_import_gen = s.studio_import_gen.saturating_add(1);
            s.studio_importing = true;
            cx.notify();
            s.studio_import_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { svc.studio_pin_remote_artifact(art) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_import_gen != captured_gen {
                    return;
                }
                s.studio_importing = false;
                match res {
                    Ok(pinned) => {
                        s.studio_pinned_store = pinned;
                        s.status_notice = Some(format!(
                            "Pinned Hugging Face metadata for '{name}' (not yet installed on disk)."
                        ));
                    }
                    Err(err) => s.studio_error = Some(err),
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_studio_remove_pinned_artifact(&self, artifact_id: String, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        let svc = self.service.clone();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            s.studio_import_gen = s.studio_import_gen.saturating_add(1);
            s.studio_importing = true;
            cx.notify();
            s.studio_import_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let _ = svc.studio_remove_pinned_artifact(&artifact_id)?;
                    Ok::<_, String>((
                        svc.studio_list_imported_models(),
                        svc.studio_list_pinned_artifacts(),
                    ))
                })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_import_gen != captured_gen {
                    return;
                }
                s.studio_importing = false;
                match res {
                    Ok((imported, pinned)) => {
                        s.studio_imported_models = imported;
                        s.studio_pinned_store = pinned;
                        s.status_notice = Some("Removed pinned model metadata.".into());
                    }
                    Err(err) => s.studio_error = Some(err),
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn build_hf_inspect_config(&self, cx: &App) -> HfInspectConfig {
        let sess = self.session.read(cx).clone();
        let data_dir = self.service.data_dir();
        HfInspectConfig {
            security_profile: sess.security_profile,
            offline_session_enforced: sess.offline_session_enforced,
            host_ram_bytes: detect_system_memory_gib()
                .unwrap_or(16)
                .saturating_mul(1_073_741_824),
            host_free_disk_bytes: available_volume_bytes(&data_dir),
            is_apple_silicon: is_apple_silicon_host(),
            ..HfInspectConfig::default()
        }
    }

    fn trigger_studio_hf_inspect(
        &self,
        repo_raw: String,
        preferred_file: Option<String>,
        is_mlx: bool,
        cx: &mut Context<Self>,
    ) {
        let sess = self.session.read(cx).clone();
        if sess.locked {
            return;
        }
        if !direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced) {
            let msg = blocked_download_reason(sess.security_profile, sess.offline_session_enforced);
            return self.update_local_ui(cx, |s| s.studio_error = Some(msg));
        }
        let repo_id = match normalize_hf_repo_id(&repo_raw) {
            Ok(id) => id,
            Err(err) => {
                return self.update_local_ui(cx, |s| s.studio_error = Some(err.to_string()));
            }
        };
        let cfg = self.build_hf_inspect_config(cx);
        let preferred_for_bg = preferred_file.clone();
        let (rx, abort) =
            bridge_tokio_oneshot_abortable(self.service.runtime_bridge(), async move {
                if is_mlx {
                    inspect_hf_mlx_repo(&repo_id, &cfg)
                        .await
                        .map(|m| (None, Some(m)))
                        .map_err(|e| e.to_string())
                } else {
                    inspect_hf_gguf_repo(&repo_id, preferred_for_bg.as_deref(), &cfg)
                        .await
                        .map(|g| (Some(g), None))
                        .map_err(|e| e.to_string())
                }
            });
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            if let Some(mut prev) = s.studio_inspect_abort.take() {
                prev.abort_now();
            }
            s.studio_inspect_abort = Some(abort);
            s.studio_inspect_gen = s.studio_inspect_gen.saturating_add(1);
            s.studio_inspecting = true;
            s.studio_error = None;
            s.studio_hf_selected_candidate = preferred_file.clone();
            if is_mlx {
                s.studio_hf_gguf = None;
            } else {
                s.studio_hf_mlx = None;
            }
            cx.notify();
            s.studio_inspect_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let outcome = recv_tokio_oneshot(rx, cx.background_executor())
                .await
                .unwrap_or_else(|| Err("Hugging Face inspection was interrupted.".into()));
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_inspect_gen != captured_gen {
                    return;
                }
                if let Some(mut ab) = s.studio_inspect_abort.take() {
                    ab.disarm();
                }
                s.studio_inspecting = false;
                match outcome {
                    Ok((gguf, mlx)) => {
                        if let Some(ref g) = gguf {
                            s.studio_hf_selected_candidate = g.selected_candidate_id.clone();
                        }
                        s.studio_hf_gguf = gguf;
                        s.studio_hf_mlx = mlx;
                        s.studio_error = None;
                    }
                    Err(err) => s.studio_error = Some(err),
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn trigger_studio_hf_search(&self, query: String, is_mlx: bool, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        if sess.locked {
            return;
        }
        if !direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced) {
            let msg = blocked_download_reason(sess.security_profile, sess.offline_session_enforced);
            return self.update_local_ui(cx, |s| s.studio_error = Some(msg));
        }
        let trimmed = query.trim().to_owned();
        if trimmed.is_empty() {
            return self.update_local_ui(cx, |s| {
                s.studio_error = Some("Enter a Hugging Face search query first.".into());
            });
        }
        let cfg = self.build_hf_inspect_config(cx);
        let (rx, abort) =
            bridge_tokio_oneshot_abortable(self.service.runtime_bridge(), async move {
                if is_mlx {
                    search_hf_mlx_repos(&trimmed, 8, &cfg)
                        .await
                        .map_err(|e| e.to_string())
                } else {
                    search_hf_gguf_repos(&trimmed, 8, &cfg)
                        .await
                        .map_err(|e| e.to_string())
                }
            });
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, cx| {
            if let Some(mut prev) = s.studio_search_abort.take() {
                prev.abort_now();
            }
            s.studio_search_abort = Some(abort);
            s.studio_search_gen = s.studio_search_gen.saturating_add(1);
            s.studio_searching = true;
            s.studio_error = None;
            cx.notify();
            s.studio_search_gen
        });
        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let outcome = recv_tokio_oneshot(rx, cx.background_executor())
                .await
                .unwrap_or_else(|| Err("Hugging Face search was interrupted.".into()));
            let _ = weak_ent.update(cx, |s, cx| {
                if s.studio_search_gen != captured_gen {
                    return;
                }
                if let Some(mut ab) = s.studio_search_abort.take() {
                    ab.disarm();
                }
                s.studio_searching = false;
                match outcome {
                    Ok(resp) => {
                        s.studio_hf_search = Some(resp);
                        s.studio_error = None;
                    }
                    Err(err) => s.studio_error = Some(err),
                }
                cx.notify();
            });
            let _ = weak_self.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn set_studio_format_mlx(&self, is_mlx: bool, cx: &mut Context<Self>) {
        self.update_local_ui(cx, |s| {
            if s.studio_format_mlx == is_mlx {
                return;
            }
            s.studio_format_mlx = is_mlx;
            if let Some(mut ab) = s.studio_inspect_abort.take() {
                ab.abort_now();
            }
            if let Some(mut ab) = s.studio_search_abort.take() {
                ab.abort_now();
            }
            s.studio_inspect_gen = s.studio_inspect_gen.saturating_add(1);
            s.studio_search_gen = s.studio_search_gen.saturating_add(1);
            s.studio_inspecting = false;
            s.studio_searching = false;
            s.studio_local_artifact = None;
            s.studio_hf_gguf = None;
            s.studio_hf_mlx = None;
            s.studio_hf_selected_candidate = None;
            s.studio_hf_search = None;
            s.studio_error = None;
        });
    }

    fn render_studio_inspector_panel(
        &self,
        online_ok: bool,
        sess: &crate::state::AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = local_ui_entity(&self.window_id, cx).read(cx);
        let (is_mlx, inspecting, searching, importing) = (
            ui.studio_format_mlx,
            ui.studio_inspecting,
            ui.studio_searching,
            ui.studio_importing,
        );
        let (local_path_in, hf_repo_in, hf_search_in) = (
            ui.studio_local_path_input.clone(),
            ui.studio_hf_repo_input.clone(),
            ui.studio_hf_search_input.clone(),
        );
        let (local_art, hf_gguf, hf_mlx, hf_sel, hf_search, err_msg) = (
            ui.studio_local_artifact.clone(),
            ui.studio_hf_gguf.clone(),
            ui.studio_hf_mlx.clone(),
            ui.studio_hf_selected_candidate.clone(),
            ui.studio_hf_search.clone(),
            ui.studio_error.clone(),
        );
        let imported_models = ui.studio_imported_models.clone();
        let pinned_meta_only: Vec<ModelArtifact> = ui
            .studio_pinned_store
            .artifacts
            .iter()
            .filter(|a| {
                !imported_models
                    .iter()
                    .any(|m| m.artifact_id.as_deref() == Some(a.artifact_id.as_str()))
            })
            .cloned()
            .collect();

        let policy_note = if sess.offline_session_enforced {
            "Offline Session is on. Local GGUF / MLX inspection & import work 100% offline; \
             Hugging Face lookups are blocked."
        } else if sess.security_profile == SecurityProfile::LocalOnly {
            "Local only enforces zero external egress. Import a local GGUF file or MLX folder \
             offline, or switch to Private cloud for bounded Hugging Face Range lookups."
        } else if sess.security_profile == SecurityProfile::AnonCloud {
            "Hugging Face lookups use direct HTTPS and are paused in Anonymous cloud. Import \
             locally offline or switch to Private cloud."
        } else {
            "Direct HTTPS bounded Range lookup to huggingface.co. Chat prompts are never sent \
             and inspection stays independent of the active Chat conversation."
        };

        let locked = sess.locked;
        let local_in_for_btn = local_path_in.clone();
        let hf_repo_for_btn = hf_repo_in.clone();
        let hf_search_for_btn = hf_search_in.clone();

        col()
            .child(grouped_rows(
                "studio-inspector-group",
                [
                    row_sub(
                        "Model Format & Offline Inspection",
                        "Inspect a local GGUF file or Apple Silicon MLX folder offline, review \
                         compatibility and RAM fit, then explicitly import/pin.",
                        wrap_bar()
                            .gap_1()
                            .child(choice_btn(
                                "studio-fmt-gguf",
                                "GGUF",
                                !is_mlx,
                                cx.listener(|this, _, _, cx| {
                                    this.set_studio_format_mlx(false, cx);
                                }),
                            ))
                            .child(choice_btn(
                                "studio-fmt-mlx",
                                "Apple Silicon MLX",
                                is_mlx,
                                cx.listener(|this, _, _, cx| {
                                    this.set_studio_format_mlx(true, cx);
                                }),
                            ))
                            .child(btn(
                                "studio-import-local-gguf",
                                pick(
                                    inspecting,
                                    "Inspecting…",
                                    pick(is_mlx, "Choose MLX Folder…", "Inspect Local GGUF…"),
                                ),
                                Btn::Primary,
                                inspecting || locked,
                                cx.listener(move |this, _, window, cx| {
                                    this.prompt_and_inspect_local_model(is_mlx, window, cx);
                                }),
                            )),
                        cx,
                    ),
                    kv_sub(
                        "Security Boundary & Policy",
                        policy_note,
                        pick(online_ok, "HF Range allowed", "Offline import only"),
                        cx,
                    ),
                ],
                cx,
            ))
            .child(input_bar(
                "studio-local-path-bar",
                local_path_in.as_ref(),
                btn(
                    "studio-inspect-path-btn",
                    pick(inspecting, "Inspecting…", "Inspect Path"),
                    Btn::Ghost,
                    inspecting || locked,
                    cx.listener(move |this, _, _, cx| {
                        let raw = read_input_trimmed(&local_in_for_btn, cx);
                        this.trigger_studio_inspect_local_path(
                            expand_user_local_path(&raw),
                            is_mlx,
                            cx,
                        );
                    }),
                ),
            ))
            .child(input_bar(
                "studio-hf-repo-bar",
                hf_repo_in.as_ref(),
                btn(
                    "studio-hf-inspect-btn",
                    pick(inspecting, "Inspecting…", "Inspect HF Repo"),
                    Btn::Ghost,
                    inspecting || !online_ok || locked,
                    cx.listener(move |this, _, _, cx| {
                        let raw = read_input_trimmed(&hf_repo_for_btn, cx);
                        this.trigger_studio_hf_inspect(raw, None, is_mlx, cx);
                    }),
                ),
            ))
            .child(input_bar(
                "studio-hf-search-bar",
                hf_search_in.as_ref(),
                btn(
                    "studio-hf-search-btn",
                    pick(searching, "Searching…", "Search HF"),
                    Btn::Ghost,
                    searching || !online_ok || locked,
                    cx.listener(move |this, _, _, cx| {
                        let raw = read_input_trimmed(&hf_search_for_btn, cx);
                        this.trigger_studio_hf_search(raw, is_mlx, cx);
                    }),
                ),
            ))
            .when_some(err_msg, |el, msg| {
                el.child(banner(NoticeTone::ErrorRed, "Model Studio", msg, cx))
            })
            .when_some(local_art, |el, art| {
                el.child(self.render_local_artifact_preview_card(art, importing || locked, cx))
            })
            .when_some(hf_search, |el, resp| {
                el.child(self.render_hf_search_results_card(
                    resp,
                    is_mlx,
                    inspecting || locked,
                    hf_repo_in.clone(),
                    cx,
                ))
            })
            .when_some(hf_gguf, |el, insp| {
                el.child(self.render_hf_gguf_inspection_card(
                    insp,
                    hf_sel.as_deref(),
                    inspecting || locked,
                    importing || locked,
                    cx,
                ))
            })
            .when_some(hf_mlx, |el, insp| {
                el.child(self.render_hf_mlx_inspection_card(insp, importing || locked, cx))
            })
            .when(!imported_models.is_empty(), |el| {
                el.child(self.render_persisted_imported_models_card(
                    imported_models,
                    importing || locked,
                    cx,
                ))
            })
            .when(!pinned_meta_only.is_empty(), |el| {
                el.child(self.render_pinned_metadata_card(
                    pinned_meta_only,
                    importing || locked,
                    cx,
                ))
            })
            .into_any_element()
    }

    fn render_local_artifact_preview_card(
        &self,
        art: ModelArtifact,
        importing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let can_import = art.compatibility.is_installable();
        let reason = verdict_reason_text(&art.compatibility).map(str::to_owned);
        let path_str = match &art.provenance {
            cloak_core::local_models_studio::ArtifactProvenance::LocalFile { path } => path.clone(),
            cloak_core::local_models_studio::ArtifactProvenance::HuggingFace {
                repo_id, ..
            } => repo_id.clone(),
        };
        let art_for_import = art.clone();
        section_card(
            "studio-local-inspection-preview",
            format!("Local Inspection Preview · {}", art.display_name),
            Some(middle_truncate(&path_str, 72).into()),
            cx,
        )
        .child(
            wrap_bar()
                .justify_between()
                .child(local_boundary_pill(
                    art.compatibility.label(),
                    verdict_badge_tone(&art.compatibility),
                    cx,
                ))
                .child(btn_pair(
                    v_btn(
                        "studio-local-import-pin-btn",
                        pick(importing, "Importing…", "Import & Pin to Local Models"),
                        Btn::Primary,
                        importing || !can_import,
                        move |t, cx| {
                            t.trigger_studio_import_local_artifact(art_for_import.clone(), cx)
                        },
                        cx,
                    ),
                    v_ghost(
                        "studio-local-clear-preview",
                        "Dismiss",
                        |t, cx| t.update_local_ui(cx, |s| s.studio_local_artifact = None),
                        cx,
                    ),
                )),
        )
        .when_some(reason, |el, r| el.child(quiet_value(r, cx)))
        .child(render_artifact_summary_lines(&art, cx))
    }

    fn render_hf_search_results_card(
        &self,
        resp: HfSearchResponse,
        is_mlx: bool,
        inspecting: bool,
        hf_repo_in: Option<Entity<gpui_kit::component::input::InputState>>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hits = resp.hits;
        section_card(
            "studio-hf-search-results",
            format!(
                "Hugging Face {} Results ({})",
                pick(is_mlx, "MLX", "GGUF"),
                hits.len()
            ),
            Some(resp.privacy_notice.into()),
            cx,
        )
        .when(hits.is_empty(), |el| {
            el.child(quiet_value("No matching repositories found.", cx))
        })
        .children(hits.into_iter().take(8).enumerate().map(|(ix, hit)| {
            let repo = hit.repo_id.clone();
            let repo_input = hf_repo_in.clone();
            let gated_note = pick(hit.gated, " · Gated", "");
            row_sub(
                middle_truncate(&hit.repo_id, 56),
                format!(
                    "{} downloads · {} likes{gated_note}",
                    format_thousands(hit.downloads),
                    format_thousands(hit.likes)
                ),
                btn(
                    format!("studio-hf-hit-inspect-{ix}"),
                    "Inspect",
                    Btn::Ghost,
                    inspecting,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(inp) = repo_input.as_ref() {
                            inp.update(cx, |st, cx| st.set_value(repo.clone(), window, cx));
                        }
                        this.trigger_studio_hf_inspect(repo.clone(), None, is_mlx, cx);
                    }),
                ),
                cx,
            )
        }))
    }

    fn render_hf_gguf_inspection_card(
        &self,
        insp: HfRepoInspection,
        selected_cand: Option<&str>,
        inspecting: bool,
        importing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current_id = selected_cand
            .map(str::to_owned)
            .or_else(|| insp.selected_candidate_id.clone())
            .or_else(|| insp.candidates.first().map(|c| c.id.clone()));
        let repo_for_var = insp.repo_id.clone();
        let reason = verdict_reason_text(&insp.compatibility).map(str::to_owned);
        let commit_short: String = insp.commit_sha.chars().take(12).collect();
        let range_note = insp.inspect_stats.map(|st| {
            format!(
                "Bounded HTTP Range: {} · {} fetched",
                human_plural(st.requests_used, "request", "requests"),
                format_bytes(st.bytes_fetched)
            )
        });
        let pin_btn = insp.selected_artifact.clone().map(|art| {
            let can_pin = insp.compatibility.is_installable();
            v_btn(
                "studio-hf-pin-meta-btn",
                pick(importing, "Pinning…", "Pin HF Metadata"),
                Btn::Primary,
                importing || !can_pin,
                move |t, cx| t.trigger_studio_pin_remote_artifact(art.clone(), cx),
                cx,
            )
        });
        section_card(
            "studio-hf-gguf-card",
            format!("HF GGUF Inspection · {}", insp.repo_id),
            Some(format!("Commit {} · {}", commit_short, insp.privacy_notice).into()),
            cx,
        )
        .child(
            wrap_bar()
                .justify_between()
                .child(local_boundary_pill(
                    insp.compatibility.label(),
                    verdict_badge_tone(&insp.compatibility),
                    cx,
                ))
                .child(
                    row_wrap()
                        .when_some(pin_btn, |bar, b| bar.child(b))
                        .child(v_ghost(
                            "studio-hf-gguf-dismiss",
                            "Dismiss",
                            |t, cx| t.update_local_ui(cx, |s| s.studio_hf_gguf = None),
                            cx,
                        )),
                ),
        )
        .when_some(insp.gated_notice, |el, n| {
            el.child(banner(
                NoticeTone::SecurityOrange,
                "Gated Repository",
                n,
                cx,
            ))
        })
        .when_some(reason, |el, r| el.child(quiet_value(r, cx)))
        .when_some(range_note, |el, n| el.child(quiet_value(n, cx)))
        .when(insp.candidates.len() > 1, |el| {
            el.child(quiet_value("Choose GGUF variant to inspect:", cx))
                .child(
                    wrap_bar()
                        .gap_1()
                        .children(
                            insp.candidates
                                .iter()
                                .take(10)
                                .enumerate()
                                .map(|(ix, cand)| {
                                    let is_sel = current_id.as_deref() == Some(cand.id.as_str());
                                    let repo_c = repo_for_var.clone();
                                    let cid = cand.id.clone();
                                    let sz = cand
                                        .total_bytes_known
                                        .map(|b| format!(" · {}", format_bytes(b)))
                                        .unwrap_or_default();
                                    let lbl = format!("{}{sz}", cand.quant_label);
                                    btn(
                                        format!("studio-hf-cand-{ix}"),
                                        lbl,
                                        if is_sel { Btn::Primary } else { Btn::Ghost },
                                        inspecting,
                                        ws_cb(
                                            move |t, cx| {
                                                t.trigger_studio_hf_inspect(
                                                    repo_c.clone(),
                                                    Some(cid.clone()),
                                                    false,
                                                    cx,
                                                )
                                            },
                                            cx,
                                        ),
                                    )
                                }),
                        ),
                )
        })
        .when_some(insp.selected_artifact, |el, art| {
            el.child(render_artifact_summary_lines(&art, cx))
        })
    }

    fn render_hf_mlx_inspection_card(
        &self,
        insp: HfMlxInspection,
        importing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let reason = verdict_reason_text(&insp.compatibility).map(str::to_owned);
        let commit_short: String = insp.commit_sha.chars().take(12).collect();
        let pin_btn = insp.artifact.clone().map(|art| {
            let can_pin = insp.compatibility.is_installable();
            v_btn(
                "studio-hf-mlx-pin-btn",
                pick(importing, "Pinning…", "Pin HF Metadata"),
                Btn::Primary,
                importing || !can_pin,
                move |t, cx| t.trigger_studio_pin_remote_artifact(art.clone(), cx),
                cx,
            )
        });
        section_card(
            "studio-hf-mlx-card",
            format!("HF MLX Inspection · {}", insp.repo_id),
            Some(format!("Commit {} · {}", commit_short, insp.privacy_notice).into()),
            cx,
        )
        .child(
            wrap_bar()
                .justify_between()
                .child(local_boundary_pill(
                    insp.compatibility.label(),
                    verdict_badge_tone(&insp.compatibility),
                    cx,
                ))
                .child(
                    row_wrap()
                        .when_some(pin_btn, |bar, b| bar.child(b))
                        .child(v_ghost(
                            "studio-hf-mlx-dismiss",
                            "Dismiss",
                            |t, cx| t.update_local_ui(cx, |s| s.studio_hf_mlx = None),
                            cx,
                        )),
                ),
        )
        .when_some(insp.gated_notice, |el, n| {
            el.child(banner(
                NoticeTone::SecurityOrange,
                "Gated Repository",
                n,
                cx,
            ))
        })
        .when_some(reason, |el, r| el.child(quiet_value(r, cx)))
        .when_some(insp.artifact, |el, art| {
            el.child(render_artifact_summary_lines(&art, cx))
        })
    }

    fn render_persisted_imported_models_card(
        &self,
        models: Vec<PersistedImportedModel>,
        importing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        section_card(
            "studio-imported-models-card",
            format!("Persisted Imported Local Models ({})", models.len()),
            Some(
                "Saved to <data_dir>/imported-local-models.json (0600) so they survive restart."
                    .into(),
            ),
            cx,
        )
        .children(models.into_iter().enumerate().map(|(ix, m)| {
            let mid = m.model_id.clone();
            let quant = m.quant_label.as_deref().unwrap_or(&m.format);
            let ctx = m
                .context_length
                .map(|c| format!(" · {} ctx", format_thousands(c as u64)))
                .unwrap_or_default();
            card_box(format!("studio-imported-row-{ix}"), cx)
                .child(row_sub(
                    format!("{} · {}", m.display_name, m.compatibility),
                    format!(
                        "{quant}{ctx} · {} · {}",
                        format_bytes(m.total_bytes),
                        middle_truncate(&m.path, 58)
                    ),
                    v_btn(
                        format!("studio-remove-imported-{ix}"),
                        "Remove Pin",
                        Btn::Danger,
                        importing,
                        move |t, cx| t.trigger_studio_remove_imported(mid.clone(), cx),
                        cx,
                    ),
                    cx,
                ))
                .child(selectable_mono(
                    format!("studio-imported-id-{ix}"),
                    format!("id={} · imported {}", m.model_id, m.imported_at),
                    cx,
                ))
        }))
    }

    fn render_pinned_metadata_card(
        &self,
        artifacts: Vec<ModelArtifact>,
        importing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        section_card(
            "studio-pinned-meta-card",
            format!("Pinned Model Metadata ({})", artifacts.len()),
            Some("Stored in <data_dir>/local-model-pins.json.".into()),
            cx,
        )
        .children(artifacts.into_iter().enumerate().map(|(ix, art)| {
            let aid = art.artifact_id.clone();
            row_sub(
                format!("{} · {}", art.display_name, art.compatibility.label()),
                format!("{} · {}", art.badge_text, art.resource_estimate.fit_summary),
                v_btn(
                    format!("studio-remove-pin-{ix}"),
                    "Remove",
                    Btn::Ghost,
                    importing,
                    move |t, cx| t.trigger_studio_remove_pinned_artifact(aid.clone(), cx),
                    cx,
                ),
                cx,
            )
        }))
    }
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
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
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
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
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
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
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
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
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
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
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
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
        let _ = svc.handle_lifecycle_event(LifecycleEvent::SecurityProfileChanged(
            SecurityProfile::PrivateCloud,
        ));
        let _ = svc.handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence);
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
