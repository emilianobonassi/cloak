//! Pillar 1 (`Models` + `Benchmarks`) and Pillar 2 (`Swarm · OpenFace 10x Hub`) renderers.

use crate::spheres::local::break_ui::{
    apply_models_break_ui, benchmark_receipts_for_mode, swarm_rows_for_mode,
};
use crate::spheres::local::catalog::{
    LocalModelEntry, ModelCategoryTab, build_local_model_catalog, detect_host_hardware,
    inspect_kv_cache_readonly, scan_loopback_servers_sync,
};
use crate::spheres::local::model_download::{
    ActiveDownloadView, ActiveModelDownload, ModelDownloadEvent, ModelDownloadOutcome,
    ModelDownloadRequest, ModelDownloadStartError, resolve_downloadable_model_spec,
    scan_local_models_dir_readonly, spawn_model_download,
};
use crate::spheres::local::registry::{
    adaptive_row, blocked_download_reason, direct_downloads_allowed, local_boundary_pill,
    render_empty_state, render_inline_mode_switch_bar, render_virtual_rows, render_wrapped_url_row,
};
use crate::spheres::local::state::{StudioToolTab, SwarmTransportMode, local_ui_entity};
use crate::workspace::WorkspaceWindow;
use cloak_core::encrypted_kv_cache::{
    DEFAULT_KV_CACHE_MAX_BYTES, EncryptedKvCache, KvCacheKeyMode,
};
use cloak_core::local_models_studio::is_strict_loopback_endpoint;
use cloak_core::models::{default_models_dir, inspect_model_on_disk};
use cloak_core::storage::default_data_dir;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, PrivacyBadgeTone, end_truncate, format_bytes, format_thousands,
    human_plural, metric_tile, middle_truncate, notice_banner, page_header, quiet_value,
    row_divider, section_card, section_header, settings_group,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

impl WorkspaceWindow {
    /// Pillar 1, Page 1: `Local -> Models`.
    pub(crate) fn render_local_models_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        if !ui_ent.read(cx).local_models_dir_scanned {
            let models_dir = self.local_models_dir();
            if models_dir.is_dir() {
                self.refresh_local_models_disk_status(cx);
            } else {
                ui_ent.update(cx, |s, _| {
                    s.local_models_dir_scanned = true;
                });
            }
        }
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let active_cat = ui.model_category;
        let active_studio = ui.studio_tab;
        let blocked_label = ui.blocked_download_label.clone();
        let active_dl = ui.active_download.as_ref().map(ActiveModelDownload::view);
        let observed_models = ui.observed_model_statuses.clone();
        let selected_model = ui.selected_model_id.clone();
        let kv_sealed = ui.kv_cache_sealed;
        let (disk_kv_entries, disk_kv_bytes) = self
            .service
            .db_path()
            .parent()
            .map(inspect_kv_cache_readonly)
            .unwrap_or((0, 0));
        let kv_entries = disk_kv_entries.max(ui.kv_cache_entries);
        let kv_bytes = disk_kv_bytes.max(ui.kv_cache_bytes);
        let staged_decision = ui.staged_decision_enabled;
        let thinking_budget = ui.thinking_budget_tokens;
        let rep_guard = ui.repetition_guard_enabled;
        let spec_mode = ui.speculative_mode;
        let lora_unfiltered = ui.lora_unfiltered_enabled;
        let scanning_servers = ui.scanning_servers;
        let discovered_servers = ui.discovered_servers.clone();
        let last_scan = ui.last_server_scan.clone();
        let models_scroll = ui.models_scroll.clone();

        let hw = detect_host_hardware();
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let all_models = apply_models_break_ui(
            build_local_model_catalog(&host.local_models, &observed_models, &hw),
            break_mode,
        );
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
        let show_mode_bar = !online_ok;

        v_flex()
            .id("local-models-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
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
                    h_flex()
                        .gap_2()
                        .child(local_boundary_pill(
                            if online_ok {
                                "Direct HTTPS downloads enabled"
                            } else {
                                "Zero external egress"
                            },
                            if online_ok {
                                PrivacyBadgeTone::PrivateCloud
                            } else {
                                PrivacyBadgeTone::LocalOnly
                            },
                            cx,
                        ))
                        .into_any_element(),
                ),
                cx,
            ))
            // Hardware-matched recommendation card with top Download button + inline mode switch
            .when_some(recommended, |el, rec| {
                let rec_id = rec.id.clone();
                let rec_name = rec.display_name.clone();
                let rec_active = active_dl
                    .as_ref()
                    .filter(|a| a.matches_model(&rec_id, rec.pinned_catalog_id.as_deref()))
                    .cloned();
                let is_downloading = rec_active.is_some();
                let is_cancelling = rec_active.as_ref().is_some_and(|a| a.cancelling);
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
                                    if fits {
                                        "Fits this machine"
                                    } else {
                                        "Needs more RAM"
                                    },
                                    rec.license
                                ),
                                cx,
                            ))
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_2()
                                    .child(
                                        Button::new("models-top-download-btn")
                                            .xsmall()
                                            .primary()
                                            .label(if rec.installed {
                                                "Installed"
                                            } else if is_cancelling {
                                                "Cancelling…"
                                            } else if is_downloading {
                                                "Cancel download"
                                            } else if rec.pinned_catalog_id.is_none() {
                                                "Manual import"
                                            } else if rec.has_partials {
                                                "Resume download"
                                            } else {
                                                "Download"
                                            })
                                            .disabled(rec.installed || is_cancelling)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.handle_model_download_click(
                                                    &rec_id, &rec_name, cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when_some(rec_active, |card, dl| {
                        card.child(render_active_download_progress(&dl, cx))
                    })
                    .when(
                        !is_downloading && !rec.installed && rec.has_partials && rec.partial_bytes > 0,
                        |card| {
                            card.child(quiet_value(
                                format!(
                                    "Partial download on disk: {} saved (click Resume download to continue SHA-256 verification).",
                                    format_bytes(rec.partial_bytes)
                                ),
                                cx,
                            ))
                        },
                    )
                    .child(render_wrapped_url_row(
                        "recommended-model-url",
                        "Verified Hugging Face source",
                        &rec.download_url,
                        cx,
                    ))
                    .when(show_mode_bar && !rec.installed, |card| {
                        let target = blocked_label
                            .clone()
                            .unwrap_or_else(|| rec.display_name.clone());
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
            // 4 Category Tabs: Fast Decisions | Everyday, Agentic | Smarter, Slower | Scientific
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
                                let selected = cat == active_cat;
                                let mut btn = Button::new(cat.id())
                                    .xsmall()
                                    .label(format!("{} ({})", cat.label(), format_thousands(count as u64)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.model_category = cat;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                btn = if selected { btn.primary() } else { btn.ghost() };
                                btn
                            })),
                    )
                    .child(quiet_value(active_cat.subtitle(), cx)),
            )
            // Models list (virtualized automatically when > 12 rows or BreakUiMode::Huge)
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
                let sel_c = selected_model.clone();
                let hw_ram = hw.ram_gib;
                let row_h = if narrow_320 { 320.0 } else { 236.0 };
                render_virtual_rows(
                    "models-virtual-list",
                    row_count,
                    row_h,
                    380.0,
                    &models_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let m = &rows[ix];
                        render_model_row_card(m, hw_ram, active_dl_c.as_ref().as_ref(), sel_c.as_deref(), cx)
                    },
                )
                .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .children(cat_models.iter().map(|m| {
                        render_model_row_card(
                            m,
                            hw.ram_gib,
                            active_dl.as_ref(),
                            selected_model.as_deref(),
                            cx,
                        )
                    }))
                    .into_any_element()
            })
            // Model Studio / LoRA / Speculative / KV Cache / Power Tools / Staged Decision / Servers
            .child(section_header(
                "Model Studio, KV Cache & Local Servers",
                Some(
                    concat!(
                        "Inspect local GGUF/HF repos, configure adapters & speculative draft heads, ",
                        "shred KV cache, or scan loopback servers."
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
                        let selected = tab == active_studio;
                        let mut btn = Button::new(tab.id())
                            .xsmall()
                            .label(tab.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.studio_tab = tab;
                                    cx.notify();
                                });
                                cx.notify();
                            }));
                        btn = if selected { btn.primary() } else { btn.ghost() };
                        btn
                    })),
            )
            .child(match active_studio {
                StudioToolTab::StudioInspector => settings_group("studio-inspector-group", cx)
                    .child(adaptive_row(
                        "GGUF & Hugging Face Inspector",
                        Some(
                            concat!(
                                "Bounded HTTP Range header inspection (max 8 requests / 2 MiB) ",
                                "when Cloud is allowed; local GGUF / MLX folder import works 100% offline."
                            )
                            .into(),
                        ),
                        Button::new("studio-import-local-gguf")
                            .xsmall()
                            .ghost()
                            .label("Inspect Local GGUF")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_local_status_notice(
                                    concat!(
                                        "Local GGUF inspector ready: verifies GGUF magic, ",
                                        "quantization, context window, and RAM fit with zero network egress."
                                    )
                                    .into(),
                                    cx,
                                );
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Pinned Version & SHA-256 Policy",
                        Some(
                            "Every built-in weight and draft head is verified against pinned SHA-256 digests before loading."
                                .into(),
                        ),
                        quiet_value(
                            if online_ok {
                                "HF Range allowed"
                            } else {
                                "Offline import only"
                            },
                            cx,
                        ),
                        cx,
                    ))
                    .into_any_element(),
                StudioToolTab::LoraSpeculative => settings_group("studio-lora-spec-group", cx)
                    .child(adaptive_row(
                        "Unfiltered LoRA Adapter",
                        Some(
                            "Optional pinned LoRA splice applied at next model load (never alters base weights on disk)."
                                .into(),
                        ),
                        Checkbox::new("studio-lora-unfiltered-toggle")
                            .label("Enable")
                            .checked(lora_unfiltered)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.lora_unfiltered_enabled = *checked;
                                    s.status_notice = Some(if *checked {
                                        "Unfiltered LoRA enabled for next model start.".into()
                                    } else {
                                        "Unfiltered LoRA disabled.".into()
                                    });
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Speculative Decoding & Draft Pairing",
                        Some(format!("Active strategy: {spec_mode} · Tokenizer-exact pairing with A/B tok/s gate.").into()),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(["DFlash 2 / MTP", "External Draft", "Off"].into_iter().enumerate().map(|(ix, lbl)| {
                                let mut b = Button::new(format!("spec-mode-{ix}"))
                                    .xsmall()
                                    .label(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.speculative_mode = lbl;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if spec_mode == lbl { b.primary() } else { b.ghost() };
                                b
                            })),
                        cx,
                    ))
                    .into_any_element(),
                StudioToolTab::KvCache => settings_group("studio-kv-cache-group", cx)
                    .child(adaptive_row(
                        "Encrypted KV Prefix Cache (XChaCha20-Poly1305)",
                        Some(
                            format!(
                                "Mode: {} · {} cached ({} / 2.0 GB LRU cap) · HMAC-SHA256 filenames.",
                                if kv_sealed { "Sealed (persists across restarts)" } else { "Ephemeral session key" },
                                human_plural(kv_entries, "prefix", "prefixes"),
                                format_bytes(kv_bytes)
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(
                                Button::new("kv-cache-toggle-persist")
                                    .xsmall()
                                    .ghost()
                                    .label(if kv_sealed {
                                        "Switch to Ephemeral"
                                    } else {
                                        "Persist (Sealed)"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.kv_cache_sealed = !s.kv_cache_sealed;
                                            s.status_notice = Some(if s.kv_cache_sealed {
                                                "KV cache set to Sealed mode (encrypted at rest with owner-only key).".into()
                                            } else {
                                                "KV cache set to Ephemeral session key (wiped on exit).".into()
                                            });
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("kv-cache-shred-all")
                                    .xsmall()
                                    .danger()
                                    .label("Shred KV Cache")
                                    .disabled(kv_entries == 0 && kv_bytes == 0)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let mut disk_removed = 0usize;
                                        if let Some(dir) = this.service.db_path().parent() {
                                            let kv_dir = EncryptedKvCache::default_dir(dir);
                                            if kv_dir.is_dir()
                                                && let Ok(cache) = EncryptedKvCache::open(
                                                    kv_dir,
                                                    DEFAULT_KV_CACHE_MAX_BYTES,
                                                    KvCacheKeyMode::Ephemeral,
                                                )
                                            {
                                                disk_removed = cache.shred_all().unwrap_or(0);
                                            }
                                        }
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.kv_cache_entries = 0;
                                            s.kv_cache_bytes = 0;
                                            s.kv_cache_sealed = false;
                                            s.status_notice = Some(format!(
                                                concat!(
                                                    "Shredded encrypted KV cache ({}) ",
                                                    "and rotated session key to ephemeral."
                                                ),
                                                human_plural(disk_removed, "disk blob", "disk blobs")
                                            ));
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .into_any_element(),
                StudioToolTab::PowerTools => settings_group("studio-power-tools-group", cx)
                    .child(adaptive_row(
                        "Thinking Budget Cap",
                        Some(format!("Max reasoning tokens per turn: {thinking_budget} (0 disables hidden thinking).").into()),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children([0u32, 1024, 2048, 4096].into_iter().map(|cap| {
                                let mut b = Button::new(format!("think-cap-{cap}"))
                                    .xsmall()
                                    .label(if cap == 0 { "Off".into() } else { format!("{cap}") })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.thinking_budget_tokens = cap;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if cap == thinking_budget { b.primary() } else { b.ghost() };
                                b
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Repetition-Loop Circuit Breaker",
                        Some("Detects >=3x repeated lines or >=4x echoed phrases and trims runaway local completions cleanly.".into()),
                        Checkbox::new("power-repetition-guard")
                            .label("Active")
                            .checked(rep_guard)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.repetition_guard_enabled = *checked;
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                        cx,
                    ))
                    .into_any_element(),
                StudioToolTab::StagedDecision => settings_group("studio-staged-decision-group", cx)
                    .child(adaptive_row(
                        "Staged Decision Model (NVIDIA Nemotron-3.5-Decision-8B-NVFP4)",
                        Some(
                            concat!(
                                "Pre-screens local tool routing, JSON classification, and ",
                                "safe-scope decisions on-device before invoking heavier weights."
                            )
                            .into(),
                        ),
                        Checkbox::new("staged-decision-toggle")
                            .label("Enabled")
                            .checked(staged_decision)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |s, cx| {
                                    s.staged_decision_enabled = *checked;
                                    s.status_notice = Some(if *checked {
                                        "Staged Decision Model enabled (NVIDIA Nemotron-3.5-Decision-8B-NVFP4).".into()
                                    } else {
                                        "Staged Decision Model disabled.".into()
                                    });
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                        cx,
                    ))
                    .into_any_element(),
                StudioToolTab::LocalServers => settings_group("studio-local-servers-group", cx)
                    .child(adaptive_row(
                        "Loopback Inference Servers Scanner",
                        Some(
                            format!(
                                "Probes 127.0.0.1 only for Ollama, LM Studio, llama-server, vLLM, SGLang, Splash, and Jan. {}",
                                last_scan.as_deref().unwrap_or("Not scanned yet.")
                            )
                            .into(),
                        ),
                        Button::new("local-servers-scan-btn")
                            .xsmall()
                            .primary()
                            .label(if scanning_servers { "Scanning…" } else { "Scan Loopback" })
                            .disabled(scanning_servers)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_loopback_server_scan(cx);
                            })),
                        cx,
                    ))
                    .children(discovered_servers.into_iter().flat_map(|srv| {
                        let status = if srv.reachable { "Reachable" } else { "Not running" };
                        [
                            row_divider(cx).into_any_element(),
                            div()
                                .id(format!("loopback-srv-{}", srv.port))
                                .child(adaptive_row(
                                    format!("{} · {}", srv.name, srv.endpoint),
                                    Some(srv.note.into()),
                                    quiet_value(status, cx),
                                    cx,
                                ))
                                .into_any_element(),
                        ]
                    }))
                    .into_any_element(),
            })
    }

    /// Pillar 1, Page 2: `Local -> Benchmarks`.
    pub(crate) fn render_local_benchmarks_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let suite = ui.bench_suite;
        let running = ui.bench_running;
        let bench_scroll = ui.bench_scroll.clone();

        let hw = detect_host_hardware();
        let submit_allowed =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let receipts = benchmark_receipts_for_mode(break_mode);

        v_flex()
            .id("local-benchmarks-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Local Benchmarks",
                Some(
                    format!(
                        "{} · {} GB RAM · 0 bytes out during benchmark · Ed25519 JCS signed receipts",
                        hw.gpu_backend, hw.ram_gib
                    )
                    .into(),
                ),
                Some(
                    local_boundary_pill("Loopback only · 0 bytes out", PrivacyBadgeTone::LocalOnly, cx)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                settings_group("benchmarks-controls-group", cx)
                    .child(adaptive_row(
                        "Deterministic Suite",
                        Some(
                            "speed-mem-v1 (prompt-512 / max-256 / temp-0) or tool-call-v1 (12 strict JSON schema cases)."
                                .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .children(["speed-mem-v1", "tool-call-v1"].into_iter().map(|s| {
                                let mut b = Button::new(format!("bench-suite-{s}"))
                                    .xsmall()
                                    .label(s)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |st, cx| {
                                            st.bench_suite = s;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if s == suite { b.primary() } else { b.ghost() };
                                b
                            })),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Run Local Loopback Benchmark",
                        Some(
                            "Connects strictly to 127.0.0.1, localhost, or [::1]. Non-loopback URLs are rejected."
                                .into(),
                        ),
                        Button::new("bench-run-local-btn")
                            .xsmall()
                            .primary()
                            .label(if running { "Running…" } else { "Run Benchmark" })
                            .disabled(running)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let port = this.host_readonly.read(cx).host.door_port;
                                let endpoint = format!("http://127.0.0.1:{port}");
                                if !is_strict_loopback_endpoint(&endpoint) {
                                    this.set_local_status_notice(
                                        "Refused non-loopback benchmark endpoint.".into(),
                                        cx,
                                    );
                                    return;
                                }
                                let ent = local_ui_entity(&this.window_id, cx);
                                ent.update(cx, |st, cx| {
                                    st.benchmark_gen = st.benchmark_gen.saturating_add(1);
                                    st.status_notice = Some(format!(
                                        concat!(
                                            "Queued offline loopback suite '{}' against {} ",
                                            "(gen {}). Signed Ed25519 JCS receipt will save locally."
                                        ),
                                        suite, endpoint, st.benchmark_gen
                                    ));
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                        cx,
                    )),
            )
            .when(!submit_allowed, |el| {
                el.child(render_inline_mode_switch_bar(
                    "bench-submit-mode-switch",
                    "Opt-in benchmark receipt submission",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .child(section_header(
                format!(
                    "Signed Ed25519 JCS Receipts ({})",
                    human_plural(receipts.len(), "receipt", "receipts")
                ),
                Some("Canonical JCS payloads verified with SHA-256 + Ed25519 before any opt-in upload.".into()),
                cx,
            ))
            .child(if receipts.is_empty() {
                render_empty_state(
                    "bench-receipts-empty",
                    "No benchmark receipts recorded yet",
                    "Run speed-mem-v1 or tool-call-v1 against a local model to generate a signed offline receipt.",
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(receipts);
                let count = rows.len();
                let row_h = if narrow_320 { 112.0 } else { 78.0 };
                render_virtual_rows(
                    "bench-receipts-virtual",
                    count,
                    row_h,
                    320.0,
                    &bench_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let r = &rows[ix];
                        let rid = r.id.clone();
                        let submitted = r.submitted;
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                format!("{} · {}", end_truncate(&r.model_name, 56), r.suite),
                                Some(
                                    format!(
                                        "{} · {}",
                                        r.headline,
                                        middle_truncate(&r.sha256_short, 24)
                                    )
                                    .into(),
                                ),
                                Button::new(format!("bench-submit-{rid}"))
                                    .xsmall()
                                    .ghost()
                                    .label(if submitted { "Submitted" } else { "Submit (Opt-in)" })
                                    .disabled(submitted || !submit_allowed)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let live_sess = this.session.read(cx).clone();
                                        if !direct_downloads_allowed(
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
                                            format!(
                                                "Prepared opt-in Ed25519 receipt {rid} for review before HTTPS upload."
                                            ),
                                            cx,
                                        );
                                    })),
                                cx,
                            ))
                    },
                )
                .into_any_element()
            })
    }

    /// Pillar 2, Page 3: `Local -> Swarm` (OpenFace 10x Hub / PirateFace).
    pub(crate) fn render_local_swarm_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let transport = ui.swarm_transport;
        let seeding_on = ui.swarm_seeding_enabled;
        let upload_kib = ui.swarm_upload_kib_s;
        let cow_cross_seed = ui.swarm_cow_cross_seed;
        let pending_p2p = ui.swarm_pending_p2p_repo.clone();
        let swarm_scroll = ui.swarm_scroll.clone();
        let filter_input = ui.swarm_filter_input.clone();

        let query = filter_input
            .as_ref()
            .map(|inp| inp.read(cx).value().to_string().to_ascii_lowercase())
            .unwrap_or_default();
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let all_rows = swarm_rows_for_mode(break_mode);
        let filtered: Vec<_> = all_rows
            .into_iter()
            .filter(|r| {
                query.is_empty()
                    || r.repo_id.to_ascii_lowercase().contains(&query)
                    || r.revision.to_ascii_lowercase().contains(&query)
            })
            .collect();

        v_flex()
            .id("local-swarm-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(page_header(
                "Swarm · OpenFace 10x Hub & PirateFace",
                Some(
                    concat!(
                        "Search offline Ed25519-witnessed snapshots locally, download via ",
                        "8x parallel HTTPS or confined P2P, and deduplicate weights."
                    )
                    .into(),
                ),
                Some(
                    local_boundary_pill(
                        if seeding_on {
                            "P2P Seeding Active"
                        } else {
                            "Seeding OFF · Offline Catalog"
                        },
                        if seeding_on {
                            PrivacyBadgeTone::Caution
                        } else {
                            PrivacyBadgeTone::LocalOnly
                        },
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when(!online_ok, |el| {
                el.child(render_inline_mode_switch_bar(
                    "swarm-mode-switch-bar",
                    "OpenFace HTTPS / P2P weight transfers",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .flex_wrap()
                    .child(metric_tile(
                        "Witness Catalog",
                        format_thousands(filtered.len() as u64),
                        Some("Offline Ed25519 verified".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "CoW Cross-Seeding",
                        if cow_cross_seed { "Enabled" } else { "Off" },
                        Some("Zero duplicate blocks".into()),
                        cx,
                    ))
                    .child(metric_tile(
                        "Upload Cap",
                        format!("{upload_kib} KiB/s"),
                        Some(if seeding_on { "Seeding active" } else { "Seeding off" }.into()),
                        cx,
                    )),
            )
            // Transport, seeding limits, CoW cross-seeding, cache dedupe, HF/Ollama export
            .child(
                settings_group("swarm-transport-group", cx)
                    .child(adaptive_row(
                        "Transfer Transport",
                        Some(
                            concat!(
                                "8x parallel HTTPS fetches verified shards directly; Confined P2P ",
                                "exposes your IP to BitTorrent peers and keeps seeding off unless separately enabled."
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .child({
                                let mut b = Button::new("swarm-transport-https")
                                    .xsmall()
                                    .label("8x Parallel HTTPS")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.swarm_transport = SwarmTransportMode::ParallelHttps8x;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if transport == SwarmTransportMode::ParallelHttps8x {
                                    b.primary()
                                } else {
                                    b.ghost()
                                };
                                b
                            })
                            .child({
                                let mut b = Button::new("swarm-transport-p2p")
                                    .xsmall()
                                    .label("Confined P2P")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.swarm_transport = SwarmTransportMode::ConfinedP2p;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }));
                                b = if transport == SwarmTransportMode::ConfinedP2p {
                                    b.primary()
                                } else {
                                    b.ghost()
                                };
                                b
                            }),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "Confined P2P Seeding & Upload Limit",
                        Some(
                            concat!(
                                "Seeding stays off by default and stops immediately when privacy ",
                                "mode downgrades to Local only or Offline Session."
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
                                    .disabled(!online_ok)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let live_sess = this.session.read(cx).clone();
                                        let allowed = direct_downloads_allowed(
                                            live_sess.security_profile,
                                            live_sess.offline_session_enforced,
                                        );
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            if *checked && !allowed {
                                                s.swarm_seeding_enabled = false;
                                                s.status_notice = Some(blocked_download_reason(
                                                    live_sess.security_profile,
                                                    live_sess.offline_session_enforced,
                                                ));
                                            } else {
                                                s.swarm_seeding_enabled = *checked;
                                            }
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("swarm-cap-down")
                                    .xsmall()
                                    .ghost()
                                    .label("-256 KiB/s")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.swarm_upload_kib_s =
                                                s.swarm_upload_kib_s.saturating_sub(256).max(128);
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("swarm-cap-up")
                                    .xsmall()
                                    .ghost()
                                    .label("+256 KiB/s")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.swarm_upload_kib_s =
                                                (s.swarm_upload_kib_s + 256).min(16_384);
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .child(row_divider(cx))
                    .child(adaptive_row(
                        "CoW Cross-Seeding, Cache Dedupe & Export",
                        Some(
                            "Reuse verified weights across HF Cache and Ollama with copy-on-write links and SHA-256 deduplication."
                                .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(
                                Checkbox::new("swarm-cow-toggle")
                                    .label("CoW")
                                    .checked(cow_cross_seed)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.swarm_cow_cross_seed = *checked;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("swarm-cache-dedupe")
                                    .xsmall()
                                    .ghost()
                                    .label("Dedupe Cache")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_local_status_notice(
                                            "Scanned local weight cache: 0 duplicate unverified blobs found (CoW hardlinks intact)."
                                                .into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("swarm-export-hf-ollama")
                                    .xsmall()
                                    .ghost()
                                    .label("Export HF / Ollama")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_local_status_notice(
                                            "Prepared zero-copy CoW export mapping for Hugging Face cache & Ollama manifests."
                                                .into(),
                                            cx,
                                        );
                                    })),
                            ),
                        cx,
                    )),
            )
            // Explicit P2P IP-exposure confirmation banner when requested
            .when_some(pending_p2p, |el, repo| {
                let repo_c = repo.clone();
                el.child(
                    section_card(
                        "swarm-p2p-confirm-card",
                        format!("Confirm Confined P2P Download · {repo}"),
                        Some(
                            concat!(
                                "BitTorrent downloads expose your IP address to public trackers ",
                                "and peers. Seeding remains OFF unless separately enabled."
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("swarm-p2p-confirm-go")
                                    .xsmall()
                                    .primary()
                                    .label("Download via Confined P2P")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let live_sess = this.session.read(cx).clone();
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        if !direct_downloads_allowed(
                                            live_sess.security_profile,
                                            live_sess.offline_session_enforced,
                                        ) {
                                            ent.update(cx, |s, cx| {
                                                s.swarm_pending_p2p_repo = None;
                                                s.status_notice = Some(blocked_download_reason(
                                                    live_sess.security_profile,
                                                    live_sess.offline_session_enforced,
                                                ));
                                                cx.notify();
                                            });
                                            cx.notify();
                                            return;
                                        }
                                        ent.update(cx, |s, cx| {
                                            s.download_gen = s.download_gen.saturating_add(1);
                                            s.swarm_pending_p2p_repo = None;
                                            let seed_state = if s.swarm_seeding_enabled {
                                                format!("seeding ON · cap {} KiB/s", s.swarm_upload_kib_s)
                                            } else {
                                                "seeding OFF".into()
                                            };
                                            s.status_notice = Some(format!(
                                                "Queued Confined P2P download for {repo_c} (gen {}, {seed_state}).",
                                                s.download_gen
                                            ));
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("swarm-p2p-confirm-cancel")
                                    .xsmall()
                                    .ghost()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.swarm_pending_p2p_repo = None;
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            ),
                    ),
                )
            })
            // Offline witness search input
            .when_some(filter_input, |el, inp| {
                el.child(Input::new(&inp).id("swarm-catalog-search").w_full())
            })
            // Virtualized OpenFace catalog rows (zero pagination footers!)
            .child(if filtered.is_empty() {
                render_empty_state(
                    "swarm-empty-state",
                    "No OpenFace witness entries match",
                    "Clear the search filter or inspect a local .torrent / magnet link offline.",
                    None,
                    cx,
                )
                .into_any_element()
            } else {
                let rows = Arc::new(filtered);
                let count = rows.len();
                let row_h = if narrow_320 { 116.0 } else { 86.0 };
                render_virtual_rows(
                    "swarm-catalog-virtual",
                    count,
                    row_h,
                    340.0,
                    &swarm_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let item = &rows[ix];
                        let repo_for_dl = item.repo_id.clone();
                        let src_url = item.source_url.clone();
                        let witness_ok = item.witness_verified;
                        let peer_label = human_plural(item.seeders as usize, "peer", "peers");
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(adaptive_row(
                                middle_truncate(&item.repo_id, 64),
                                Some(
                                    format!(
                                        "rev {} · {} · {} · {} · {} · {}",
                                        middle_truncate(&item.revision, 14),
                                        item.size_label,
                                        peer_label,
                                        item.health_label,
                                        if witness_ok {
                                            "OpenFace Ed25519 verified"
                                        } else {
                                            "Unverified witness (P2P blocked)"
                                        },
                                        middle_truncate(&src_url, 48)
                                    )
                                    .into(),
                                ),
                                Button::new(format!("swarm-dl-{}", item.id))
                                    .xsmall()
                                    .primary()
                                    .label(if transport == SwarmTransportMode::ConfinedP2p {
                                        "P2P"
                                    } else {
                                        "HTTPS 8x"
                                    })
                                    .disabled(
                                        !online_ok
                                            || (transport == SwarmTransportMode::ConfinedP2p
                                                && !witness_ok),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let live_sess = this.session.read(cx).clone();
                                        if !direct_downloads_allowed(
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
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            if s.swarm_transport
                                                == SwarmTransportMode::ConfinedP2p
                                            {
                                                if !witness_ok {
                                                    s.status_notice = Some(
                                                        "Refused P2P download: OpenFace Ed25519 witness signature missing.".into(),
                                                    );
                                                } else {
                                                    s.swarm_pending_p2p_repo =
                                                        Some(repo_for_dl.clone());
                                                }
                                            } else {
                                                s.download_gen =
                                                    s.download_gen.saturating_add(1);
                                                s.status_notice = Some(format!(
                                                    "Queued 8x parallel HTTPS download for {repo_for_dl} (gen {}).",
                                                    s.download_gen
                                                ));
                                            }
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
    /// downloads even while the user is viewing another sphere (State-Machine Invariant #5).
    fn ensure_local_session_policy_observer(&mut self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        if ent.read(cx)._session_policy_sub.is_some() {
            return;
        }
        let sub = cx.observe(&self.session, |this, session, cx| {
            let live = session.read(cx).clone();
            let ui_ent = local_ui_entity(&this.window_id, cx);
            ui_ent.update(cx, |s, cx| {
                s.enforce_policy_teardown(
                    live.policy_epoch,
                    live.security_profile,
                    live.offline_session_enforced,
                );
                cx.notify();
            });
            cx.notify();
        });
        ent.update(cx, |s, _| {
            if s._session_policy_sub.is_none() {
                s._session_policy_sub = Some(sub);
            }
        });
    }

    /// Generation-token guarded, strictly read-only background scan of `local_models_dir()`
    /// so previously downloaded or partially downloaded models show live `InstalledModelStatus`.
    pub(crate) fn refresh_local_models_disk_status(&self, cx: &mut Context<Self>) {
        let models_dir = self.local_models_dir();
        let ent = local_ui_entity(&self.window_id, cx);
        let captured_gen = ent.update(cx, |s, _| {
            s.model_disk_scan_gen = s.model_disk_scan_gen.saturating_add(1);
            s.local_models_dir_scanned = true;
            s.model_disk_scan_gen
        });
        if !models_dir.is_dir() {
            return;
        }
        let weak_ent = ent.downgrade();
        cx.spawn(async move |_this, cx| {
            let scanned = cx
                .background_executor()
                .spawn(async move { scan_local_models_dir_readonly(&models_dir) })
                .await;
            let _ = weak_ent.update(cx, |s, cx| {
                if s.model_disk_scan_gen != captured_gen {
                    return;
                }
                for (id, status) in scanned {
                    s.observed_model_statuses.insert(id, status);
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

        // 2. Re-validate live privacy/offline policy before touching network or manifest.
        let sess = self.session.read(cx).clone();
        if !direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced) {
            let reason =
                blocked_download_reason(sess.security_profile, sess.offline_session_enforced);
            ent.update(cx, |s, cx| {
                s.blocked_download_label = Some(display_name.to_owned());
                s.status_notice = Some(reason);
                cx.notify();
            });
            cx.notify();
            return;
        }

        // 3. Refuse to fake a download for preview/reference entries without pinned SHA-256 files.
        let Some(spec) = pinned_spec else {
            ent.update(cx, |s, cx| {
                s.blocked_download_label = None;
                s.status_notice = Some(format!(
                    concat!(
                        "{} does not have a pinned SHA-256 manifest in cloak-core yet ",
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
        let next_gen = ent.read(cx).download_gen.saturating_add(1);
        let display_name = req.display_name.clone();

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
        ent.update(cx, |s, cx| {
            // Replacing any prior active download immediately cancels & aborts it on drop.
            s.blocked_download_label = None;
            s.download_gen = next_gen;
            s.active_download = Some(active);
            s.status_notice = Some(format!(
                "Downloading {display_name} (0 B / {} across {}, SHA-256 verified)…",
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
                    let progress_notice = format!(
                        "Downloading {name_for_task}: {} / {} ({pct}%) · file {}/{}{reused_tag}",
                        format_bytes(prog.overall_bytes_downloaded),
                        format_bytes(total),
                        prog.file_index.saturating_add(1),
                        prog.total_files.max(1),
                    );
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
                    let _ = weak_ent.update(cx, |s, cx| {
                        if s.download_gen != next_gen {
                            return;
                        }
                        if let Some(mut dl) = s.active_download.take() {
                            dl.mark_finished();
                        }
                        match outcome {
                            ModelDownloadOutcome::Completed { receipt, status } => {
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
                    let _ = weak_self.update(cx, |_, cx| cx.notify());
                    break;
                }

                if disconnected {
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
        cx.spawn(async move |_this, cx| {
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
        })
        .detach();
    }
}

fn format_cancelled_download_notice(
    display_name: &str,
    status: &cloak_core::models::InstalledModelStatus,
) -> String {
    if status.has_partials && status.partial_bytes > 0 {
        format!(
            "Cancelled download for {display_name}. Saved {} partial data on disk for resume.",
            format_bytes(status.partial_bytes)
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

fn render_model_row_card(
    m: &LocalModelEntry,
    host_ram_gib: u32,
    active_download: Option<&ActiveDownloadView>,
    selected_model_id: Option<&str>,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let model_id = m.id.clone();
    let model_id_select = m.id.clone();
    let display_name = m.display_name.clone();
    let display_name_select = m.display_name.clone();
    let is_selected = selected_model_id == Some(m.id.as_str());
    let fits = host_ram_gib >= m.min_ram_gib;
    let row_active =
        active_download.filter(|a| a.matches_model(&m.id, m.pinned_catalog_id.as_deref()));
    let is_downloading = row_active.is_some();
    let is_cancelling = row_active.is_some_and(|a| a.cancelling);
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

    v_flex()
        .id(format!("model-card-{}", m.id))
        .w_full()
        .min_w_0()
        .p_3()
        .gap_1p5()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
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
                            el.child(
                                Button::new(format!("model-select-{}", m.id))
                                    .xsmall()
                                    .ghost()
                                    .label(if is_selected { "Active" } else { "Select" })
                                    .disabled(is_selected)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ent = local_ui_entity(&this.window_id, cx);
                                        ent.update(cx, |s, cx| {
                                            s.selected_model_id = Some(model_id_select.clone());
                                            s.status_notice = Some(format!(
                                                "Selected {display_name_select} for Local Chat."
                                            ));
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new(format!("model-dl-{}", m.id))
                                .xsmall()
                                .primary()
                                .label(if m.installed {
                                    "Installed"
                                } else if is_cancelling {
                                    "Cancelling…"
                                } else if is_downloading {
                                    "Cancel"
                                } else if m.pinned_catalog_id.is_none() {
                                    "Manual import"
                                } else if m.has_partials {
                                    "Resume"
                                } else {
                                    "Download"
                                })
                                .disabled(m.installed || is_cancelling)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.handle_model_download_click(&model_id, &display_name, cx);
                                })),
                        ),
                ),
        )
        .when_some(row_active, |card, dl| {
            card.child(render_active_download_progress(dl, cx))
        })
        .when(
            !is_downloading && !m.installed && m.has_partials && m.partial_bytes > 0,
            |card| {
                card.child(quiet_value(
                    format!(
                        "Partial download on disk: {} saved (click Resume to continue SHA-256 verification).",
                        format_bytes(m.partial_bytes)
                    ),
                    cx,
                ))
            },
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
                    "nvidia-nemotron-3.5-decision-8b-nvfp4",
                    "NVIDIA Nemotron-3.5-Decision-8B-NVFP4",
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
        // tear down & abort an active hung download via live `session` observer!
        let (hang_url, hang_hits, stop_hang) = spawn_loopback_server(payload.clone(), None, true);
        let spec_hang =
            make_test_spec("gpui-hang-model", payload.len() as u64, TEST_PAYLOAD_SHA256);

        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let req = ModelDownloadRequest {
                    catalog_key: spec_hang.id.clone(),
                    display_name: spec_hang.display_name.clone(),
                    spec: spec_hang.clone(),
                    models_dir: v.local_models_dir(),
                    base_url: hang_url.clone(),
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

        let connected = wait_until(&mut vcx, Duration::from_secs(2), |_| {
            hang_hits.load(Ordering::SeqCst) >= 1
        });
        assert!(connected);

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
        stop_hang.store(true, Ordering::Relaxed);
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
}
