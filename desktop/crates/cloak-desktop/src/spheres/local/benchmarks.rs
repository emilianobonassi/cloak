//! Pillar 1, Page 2 (`Local -> Benchmarks`) renderer.

use crate::spheres::local::break_ui::benchmark_receipts_for_mode;
use crate::spheres::local::catalog::detect_host_hardware;
use crate::spheres::local::registry::{
    direct_downloads_allowed, local_boundary_pill, local_page_shell, render_inline_mode_switch_bar,
    render_virtual_or_empty, vrow_line,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_core::local_models_studio::is_strict_loopback_endpoint;
use cloak_ui_kit::{
    Btn, PrivacyBadgeTone, action_row, btn, end_truncate, grouped_rows, human_plural,
    middle_truncate, page_header, pick, section_header,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkspaceWindow {
    /// Pillar 1, Page 2: `Local -> Benchmarks`.
    pub(crate) fn render_local_benchmarks_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let ui_ent = local_ui_entity(&self.window_id, cx);
        let ui = ui_ent.read(cx);
        let (break_mode, narrow_320, suite, running, bench_scroll) = (
            ui.break_ui_mode,
            ui.narrow_320_preview,
            ui.bench_suite,
            ui.bench_running,
            ui.bench_scroll.clone(),
        );
        let hw = detect_host_hardware();
        let submit_allowed =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let receipts = benchmark_receipts_for_mode(break_mode);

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
                Some(local_boundary_pill("Loopback only · 0 bytes out", PrivacyBadgeTone::LocalOnly, cx).into_any_element()),
                cx,
            ))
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
                    action_row(
                        "Run Local Loopback Benchmark",
                        "Connects strictly to 127.0.0.1, localhost, or [::1]. Non-loopback URLs are rejected.",
                        ("bench-run-local-btn", pick(running, "Running…", "Run Benchmark"), Btn::Primary, running),
                        cx.listener(move |this, _, _, cx| {
                            let endpoint = format!("http://127.0.0.1:{}", this.host_readonly.read(cx).host.door_port);
                            if !is_strict_loopback_endpoint(&endpoint) {
                                return this.set_local_status_notice("Refused non-loopback benchmark endpoint.".into(), cx);
                            }
                            this.update_local_ui(cx, |st| {
                                st.benchmark_gen = st.benchmark_gen.saturating_add(1);
                                st.status_notice = Some(format!(
                                    "Staged offline suite '{suite}' against {endpoint} (preview — no requests sent)."
                                ));
                            });
                        }),
                        cx,
                    ),
                ],
                cx,
            ))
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
                format!("Signed Ed25519 JCS Receipts ({})", human_plural(receipts.len(), "receipt", "receipts")),
                Some("Canonical JCS payloads verified with SHA-256 + Ed25519 before any opt-in upload.".into()),
                cx,
            ))
            .child(render_virtual_or_empty(
                receipts,
                (
                    "bench-receipts-empty",
                    "No benchmark receipts recorded yet",
                    "Run speed-mem-v1 or tool-call-v1 against a local model to generate a signed offline receipt.",
                    None,
                ),
                "bench-receipts-virtual",
                (if narrow_320 { 112.0 } else { 78.0 }, 320.0),
                &bench_scroll,
                cx,
                move |_this, r, _ix, _win, cx| {
                    let (rid, submitted) = (r.id.clone(), r.submitted);
                    vrow_line(
                        format!("bench-row-{rid}"),
                        format!("{} · {}", end_truncate(&r.model_name, 56), r.suite),
                        format!("{} · {}", r.headline, middle_truncate(&r.sha256_short, 24)),
                        btn(
                            format!("bench-submit-{rid}"),
                            if submitted { "Submitted" } else { "Submit (Opt-in)" },
                            Btn::Ghost,
                            submitted || !submit_allowed,
                            cx.listener(move |this, _, _, cx| {
                                if this.require_local_downloads_allowed(cx) {
                                    this.set_local_status_notice(
                                        format!("Preview — opt-in Ed25519 receipt submit for {rid} not wired yet."),
                                        cx,
                                    );
                                }
                            }),
                        ),
                        cx,
                    )
                },
            ))
    }
}
