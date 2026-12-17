//! Pillar 1, Page 2 (`Local -> Benchmarks`) renderer backed by real `cloak_core::benchmarks`
//! (`BenchStore`, loopback SSE runner, Ed25519 JCS verification, JSON export, delete, and
//! strictly opt-in `PrivateCloud && !offline` submission with explicit payload confirmation).

use crate::spheres::local::break_ui::{BenchmarkReceiptRow, benchmark_receipts_for_mode};
use crate::spheres::local::catalog::detect_host_hardware;
use crate::spheres::local::registry::{
    direct_downloads_allowed, local_boundary_pill, local_page_shell, render_inline_mode_switch_bar,
    render_virtual_or_empty, vrow_line,
};
use crate::spheres::local::state::{LocalUiState, local_ui_entity};
use crate::workspace::WorkspaceWindow;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::file_stamp;
use cloak_desktop_service::domains::benchmarks::{
    BenchStore, BenchSuiteKind, BenchmarkRunEvent, BenchmarkRunRequest, BenchmarkSubmitPreview,
    StoredBenchReceipt, is_strict_loopback_bench_url, verify_envelope,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, banner, btn, btn_pair, col,
    end_truncate, format_bytes, grouped_rows, human_plural, inset_text_box, page_header, pick,
    quiet_value, row_divider, row_sub, row_wrap, section_card, section_sub, selectable_mono,
    selectable_text,
};
use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn is_safe_https_permalink(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 512
        && trimmed.starts_with("https://")
        && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn stored_receipt_to_row(r: &StoredBenchReceipt) -> BenchmarkReceiptRow {
    let (verified_signature, evidence_tier, signer_key_short) = match verify_envelope(&r.envelope) {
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

fn finish_benchmark_run(
    weak_ent: &WeakEntity<LocalUiState>,
    weak_self: &WeakEntity<WorkspaceWindow>,
    next_gen: u64,
    notice: String,
    cx: &mut AsyncApp,
) {
    let matched = weak_ent
        .update(cx, |s, cx| {
            if s.benchmark_gen != next_gen {
                return false;
            }
            if let Some(mut h) = s.active_benchmark.take() {
                h.mark_finished();
            }
            s.bench_running = false;
            s.bench_progress = None;
            s.status_notice = Some(notice);
            cx.notify();
            true
        })
        .unwrap_or(false);
    if matched {
        let _ = weak_self.update(cx, |_, cx| cx.notify());
    }
}

impl WorkspaceWindow {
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
            Err(err) => return self.set_local_status_notice(err.to_string(), cx),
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
                            local_ui_entity(&this.window_id, cx).update(cx, |s, cx| {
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
                        finish_benchmark_run(
                            &weak_ent,
                            &weak_self,
                            next_gen,
                            "Benchmark cancelled.".into(),
                            cx,
                        );
                        break;
                    }
                    BenchmarkRunEvent::Failed(msg) => {
                        finished = true;
                        finish_benchmark_run(
                            &weak_ent,
                            &weak_self,
                            next_gen,
                            format!("Benchmark stopped: {msg}"),
                            cx,
                        );
                        break;
                    }
                }
            }
            if !finished {
                finish_benchmark_run(
                    &weak_ent,
                    &weak_self,
                    next_gen,
                    "Benchmark stopped unexpectedly.".into(),
                    cx,
                );
            }
        })
        .detach();
    }

    fn cancel_local_benchmark_run(&mut self, cx: &mut Context<Self>) {
        local_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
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

    fn cancel_benchmark_submit(&mut self, cx: &mut Context<Self>) {
        local_ui_entity(&self.window_id, cx).update(cx, |s, cx| {
            if let Some(mut old) = s.active_bench_submit.take() {
                old.cancel_and_abort();
            }
            s.bench_submit_gen = s.bench_submit_gen.saturating_add(1);
            s.bench_pending_submit_preview = None;
            s.status_notice = Some("Cancelled opt-in benchmark receipt submission.".into());
            cx.notify();
        });
        cx.notify();
    }

    fn confirm_submit_benchmark_receipt(&mut self, payload_sha256: String, cx: &mut Context<Self>) {
        self.ensure_local_session_policy_observer(cx);
        let Ok(live_snap) = self.service.snapshot() else {
            return self.update_local_ui(cx, |s| {
                s.bench_pending_submit_preview = None;
                s.status_notice = Some("Could not read live Cloak session snapshot.".into());
            });
        };
        if live_snap.locked {
            return self.update_local_ui(cx, |s| {
                s.bench_pending_submit_preview = None;
                s.status_notice =
                    Some("Unlock Cloak before submitting a signed benchmark receipt.".into());
            });
        }
        if !direct_downloads_allowed(
            live_snap.security_profile,
            live_snap.offline_session_enforced,
        ) || !self.require_local_downloads_allowed(cx)
        {
            return self.update_local_ui(cx, |s| {
                s.bench_pending_submit_preview = None;
                s.status_notice = Some(
                    "Opt-in benchmark submission requires Cloud allowed (Private cloud) with Offline Session off."
                        .into(),
                );
            });
        }
        let target_receipt = self
            .service
            .benchmark_list_receipts()
            .ok()
            .and_then(|list| {
                list.into_iter()
                    .find(|r| r.envelope.payload_sha256 == payload_sha256)
            });
        let Some(receipt) = target_receipt else {
            return self.update_local_ui(cx, |s| {
                s.bench_pending_submit_preview = None;
                s.status_notice = Some("Benchmark receipt is no longer present on disk.".into());
            });
        };
        if receipt.submission.is_some() {
            return self.update_local_ui(cx, |s| {
                s.bench_pending_submit_preview = None;
                s.status_notice = Some("This benchmark receipt was already submitted.".into());
            });
        }
        match verify_envelope(&receipt.envelope) {
            Ok(v) if v.signer_key_id.is_some() && v.evidence_tier == "cloak_signed" => {}
            Ok(_) => {
                return self.update_local_ui(cx, |s| {
                    s.bench_pending_submit_preview = None;
                    s.status_notice = Some(
                        "Submission blocked: receipt is missing a verified Cloak Ed25519 signature."
                            .into(),
                    );
                });
            }
            Err(err) => {
                return self.update_local_ui(cx, |s| {
                    s.bench_pending_submit_preview = None;
                    s.status_notice = Some(format!(
                        "Submission blocked: receipt signature check failed ({}).",
                        redact_diagnostic_text(&err.to_string())
                    ));
                });
            }
        }

        let start_epoch = live_snap.policy_epoch;
        let start_svc_gen = live_snap.service_generation;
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
                    return self.update_local_ui(cx, |s| {
                        s.bench_pending_submit_preview = None;
                        s.status_notice = Some(redact_diagnostic_text(&err.to_string()));
                    });
                }
            };
        ent.update(cx, |s, cx| {
            s.active_bench_submit = Some(handle);
            s.bench_pending_submit_preview = None;
            s.status_notice =
                Some("Submitting Ed25519 JCS signed benchmark receipt to regents.sh…".into());
            cx.notify();
        });
        cx.notify();

        let weak_ent = ent.downgrade();
        cx.spawn(async move |weak_self, cx| {
            let result = rx.recv().await;
            let _ = weak_self.update(cx, |this, cx| {
                let post_snap = this.service.snapshot().ok();
                let still_current = weak_ent
                    .update(cx, |s, _| s.bench_submit_gen == next_gen)
                    .unwrap_or(false);
                if !still_current {
                    return;
                }
                let posture_ok = post_snap.as_ref().is_some_and(|p| {
                    !p.locked
                        && p.policy_epoch == start_epoch
                        && p.service_generation == start_svc_gen
                        && direct_downloads_allowed(p.security_profile, p.offline_session_enforced)
                });
                let fresh_receipts = if posture_ok {
                    let fresh = this.service.benchmark_list_receipts().unwrap_or_default();
                    let store = BenchStore::new(&this.service.data_dir());
                    let stamp = (
                        file_stamp(&store.receipts_dir()),
                        file_stamp(&store.submissions_index_path()),
                    );
                    Some((fresh, stamp))
                } else {
                    None
                };
                let _ = weak_ent.update(cx, |s, cx| {
                    if s.bench_submit_gen != next_gen {
                        return;
                    }
                    if let Some(mut h) = s.active_bench_submit.take() {
                        h.mark_finished();
                    }
                    let Some((fresh, stamp)) = fresh_receipts else {
                        s.status_notice = Some(
                            "Submission outcome discarded after privacy or lock change.".into(),
                        );
                        cx.notify();
                        return;
                    };
                    s.bench_receipts = fresh;
                    s.bench_store_stamp = Some(stamp);
                    s.bench_receipts_loaded = true;
                    s.status_notice = Some(match result {
                        Ok(Ok(sub)) => {
                            let safe_link = if is_safe_https_permalink(&sub.permalink) {
                                sub.permalink.trim().to_owned()
                            } else {
                                "permalink omitted (invalid URL)".into()
                            };
                            format!(
                                "Submitted Ed25519-signed receipt ({}) — {safe_link}",
                                sub.id
                            )
                        }
                        Ok(Err(msg)) => {
                            format!("Submission stopped: {}", redact_diagnostic_text(&msg))
                        }
                        Err(_) => "Submission cancelled.".into(),
                    });
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn is_live_locked(&self, cx: &Context<Self>) -> bool {
        self.session.read(cx).locked || self.service.snapshot().map_or(true, |s| s.locked)
    }

    fn export_benchmark_receipt(&mut self, rid: &str, cx: &mut Context<Self>) {
        if self.is_live_locked(cx) || self.is_any_break_ui_active(cx) {
            return self.set_local_status_notice(
                "Unlock Cloak before exporting benchmark receipts.".into(),
                cx,
            );
        }
        let short: String = rid
            .chars()
            .filter(char::is_ascii_hexdigit)
            .take(12)
            .collect();
        let stem = if short.is_empty() { "receipt" } else { &short };
        let dest = self
            .service
            .data_dir()
            .join("benchmarks")
            .join("exports")
            .join(format!("bench-{stem}.json"));
        match self
            .service
            .benchmark_export_receipt_to_file(rid, &dest)
            .and_then(|path| Ok((path, self.service.benchmark_export_receipt_json(rid)?)))
        {
            Ok((path, json)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(json));
                self.set_local_status_notice(
                    format!(
                        "Exported verified JSON receipt to {} and copied to clipboard.",
                        path.display()
                    ),
                    cx,
                );
            }
            Err(e) => self.set_local_status_notice(
                format!("Export failed: {}", redact_diagnostic_text(&e.to_string())),
                cx,
            ),
        }
    }

    fn delete_benchmark_receipt(&mut self, rid: &str, cx: &mut Context<Self>) {
        if self.is_live_locked(cx) || self.is_any_break_ui_active(cx) {
            return self.set_local_status_notice(
                "Unlock Cloak before deleting benchmark receipts.".into(),
                cx,
            );
        }
        local_ui_entity(&self.window_id, cx).update(cx, |s, _| {
            if s.active_bench_submit
                .as_ref()
                .is_some_and(|h| h.payload_sha256 == rid)
            {
                if let Some(mut old) = s.active_bench_submit.take() {
                    old.cancel_and_abort();
                }
                s.bench_submit_gen = s.bench_submit_gen.saturating_add(1);
            }
        });
        match self.service.benchmark_delete_receipt(rid) {
            Ok(()) => {
                let fresh = self.service.benchmark_list_receipts().unwrap_or_default();
                let store = BenchStore::new(&self.service.data_dir());
                let stamp = (
                    file_stamp(&store.receipts_dir()),
                    file_stamp(&store.submissions_index_path()),
                );
                self.update_local_ui(cx, |s| {
                    s.bench_receipts = fresh;
                    s.bench_store_stamp = Some(stamp);
                    if s.bench_pending_submit_preview
                        .as_ref()
                        .is_some_and(|p| p.payload_sha256 == rid)
                    {
                        s.bench_pending_submit_preview = None;
                    }
                    s.status_notice = Some("Deleted benchmark receipt from disk.".into());
                });
            }
            Err(e) => self.set_local_status_notice(
                format!("Delete failed: {}", redact_diagnostic_text(&e.to_string())),
                cx,
            ),
        }
    }

    fn preview_benchmark_submit(&mut self, rid: &str, cx: &mut Context<Self>) {
        if self.is_live_locked(cx) {
            return self.set_local_status_notice(
                "Unlock Cloak before preparing an opt-in benchmark submission.".into(),
                cx,
            );
        }
        if !self.require_local_downloads_allowed(cx) {
            return;
        }
        let already_submitted = self.service.benchmark_list_receipts().is_ok_and(|list| {
            list.iter()
                .any(|r| r.envelope.payload_sha256 == rid && r.submission.is_some())
        });
        if already_submitted {
            return self.set_local_status_notice(
                "This benchmark receipt was already submitted.".into(),
                cx,
            );
        }
        match self.service.benchmark_preview_submission(rid, None) {
            Ok(preview) => {
                if preview.signer_key_id.is_none() || preview.evidence_tier != "cloak_signed" {
                    return self.set_local_status_notice(
                        "Cannot submit an unsigned or unverified benchmark receipt.".into(),
                        cx,
                    );
                }
                self.update_local_ui(cx, |s| s.bench_pending_submit_preview = Some(preview));
            }
            Err(e) => self.set_local_status_notice(
                format!(
                    "Could not prepare submission preview: {}",
                    redact_diagnostic_text(&e.to_string())
                ),
                cx,
            ),
        }
    }

    fn render_bench_submit_confirm_card(
        &self,
        preview: BenchmarkSubmitPreview,
        submitting: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sha_confirm = preview.payload_sha256.clone();
        let signer_lbl = preview
            .signer_key_id
            .as_deref()
            .map(|k| format!("ed25519:{}", k.chars().take(16).collect::<String>()))
            .unwrap_or_else(|| "unsigned".into());
        let json_preview: String = preview.canonical_json_pretty.chars().take(1200).collect();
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
        .child(btn_pair(
            btn(
                "bench-submit-confirm-send",
                pick(submitting, "Submitting…", "Confirm & Submit Signed Receipt"),
                Btn::Primary,
                submitting,
                cx.listener(move |this, _, _, cx| {
                    this.confirm_submit_benchmark_receipt(sha_confirm.clone(), cx);
                }),
            ),
            act_btn(
                "bench-submit-confirm-cancel",
                "Cancel",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.update_local_ui(cx, |s| s.bench_pending_submit_preview = None);
                }),
            ),
        ))
        .child(
            inset_text_box(json_preview, true, cx)
                .id("bench-submit-json-preview")
                .max_h(px(140.))
                .overflow_y_scroll(),
        )
    }

    fn open_bench_receipt_details(
        &self,
        r: BenchmarkReceiptRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = cx.entity();
        let ui = local_ui_entity(&self.window_id, cx);
        window.open_sheet(cx, move |sheet, window, cx| {
            let ws = workspace.read(cx);
            let session = ws.session.read(cx);
            let ui = ui.read(cx);
            let live = ui
                .bench_receipts
                .iter()
                .find(|item| item.envelope.payload_sha256 == r.id);
            let submitted = r.submitted || live.is_some_and(|item| item.submission.is_some());
            let read_only = !r.is_live
                || live.is_none()
                || ws.is_any_break_ui_active(cx)
                || session.locked
                || ui.active_bench_submit.is_some();
            let allowed = direct_downloads_allowed(
                session.security_profile,
                session.offline_session_enforced,
            );
            let submit_id = r.id.clone();
            let delete_id = r.id.clone();
            let name = r.model_name.clone();
            let submit = btn(
                format!("bench-submit-{}", r.id),
                pick(submitted, "Submitted", "Submit (Opt-in)"),
                Btn::Primary,
                read_only || submitted || !allowed || !r.verified_signature,
                window.listener_for(&workspace, move |this, _, window, cx| {
                    window.close_sheet(cx);
                    this.preview_benchmark_submit(&submit_id, cx);
                }),
            );
            let delete = btn(
                format!("bench-delete-{}", r.id),
                "Delete",
                Btn::Danger,
                read_only,
                window.listener_for(&workspace, move |_, _, window, cx| {
                    confirm_receipt_delete(&delete_id, &name, window, cx);
                }),
            );
            let note = if submitted {
                "This receipt was submitted."
            } else if !r.verified_signature {
                "Only verified receipts can be submitted."
            } else if !allowed {
                "Submission requires Private cloud with Offline Session off."
            } else {
                "Review the signed receipt before sending it to Regents."
            };
            let details = col()
                .child(selectable_text(
                    "bench-detail-model",
                    r.model_name.clone(),
                    cx,
                ))
                .child(quiet_value(r.suite.clone(), cx))
                .child(selectable_mono(
                    "bench-detail-metrics",
                    r.headline.clone(),
                    cx,
                ))
                .child(receipt_badge(&r, cx))
                .child(selectable_mono(
                    "bench-detail-sha",
                    r.sha256_short.clone(),
                    cx,
                ))
                .when_some(r.signer_key_short.clone(), |el, signer| {
                    el.child(selectable_mono("bench-detail-signer", signer, cx))
                })
                .when_some(receipt_link(&r), |el, url| {
                    el.child(selectable_text("bench-detail-link", url, cx))
                })
                .child(row_divider(cx))
                .child(quiet_value(note, cx))
                .child(submit);
            sheet
                .title("Benchmark receipt")
                .size(window.viewport_size().width.min(px(384.)))
                .child(details)
                .footer(delete)
        });
    }

    /// Pillar 1, Page 2: `Local -> Benchmarks`.
    pub(crate) fn render_local_benchmarks_page(
        &self,
        narrow_320: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.ensure_local_session_policy_observer(cx);
        let sess = self.session.read(cx).clone();
        let door_port = self.host_readonly.read(cx).host.door_port;
        self.sync_benchmark_receipts_from_store(false, cx);
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let break_mode = self.break_ui_mode(cx);
        let ui = ui_ent.read(cx);
        let (suite, running, bench_scroll) =
            (ui.bench_suite, ui.bench_running, ui.bench_scroll.clone());
        let (progress, submit_preview, submitting, endpoint_input, model_input) = (
            ui.bench_progress.clone(),
            ui.bench_pending_submit_preview.clone(),
            ui.active_bench_submit.is_some(),
            ui.bench_endpoint_input.clone(),
            ui.bench_model_input.clone(),
        );
        let live_rows: Vec<BenchmarkReceiptRow> = ui
            .bench_receipts
            .iter()
            .map(stored_receipt_to_row)
            .collect();
        let hw = detect_host_hardware();
        let submit_allowed = !sess.locked
            && direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let receipts = benchmark_receipts_for_mode(&live_rows, break_mode);
        let (ep_for_run, model_for_run) = (endpoint_input.clone(), model_input.clone());
        let sess_locked = sess.locked;
        let read_only = sess_locked || break_mode != BreakUiMode::Normal;

        let header_actions = btn_pair(
            act_btn(
                "bench-refresh-receipts",
                "Refresh",
                Btn::Ghost,
                cx.listener(|this, _, _, cx| {
                    this.sync_benchmark_receipts_from_store(true, cx);
                    cx.notify();
                }),
            ),
            local_boundary_pill(
                "Loopback only · 0 bytes out",
                PrivacyBadgeTone::LocalOnly,
                cx,
            ),
        )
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
                el.child(self.render_bench_submit_confirm_card(preview, submitting, cx))
            })
            .when(submitting, |el| {
                el.child(section_card(
                    "bench-submit-inflight-card",
                    "Submitting Ed25519-Signed Benchmark Receipt…",
                    Some(
                        concat!(
                            "Sending canonical JCS metrics to ",
                            "https://regents.sh/api/v1/cloak/benchmarks ",
                            "(strictly opt-in; zero prompts or secrets)."
                        )
                        .into(),
                    ),
                    cx,
                )
                .child(act_btn(
                    "bench-submit-abort-btn",
                    "Cancel Submission",
                    Btn::Danger,
                    cx.listener(|this, _, _, cx| this.cancel_benchmark_submit(cx)),
                )))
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
                    row_sub(
                        "Loopback Target & Optional Model ID",
                        format!(
                            "Defaults to http://127.0.0.1:{door_port} and /v1/models auto-discovery. \
                             Non-loopback URLs are rejected."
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
                    ),
                    row_sub(
                        "Run Local Loopback Benchmark",
                        "Connects strictly to 127.0.0.1, localhost, or [::1]. \
                         Signs receipts offline with Ed25519 over canonical JCS.",
                        h_flex()
                            .gap_1p5()
                            .child(btn(
                                "bench-run-local-btn",
                                pick(running, "Running…", "Run Benchmark"),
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
                    ),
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
                el.child(banner(
                    NoticeTone::InfoBlue,
                    "Live Loopback Benchmark Progress",
                    detail,
                    cx,
                ))
            })
            .when(sess_locked, |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "Cloak is locked — receipt export, delete, and opt-in submission paused",
                    "Unlock Cloak to export, delete, or submit Ed25519-signed benchmark receipts.",
                    cx,
                ))
            })
            .when(!sess_locked && !submit_allowed, |el| {
                el.child(render_inline_mode_switch_bar(
                    "bench-submit-mode-switch",
                    if sess.security_profile == SecurityProfile::AnonCloud {
                        "Opt-in benchmark submission (requires Private cloud; paused under Anonymous cloud)"
                    } else {
                        "Opt-in benchmark receipt submission"
                    },
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
            .child(section_sub(
                format!(
                    "Signed Ed25519 JCS Receipts ({})",
                    human_plural(receipts.len(), "receipt", "receipts")
                ),
                "Canonical JCS payloads verified with SHA-256 + Ed25519 before any export or opt-in upload.",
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
                (if narrow_320 { 156.0 } else { 92.0 }, 360.0),
                &bench_scroll,
                cx,
                move |_this, r, _ix, window, cx| {
                    render_bench_receipt_row(r, narrow_320, read_only, window, cx)
                },
            ))
            .when(live_rows.is_empty() && break_mode == BreakUiMode::Normal, |el| {
                el.child(quiet_value(
                    "Stored receipts live in <data_dir>/benchmarks/receipts/ with owner-only 0600 permissions.",
                    cx,
                ))
            })
    }
}

fn receipt_link(r: &BenchmarkReceiptRow) -> Option<&str> {
    r.permalink
        .as_deref()
        .map(str::trim)
        .filter(|url| is_safe_https_permalink(url))
}

fn receipt_badge(r: &BenchmarkReceiptRow, cx: &App) -> Div {
    let (label, tone) = if r.verified_signature {
        ("Ed25519 Verified", PrivacyBadgeTone::LocalOnly)
    } else if r.evidence_tier == "self_reported" {
        ("Unsigned", PrivacyBadgeTone::Caution)
    } else {
        ("Signature invalid", PrivacyBadgeTone::Caution)
    };
    local_boundary_pill(label, tone, cx)
}

fn render_bench_receipt_row(
    r: &BenchmarkReceiptRow,
    narrow_320: bool,
    read_only: bool,
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) -> Stateful<Div> {
    let rid = &r.id;
    let focus = window.use_keyed_state(format!("bench-more-focus-{rid}"), cx, |_, cx| {
        cx.focus_handle()
    });
    let focus = focus.read(cx).clone();
    let workspace = cx.entity();
    let export_id = rid.clone();
    let export_disabled = read_only || !r.is_live;
    let link = receipt_link(r).map(str::to_owned);
    let more = Button::new(format!("bench-more-{rid}"))
        .xsmall()
        .ghost()
        .label("More")
        .track_focus(&focus)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, _| {
            let id = export_id.clone();
            menu.action_context(focus.clone())
                .when_some(link.clone(), |menu, url| {
                    menu.item(
                        PopupMenuItem::new("Copy Link").on_click(window.listener_for(
                            &workspace,
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                this.set_local_status_notice("Copied benchmark link.".into(), cx);
                            },
                        )),
                    )
                })
                .item(
                    PopupMenuItem::new("Export JSON")
                        .disabled(export_disabled)
                        .on_click(window.listener_for(&workspace, move |this, _, _, cx| {
                            this.export_benchmark_receipt(&id, cx);
                        })),
                )
        });

    let receipt = r.clone();
    vrow_line(
        format!("bench-row-{rid}"),
        format!(
            "{} · {}",
            end_truncate(&r.model_name, if narrow_320 { 24 } else { 52 }),
            r.suite
        ),
        end_truncate(&r.headline, if narrow_320 { 32 } else { 72 }),
        row_wrap()
            .child(receipt_badge(r, cx))
            .child(act_btn(
                format!("bench-details-{rid}"),
                "Details",
                Btn::Primary,
                cx.listener(move |this, _, window, cx| {
                    this.open_bench_receipt_details(receipt.clone(), window, cx);
                }),
            ))
            .child(more),
        cx,
    )
}

fn confirm_receipt_delete(
    rid: &str,
    model_name: &str,
    window: &mut Window,
    cx: &mut Context<WorkspaceWindow>,
) {
    let workspace = cx.entity();
    let id = rid.to_owned();
    let title = format!("Delete the receipt for {}?", end_truncate(model_name, 48));
    window.open_dialog(cx, move |dialog, window, _| {
        let id = id.clone();
        dialog
            .title(title.clone())
            .close_button(false)
            .child("This permanently deletes the local receipt. It won’t remove any submitted results.")
            .footer(btn_pair(
                act_btn(
                    "bench-delete-cancel",
                    "Cancel",
                    Btn::Primary,
                    |_, window, cx| {
                        window.close_dialog(cx);
                    },
                ),
                act_btn(
                    "bench-delete-confirm",
                    "Delete receipt",
                    Btn::Danger,
                    window.listener_for(&workspace, move |this, _, window, cx| {
                        window.close_dialog(cx);
                        window.close_sheet(cx);
                        this.delete_benchmark_receipt(&id, cx);
                    }),
                ),
            ))
    });
}
