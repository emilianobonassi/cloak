//! Pillar 1, Page 2 (`Local -> Benchmarks`) renderer backed by real `cloak_core::benchmarks`
//! (`BenchStore`, loopback SSE runner, Ed25519 JCS verification, JSON export, delete, and
//! strictly opt-in `PrivateCloud && !offline` submission with explicit payload confirmation).

use crate::spheres::local::break_ui::{BenchmarkReceiptRow, benchmark_receipts_for_mode};
use crate::spheres::local::catalog::detect_host_hardware;
use crate::spheres::local::registry::{
    adaptive_row, direct_downloads_allowed, local_boundary_pill, local_page_shell,
    render_inline_mode_switch_bar, render_virtual_or_empty, vrow_line,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::storage::file_stamp;
use cloak_desktop_service::domains::benchmarks::{
    BenchStore, BenchSuiteKind, BenchmarkRunEvent, BenchmarkRunRequest, StoredBenchReceipt,
    is_strict_loopback_bench_url, verify_envelope,
};
use cloak_ui_kit::{
    Btn, NoticeTone, PrivacyBadgeTone, act_btn, btn, end_truncate, format_bytes, grouped_rows,
    human_plural, middle_truncate, notice_banner, page_header, quiet_value, section_card,
    section_header,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, input::Input, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn stored_receipt_to_row(r: &StoredBenchReceipt) -> BenchmarkReceiptRow {
    let verified = verify_envelope(&r.envelope);
    let (verified_signature, evidence_tier, signer_key_short) = match verified {
        Ok(v) => (
            v.signer_key_id.is_some() && v.evidence_tier == "cloak_signed",
            v.evidence_tier,
            v.signer_key_id
                .map(|k| format!("ed25519:{}", k.chars().take(12).collect::<String>())),
        ),
        Err(_) => (false, "invalid".into(), None),
    };
    let p = &r.verification.payload;
    let mut parts = vec![p.metrics.headline_value.clone()];
    if let Some(ttft) = p.metrics.ttft_ms {
        parts.push(format!("TTFT {ttft} ms"));
    }
    parts.push(format!("{:.1} GB peak", p.metrics.peak_ram_gb));
    let suite_label = match (p.metrics.cases_ok, p.metrics.cases_total) {
        (Some(ok), Some(total)) => format!("{} ({ok}/{total})", p.suite.id),
        _ => p.suite.id.clone(),
    };
    let short_sha: String = r.envelope.payload_sha256.chars().take(16).collect();
    BenchmarkReceiptRow {
        id: r.envelope.payload_sha256.clone(),
        model_name: p.model.display_name.clone(),
        suite: suite_label,
        headline: parts.join(" · "),
        sha256_short: format!("sha256:{short_sha}"),
        submitted: r.submission.is_some(),
        verified_signature,
        evidence_tier,
        signer_key_short,
        permalink: r.submission.as_ref().map(|s| s.permalink.clone()),
        is_live: true,
    }
}

impl WorkspaceWindow {
    /// Attaches the shared per-window `self.session` policy observer if not yet registered, so
    /// downgrading to `Local only` / `Anonymous cloud` / `Offline Session` from ANY sphere
    /// immediately tears down in-flight benchmark submissions and confirmation previews.
    fn ensure_benchmark_policy_observer(&self, cx: &mut Context<Self>) {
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

    fn sync_benchmark_receipts_from_store(&self, force: bool, cx: &mut Context<Self>) {
        let store = BenchStore::new(&self.service.data_dir());
        let live_stamp = (
            file_stamp(&store.receipts_dir()),
            file_stamp(&store.submissions_index_path()),
        );
        let ent = local_ui_entity(&self.window_id, cx);
        let needs_load = {
            let ui = ent.read(cx);
            force || !ui.bench_receipts_loaded || ui.bench_store_stamp != Some(live_stamp)
        };
        if !needs_load {
            return;
        }
        let loaded = self.service.benchmark_list_receipts().unwrap_or_default();
        ent.update(cx, |s, _| {
            s.bench_receipts = loaded;
            s.bench_store_stamp = Some(live_stamp);
            s.bench_receipts_loaded = true;
        });
    }

    fn start_local_benchmark_run(
        &mut self,
        suite_str: &'static str,
        endpoint_override: String,
        model_override: String,
        cx: &mut Context<Self>,
    ) {
        let door_port = self.host_readonly.read(cx).host.door_port;
        let endpoint = if endpoint_override.trim().is_empty() {
            format!("http://127.0.0.1:{door_port}")
        } else {
            endpoint_override.trim().to_owned()
        };
        if !is_strict_loopback_bench_url(&endpoint) {
            return self.set_local_status_notice(
                format!(
                    "Refused non-loopback benchmark endpoint '{endpoint}'. \
                     Benchmarks only connect to 127.0.0.1, localhost, or [::1]."
                ),
                cx,
            );
        }
        let suite = BenchSuiteKind::parse(suite_str).unwrap_or(BenchSuiteKind::SpeedMem);
        let ent = local_ui_entity(&self.window_id, cx);
        let next_gen = ent.update(cx, |s, _| {
            if let Some(mut prev) = s.active_benchmark.take() {
                prev.request_cancel();
            }
            s.benchmark_gen = s.benchmark_gen.saturating_add(1);
            s.benchmark_gen
        });

        let req = BenchmarkRunRequest {
            suite,
            endpoint: endpoint.clone(),
            model_id: model_override,
            display_name: None,
            runtime_engine: "Local server".into(),
            api_key: None,
        };
        let (handle, rx) = match self.service.benchmark_start_run(next_gen, req) {
            Ok(pair) => pair,
            Err(err) => {
                return self.set_local_status_notice(err.to_string(), cx);
            }
        };

        ent.update(cx, |s, cx| {
            s.active_benchmark = Some(handle);
            s.bench_running = true;
            s.bench_progress = None;
            s.status_notice = Some(format!(
                "Running deterministic suite '{}' against {} (loopback only, 0 bytes out)…",
                suite.id(),
                endpoint
            ));
            cx.notify();
        });
        cx.notify();

        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let mut finished = false;
            while let Ok(ev) = rx.recv().await {
                match ev {
                    BenchmarkRunEvent::Progress(prog) => {
                        let keep = weak_ent
                            .update(cx, |s, cx| {
                                if s.benchmark_gen != next_gen {
                                    return false;
                                }
                                s.bench_progress = Some(prog);
                                cx.notify();
                                true
                            })
                            .unwrap_or(false);
                        let _ = weak_self.update(cx, |_, cx| cx.notify());
                        if !keep {
                            finished = true;
                            break;
                        }
                    }
                    BenchmarkRunEvent::Completed(stored) => {
                        finished = true;
                        let headline = stored.verification.payload.metrics.headline_value.clone();
                        let model = stored.verification.payload.model.display_name.clone();
                        let sha: String = stored.envelope.payload_sha256.chars().take(12).collect();
                        let _ = weak_self.update(cx, |this, cx| {
                            let fresh = this.service.benchmark_list_receipts().unwrap_or_default();
                            let store = BenchStore::new(&this.service.data_dir());
                            let stamp = (
                                file_stamp(&store.receipts_dir()),
                                file_stamp(&store.submissions_index_path()),
                            );
                            let ent = local_ui_entity(&this.window_id, cx);
                            ent.update(cx, |s, cx| {
                                if s.benchmark_gen != next_gen {
                                    return;
                                }
                                if let Some(mut h) = s.active_benchmark.take() {
                                    h.mark_finished();
                                }
                                s.bench_running = false;
                                s.bench_progress = None;
                                s.bench_receipts = fresh;
                                s.bench_store_stamp = Some(stamp);
                                s.bench_receipts_loaded = true;
                                s.status_notice = Some(format!(
                                    "Saved Ed25519-signed receipt for {model}: {headline} \
                                     (sha256:{sha})."
                                ));
                                cx.notify();
                            });
                            cx.notify();
                        });
                        break;
                    }
                    BenchmarkRunEvent::Cancelled => {
                        finished = true;
                        let _ = weak_ent.update(cx, |s, cx| {
                            if s.benchmark_gen != next_gen {
                                return;
                            }
                            if let Some(mut h) = s.active_benchmark.take() {
                                h.mark_finished();
                            }
                            s.bench_running = false;
                            s.bench_progress = None;
                            s.status_notice = Some("Benchmark cancelled.".into());
                            cx.notify();
                        });
                        let _ = weak_self.update(cx, |_, cx| cx.notify());
                        break;
                    }
                    BenchmarkRunEvent::Failed(msg) => {
                        finished = true;
                        let _ = weak_ent.update(cx, |s, cx| {
                            if s.benchmark_gen != next_gen {
                                return;
                            }
                            if let Some(mut h) = s.active_benchmark.take() {
                                h.mark_finished();
                            }
                            s.bench_running = false;
                            s.bench_progress = None;
                            s.status_notice = Some(format!("Benchmark stopped: {msg}"));
                            cx.notify();
                        });
                        let _ = weak_self.update(cx, |_, cx| cx.notify());
                        break;
                    }
                }
            }
            if !finished {
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.benchmark_gen != next_gen {
                        return;
                    }
                    if let Some(mut h) = s.active_benchmark.take() {
                        h.mark_finished();
                    }
                    s.bench_running = false;
                    s.bench_progress = None;
                    s.status_notice = Some("Benchmark stopped unexpectedly.".into());
                    cx.notify();
                });
                let _ = weak_self.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn cancel_local_benchmark_run(&mut self, cx: &mut Context<Self>) {
        let ent = local_ui_entity(&self.window_id, cx);
        ent.update(cx, |s, cx| {
            if let Some(mut h) = s.active_benchmark.take() {
                h.request_cancel();
            }
            s.benchmark_gen = s.benchmark_gen.saturating_add(1);
            s.bench_running = false;
            s.bench_progress = None;
            s.status_notice = Some("Cancelled active loopback benchmark.".into());
            cx.notify();
        });
        cx.notify();
    }

    fn confirm_submit_benchmark_receipt(&mut self, payload_sha256: String, cx: &mut Context<Self>) {
        self.ensure_benchmark_policy_observer(cx);
        if !self.require_local_downloads_allowed(cx) {
            self.update_local_ui(cx, |s| {
                s.bench_pending_submit_preview = None;
            });
            return;
        }
        let ent = local_ui_entity(&self.window_id, cx);
        let next_gen = ent.update(cx, |s, _| {
            if let Some(mut old) = s.active_bench_submit.take() {
                old.cancel_and_abort();
            }
            s.bench_submit_gen = s.bench_submit_gen.saturating_add(1);
            s.bench_submit_gen
        });
        let (handle, rx) =
            match self
                .service
                .benchmark_submit_receipt(next_gen, &payload_sha256, None)
            {
                Ok(pair) => pair,
                Err(err) => {
                    self.update_local_ui(cx, |s| {
                        s.bench_pending_submit_preview = None;
                        s.status_notice = Some(err.to_string());
                    });
                    return;
                }
            };
        ent.update(cx, |s, cx| {
            s.active_bench_submit = Some(handle);
            s.bench_pending_submit_preview = None;
            s.status_notice = Some("Submitting signed Ed25519 benchmark receipt…".into());
            cx.notify();
        });
        cx.notify();

        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let result = rx.recv().await;
            let _ = weak_self.update(cx, |this, cx| {
                let fresh = this.service.benchmark_list_receipts().unwrap_or_default();
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.bench_submit_gen != next_gen {
                        return;
                    }
                    if let Some(mut h) = s.active_bench_submit.take() {
                        h.mark_finished();
                    }
                    s.bench_receipts = fresh;
                    s.bench_receipts_loaded = true;
                    match result {
                        Ok(Ok(sub)) => {
                            s.status_notice = Some(format!(
                                "Submitted signed receipt ({}) — {}",
                                sub.id, sub.permalink
                            ));
                        }
                        Ok(Err(msg)) => {
                            s.status_notice = Some(format!("Submission stopped: {msg}"));
                        }
                        Err(_) => {
                            s.status_notice = Some("Submission cancelled.".into());
                        }
                    }
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Pillar 1, Page 2: `Local -> Benchmarks`.
    pub(crate) fn render_local_benchmarks_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_benchmark_policy_observer(cx);
        let sess = self.session.read(cx).clone();
        let door_port = self.host_readonly.read(cx).host.door_port;
        self.sync_benchmark_receipts_from_store(false, cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, suite, running, bench_scroll) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.bench_suite,
            ui.bench_running,
            ui.bench_scroll.clone(),
        );
        let progress = ui.bench_progress.clone();
        let submit_preview = ui.bench_pending_submit_preview.clone();
        let submitting = ui.active_bench_submit.is_some();
        let endpoint_input = ui.bench_endpoint_input.clone();
        let model_input = ui.bench_model_input.clone();
        let live_rows: Vec<BenchmarkReceiptRow> = ui
            .bench_receipts
            .iter()
            .map(stored_receipt_to_row)
            .collect();
        let hw = detect_host_hardware();
        let submit_allowed =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let receipts = benchmark_receipts_for_mode(&live_rows, break_mode);

        let ep_for_run = endpoint_input.clone();
        let model_for_run = model_input.clone();

        let header_actions = h_flex()
            .gap_1p5()
            .child(act_btn(
                "bench-refresh-receipts",
                "Refresh",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.sync_benchmark_receipts_from_store(true, cx);
                    cx.notify();
                }),
            ))
            .child(local_boundary_pill(
                "Loopback only · 0 bytes out",
                PrivacyBadgeTone::LocalOnly,
                cx,
            ))
            .into_any_element();

        local_page_shell("local-benchmarks-page")
            .child(page_header(
                "Local Benchmarks",
                Some(
                    format!(
                        "{} · {} GB RAM · 0 bytes out during benchmark · Ed25519 JCS signed receipts",
                        hw.gpu_backend, hw.ram_gib
                    )
                    .into(),
                ),
                Some(header_actions),
                cx,
            ))
            .when_some(submit_preview.filter(|_| submit_allowed), |el, preview| {
                let sha_confirm = preview.payload_sha256.clone();
                let signer_lbl = preview
                    .signer_key_id
                    .as_deref()
                    .map(|k| format!("ed25519:{}", k.chars().take(16).collect::<String>()))
                    .unwrap_or_else(|| "unsigned".into());
                let json_preview: String =
                    preview.canonical_json_pretty.chars().take(1200).collect();
                el.child(
                    section_card(
                        "bench-submit-confirm-card",
                        format!(
                            "Confirm Opt-In Submission · {} ({})",
                            preview.model_name, preview.suite_id
                        ),
                        Some(
                            format!(
                                "Destination: {} · {} · {} · signer {}",
                                preview.destination_url,
                                format_bytes(preview.bytes_to_send as u64),
                                preview.evidence_tier,
                                signer_lbl
                            )
                            .into(),
                        ),
                        cx,
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(btn(
                                "bench-submit-confirm-send",
                                if submitting {
                                    "Submitting…"
                                } else {
                                    "Confirm & Submit Signed Receipt"
                                },
                                Btn::Primary,
                                submitting,
                                cx.listener(move |this, _, _, cx| {
                                    this.confirm_submit_benchmark_receipt(sha_confirm.clone(), cx);
                                }),
                            ))
                            .child(act_btn(
                                "bench-submit-confirm-cancel",
                                "Cancel",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.update_local_ui(cx, |s| {
                                        s.bench_pending_submit_preview = None;
                                    });
                                }),
                            )),
                    )
                    .child(
                        div()
                            .id("bench-submit-json-preview")
                            .w_full()
                            .max_h(px(140.))
                            .overflow_y_scroll()
                            .p_2()
                            .rounded(px(6.))
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(json_preview),
                    ),
                )
            })
            .child(grouped_rows(
                "benchmarks-controls-group",
                [
                    self.local_choice_row(
                        "Deterministic Suite",
                        "speed-mem-v1 (prompt-512 / max-256 / temp-0) or tool-call-v1 (12 strict JSON cases).",
                        (
                            "bench-suite",
                            &[("speed-mem-v1", "speed-mem-v1"), ("tool-call-v1", "tool-call-v1")],
                            suite,
                        ),
                        |st, s| st.bench_suite = s,
                        cx,
                    ),
                    adaptive_row(
                        "Loopback Target & Optional Model ID",
                        Some(
                            format!(
                                "Defaults to http://127.0.0.1:{door_port} and /v1/models auto-discovery. \
                                 Non-loopback URLs are rejected."
                            )
                            .into(),
                        ),
                        v_flex()
                            .w(px(300.))
                            .max_w_full()
                            .gap_1()
                            .when_some(endpoint_input, |col, inp| {
                                col.child(Input::new(&inp).id("bench-endpoint-input").w_full())
                            })
                            .when_some(model_input, |col, inp| {
                                col.child(Input::new(&inp).id("bench-model-input").w_full())
                            }),
                        cx,
                    )
                    .into_any_element(),
                    adaptive_row(
                        "Run Local Loopback Benchmark",
                        Some(
                            "Connects strictly to 127.0.0.1, localhost, or [::1]. \
                             Signs receipts offline with Ed25519 over canonical JCS."
                                .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .child(btn(
                                "bench-run-local-btn",
                                if running { "Running…" } else { "Run Benchmark" },
                                Btn::Primary,
                                running,
                                cx.listener(move |this, _, _, cx| {
                                    let ep = ep_for_run
                                        .as_ref()
                                        .map(|i| i.read(cx).value().to_string())
                                        .unwrap_or_default();
                                    let model = model_for_run
                                        .as_ref()
                                        .map(|i| i.read(cx).value().to_string())
                                        .unwrap_or_default();
                                    this.start_local_benchmark_run(suite, ep, model, cx);
                                }),
                            ))
                            .when(running, |row| {
                                row.child(act_btn(
                                    "bench-cancel-local-btn",
                                    "Cancel",
                                    Btn::Danger,
                                    cx.listener(|this, _, _, cx| {
                                        this.cancel_local_benchmark_run(cx);
                                    }),
                                ))
                            }),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .when_some(progress, |el, prog| {
                let mut detail = format!(
                    "{} ({}/{})",
                    prog.stage, prog.completed_units, prog.total_units
                );
                if let Some(tps) = prog.live_tok_per_sec {
                    detail.push_str(&format!(" · {tps:.1} tok/s"));
                }
                if let Some(ttft) = prog.live_ttft_ms {
                    detail.push_str(&format!(" · TTFT {ttft} ms"));
                }
                if let Some(passed) = prog.cases_passed {
                    detail.push_str(&format!(" · {passed} passed"));
                }
                el.child(notice_banner(
                    NoticeTone::InfoBlue,
                    "Live Loopback Benchmark Progress",
                    Some(detail.into()),
                    cx,
                ))
            })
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
                Some(
                    "Canonical JCS payloads verified with SHA-256 + Ed25519 before any export or opt-in upload."
                        .into(),
                ),
                cx,
            ))
            .child(render_virtual_or_empty(
                receipts,
                (
                    "bench-receipts-empty",
                    "No benchmark receipts recorded yet",
                    "Run speed-mem-v1 or tool-call-v1 against a local loopback server to create a signed receipt.",
                    None,
                ),
                "bench-receipts-virtual",
                (if narrow_320 { 132.0 } else { 92.0 }, 360.0),
                &bench_scroll,
                cx,
                move |_this, r, _ix, _win, cx| {
                    let (rid, submitted, is_live, verified_sig) =
                        (r.id.clone(), r.submitted, r.is_live, r.verified_signature);
                    let rid_export = rid.clone();
                    let rid_delete = rid.clone();
                    let rid_submit = rid.clone();
                    let badge_label = if verified_sig {
                        "Ed25519 Verified"
                    } else if r.evidence_tier == "self_reported" {
                        "Unsigned"
                    } else {
                        "Signature invalid"
                    };
                    let badge_tone = if verified_sig {
                        PrivacyBadgeTone::LocalOnly
                    } else {
                        PrivacyBadgeTone::Caution
                    };
                    let mut sub_line = format!("{} · {}", r.headline, middle_truncate(&r.sha256_short, 24));
                    if let Some(ref signer) = r.signer_key_short {
                        sub_line.push_str(&format!(" · {signer}"));
                    }
                    if let Some(ref url) = r.permalink {
                        sub_line.push_str(&format!(" · {url}"));
                    }
                    vrow_line(
                        format!("bench-row-{rid}"),
                        format!("{} · {}", end_truncate(&r.model_name, 52), r.suite),
                        sub_line,
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .child(local_boundary_pill(badge_label, badge_tone, cx))
                            .child(btn(
                                format!("bench-export-{rid}"),
                                "Export JSON",
                                Btn::Ghost,
                                !is_live,
                                cx.listener(move |this, _, _, cx| {
                                    let short: String = rid_export
                                        .chars()
                                        .filter(char::is_ascii_hexdigit)
                                        .take(12)
                                        .collect();
                                    let stem = if short.is_empty() { "receipt" } else { &short };
                                    let dest = this
                                        .service
                                        .data_dir()
                                        .join("benchmarks")
                                        .join("exports")
                                        .join(format!("bench-{stem}.json"));
                                    match this
                                        .service
                                        .benchmark_export_receipt_to_file(&rid_export, &dest)
                                        .and_then(|path| {
                                            let json = std::fs::read_to_string(&path)?;
                                            Ok((path, json))
                                        }) {
                                        Ok((path, json)) => {
                                            cx.write_to_clipboard(ClipboardItem::new_string(json));
                                            this.set_local_status_notice(
                                                format!(
                                                    "Exported verified JSON receipt to {} and copied to clipboard.",
                                                    path.display()
                                                ),
                                                cx,
                                            );
                                        }
                                        Err(e) => {
                                            this.set_local_status_notice(
                                                format!("Export failed: {e}"),
                                                cx,
                                            );
                                        }
                                    }
                                }),
                            ))
                            .child(btn(
                                format!("bench-delete-{rid}"),
                                "Delete",
                                Btn::Danger,
                                !is_live,
                                cx.listener(move |this, _, _, cx| {
                                    match this.service.benchmark_delete_receipt(&rid_delete) {
                                        Ok(()) => {
                                            let fresh = this
                                                .service
                                                .benchmark_list_receipts()
                                                .unwrap_or_default();
                                            this.update_local_ui(cx, |s| {
                                                s.bench_receipts = fresh;
                                                if s.bench_pending_submit_preview
                                                    .as_ref()
                                                    .is_some_and(|p| p.payload_sha256 == rid_delete)
                                                {
                                                    s.bench_pending_submit_preview = None;
                                                }
                                                s.status_notice =
                                                    Some("Deleted benchmark receipt from disk.".into());
                                            });
                                        }
                                        Err(e) => {
                                            this.set_local_status_notice(
                                                format!("Delete failed: {e}"),
                                                cx,
                                            );
                                        }
                                    }
                                }),
                            ))
                            .child(btn(
                                format!("bench-submit-{rid}"),
                                if submitted { "Submitted" } else { "Submit (Opt-in)" },
                                Btn::Ghost,
                                !is_live || submitted || !submit_allowed || !verified_sig,
                                cx.listener(move |this, _, _, cx| {
                                    if !this.require_local_downloads_allowed(cx) {
                                        return;
                                    }
                                    match this
                                        .service
                                        .benchmark_preview_submission(&rid_submit, None)
                                    {
                                        Ok(preview) => {
                                            this.update_local_ui(cx, |s| {
                                                s.bench_pending_submit_preview = Some(preview);
                                            });
                                        }
                                        Err(e) => {
                                            this.set_local_status_notice(
                                                format!("Could not prepare submission preview: {e}"),
                                                cx,
                                            );
                                        }
                                    }
                                }),
                            )),
                        cx,
                    )
                },
            ))
            .when(live_rows.is_empty() && break_mode == cloak_ui_kit::BreakUiMode::Normal, |el| {
                el.child(quiet_value(
                    "Stored receipts live in <data_dir>/benchmarks/receipts/ with owner-only 0600 permissions.",
                    cx,
                ))
            })
    }
}
