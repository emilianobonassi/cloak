//! MegaETH Gray.ai Provider Workbench (`Work → MegaETH Gray.ai`, 3-OS):
//! - Direct API vs Custom Container (BYOC) setup overview matching `gray.ai/app/provide/setup`
//! - Interactive Direct API Standard v2.9 offline pre-flight validator (Clauses 1.1–1.8, 3.1–3.2,
//!   7.1, 8.3, 9.1–9.4, AWS Bedrock ARN/Region rules) + optional live TLS & `/models` probe
//! - Live Gray market opportunity & max-supplier-price (`buyer / 1.05`) board synced with MCP cache
//! - 64-hex `provider_ref` / `supplier_ref` self-route tester (`@<ref>` & `x-gray-routing`)
//! - Honest MegaETH chain 4326 `gCREDIT` settlement, holdback, and check-cap disclosures.

use super::schema::{LiveLoadState, WorkTabId};
use super::state::WorkWorkbenchView;
use crate::state::AppSession;
use cloak_core::gray::{
    GRAY_DOCS_URL, GRAY_MEGAETH_CHAIN_ID, GRAY_PROVIDE_SETUP_URL, GRAY_PROVIDER_GUIDE_URL,
    GRAY_PROVIDER_STANDARD_URL, GrayCatalogSnapshot, GrayEndpointProbeResult,
    GrayEndpointValidationInput, GrayProviderAuthHeader, GrayProviderProtocol,
    fetch_gray_catalog_snapshot, find_routes_for_ref, load_cached_gray_catalog_snapshot,
    max_supplier_microusd_per_million, probe_gray_provider_endpoint,
    save_cached_gray_catalog_snapshot, validate_gray_provider_endpoint,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, action_row, banner, btn, btn_pair, choice_strip, col, end_truncate,
    format_usd_micros, grouped_rows, human_plural, kv_sub, metrics_rows, middle_truncate,
    padded_quiet, pick, quiet_value, row_sub, row_wrap, section_heading_xs, selectable_mono,
    selectable_row, selectable_text,
};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrayWorkMode {
    #[default]
    DirectApi,
    ByocCvm,
}

impl GrayWorkMode {
    pub const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::DirectApi, "Direct API"),
        (Self::ByocCvm, "Custom Container (BYOC)"),
    ];
}

pub struct GrayWorkState {
    pub mode: GrayWorkMode,
    pub via_tor: bool,
    pub protocol: GrayProviderProtocol,
    pub auth_header: GrayProviderAuthHeader,
    pub base_url_draft: String,
    pub custom_path_draft: String,
    pub self_ref_draft: String,
    pub base_url_input: Option<Entity<InputState>>,
    pub custom_path_input: Option<Entity<InputState>>,
    pub self_ref_input: Option<Entity<InputState>>,
    pub market_catalog: LiveLoadState<GrayCatalogSnapshot>,
    pub probe_result: LiveLoadState<GrayEndpointProbeResult>,
    pub market_loading: bool,
    pub probe_loading: bool,
    pub local_note: Option<String>,
    pub in_flight_abort: Option<Box<dyn FnOnce() + Send>>,
}

impl Default for GrayWorkState {
    fn default() -> Self {
        Self {
            mode: GrayWorkMode::DirectApi,
            via_tor: false,
            protocol: GrayProviderProtocol::OpenAiChat,
            auth_header: GrayProviderAuthHeader::AuthorizationBearer,
            base_url_draft: "https://api.example.com/v1".into(),
            custom_path_draft: String::new(),
            self_ref_draft: String::new(),
            base_url_input: None,
            custom_path_input: None,
            self_ref_input: None,
            market_catalog: LiveLoadState::NotLoaded,
            probe_result: LiveLoadState::NotLoaded,
            market_loading: false,
            probe_loading: false,
            local_note: None,
            in_flight_abort: None,
        }
    }
}

impl GrayWorkState {
    pub fn cancel_in_flight(&mut self) {
        if let Some(abort) = self.in_flight_abort.take() {
            abort();
        }
        self.market_loading = false;
        self.probe_loading = false;
    }

    pub fn on_posture_change(&mut self, sess: &AppSession, downgraded: bool, drifted: bool) {
        if downgraded || drifted {
            self.cancel_in_flight();
        }
        if downgraded || (self.via_tor && !sess.tor_available) {
            self.probe_result = LiveLoadState::NotLoaded;
            self.local_note = None;
        }
        if downgraded {
            self.market_catalog = LiveLoadState::NotLoaded;
        }
    }

    pub fn validation_input(&self) -> GrayEndpointValidationInput {
        let trimmed_path = self.custom_path_draft.trim();
        GrayEndpointValidationInput {
            base_url: self.base_url_draft.clone(),
            protocol: self.protocol,
            auth_header: self.auth_header,
            custom_model_path: (!trimmed_path.is_empty()).then(|| trimmed_path.to_owned()),
            bedrock_profile_arn: None,
            key_byte_len: None,
            key_has_control_chars: false,
            key_starts_with_bedrock_short_term: false,
        }
    }
}

fn live_tor_socks_proxy_for_work(port: Option<u16>) -> Option<String> {
    port.filter(|&p| p > 0)
        .map(|p| format!("socks5h://127.0.0.1:{p}"))
}

impl WorkWorkbenchView {
    pub(crate) fn load_gray_work_state(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let data_dir = self.service.data_dir();
        if let Some(cached) = load_cached_gray_catalog_snapshot(&data_dir) {
            self.gray.market_catalog = LiveLoadState::Loaded(cached);
            self.sync_tab_rows(WorkTabId::Gray);
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        let online = !snap.offline_session_enforced
            && snap.security_profile == SecurityProfile::PrivateCloud
            && !snap.locked;
        if !online {
            if self.gray.market_catalog.loaded().is_some() {
                self.status_notice = Some(
                    "Loaded cached Gray.ai market snapshot (live refresh paused under current privacy mode).".into(),
                );
                self.error_notice = None;
            } else {
                self.status_notice = Some(
                    "Offline Direct API Standard v2.9 validator is ready; enable Cloud allowed to fetch live Gray.ai market pricing.".into(),
                );
            }
            cx.notify();
            return;
        }
        let via_tor = self.gray.via_tor;
        let (tor_port, _) = self.live_managed_tor_endpoint();
        let tor_proxy = live_tor_socks_proxy_for_work(tor_port);
        if via_tor && (!snap.tor_available || tor_proxy.is_none()) {
            self.error_notice = Some(
                "Tor routing is enabled for MegaETH Gray.ai and Tor is stopped. Start Tor or switch to Direct HTTPS.".into(),
            );
            cx.notify();
            return;
        }
        self.gray.cancel_in_flight();
        let token = self.invalidate_in_flight();
        self.gray.market_loading = true;
        self.refresh_busy = true;
        self.error_notice = None;
        self.status_notice = Some("Fetching live MegaETH Gray.ai market catalog…".into());
        let (captured_epoch, captured_gen, profile, offline) = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
            snap.offline_session_enforced,
        );
        let (tx, rx) = smol::channel::bounded::<Result<GrayCatalogSnapshot, String>>(1);
        let handle = self.service.runtime_bridge().spawn(async move {
            let res =
                fetch_gray_catalog_snapshot(profile, offline, via_tor, tor_proxy.as_deref()).await;
            if let Ok(ref s) = res {
                let _ = save_cached_gray_catalog_snapshot(&data_dir, s);
            }
            let _ = tx.send(res).await;
        });
        self.gray.in_flight_abort = Some(Box::new(move || handle.abort()));
        cx.spawn(async move |weak, cx| {
            let Ok(result) = rx.recv().await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.fetch_token != token || !this.is_visible {
                    return;
                }
                let Ok(live) = this.service.snapshot() else {
                    this.gray.market_loading = false;
                    this.refresh_busy = false;
                    cx.notify();
                    return;
                };
                if live.locked
                    || live.offline_session_enforced
                    || live.security_profile != SecurityProfile::PrivateCloud
                    || live.policy_epoch != captured_epoch
                    || live.service_generation != captured_gen
                {
                    this.gray.market_loading = false;
                    this.refresh_busy = false;
                    cx.notify();
                    return;
                }
                this.gray.market_loading = false;
                this.gray.in_flight_abort = None;
                this.refresh_busy = false;
                match result {
                    Ok(snapshot) => {
                        let total = snapshot.models.len();
                        let thin = snapshot
                            .models
                            .iter()
                            .filter(|m| m.provider_count <= 1)
                            .count();
                        this.gray.market_catalog = LiveLoadState::Loaded(snapshot);
                        this.sync_tab_rows(WorkTabId::Gray);
                        this.error_notice = None;
                        this.status_notice = Some(format!(
                            "Loaded live Gray.ai market ({}, {thin} single-provider opportunities).",
                            human_plural(total, "model", "models")
                        ));
                    }
                    Err(err) => {
                        this.gray.market_catalog = LiveLoadState::Error {
                            reason: err.clone(),
                        };
                        this.error_notice = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn run_gray_endpoint_live_probe(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked
            || snap.offline_session_enforced
            || snap.security_profile != SecurityProfile::PrivateCloud
        {
            return self.fail(
                "Live endpoint TLS probe requires Cloud allowed and unlocked session. Offline Standard v2.9 checks still work locally.",
                cx,
            );
        }
        let via_tor = self.gray.via_tor;
        let (tor_port, _) = self.live_managed_tor_endpoint();
        let tor_proxy = live_tor_socks_proxy_for_work(tor_port);
        if via_tor && (!snap.tor_available || tor_proxy.is_none()) {
            return self.fail(
                "Tor routing is enabled for MegaETH Gray.ai and Tor is stopped.",
                cx,
            );
        }
        let input = self.gray.validation_input();
        self.gray.cancel_in_flight();
        let token = self.invalidate_in_flight();
        self.gray.probe_loading = true;
        self.gray.probe_result = LiveLoadState::NotLoaded;
        self.error_notice = None;
        self.status_notice = Some("Running read-only TLS & no-redirect Clause 7.1 probe…".into());
        let (captured_epoch, captured_gen, profile, offline) = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
            snap.offline_session_enforced,
        );
        let (tx, rx) = smol::channel::bounded::<Result<GrayEndpointProbeResult, String>>(1);
        let handle = self.service.runtime_bridge().spawn(async move {
            let res = probe_gray_provider_endpoint(
                &input,
                "",
                profile,
                offline,
                via_tor,
                tor_proxy.as_deref(),
            )
            .await;
            let _ = tx.send(res).await;
        });
        self.gray.in_flight_abort = Some(Box::new(move || handle.abort()));
        cx.spawn(async move |weak, cx| {
            let Ok(result) = rx.recv().await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.fetch_token != token || !this.is_visible {
                    return;
                }
                let Ok(live) = this.service.snapshot() else {
                    this.gray.probe_loading = false;
                    cx.notify();
                    return;
                };
                if live.locked
                    || live.offline_session_enforced
                    || live.security_profile != SecurityProfile::PrivateCloud
                    || live.policy_epoch != captured_epoch
                    || live.service_generation != captured_gen
                {
                    this.gray.probe_loading = false;
                    cx.notify();
                    return;
                }
                this.gray.probe_loading = false;
                this.gray.in_flight_abort = None;
                match result {
                    Ok(res) => {
                        this.status_notice = Some(res.summary.clone());
                        this.error_notice = None;
                        this.gray.probe_result = LiveLoadState::Loaded(res);
                    }
                    Err(err) => {
                        this.error_notice = Some(err.clone());
                        this.gray.probe_result = LiveLoadState::Error { reason: err };
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn render_gray_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let online = self.is_network_allowed(sess);
        let tor_blocked = self.gray.via_tor && !sess.tor_available;
        let report = validate_gray_provider_endpoint(&self.gray.validation_input());
        let catalog_opt = self.gray.market_catalog.loaded();
        let (model_count, thin_count, lowest_supplier_label) = match catalog_opt {
            Some(snap) => {
                let thin = snap.models.iter().filter(|m| m.provider_count <= 1).count();
                let cheapest = snap
                    .models
                    .iter()
                    .filter_map(|m| m.pricing.input_microusd_per_million)
                    .min()
                    .map(|b| {
                        format!(
                            "{} / 1M in",
                            format_usd_micros(max_supplier_microusd_per_million(b))
                        )
                    })
                    .unwrap_or_else(|| "Varies by model".into());
                (
                    human_plural(snap.models.len(), "model", "models"),
                    format!("{thin} thin-supply (1 provider)"),
                    cheapest,
                )
            }
            None => (
                pick(self.gray.market_loading, "Loading…", "Not loaded").into(),
                "Click Load Live Market below".into(),
                "buyer / 1.05".into(),
            ),
        };

        let weak_mode = cx.weak_entity();
        let weak_proto = cx.weak_entity();
        let weak_auth = cx.weak_entity();
        let setup_rows: Vec<AnyElement> = vec![
            row_sub(
                "Backend Connection Mode",
                match self.gray.mode {
                    GrayWorkMode::DirectApi => {
                        "Forward customer traffic from Gray's Intel TDX VM to your public HTTPS port 443 API (no code changes, no manual review)."
                    }
                    GrayWorkMode::ByocCvm => {
                        "Package custom routing/forwarding inside Gray's Intel TDX VM (Trusted hosts eligible, zero container disk/log access, 5% / 7d holdback)."
                    }
                },
                choice_strip(
                    "gray-work-mode",
                    GrayWorkMode::ITEMS,
                    self.gray.mode,
                    move |m, _, cx| {
                        let _ = weak_mode.update(cx, |this, cx| {
                            this.gray.mode = m;
                            cx.notify();
                        });
                    },
                ),
                cx,
            ),
            action_row(
                "Live Market Opportunity Board (MegaETH Chain 4326)",
                "Loads gray.ai/api/v1/catalog into the searchable table below with exact Max Supplier Price = buyer / 1.05.",
                (
                    "gray-work-load-market",
                    pick(self.gray.market_loading, "Loading…", "Load Live Market"),
                    Btn::Primary,
                    self.gray.market_loading || tor_blocked,
                ),
                cx.listener(|this, _, _, cx| this.load_gray_work_state(cx)),
                cx,
            ),
            action_row(
                "Network Route for Gray Checks & Market Sync",
                "Optional Tor routing; stops cleanly if enabled while Tor is stopped.",
                (
                    "gray-work-tor-toggle",
                    pick(
                        self.gray.via_tor,
                        "Via Tor (Switch Direct)",
                        "Direct HTTPS (Switch Tor)",
                    ),
                    Btn::Ghost,
                    false,
                ),
                cx.listener(|this, _, _, cx| {
                    this.gray.via_tor = !this.gray.via_tor;
                    this.gray.probe_result = LiveLoadState::NotLoaded;
                    cx.notify();
                }),
                cx,
            ),
            row_sub(
                "Gray Console & Cloud Client",
                "Complete setup in Gray's Provide › Set up console, or switch to Cloud → MegaETH Gray.ai to consume inference.",
                btn_pair(
                    act_btn(
                        "gray-work-open-cloud",
                        "Open Cloud → Gray.ai",
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            if let Some(ws) = this.workspace.upgrade() {
                                ws.update(cx, |w, cx| {
                                    let _ = w.apply_deep_link("cloak://cloud/gray", window, cx);
                                });
                            }
                        }),
                    ),
                    act_btn(
                        "gray-work-copy-setup",
                        "Copy Setup URL",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                GRAY_PROVIDE_SETUP_URL.into(),
                            ));
                            this.status_notice =
                                Some(format!("Copied {GRAY_PROVIDE_SETUP_URL} to clipboard."));
                            cx.notify();
                        }),
                    ),
                )
                .gap_1(),
                cx,
            ),
        ];

        // Standard v2.9 Pre-Flight Validator section
        let mut validator_rows: Vec<AnyElement> = vec![
            row_sub(
                "API Protocol (Standard v2.9)",
                "Text protocols (OpenAI Chat/Responses, Anthropic, Gemini, AWS Bedrock) & Section 13 media (OpenAI Videos v2.5).",
                choice_strip(
                    "gray-work-proto",
                    GrayProviderProtocol::PRIMARY_ITEMS,
                    self.gray.protocol,
                    move |p, _, cx| {
                        let _ = weak_proto.update(cx, |this, cx| {
                            this.gray.protocol = p;
                            if p == GrayProviderProtocol::AwsBedrock || p.is_section13() {
                                this.gray.auth_header = GrayProviderAuthHeader::AuthorizationBearer;
                            }
                            this.gray.probe_result = LiveLoadState::NotLoaded;
                            cx.notify();
                        });
                    },
                ),
                cx,
            ),
            row_sub(
                "Auth Header (Clause 3.1)",
                "Dedicated API key for Gray alone. Section 13 media & AWS Bedrock require Authorization: Bearer.",
                choice_strip(
                    "gray-work-auth",
                    GrayProviderAuthHeader::ITEMS,
                    self.gray.auth_header,
                    move |a, _, cx| {
                        let _ = weak_auth.update(cx, |this, cx| {
                            this.gray.auth_header = a;
                            cx.notify();
                        });
                    },
                ),
                cx,
            ),
            v_flex()
                .id("gray-work-url-editor")
                .px_3()
                .py_2p5()
                .gap_2()
                .child(section_heading_xs(
                    "API Base URL or AWS Bedrock Application Inference Profile ARN",
                ))
                .child(selectable_mono(
                    "gray-work-url-current",
                    format!("Endpoint: {}", self.gray.base_url_draft),
                    cx,
                ))
                .when_some(self.gray.base_url_input.clone(), |el, inp| {
                    el.child(Input::new(&inp).id("gray-work-base-url-input").w_full())
                })
                .when_some(self.gray.custom_path_input.clone(), |el, inp| {
                    el.child(Input::new(&inp).id("gray-work-custom-path-input").w_full())
                })
                .child(
                    row_wrap()
                        .child(act_btn(
                            "gray-work-focus-url",
                            pick(self.gray.base_url_input.is_some(), "Focus Base URL", "Edit Base URL / ARN…"),
                            Btn::Ghost,
                            cx.listener(|this, _, window, cx| {
                                let inp = this.gray.base_url_input.clone().unwrap_or_else(|| {
                                    let initial = this.gray.base_url_draft.clone();
                                    let e = cx.new(|cx| {
                                        let mut s = InputState::new(window, cx)
                                            .placeholder("https://api.example.com/v1 or arn:aws:bedrock:us-east-1:...");
                                        if !initial.is_empty() {
                                            s.set_value(initial, window, cx);
                                        }
                                        s
                                    });
                                    let sub = cx.subscribe(&e, |this, state, ev: &InputEvent, cx| {
                                        if matches!(ev, InputEvent::Change) {
                                            this.gray.base_url_draft = state.read(cx).value().to_string();
                                            this.gray.probe_result = LiveLoadState::NotLoaded;
                                            cx.notify();
                                        }
                                    });
                                    this.gray.base_url_input = Some(e.clone());
                                    this._subscriptions.push(sub);
                                    e
                                });
                                let fh = inp.focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            }),
                        ))
                        .child(act_btn(
                            "gray-work-focus-path",
                            pick(self.gray.custom_path_input.is_some(), "Focus Custom Path", "Custom Path (Optional)…"),
                            Btn::Ghost,
                            cx.listener(|this, _, window, cx| {
                                let inp = this.gray.custom_path_input.clone().unwrap_or_else(|| {
                                    let initial = this.gray.custom_path_draft.clone();
                                    let e = cx.new(|cx| {
                                        let mut s = InputState::new(window, cx)
                                            .placeholder("Optional fixed request path (e.g. /v1/chat/completions)");
                                        if !initial.is_empty() {
                                            s.set_value(initial, window, cx);
                                        }
                                        s
                                    });
                                    let sub = cx.subscribe(&e, |this, state, ev: &InputEvent, cx| {
                                        if matches!(ev, InputEvent::Change) {
                                            this.gray.custom_path_draft = state.read(cx).value().to_string();
                                            cx.notify();
                                        }
                                    });
                                    this.gray.custom_path_input = Some(e.clone());
                                    this._subscriptions.push(sub);
                                    e
                                });
                                let fh = inp.focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            }),
                        ))
                        .child(btn(
                            "gray-work-live-probe",
                            pick(self.gray.probe_loading, "Probing…", "Run Live TLS & /models Probe"),
                            Btn::Primary,
                            self.gray.probe_loading || !report.ready_to_connect || !online || tor_blocked,
                            cx.listener(|this, _, _, cx| this.run_gray_endpoint_live_probe(cx)),
                        )),
                )
                .into_any_element(),
        ];

        validator_rows.push(kv_sub(
            "Standard v2.9 Pre-Flight Result",
            report
                .derived_request_path
                .as_deref()
                .map(|p| format!("Request path: {p}"))
                .unwrap_or_else(|| "Enter a valid https:// base URL to derive paths.".into()),
            pick(
                report.ready_to_connect,
                "Ready for Gray checks",
                "Fix blocking checks",
            ),
            cx,
        ));
        if let Some(murl) = &report.derived_models_list_url {
            validator_rows.push(selectable_row(
                "gray-work-models-url",
                "Clause 7.1 Model List URL",
                murl.clone(),
                true,
                quiet_value("GET (no redirects)", cx),
                cx,
            ));
        }
        for (ix, issue) in report.blocking_issues.iter().enumerate() {
            validator_rows.push(
                selectable_text(format!("gray-issue-{ix}"), format!("Blocking: {issue}"), cx)
                    .px_3()
                    .py_1()
                    .into_any_element(),
            );
        }
        if let LiveLoadState::Loaded(probe) = &self.gray.probe_result {
            let sample = if probe.sample_models.is_empty() {
                "No models returned by unauthenticated GET (Clause 7.1 is optional).".into()
            } else {
                format!("Sample models: {}", probe.sample_models.join(", "))
            };
            validator_rows.push(kv_sub(
                format!(
                    "Live Probe: HTTP {} ({} ms)",
                    probe.http_status, probe.latency_ms
                ),
                format!("{} · {sample}", probe.summary),
                pick(probe.redirect_free, "Redirect-free", "Redirect failed"),
                cx,
            ));
        }

        // Self-Route Tester (@<64-hex>)
        let mut self_rows: Vec<AnyElement> = vec![
            v_flex()
                .id("gray-work-self-ref-box")
                .px_3()
                .py_2p5()
                .gap_2()
                .child(section_heading_xs(
                    "Self-Route Inspector & Tester (@<64-hex provider_ref or supplier_ref>)",
                ))
                .when_some(self.gray.self_ref_input.clone(), |el, inp| {
                    el.child(Input::new(&inp).id("gray-work-self-ref-input").w_full())
                })
                .child(
                    row_wrap()
                        .child(act_btn(
                            "gray-work-focus-self-ref",
                            pick(self.gray.self_ref_input.is_some(), "Focus 64-Hex Ref", "Enter 64-Hex Ref…"),
                            Btn::Ghost,
                            cx.listener(|this, _, window, cx| {
                                let inp = this.gray.self_ref_input.clone().unwrap_or_else(|| {
                                    let initial = this.gray.self_ref_draft.clone();
                                    let e = cx.new(|cx| {
                                        let mut s = InputState::new(window, cx)
                                            .placeholder("Paste 64-hex provider_ref or supplier_ref from Gray Console → Models");
                                        if !initial.is_empty() {
                                            s.set_value(initial, window, cx);
                                        }
                                        s
                                    });
                                    let sub = cx.subscribe(&e, |this, state, ev: &InputEvent, cx| {
                                        if matches!(ev, InputEvent::Change) {
                                            this.gray.self_ref_draft = state.read(cx).value().to_string();
                                            cx.notify();
                                        }
                                    });
                                    this.gray.self_ref_input = Some(e.clone());
                                    this._subscriptions.push(sub);
                                    e
                                });
                                let fh = inp.focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            }),
                        ))
                        .child(act_btn(
                            "gray-work-copy-guide",
                            "Copy Provider Guide URL",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    format!("{GRAY_PROVIDER_GUIDE_URL} · {GRAY_PROVIDER_STANDARD_URL}"),
                                ));
                                this.status_notice = Some("Copied Gray Provider Guide & Standard v2.9 URLs.".into());
                                cx.notify();
                            }),
                        ))
                        .child(act_btn(
                            "gray-work-copy-docs",
                            "Copy User Docs URL",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(GRAY_DOCS_URL.into()));
                                this.status_notice = Some(format!("Copied {GRAY_DOCS_URL} to clipboard."));
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
        ];

        if !self.gray.self_ref_draft.trim().is_empty() {
            match catalog_opt {
                Some(snap) => match find_routes_for_ref(snap, &self.gray.self_ref_draft) {
                    Ok(hits) if hits.is_empty() => {
                        self_rows.push(padded_quiet(
                            "No live public catalog routes currently match that 64-hex ref.",
                            cx,
                        ));
                    }
                    Ok(hits) => {
                        for (ix, hit) in hits.into_iter().take(6).enumerate() {
                            let pin_copy = hit.test_model_pin.clone();
                            let hdr_copy = hit.test_routing_header.clone();
                            self_rows.push(selectable_row(
                                format!("gray-self-hit-{ix}"),
                                format!("{} · {}", hit.model_id, hit.supplier_label),
                                format!(
                                    "{} · verify: {} · {}",
                                    hit.protocol,
                                    hit.verification_status,
                                    pick(hit.confidential, "Confidential", "Standard")
                                ),
                                true,
                                btn_pair(
                                    act_btn(
                                        format!("gray-copy-pin-{ix}"),
                                        "Copy @ref",
                                        Btn::Ghost,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                pin_copy.clone(),
                                            ));
                                            this.status_notice =
                                                Some("Copied <model>@<provider_ref> pin.".into());
                                            cx.notify();
                                        }),
                                    ),
                                    act_btn(
                                        format!("gray-copy-hdr-{ix}"),
                                        "Copy Header",
                                        Btn::Ghost,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                hdr_copy.clone(),
                                            ));
                                            this.status_notice = Some(
                                                "Copied x-gray-routing only:[...] test header."
                                                    .into(),
                                            );
                                            cx.notify();
                                        }),
                                    ),
                                )
                                .gap_1(),
                                cx,
                            ));
                        }
                    }
                    Err(err) => {
                        self_rows.push(padded_quiet(err, cx));
                    }
                },
                None => {
                    self_rows.push(padded_quiet(
                        "Click Load Live Market first to match your 64-hex ref against live Gray routes.",
                        cx,
                    ));
                }
            }
        }

        // Honest Economics, Holdback & Check-Cap Disclosures
        let economics_rows = vec![
            kv_sub(
                "Anonymous Provider Identity & 5% Buyer-Paid Fee",
                "Listed only as 'Provider <8-hex>' (no public name, wallet, or URL exposed). Keep 100% of your price; Gray adds 5% on top for buyers.",
                "0% cut from supplier",
                cx,
            ),
            kv_sub(
                "MegaETH gCREDIT Settlement (Chain 4326)",
                "Customer charges batch hourly at $1 (or within 24h) into gCREDIT ($1.00/token). Withdrawals are not open yet — ledger release is not cash settlement.",
                "Withdrawals not open",
                cx,
            ),
            kv_sub(
                "Payout Holdback Schedule",
                "Direct API: 25% held 14 days (new) -> 10% held 7 days (after 30 clean days). BYOC CVM: 5% held 7 days (max 30% / 30d).",
                "Holdback enforced",
                cx,
            ),
            kv_sub(
                "Automated Check Spend Cap & Usage Rule",
                "Your API bears check costs, auto-capped at max($10/day, 1% of 24h earnings) or a lower voluntary cap. Every buffered & streamed response MUST return usage (0 usage = $0 paid).",
                "Usage mandatory",
                cx,
            ),
        ];

        col()
            .when(tor_blocked, |el| {
                el.child(banner(
                    NoticeTone::SecurityOrange,
                    "MegaETH Gray.ai Tor routing enabled, but Tor is stopped",
                    "Live market sync and endpoint probing stop cleanly instead of falling back to clearnet.",
                    cx,
                ))
            })
            .child(banner(
                NoticeTone::InfoBlue,
                format!("MegaETH Gray.ai Provider Workbench · Chain {GRAY_MEGAETH_CHAIN_ID} (gCREDIT)"),
                "Connect an existing public HTTPS inference API (Direct API) or package custom routing in Gray's \
                 Intel TDX VM (BYOC). Offline Standard v2.9 checks run locally with zero network calls; earnings \
                 accrue in gCREDIT (withdrawals not open yet, no ROI guarantees).",
                cx,
            ))
            .child(metrics_rows(
                [
                    (
                        "Live Market Models".to_owned(),
                        model_count,
                        thin_count,
                    ),
                    (
                        "Lowest Max Supplier Rate".to_owned(),
                        lowest_supplier_label,
                        "Keep 100% · buyer pays +5%".to_owned(),
                    ),
                    (
                        "Pre-Flight Status".to_owned(),
                        pick(report.ready_to_connect, "Ready", "Needs fixes").into(),
                        middle_truncate(&self.gray.base_url_draft, 30),
                    ),
                ],
                cx,
            ))
            .child(grouped_rows("gray-work-setup-group", setup_rows, cx))
            .child(grouped_rows("gray-work-validator-group", validator_rows, cx))
            .child(grouped_rows("gray-work-self-route-group", self_rows, cx))
            .child(grouped_rows("gray-work-economics-group", economics_rows, cx))
            .when_some(
                catalog_opt.map(|s| end_truncate(&s.fetched_at, 19)),
                |el, ts| {
                    el.child(quiet_value(
                        format!(
                            "Market synced {ts} · Browse all models & exact Max Supplier Prices (buyer / 1.05) in the searchable list below."
                        ),
                        cx,
                    ))
                },
            )
    }
}
