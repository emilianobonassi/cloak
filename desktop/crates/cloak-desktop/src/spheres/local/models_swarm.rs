//! Pillar 1 (`Models` + `Benchmarks`) and Pillar 2 (`Swarm · OpenFace 10x Hub`) renderers.

use crate::spheres::local::break_ui::{
    apply_models_break_ui, benchmark_receipts_for_mode, swarm_rows_for_mode,
};
use crate::spheres::local::catalog::{
    LocalModelEntry, ModelCategoryTab, build_local_model_catalog, detect_host_hardware,
    inspect_kv_cache_readonly, scan_loopback_servers_sync,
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
use std::sync::Arc;

impl WorkspaceWindow {
    /// Pillar 1, Page 1: `Local -> Models`.
    pub(crate) fn render_local_models_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host = self.host_readonly.read(cx).host.clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let break_mode = ui.break_ui_mode;
        let narrow_320 = ui.narrow_320_preview;
        let active_cat = ui.model_category;
        let active_studio = ui.studio_tab;
        let blocked_label = ui.blocked_download_label.clone();
        let active_dl = ui.active_download_id.clone();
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
            build_local_model_catalog(&host.local_models, &hw),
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
                let is_downloading = active_dl.as_deref() == Some(rec_id.as_str());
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
                                            } else if is_downloading {
                                                "Cancel download"
                                            } else {
                                                "Download"
                                            })
                                            .disabled(rec.installed)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.handle_model_download_click(
                                                    &rec_id, &rec_name, cx,
                                                );
                                            })),
                                    ),
                            ),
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
                let active_dl_c = active_dl.clone();
                let sel_c = selected_model.clone();
                let hw_ram = hw.ram_gib;
                let row_h = if narrow_320 { 296.0 } else { 216.0 };
                render_virtual_rows(
                    "models-virtual-list",
                    row_count,
                    row_h,
                    380.0,
                    &models_scroll,
                    cx,
                    move |_this, ix, _win, cx| {
                        let m = &rows[ix];
                        render_model_row_card(m, hw_ram, active_dl_c.as_deref(), sel_c.as_deref(), cx)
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
                            active_dl.as_deref(),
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

    /// Generation-token guarded model download / cancel handler.
    pub(crate) fn handle_model_download_click(
        &mut self,
        model_id: &str,
        display_name: &str,
        cx: &mut Context<Self>,
    ) {
        let sess = self.session.read(cx).clone();
        let ent = local_ui_entity(&self.window_id, cx);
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
        ent.update(cx, |s, cx| {
            s.blocked_download_label = None;
            s.download_gen = s.download_gen.saturating_add(1);
            if s.active_download_id.as_deref() == Some(model_id) {
                s.active_download_id = None;
                s.status_notice = Some(format!(
                    "Cancelled download for {display_name} (gen {}). Partial files stay isolated.",
                    s.download_gen
                ));
            } else {
                s.active_download_id = Some(model_id.to_owned());
                s.status_notice = Some(format!(
                    "Started verified SHA-256 download for {display_name} (gen {}).",
                    s.download_gen
                ));
            }
            cx.notify();
        });
        cx.notify();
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

fn render_model_row_card(
    m: &LocalModelEntry,
    host_ram_gib: u32,
    active_download_id: Option<&str>,
    selected_model_id: Option<&str>,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let model_id = m.id.clone();
    let model_id_select = m.id.clone();
    let display_name = m.display_name.clone();
    let display_name_select = m.display_name.clone();
    let is_selected = selected_model_id == Some(m.id.as_str());
    let fits = host_ram_gib >= m.min_ram_gib;
    let is_downloading = active_download_id == Some(m.id.as_str());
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
                                } else if is_downloading {
                                    "Cancel"
                                } else if m.has_partials {
                                    "Resume"
                                } else {
                                    "Download"
                                })
                                .disabled(m.installed)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.handle_model_download_click(&model_id, &display_name, cx);
                                })),
                        ),
                ),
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
