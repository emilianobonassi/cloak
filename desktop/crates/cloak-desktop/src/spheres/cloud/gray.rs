//! MegaETH Gray.ai (`api.gray.ai` / `gray.ai`) Cloud provider panel:
//! - Live public catalog (`/api/v1/catalog` + `/v1/models` + `/api/v1/incidents`) with inline search
//! - Free `GET /v1/key` balance & scope check via OS Keychain / encrypted credential store
//! - `x-gray-routing` controls (`mode`, `trusted_hosts`, `relay_changes`, optional 64-hex pin)
//! - Secret-free Cloak Incognito (`127.0.0.1:<port>/v1`) coding-agent recipes & `gray-lane-verify`
//! - Honest Intel TDX gateway vs serving-host plaintext & MegaETH chain 4326 gCREDIT disclosures.

use super::detail::tor_blocked_banner;
use super::schema::{CloudProviderSchema, CloudTab, is_cloud_tab_allowed};
use super::state::{CloudPostureStamp, CloudSphereGlobal, CloudUiState, StampedNote};
use crate::workspace::WorkspaceWindow;
use cloak_core::gray::{
    GRAY_CREDITS_CONSOLE_URL, GRAY_KEYS_CONSOLE_URL, GRAY_LANE_VERIFY_VERSION,
    GRAY_MEGAETH_CHAIN_ID, GrayCatalogSnapshot, GrayKeyStatus, GrayRoutePlanInput, GrayRoutingMode,
    build_gray_agent_route_plan, fetch_gray_catalog_snapshot, fetch_gray_key_status,
    load_cached_gray_catalog_snapshot, save_cached_gray_catalog_snapshot,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, action_row, banner, btn, btn_pair, col, end_truncate,
    format_thousands, format_usd_micros, grouped_rows, human_plural, kv_sub, metrics_rows,
    middle_truncate, padded_quiet, pick, quiet_value, row_wrap, section_heading_xs,
    selectable_mono, selectable_row, selectable_text,
};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn live_tor_socks_proxy_url() -> Option<String> {
    std::env::var("CLOAK_TOR_SOCKS_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .map(|p| format!("socks5h://127.0.0.1:{p}"))
}

fn format_per_million(input: Option<u64>, output: Option<u64>) -> String {
    match (input, output) {
        (Some(i), Some(o)) => format!("{} / {} per 1M", format_usd_micros(i), format_usd_micros(o)),
        (Some(i), None) => format!("{} in / 1M", format_usd_micros(i)),
        _ => "See live catalog".into(),
    }
}

impl WorkspaceWindow {
    fn trigger_gray_catalog_refresh(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (snap_ui, expected_stamp) = self.live_cloud_ctx(cx);
        if !is_cloud_tab_allowed(
            CloudTab::Provider(super::schema::CloudProviderKey::Gray),
            expected_stamp.effective_profile,
            expected_stamp.offline,
        ) {
            return;
        }
        let via_tor = snap_ui.gray_via_tor;
        let tor_proxy = live_tor_socks_proxy_url();
        if via_tor && (!expected_stamp.tor_available || tor_proxy.is_none()) {
            self.update_cloud_ui(cx, |st| {
                st.gray_catalog_loading = false;
                st.gray_catalog_error = Some(
                    "Tor routing is enabled for MegaETH Gray.ai and Tor is stopped. Start Tor or turn off Tor routing.".into(),
                );
            });
            return;
        }
        let data_dir = self.service.data_dir();
        let cached = load_cached_gray_catalog_snapshot(&data_dir);
        self.update_cloud_ui(cx, |st| {
            st.gray_catalog_loading = true;
            st.gray_catalog_error = None;
            if st.gray_catalog.is_none()
                && let Some(c) = cached
            {
                st.gray_catalog = Some(c);
            }
        });
        let win_handle = window.window_handle();
        let (tx, rx) = smol::channel::bounded::<Result<GrayCatalogSnapshot, String>>(1);
        let profile = expected_stamp.effective_profile;
        let offline = expected_stamp.offline;
        let _handle = self.service.runtime_bridge().spawn(async move {
            let res =
                fetch_gray_catalog_snapshot(profile, offline, via_tor, tor_proxy.as_deref()).await;
            if let Ok(ref snapshot) = res {
                let _ = save_cached_gray_catalog_snapshot(&data_dir, snapshot);
            }
            let _ = tx.send(res).await;
        });

        cx.spawn(async move |weak, cx| {
            let Ok(result) = rx.recv().await else { return };
            let _ = cx.update_window(win_handle, |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let (_, live) = this.live_cloud_ctx(cx);
                    if live != expected_stamp
                        || live.offline
                        || live.effective_profile != SecurityProfile::PrivateCloud
                    {
                        return;
                    }
                    this.update_cloud_ui(cx, |st| {
                        st.gray_catalog_loading = false;
                        match result {
                            Ok(snapshot) => {
                                let count = snapshot.models.len();
                                let inc = snapshot.incidents.len();
                                st.gray_catalog = Some(snapshot);
                                st.gray_catalog_error = None;
                                st.set_notice(
                                    format!(
                                        "Loaded live MegaETH Gray.ai catalog ({}, {} active incidents).",
                                        human_plural(count, "model", "models"),
                                        inc
                                    ),
                                    live,
                                );
                            }
                            Err(err) => {
                                st.gray_catalog_error = Some(err);
                            }
                        }
                    });
                });
            });
        })
        .detach();
    }

    fn trigger_gray_key_check(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (snap_ui, expected_stamp) = self.live_cloud_ctx(cx);
        if !is_cloud_tab_allowed(
            CloudTab::Provider(super::schema::CloudProviderKey::Gray),
            expected_stamp.effective_profile,
            expected_stamp.offline,
        ) {
            return;
        }
        let via_tor = snap_ui.gray_via_tor;
        let tor_proxy = live_tor_socks_proxy_url();
        if via_tor && (!expected_stamp.tor_available || tor_proxy.is_none()) {
            self.update_cloud_ui(cx, |st| {
                st.gray_key_loading = false;
                st.gray_key_error =
                    Some("Tor routing is enabled for MegaETH Gray.ai and Tor is stopped.".into());
            });
            return;
        }
        let key = match self.service.lookup_provider_api_key("gray") {
            Ok(Some(k)) => k,
            Ok(None) => {
                self.update_cloud_ui(cx, |st| {
                    st.gray_key_status = None;
                    st.gray_key_error = Some(
                        "No Gray API key (gray_key_...) saved yet. Create one at gray.ai/app/keys and save it in Cloak Keychain.".into(),
                    );
                });
                return;
            }
            Err(err) => {
                self.update_cloud_ui(cx, |st| {
                    st.gray_key_status = None;
                    st.gray_key_error = Some(err);
                });
                return;
            }
        };
        self.update_cloud_ui(cx, |st| {
            st.gray_key_loading = true;
            st.gray_key_error = None;
        });
        let win_handle = window.window_handle();
        let (tx, rx) = smol::channel::bounded::<Result<GrayKeyStatus, String>>(1);
        let profile = expected_stamp.effective_profile;
        let offline = expected_stamp.offline;
        let _handle = self.service.runtime_bridge().spawn(async move {
            let res =
                fetch_gray_key_status(&key, profile, offline, via_tor, tor_proxy.as_deref()).await;
            let _ = tx.send(res).await;
        });

        cx.spawn(async move |weak, cx| {
            let Ok(result) = rx.recv().await else { return };
            let _ = cx.update_window(win_handle, |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let (_, live) = this.live_cloud_ctx(cx);
                    if live != expected_stamp
                        || live.offline
                        || live.effective_profile != SecurityProfile::PrivateCloud
                    {
                        return;
                    }
                    this.update_cloud_ui(cx, |st| {
                        st.gray_key_loading = false;
                        match result {
                            Ok(status) => {
                                st.gray_key_status = Some(status);
                                st.gray_key_error = None;
                                st.set_notice(
                                    "Verified Gray API key & gCREDIT balance via free GET /v1/key.",
                                    live,
                                );
                            }
                            Err(err) => {
                                st.gray_key_status = None;
                                st.gray_key_error = Some(err);
                            }
                        }
                    });
                });
            });
        })
        .detach();
    }

    pub(super) fn render_gray_panel(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        stamp: CloudPostureStamp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tor_blocked = ui.gray_via_tor && !stamp.tor_available;
        let routing_cfg = ui.gray_routing_config();
        let routing_header_res = routing_cfg.build_header_json();
        let port = self.host_readonly.read(cx).host.door_port;
        let plan = build_gray_agent_route_plan(GrayRoutePlanInput {
            door_port: port,
            model_id: Some(&ui.gray_selected_model),
            routing: routing_cfg,
            profile: stamp.effective_profile,
            offline_session_enforced: stamp.offline,
            via_tor: ui.gray_via_tor,
            tor_running: stamp.tor_available,
            privacy_shield_enabled: true,
            api_key_configured: ui.gray_key_status.is_some(),
            harness_filter: None,
        });

        let key_metric = match &ui.gray_key_status {
            Some(ks) => (
                ks.balance_micro_usd
                    .map(format_usd_micros)
                    .unwrap_or_else(|| "Active".into()),
                format!(
                    "{} · {}",
                    end_truncate(&ks.name, 22),
                    pick(
                        ks.trusted_hosts_only,
                        "Trusted hosts key",
                        "Open market key"
                    )
                ),
            ),
            None => (
                pick(ui.gray_key_loading, "Checking…", "Not checked").into(),
                "Free GET /v1/key balance check".into(),
            ),
        };
        let cat_metric = match &ui.gray_catalog {
            Some(snap) => (
                human_plural(snap.models.len(), "model", "models"),
                format!(
                    "{} active incidents · synced {}",
                    snap.incidents.len(),
                    end_truncate(&snap.fetched_at, 19)
                ),
            ),
            None => (
                format!("{} bundled", schema.models.len()),
                pick(
                    ui.gray_catalog_loading,
                    "Fetching gray.ai…",
                    "Click Refresh for live market",
                )
                .into(),
            ),
        };

        let routing_rows: Vec<AnyElement> = vec![
            self.cloud_ch(
                "Routing mode (x-gray-routing)",
                ui.gray_routing_mode.summary(),
                ("gray-mode", GrayRoutingMode::ALL, ui.gray_routing_mode),
                |st, m| st.gray_routing_mode = m,
                cx,
            ),
            self.cloud_sw(
                "gray-trusted-hosts-switch",
                "Trusted hosts only (recommended)",
                "Pins TLS-verified official vendors & AWS Bedrock (with Model Invocation Logging off checked every 5m).",
                ui.gray_trusted_hosts,
                |st, v| st.gray_trusted_hosts = v,
                cx,
            ),
            self.cloud_sw(
                "gray-relay-changes-switch",
                "Exclude relay changes",
                "Refuses providers that alter model parameters, tools, or thinking output.",
                ui.gray_exclude_relay_changes,
                |st, v| st.gray_exclude_relay_changes = v,
                cx,
            ),
            self.cloud_tor_sw(
                "gray-tor-switch",
                "Route MegaETH Gray.ai over Tor",
                "Optional Tor routing; stops cleanly instead of falling back to clearnet if Tor is stopped.",
                ui.gray_via_tor,
                |st, v| {
                    st.gray_via_tor = v;
                    st.gray_key_status = None;
                    st.gray_key_error = None;
                },
                cx,
            ),
            self.render_gray_pin_ref_row(ui, &routing_header_res, cx).into_any_element(),
        ];

        let catalog_rows = self.render_gray_catalog_group(schema, ui, tor_blocked, cx);
        let route_note = ui
            .gray_agent_route_note
            .as_ref()
            .and_then(|n| n.current(stamp))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "Cloak Incognito masks secrets before Gray's TDX gateway: {} (model: {})",
                    plan.cloak_base_url, plan.model_id
                )
            });
        let env_copy = plan.env_snippet.clone();
        let verify_copy = plan.lane_verify_snippet.clone();
        let ops_rows: Vec<AnyElement> = vec![
            selectable_row(
                "gray-agent-route-row",
                "Route Coding Agents via MegaETH Gray.ai",
                route_note,
                true,
                btn_pair(
                    act_btn(
                        "gray-copy-env-btn",
                        "Copy Env",
                        Btn::Primary,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(env_copy.clone()));
                            let (_, live) = this.live_cloud_ctx(cx);
                            this.update_cloud_ui(cx, |st| {
                                st.gray_agent_route_note = Some(StampedNote {
                                    text: "Copied secret-free Cloak Incognito OPENAI_BASE_URL snippet to clipboard.".into(),
                                    stamp: live,
                                });
                            });
                        }),
                    ),
                    act_btn(
                        "gray-copy-verify-btn",
                        format!("Copy gray-lane-verify v{GRAY_LANE_VERIFY_VERSION}"),
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(verify_copy.clone()));
                            let (_, live) = this.live_cloud_ctx(cx);
                            this.update_cloud_ui(cx, |st| {
                                st.set_notice(
                                    "Copied gray-lane-verify command (verify any x-receipt-id within 30 days).",
                                    live,
                                );
                            });
                        }),
                    ),
                )
                .gap_1(),
                cx,
            ),
            action_row(
                "API Keys & gCREDIT Funding (MegaETH Chain 4326)",
                "Deposit USDm on MegaETH or USDC on Base (instant), ETH/BSC stablecoins ($1–$10k), or cards with 0% fee.",
                ("gray-copy-keys-url", "Copy Keys URL", Btn::Ghost, false),
                cx.listener(|this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(GRAY_KEYS_CONSOLE_URL.into()));
                    let (_, live) = this.live_cloud_ctx(cx);
                    this.update_cloud_ui(cx, |st| {
                        st.set_notice(format!("Copied {GRAY_KEYS_CONSOLE_URL} to clipboard."), live);
                    });
                }),
                cx,
            ),
            action_row(
                "Top Up gCREDIT Balance",
                format!("1 gCREDIT = $1.00 USD on MegaETH (chain {GRAY_MEGAETH_CHAIN_ID})."),
                ("gray-copy-credits-url", "Copy Top-Up URL", Btn::Ghost, false),
                cx.listener(|this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(GRAY_CREDITS_CONSOLE_URL.into()));
                    let (_, live) = this.live_cloud_ctx(cx);
                    this.update_cloud_ui(cx, |st| {
                        st.set_notice(format!("Copied {GRAY_CREDITS_CONSOLE_URL} to clipboard."), live);
                    });
                }),
                cx,
            ),
            action_row(
                "Provide Your Own Inference API on Gray",
                "Validate your Direct API against Standard v2.9, compare live supplier pricing, or test @<ref> routes in Work.",
                ("gray-open-work-btn", "Open Work → Gray.ai", Btn::Ghost, false),
                cx.listener(|this, _, window, cx| {
                    let _ = this.apply_deep_link("cloak://work/gray", window, cx);
                }),
                cx,
            ),
        ];

        col()
            .when(tor_blocked, |el| el.child(tor_blocked_banner("MegaETH Gray.ai", cx)))
            .child(banner(
                NoticeTone::InfoBlue,
                "Intel TDX Zero-Retention Gateway · Serving Hosts See Plaintext",
                "Gray strips your account, API key, and IP inside an Intel TDX VM and returns a verifiable \
                 x-receipt-id (30-day window via gray-lane-verify). Upstream model hosts still process prompt \
                 plaintext under their terms — keep Trusted hosts and Privacy Shield enabled.",
                cx,
            ))
            .when_some(
                ui.gray_catalog
                    .as_ref()
                    .filter(|s| !s.incidents.is_empty())
                    .map(|s| {
                        let titles = s
                            .incidents
                            .iter()
                            .take(3)
                            .map(|i| i.title.as_str())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        (s.incidents.len(), titles)
                    }),
                |el, (count, titles)| {
                    el.child(banner(
                        NoticeTone::SecurityOrange,
                        format!("{} reported on gray.ai", human_plural(count, "active incident", "active incidents")),
                        titles,
                        cx,
                    ))
                },
            )
            .child(metrics_rows(
                [
                    (
                        "Selected Model".to_owned(),
                        middle_truncate(&ui.gray_selected_model, 32),
                        "OpenAI, Anthropic & Gemini compatible".to_owned(),
                    ),
                    (
                        "Key & gCREDIT Balance".to_owned(),
                        key_metric.0,
                        key_metric.1,
                    ),
                    (
                        "Live Market Catalog".to_owned(),
                        cat_metric.0,
                        cat_metric.1,
                    ),
                ],
                cx,
            ))
            .child(grouped_rows("gray-routing-group", routing_rows, cx))
            .child(catalog_rows)
            .child(grouped_rows("gray-ops-group", ops_rows, cx))
    }

    fn render_gray_pin_ref_row(
        &self,
        ui: &CloudUiState,
        header_res: &Result<String, String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        v_flex()
            .id("gray-pin-ref-editor")
            .px_3()
            .py_2p5()
            .gap_2()
            .child(section_heading_xs(
                "Optional 64-Hex Route / Supplier Pin & Live Header Preview",
            ))
            .when_some(ui.gray_pin_ref_input.clone(), |el, inp| {
                el.child(Input::new(&inp).id("gray-pin-ref-input").w_full())
            })
            .child(
                row_wrap()
                    .child(act_btn(
                        "gray-focus-pin-btn",
                        pick(
                            ui.gray_pin_ref_input.is_some(),
                            "Focus Pin Field",
                            "Pin 64-Hex Ref…",
                        ),
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            let (existing, initial) = {
                                let st = cx
                                    .default_global::<CloudSphereGlobal>()
                                    .entry_mut(&this.window_id);
                                (st.gray_pin_ref_input.clone(), st.gray_pin_ref_draft.clone())
                            };
                            let inp = existing.unwrap_or_else(|| {
                                let e = cx.new(|cx| {
                                    let mut s = InputState::new(window, cx).placeholder(
                                        "Optional 64-hex provider_ref or supplier_ref",
                                    );
                                    if !initial.is_empty() {
                                        s.set_value(initial, window, cx);
                                    }
                                    s
                                });
                                let win_id = this.window_id.clone();
                                let sub = cx.subscribe(&e, move |_, state, ev: &InputEvent, cx| {
                                    if matches!(ev, InputEvent::Change) {
                                        let v = state.read(cx).value().to_string();
                                        cx.default_global::<CloudSphereGlobal>()
                                            .entry_mut(&win_id)
                                            .gray_pin_ref_draft = v;
                                        cx.notify();
                                    }
                                });
                                let g = cx.default_global::<CloudSphereGlobal>();
                                g.entry_mut(&this.window_id).gray_pin_ref_input = Some(e.clone());
                                g.add_subscription(&this.window_id, sub);
                                e
                            });
                            let fh = inp.focus_handle(cx);
                            window.focus(&fh, cx);
                            cx.notify();
                        }),
                    ))
                    .when(!ui.gray_pin_ref_draft.trim().is_empty(), |row| {
                        row.child(act_btn(
                            "gray-clear-pin-btn",
                            "Clear Pin",
                            Btn::Ghost,
                            cx.listener(|this, _, window, cx| {
                                let inp = {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    st.gray_pin_ref_draft.clear();
                                    st.gray_pin_ref_input.clone()
                                };
                                if let Some(i) = inp {
                                    i.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                }
                                cx.notify();
                            }),
                        ))
                    }),
            )
            .child(match header_res {
                Ok(json_hdr) => selectable_mono(
                    "gray-routing-header-preview",
                    format!("x-gray-routing: {json_hdr}"),
                    cx,
                ),
                Err(err) => selectable_text("gray-routing-header-err", err.clone(), cx),
            })
    }

    fn render_gray_catalog_group(
        &self,
        schema: &CloudProviderSchema,
        ui: &CloudUiState,
        tor_blocked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let query = ui.gray_model_filter.trim().to_ascii_lowercase();
        let mut head_rows: Vec<AnyElement> = vec![
            v_flex()
                .id("gray-catalog-toolbar")
                .px_3()
                .py_2p5()
                .gap_2()
                .child(
                    row_wrap()
                        .child(btn(
                            "gray-refresh-catalog-btn",
                            pick(
                                ui.gray_catalog_loading,
                                "Refreshing…",
                                "Refresh Live Catalog",
                            ),
                            Btn::Primary,
                            ui.gray_catalog_loading || tor_blocked,
                            cx.listener(|this, _, window, cx| {
                                this.trigger_gray_catalog_refresh(window, cx);
                            }),
                        ))
                        .child(btn(
                            "gray-check-key-btn",
                            pick(ui.gray_key_loading, "Checking Key…", "Check Key & Balance"),
                            Btn::Ghost,
                            ui.gray_key_loading || tor_blocked,
                            cx.listener(|this, _, window, cx| {
                                this.trigger_gray_key_check(window, cx);
                            }),
                        ))
                        .child(act_btn(
                            "gray-filter-focus-btn",
                            pick(
                                ui.gray_model_filter_input.is_some(),
                                "Focus Search",
                                "Filter Models…",
                            ),
                            Btn::Ghost,
                            cx.listener(|this, _, window, cx| {
                                let (existing, initial) = {
                                    let st = cx
                                        .default_global::<CloudSphereGlobal>()
                                        .entry_mut(&this.window_id);
                                    (
                                        st.gray_model_filter_input.clone(),
                                        st.gray_model_filter.clone(),
                                    )
                                };
                                let inp = existing.unwrap_or_else(|| {
                                    let e = cx.new(|cx| {
                                        let mut s = InputState::new(window, cx).placeholder(
                                            "Filter models by ID, vendor, or protocol…",
                                        );
                                        if !initial.is_empty() {
                                            s.set_value(initial, window, cx);
                                        }
                                        s
                                    });
                                    let win_id = this.window_id.clone();
                                    let sub =
                                        cx.subscribe(&e, move |_, state, ev: &InputEvent, cx| {
                                            if matches!(ev, InputEvent::Change) {
                                                let v = state.read(cx).value().to_string();
                                                cx.default_global::<CloudSphereGlobal>()
                                                    .entry_mut(&win_id)
                                                    .gray_model_filter = v;
                                                cx.notify();
                                            }
                                        });
                                    let g = cx.default_global::<CloudSphereGlobal>();
                                    g.entry_mut(&this.window_id).gray_model_filter_input =
                                        Some(e.clone());
                                    g.add_subscription(&this.window_id, sub);
                                    e
                                });
                                let fh = inp.focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            }),
                        )),
                )
                .when_some(ui.gray_model_filter_input.clone(), |el, inp| {
                    el.child(Input::new(&inp).id("gray-model-filter-input").w_full())
                })
                .when_some(ui.gray_catalog_error.clone(), |el, err| {
                    el.child(selectable_text("gray-catalog-error", err, cx))
                })
                .when_some(ui.gray_key_error.clone(), |el, err| {
                    el.child(selectable_text("gray-key-error", err, cx))
                })
                .into_any_element(),
        ];

        let mut model_rows: Vec<AnyElement> = Vec::new();
        if let Some(snap) = &ui.gray_catalog {
            for (ix, m) in snap
                .models
                .iter()
                .filter(|m| {
                    query.is_empty()
                        || m.id.to_ascii_lowercase().contains(&query)
                        || m.display_name.to_ascii_lowercase().contains(&query)
                        || m.protocols
                            .iter()
                            .any(|p| p.to_ascii_lowercase().contains(&query))
                })
                .enumerate()
            {
                let sel = ui.gray_selected_model == m.id;
                let mid = m.id.clone();
                let ctx_str = m
                    .context_length
                    .map(|c| format!(" · {} ctx", format_thousands(c)))
                    .unwrap_or_default();
                let price_str = format_per_million(
                    m.pricing.input_microusd_per_million,
                    m.pricing.output_microusd_per_million,
                );
                let sub = format!(
                    "{} · {}{} · {}",
                    price_str,
                    human_plural(m.provider_count as usize, "provider", "providers"),
                    ctx_str,
                    pick(m.model_checked, "Model checked", "Standard route")
                );
                model_rows.push(action_row(
                    m.id.clone(),
                    sub,
                    (
                        format!("gray-use-live-{ix}"),
                        pick(sel, "Active", "Use"),
                        Btn::Ghost,
                        sel,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        let m_sel = mid.clone();
                        this.update_cloud_ui(cx, |st| st.gray_selected_model = m_sel);
                    }),
                    cx,
                ));
            }
            if model_rows.is_empty() {
                model_rows.push(padded_quiet("No models match your filter.", cx));
            }
        } else {
            for (ix, m) in schema.models.iter().enumerate() {
                if !query.is_empty()
                    && !m.upstream_model_id.to_ascii_lowercase().contains(&query)
                    && !m.display_name.to_ascii_lowercase().contains(&query)
                {
                    continue;
                }
                let sel = ui.gray_selected_model == m.upstream_model_id;
                let mid = m.upstream_model_id.clone();
                model_rows.push(action_row(
                    m.upstream_model_id.clone(),
                    format!(
                        "{} · {} ctx · Click Refresh Live Catalog for all Gray models & pricing",
                        m.display_name,
                        format_thousands(m.context_window)
                    ),
                    (
                        format!("gray-use-bundled-{ix}"),
                        pick(sel, "Active", "Use"),
                        Btn::Ghost,
                        sel,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        let m_sel = mid.clone();
                        this.update_cloud_ui(cx, |st| st.gray_selected_model = m_sel);
                    }),
                    cx,
                ));
            }
        }

        head_rows.push(
            v_flex()
                .id("gray-catalog-scroll-list")
                .w_full()
                .min_w_0()
                .max_h(px(300.))
                .overflow_y_scroll()
                .children(model_rows)
                .into_any_element(),
        );
        if let Some(ks) = &ui.gray_key_status {
            let scope = if ks.allowed_models.is_empty() {
                "All models allowed".into()
            } else {
                format!("Restricted to {} models", ks.allowed_models.len())
            };
            head_rows.push(kv_sub(
                format!("Verified Key: {}", ks.name),
                scope,
                ks.limit_remaining_micro_usd
                    .map(|v| format!("{} limit left", format_usd_micros(v)))
                    .unwrap_or_else(|| "No key spend cap".into()),
                cx,
            ));
        } else {
            head_rows.push(quiet_value(
                "Tip: Refresh Live Catalog caches gray/catalog_cache.json for local MCP (cloak_gray_catalog_status) and Work → MegaETH Gray.ai.",
                cx,
            ).px_3().py_2().into_any_element());
        }

        grouped_rows("gray-live-catalog-group", head_rows, cx)
    }
}
