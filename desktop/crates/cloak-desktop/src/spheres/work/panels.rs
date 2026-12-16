//! Domain-specific detail panels plugged into `WorkWorkbenchShell` for all 12 Local Work tabs,
//! wired directly to `cloak_core` registries, posture checks, and side-effect-free disk reads.

use super::schema::{
    ArkhaiSubTab, LiveLoadState, PEARL_FLAGSHIP_AGENTS, PlatformSupportKind, WORK_TAB_SPECS,
    WorkTabId, arkhai_stage_label, is_arkhai_deal_in_flight, parse_canonical_arkhai_quote_line,
};
use super::state::{AntseedOfferSort, AntseedSubTab, TaskDetailIntent, WorkWorkbenchView};
use crate::state::AppSession;
use cloak_core::antseed_mcp::{ANTSEED_MCP_PROPOSE_TOOLS, ANTSEED_MCP_READ_TOOLS};
use cloak_core::arkhai::{
    AlkahestStage, ArkhaiGpu, ArkhaiNetwork, ArkhaiProposalStatus, DEFAULT_ARKHAI_REGISTRY_URL,
    arkhai_mcp_tool_definitions, check_bounty_compute_margin, checked_escrow_total_cents,
    compiled_arkhai_contracts, evaluate_arkhai_network_posture, format_usd_cents,
    verify_arkhai_contract,
};
use cloak_core::imd::models::ImdRoute;
use cloak_core::notebooks::{
    NotebookTemplateKind, PINNED_MARIMO_VERSION, PINNED_PYTHON_VERSION, notebook_template_catalog,
};
use cloak_core::pearl::{PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency};
use cloak_core::poidh::evaluate_poidh_egress;
use cloak_core::science::{
    COMPILED_SCIENCE_CONTRACTS, LEGAL_OWNERSHIP_WARNING, RIGHTS_INTERPRETATION_NOT_COMPUTED,
};
use cloak_core::taskmarket::TASKMARKET_NETWORKS;
use cloak_ui_kit::{
    Btn, NoticeTone, act_btn, action_row, adaptive_row, btn, choice_btn, choice_strip, col,
    end_truncate, format_usd_micros, grouped_rows, human_plural, kv_sub, metrics_rows,
    notice_banner, pick, quiet_value, section_header, section_kv, wrap_bar,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl WorkWorkbenchView {
    fn antseed_propose_row(
        &self,
        title: &'static str,
        sub: &'static str,
        btn_spec: (&'static str, &'static str, bool),
        proposal: (&'static str, &'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        action_row(
            title,
            sub,
            (btn_spec.0, btn_spec.1, Btn::Primary, btn_spec.2),
            cx.listener(move |this, _, _, cx| {
                this.stage_antseed_owner_proposal(proposal.0, proposal.1, proposal.2.into(), cx);
            }),
            cx,
        )
    }
    pub(crate) fn render_domain_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use WorkTabId as T;
        match self.active_tab {
            T::Overview => self.render_overview_panel(sess, cx).into_any_element(),
            T::Darkbloom => self.render_darkbloom_panel(sess, cx).into_any_element(),
            T::Antseed => self.render_antseed_panel(sess, cx).into_any_element(),
            T::Malibu => self.render_malibu_panel(sess, cx).into_any_element(),
            T::Taskmarket => self.render_taskmarket_panel(sess, cx).into_any_element(),
            T::Poidh => self.render_poidh_panel(sess, cx).into_any_element(),
            T::Arkhai => self.render_arkhai_panel(sess, cx).into_any_element(),
            T::Yukon => self.render_yukon_panel(cx).into_any_element(),
            T::Bio => self.render_bio_panel(sess, cx).into_any_element(),
            T::Pearl => self.render_pearl_panel(sess, cx).into_any_element(),
            T::Imd => self.render_imd_panel(sess, cx).into_any_element(),
            T::Visa => self.render_visa_panel(sess, cx).into_any_element(),
        }
    }

    fn render_overview_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let pending: usize = WorkTabId::ALL
            .iter()
            .map(|&t| self.pending_reconcile_count(t))
            .sum();
        let mac_silicon = caps.os == "macos" && caps.arch == "aarch64";
        let shared = WORK_TAB_SPECS
            .iter()
            .filter(|s| s.support == PlatformSupportKind::CrossPlatform)
            .count();
        let pearl_metric = match self.read_only_pearl_spend() {
            Some((spend, cap)) => (
                format_usd_micros(spend.effective_today_micro_usd),
                format!("of {} UTC cap", format_usd_micros(cap)),
            ),
            None => (
                "Not loaded".into(),
                "Open Pearl to inspect durable spend".into(),
            ),
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(metrics_rows(
                [
                    (
                        "Work Integrations",
                        format!("{}", WORK_TAB_SPECS.len()),
                        format!("{shared} portable across 3 OSes"),
                    ),
                    (
                        "Pending Reconcile",
                        format!("{pending}"),
                        "Checked before new writes".into(),
                    ),
                    (
                        "Host Platform",
                        format!("{}/{}", caps.os, caps.arch),
                        pick(
                            mac_silicon,
                            "MLX & Darkbloom host capable",
                            "Shared Work routes active",
                        )
                        .into(),
                    ),
                    (
                        "Pearl Daily Spend",
                        pearl_metric.0,
                        pearl_metric.1,
                    ),
                ],
                cx,
            ))
            .child(section_header(
                "Quick Launch & Platform Capability Legend",
                Some(
                    format!(
                        "Global policy epoch {} · All tabs obey Settings security posture directly.",
                        sess.policy_epoch
                    )
                    .into(),
                ),
                cx,
            ))
            .child(
                h_flex().w_full().gap_1p5().flex_wrap().children(
                    WORK_TAB_SPECS
                        .iter()
                        .filter(|s| s.id != WorkTabId::Overview)
                        .map(|spec| {
                            let target = spec.id;
                            let suffix = match spec.support {
                                PlatformSupportKind::CrossPlatform => "3-OS",
                                PlatformSupportKind::MacOsAppleSiliconHostOnly => "macOS Host",
                                PlatformSupportKind::ClientAllOsHostMacSilicon => "3-OS / MLX",
                            };
                            act_btn(
                                format!("work-quick-{}", spec.slug),
                                format!("{} · {suffix}", spec.label),
                                Btn::Ghost,
                                cx.listener(move |this, _, window, cx| {
                                    this.select_tab(target, window, cx)
                                }),
                            )
                        }),
                ),
            )
    }

    fn render_darkbloom_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let capable = caps.os == "macos" && caps.arch == "aarch64";
        section_kv(
            "darkbloom-status-group",
            "Darkbloom Host Console & MemoryGovernor Lease",
            Some("Loopback control API (127.0.0.1) via O_NOFOLLOW connection.json.".into()),
            [
                (
                    "Apple Silicon Host",
                    if capable {
                        "Apple Silicon detected · Idle compute host supported".into()
                    } else {
                        format!(
                            "Host requires macOS Apple Silicon (current: {}/{})",
                            caps.os, caps.arch
                        )
                    },
                    pick(capable, "Capable", "Host-only"),
                ),
                (
                    "MemoryGovernor Lease",
                    "Preemptible serving lease yields immediately to foreground Local Chat.".into(),
                    "Awaiting daemon",
                ),
                (
                    "Darkbloom MCP Domain",
                    "cloak_darkbloom_status, models, hardware, earnings, switch_model, autopilot"
                        .into(),
                    pick(
                        self.is_network_allowed(sess),
                        "Network allowed",
                        "Loopback only",
                    ),
                ),
            ],
            cx,
        )
    }

    fn render_antseed_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let nav = self.antseed_nav();
        let health_ro = self.read_only_antseed_health(sess);
        let h = &health_ro.health;
        let installed: Vec<String> = self
            .host_readonly
            .read(cx)
            .host
            .local_models
            .iter()
            .filter(|m| m.installed)
            .map(|m| m.display_name.clone())
            .collect();
        let reuse = if installed.is_empty() {
            "0 local models installed yet — open Local → Models to download reusable weights."
                .to_owned()
        } else {
            format!(
                "{} ready for zero-redownload reuse: {}",
                human_plural(installed.len(), "local model", "local models"),
                installed
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let buyer_on = matches!(
            h.buyer_state.as_str(),
            "on" | "outside" | "running" | "starting"
        );
        let seller_on = matches!(
            h.seller_state.as_str(),
            "on" | "outside" | "running" | "starting"
        );
        let colony_on = h.external_colony_running
            || matches!(
                h.colony_phase.as_str(),
                "sharing" | "starting" | "connecting" | "waiting" | "retrying"
            );
        let any_failed =
            h.buyer_state == "failed" || h.seller_state == "failed" || h.colony_phase == "failed";
        let applied_mode = match (buyer_on, seller_on, colony_on) {
            (true, true, _) => "Buyer + Seller active",
            (true, false, true) => "Buyer + Colony active",
            (true, false, false) => "Buyer (Use) active",
            (false, true, _) => "P2P Seller active",
            (false, false, true) => "Colony worker active",
            (false, false, false) if h.colony_phase == "paused" => "Colony paused",
            (false, false, false) if any_failed => "Faulted (check Plane-A health)",
            (false, false, false)
                if h.buyer_state == "off"
                    && h.seller_state == "off"
                    && matches!(h.colony_phase.as_str(), "idle" | "stopped") =>
            {
                "Off (no service mode applied)"
            }
            _ => "Configured (standby)",
        };
        let running_state = format!(
            "Buyer: {} · Seller: {} · Colony: {} · Yield: {}",
            h.buyer_state, h.seller_state, h.colony_phase, h.serving_yield_state
        );
        let weak_tab = cx.weak_entity();
        let online = self.is_network_allowed(sess);

        let sub_body: AnyElement = match nav.active_sub_tab {
            AntseedSubTab::Colony => grouped_rows(
                "antseed-colony-group",
                [
                    kv_sub(
                        "Applied Service Mode",
                        "Distinct from viewing tabs — changes only via explicit owner approval.",
                        applied_mode,
                        cx,
                    ),
                    kv_sub(
                        "Actual Running State (Plane-A)",
                        running_state.clone(),
                        pick(h.native_colony_ready, "Colony ready", "Idle"),
                        cx,
                    ),
                    action_row(
                        "Downloaded-Model Reuse (Local → Models)",
                        reuse,
                        ("antseed-open-local-models", "Open Local → Models", Btn::Ghost, false),
                        cx.listener(|this, _, w, cx| this.open_local_models_from_antseed(w, cx)),
                        cx,
                    ),
                    self.antseed_propose_row(
                        "Colony Worker Lifecycle",
                        "Starting paid Colony serving requires explicit owner approval.",
                        ("antseed-propose-colony", "Propose Colony Start…", !online || sess.locked),
                        (
                            "colony_start_paid",
                            "Start Antseed Colony Serving",
                            "Request owner approval via cloak_antseed_propose_action (colony_start_paid).",
                        ),
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
            AntseedSubTab::Network => {
                let market = self.read_only_antseed_offers(sess, &nav);
                let weak_sort = cx.weak_entity();
                let mut rows: Vec<AnyElement> = vec![
                    adaptive_row(
                        "Offer Filter & Sort",
                        Some(
                            format!(
                                "Filter: {} · Query: {} · Showing {}",
                                pick(nav.free_only, "Free offers only", "All offers"),
                                if nav.network_query.trim().is_empty() {
                                    "(none)"
                                } else {
                                    nav.network_query.trim()
                                },
                                human_plural(market.offers.len(), "offer", "offers"),
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(btn(
                                "antseed-net-filter-all",
                                "All offers",
                                if !nav.free_only { Btn::Primary } else { Btn::Ghost },
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.antseed_nav_mut().free_only = false;
                                    cx.notify();
                                }),
                            ))
                            .child(btn(
                                "antseed-net-filter-free",
                                "Browse free offers",
                                if nav.free_only { Btn::Primary } else { Btn::Ghost },
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.antseed_nav_mut().free_only = true;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_strip(
                                "antseed-net-sort",
                                AntseedOfferSort::ITEMS,
                                nav.sort,
                                move |sort, _, cx| {
                                    let _ = weak_sort.update(cx, |this, cx| {
                                        this.antseed_nav_mut().sort = sort;
                                        cx.notify();
                                    });
                                },
                            )),
                        cx,
                    )
                    .into_any_element(),
                ];
                if let Some(err) = market.error {
                    rows.push(kv_sub("Market Search Status", err, "Blocked", cx));
                } else if market.offers.is_empty() {
                    let sub = if market.has_cache {
                        "No cached offers matched the current filter/query."
                    } else {
                        "No cached Antseed market offers yet — sync when Cloud is allowed."
                    };
                    rows.push(kv_sub("Network Offers", sub, "0 offers", cx));
                } else {
                    for (ix, offer) in market.offers.iter().enumerate() {
                        let picked = nav
                            .selected_offer
                            .as_ref()
                            .is_some_and(|s| s.offer_id == offer.offer_id);
                        let offer_c = offer.clone();
                        rows.push(action_row(
                            format!("{} · {}", offer.label, offer.model_id),
                            format!(
                                "{} · {} · {}ms",
                                offer.provider_id, offer.price_label, offer.latency_ms
                            ),
                            (
                                format!("antseed-offer-use-{ix}"),
                                pick(picked, "Selected · Use", "Use offer"),
                                if picked { Btn::Primary } else { Btn::Ghost },
                                false,
                            ),
                            cx.listener(move |this, _, _, cx| {
                                this.select_antseed_offer_for_use(offer_c.clone(), cx);
                            }),
                            cx,
                        ));
                    }
                }
                grouped_rows("antseed-network-group", rows, cx).into_any_element()
            }
            AntseedSubTab::Use => {
                let mut rows: Vec<AnyElement> = vec![kv_sub(
                    "Buyer Loopback Endpoint",
                    format!("{} · Actual buyer state: {}", health_ro.buyer_loopback_url, h.buyer_state),
                    applied_mode,
                    cx,
                )];
                if let Some(sel) = &nav.selected_offer {
                    rows.push(kv_sub(
                        format!("Selected Offer · {}", sel.label),
                        format!(
                            "Offer {} · {} · {} · {}",
                            sel.offer_id, sel.provider_id, sel.model_id, sel.price_label
                        ),
                        pick(sel.is_free, "Free", "Paid"),
                        cx,
                    ));
                } else {
                    rows.push(action_row(
                        "No Offer Selected Yet",
                        "Filter offers in Network or jump straight to free peer offers.",
                        ("antseed-browse-free-cta", "Browse free offers", Btn::Primary, false),
                        cx.listener(|this, _, w, cx| this.browse_free_antseed_offers(w, cx)),
                        cx,
                    ));
                }
                rows.push(
                    adaptive_row(
                        "Buyer Navigation & Owner Approval",
                        Some(
                            "Returning to Network preserves your exact filter, sort, and query."
                                .into(),
                        ),
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(act_btn(
                                "antseed-back-to-network",
                                "← Back to Network",
                                Btn::Ghost,
                                cx.listener(|this, _, w, cx| {
                                    this.set_antseed_sub_tab(AntseedSubTab::Network, w, cx);
                                }),
                            ))
                            .child(btn(
                                "antseed-propose-buyer",
                                "Propose Buyer Start…",
                                Btn::Primary,
                                !online || sess.locked,
                                cx.listener(|this, _, _, cx| {
                                    let detail = this
                                        .antseed_nav()
                                        .selected_offer
                                        .map(|o| format!("Selected offer {} ({})", o.offer_id, o.model_id))
                                        .unwrap_or_else(|| "Default buyer loopback session".into());
                                    this.stage_antseed_owner_proposal(
                                        "buyer_start",
                                        "Start Antseed P2P Buyer",
                                        format!("cloak_antseed_propose_action (buyer_start) · {detail}"),
                                        cx,
                                    );
                                }),
                            )),
                        cx,
                    )
                    .into_any_element(),
                );
                grouped_rows("antseed-use-group", rows, cx).into_any_element()
            }
            AntseedSubTab::Serve => grouped_rows(
                "antseed-serve-group",
                [
                    kv_sub(
                        "Actual Seller & Yield State",
                        running_state.clone(),
                        h.seller_state.clone(),
                        cx,
                    ),
                    action_row(
                        "Manage Local Weights (Local → Models)",
                        reuse,
                        ("antseed-open-local-models", "Open Local → Models", Btn::Ghost, false),
                        cx.listener(|this, _, w, cx| this.open_local_models_from_antseed(w, cx)),
                        cx,
                    ),
                    self.antseed_propose_row(
                        "P2P Seller Registration",
                        "Requires explicit owner approval via cloak_antseed_propose_action.",
                        ("antseed-propose-seller", "Propose Seller Start…", !online || sess.locked),
                        (
                            "seller_start",
                            "Start Antseed P2P Seller",
                            "Request owner approval via cloak_antseed_propose_action (seller_start).",
                        ),
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
            AntseedSubTab::Ants => grouped_rows(
                "antseed-ants-group",
                [
                    kv_sub(
                        "ANTS Staking & Rewards",
                        "Financial balances stay isolated from Plane-A health reads; staking requires owner confirmation.",
                        format!("{} pending", health_ro.pending_proposals),
                        cx,
                    ),
                    self.antseed_propose_row(
                        "Stake ANTS (Owner Approval)",
                        "Stages an ApprovalBindingV3 confirmation via cloak_antseed_propose_action.",
                        ("antseed-propose-stake", "Propose ANTS Stake…", !online || sess.locked),
                        (
                            "stake",
                            "Stake ANTS on Base",
                            "Request explicit owner approval via cloak_antseed_propose_action (stake).",
                        ),
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
        };

        col()
            .child(section_header(
                "Antseed · Colony, Network Offers, Buyer Use, Serve & ANTS",
                Some(
                    format!(
                        "Read tools: {} · Approval tool: {} · Applied mode: {}",
                        ANTSEED_MCP_READ_TOOLS.join(", "),
                        ANTSEED_MCP_PROPOSE_TOOLS.join(", "),
                        applied_mode
                    )
                    .into(),
                ),
                cx,
            ))
            .when_some(health_ro.error.clone(), |el, err| {
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "Antseed health readout",
                    Some(err.into()),
                    cx,
                ))
            })
            .child(choice_strip(
                "antseed-tab",
                AntseedSubTab::ITEMS,
                nav.active_sub_tab,
                move |tab, w, cx| {
                    let _ = weak_tab.update(cx, |this, cx| this.set_antseed_sub_tab(tab, w, cx));
                },
            ))
            .child(sub_body)
            .child(grouped_rows(
                "antseed-health-group",
                [kv_sub(
                    "Plane-A Operational Health (Read-Only)",
                    running_state,
                    pick(h.tool_installed, "Installed", "Not installed"),
                    cx,
                )],
                cx,
            ))
    }

    fn render_malibu_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let port = self.host_readonly.read(cx).host.door_port;
        let caps = self.service.platform_capabilities();
        let mac_silicon = caps.os == "macos" && caps.arch == "aarch64";
        let mut out = col().child(section_header(
            "Malibu · 3-OS Incognito Client & macOS Apple Silicon MLX Host",
            Some(
                "Client pool routes through Cloak Privacy Shield on all 3 OSes; local MLX hosting is macOS Apple Silicon only."
                    .into(),
            ),
            cx,
        ));
        match &self.malibu_state {
            LiveLoadState::NotLoaded => out.child(grouped_rows(
                "malibu-not-loaded",
                [action_row(
                    "Malibu Local Status Not Loaded",
                    "Inspect read-only Malibu disclosures, egress posture, and local host state (zero disk writes).",
                    ("malibu-load-btn", "Load Snapshot", Btn::Primary, false),
                    cx.listener(|this, _, _, cx| this.load_malibu_state(cx)),
                    cx,
                )],
                cx,
            )),
            LiveLoadState::Error { reason } => out
                .child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Malibu local inspection failed",
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(act_btn(
                    "malibu-retry-btn",
                    "Retry Load",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| this.load_malibu_state(cx)),
                )),
            LiveLoadState::Loaded(ro) => {
                let host_summary = if !mac_silicon {
                    format!(
                        "Client-only on {}/{}. Local MLX hosting requires macOS Apple Silicon.",
                        caps.os, caps.arch
                    )
                } else {
                    format!(
                        "CLI: {} · LaunchAgent: {} · Config: {} · Manifest: {}",
                        pick(ro.cli_present, "Present", "Missing"),
                        pick(ro.launch_agent_present, "Installed", "Not installed"),
                        pick(ro.config_present, "Saved", "None"),
                        pick(ro.install_manifest_present, "Present", "None")
                    )
                };
                let mut rows = vec![
                    action_row(
                        "Cloak Incognito Client Route (3-OS)",
                        format!(
                            "127.0.0.1:{port} -> Privacy Shield -> {} (default {})",
                            ro.api_base, ro.default_model
                        ),
                        ("malibu-refresh-local", "Refresh Local", Btn::Ghost, false),
                        cx.listener(|this, _, _, cx| this.load_malibu_state(cx)),
                        cx,
                    ),
                    kv_sub(
                        "Egress Posture",
                        ro.egress_reason
                            .clone()
                            .unwrap_or_else(|| "Direct Private Cloud HTTPS allowed.".into()),
                        pick(ro.egress_allowed && self.is_network_allowed(sess), "Allowed", "Paused"),
                        cx,
                    ),
                    kv_sub(
                        "Local MLX Host Availability",
                        host_summary,
                        if !mac_silicon {
                            "Client only"
                        } else if ro.cli_present {
                            "Host CLI found"
                        } else {
                            "Capable (not installed)"
                        },
                        cx,
                    ),
                    kv_sub(
                        "Plaintext & Verification Boundary",
                        format!("{} {}", ro.plaintext_boundary, ro.verification_boundary),
                        "Honest disclosure",
                        cx,
                    ),
                    kv_sub(
                        "App Attest & Beta Credits",
                        format!("{} {}", ro.app_attest_boundary, ro.credits_notice),
                        format!("{} proposals", ro.proposals.len()),
                        cx,
                    ),
                ];
                if let Some(obs) = &ro.last_observed_at {
                    rows.push(kv_sub(
                        "Last Host Observation",
                        format!(
                            "CLI {} · Pool {}",
                            ro.last_cli_version.as_deref().unwrap_or("unknown"),
                            ro.last_pool_status.as_deref().unwrap_or("none")
                        ),
                        obs.clone(),
                        cx,
                    ));
                }
                out = out.child(grouped_rows("malibu-route-group", rows, cx));
                out
            }
        }
    }

    fn render_taskmarket_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_row();
        let online = self.is_network_allowed(sess);
        let net_summary = TASKMARKET_NETWORKS
            .iter()
            .filter(|n| !n.is_testnet)
            .map(|n| format!("{} ({} · {})", n.display_name, n.chain_id, n.token_symbol))
            .collect::<Vec<_>>()
            .join(", ");
        let draft_sub = match &self.last_isolated_draft {
            Some(d) => format!(
                "Last handoff: {} (return {}, personal context excluded) · {}",
                d.task_id,
                d.return_tab,
                end_truncate(&d.prompt_body, 52)
            ),
            None => "Select a clean task to open an isolated Local Chat thread.".into(),
        };

        let mut rows = vec![
            kv_sub(
                "Registered Mainnets (cloak-core)",
                net_summary,
                format!("{} specs", TASKMARKET_NETWORKS.len()),
                cx,
            ),
            action_row(
                "Highlighted Taskmarket Listings",
                if self.highlighted_taskmarket_rows.is_empty() {
                    "Not loaded yet — click Load Highlighted or Refresh when Cloud is allowed."
                        .into()
                } else {
                    format!(
                        "{} loaded via highlighted_tasks.",
                        human_plural(
                            self.highlighted_taskmarket_rows.len(),
                            "highlighted listing",
                            "highlighted listings"
                        )
                    )
                },
                (
                    "tm-load-highlighted-btn",
                    pick(self.refresh_busy, "Loading…", "Load Highlighted"),
                    Btn::Ghost,
                    self.refresh_busy || !online || sess.locked,
                ),
                cx.listener(|this, _, _, cx| this.load_highlighted_tasks(cx)),
                cx,
            ),
        ];
        for (ix, hl) in self.highlighted_taskmarket_rows.iter().enumerate() {
            let (hl_sel, hl_chat) = (hl.clone(), hl.clone());
            let sub = format!(
                "{} · {}",
                hl.formatted_value().unwrap_or_else(|| "Open".into()),
                end_truncate(&hl.subtitle, 56)
            );
            let actions = h_flex()
                .gap_1()
                .child(act_btn(
                    format!("tm-hl-select-{ix}"),
                    "Inspect",
                    Btn::Ghost,
                    cx.listener(move |this, _, window, cx| {
                        this.open_taskmarket_row(
                            hl_sel.clone(),
                            TaskDetailIntent::Inspect,
                            window,
                            cx,
                        );
                    }),
                ))
                .when(!hl.flagged_untrusted, |el| {
                    el.child(act_btn(
                        format!("tm-hl-chat-{ix}"),
                        "Isolated Chat",
                        Btn::Primary,
                        cx.listener(move |this, _, window, cx| {
                            this.open_taskmarket_row(
                                hl_chat.clone(),
                                TaskDetailIntent::IsolatedChat,
                                window,
                                cx,
                            );
                        }),
                    ))
                });
            rows.push(
                adaptive_row(end_truncate(&hl.title, 48), Some(sub.into()), actions, cx)
                    .into_any_element(),
            );
        }
        rows.extend([
            action_row(
                "Isolated Local Chat Draft Launcher",
                draft_sub,
                (
                    "tm-launch-isolated-draft",
                    "Open Isolated Local Chat",
                    Btn::Primary,
                    selected.as_ref().is_none_or(|r| r.flagged_untrusted),
                ),
                cx.listener(|this, _, window, cx| {
                    if let Some(row) = this.selected_row() {
                        this.launch_isolated_taskmarket_draft(&row, window, cx);
                    }
                }),
                cx,
            ),
            action_row(
                "Holdout, De-Abstraction & Reconcile",
                "Clean-room dictionary inverted locally; metadata scrubbed before staging.",
                (
                    "tm-reconcile-ops",
                    "Inspect Reconcile",
                    Btn::Ghost,
                    !online || sess.locked,
                ),
                cx.listener(|this, _, _, cx| this.batch_reconcile_active_tab(cx)),
                cx,
            ),
        ]);

        col()
            .child(section_header(
                "Taskmarket 10x · Highlighted Listings & Isolated Local Chat",
                Some(
                    "Paste taskmarket.dev/tasks/<id> or search above; isolated drafts exclude personal context."
                        .into(),
                ),
                cx,
            ))
            .when_some(self.highlighted_partial_error.clone(), |el, warn| {
                el.child(notice_banner(NoticeTone::SecurityOrange, warn, None, cx))
            })
            .when_some(self.pending_detail_retry.clone(), |el, retry| {
                el.child(
                    h_flex()
                        .id("tm-detail-retry-banner")
                        .w_full()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .child(
                            div().flex_1().min_w_0().child(notice_banner(
                                NoticeTone::SecurityOrange,
                                format!("Full brief unavailable for {}", retry.row.id),
                                Some(retry.error.into()),
                                cx,
                            )),
                        )
                        .child(act_btn(
                            "tm-detail-retry-btn",
                            "Retry",
                            Btn::Primary,
                            cx.listener(|this, _, window, cx| {
                                this.retry_pending_taskmarket_detail(window, cx);
                            }),
                        )),
                )
            })
            .child(grouped_rows("taskmarket-workflow-group", rows, cx))
    }

    fn render_poidh_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let tor_proxy = self.live_tor_proxy_uri(sess.tor_available);
        let egress = evaluate_poidh_egress(
            sess.security_profile,
            sess.offline_session_enforced,
            self.poidh_via_tor,
            tor_proxy.as_deref(),
        );
        let step1 = evaluate_poidh_egress(
            sess.security_profile,
            sess.offline_session_enforced,
            true,
            tor_proxy.as_deref(),
        );
        let mut out = col().child(section_header(
            "POIDH v3 · Chain Pins, Local Cache, Proof Preflight & Tor Step-1",
            Some(
                "Zero disk writes on read; Step-1 shield routes over Tor with zero clearnet fallback."
                    .into(),
            ),
            cx,
        ));
        match &self.poidh_state {
            LiveLoadState::NotLoaded => out.child(grouped_rows(
                "poidh-not-loaded",
                [action_row(
                    "POIDH Local State Not Loaded",
                    "Inspect pinned v3 contracts (Ethereum, Base, Arbitrum), local ops, drafts, and IPFS pinning status.",
                    ("poidh-load-btn", "Load Snapshot", Btn::Primary, false),
                    cx.listener(|this, _, _, cx| this.load_poidh_state(cx)),
                    cx,
                )],
                cx,
            )),
            LiveLoadState::Error { reason } => out
                .child(notice_banner(
                    NoticeTone::ErrorRed,
                    "POIDH local state error",
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(act_btn(
                    "poidh-retry-btn",
                    "Retry Load",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| this.load_poidh_state(cx)),
                )),
            LiveLoadState::Loaded(ro) => {
                let chains = ro
                    .registry
                    .iter()
                    .map(|c| format!("{} ({})", c.display_name, c.chain_id))
                    .collect::<Vec<_>>()
                    .join(", ");
                let feed_sub = match &self.poidh_feed {
                    LiveLoadState::NotLoaded => {
                        "Not fetched yet — click Fetch Live Feed when Cloud is allowed.".into()
                    }
                    LiveLoadState::Error { reason } => format!("Feed error: {reason}"),
                    LiveLoadState::Loaded(f) => format!(
                        "{} loaded ({} scanned, via Tor: {}).",
                        human_plural(f.items.len(), "v3 bounty", "v3 bounties"),
                        f.total_scanned,
                        pick(f.verified_via_tor, "Yes", "Direct HTTPS")
                    ),
                };
                out = out
                    .child(metrics_rows(
                        [
                            (
                                "Pinned v3 Chains",
                                format!("{}", ro.registry.len()),
                                chains,
                            ),
                            (
                                "Local Ops & Drafts",
                                format!("{} / {}", ro.ops.len(), ro.drafts.len()),
                                "ops.json · drafts.json".into(),
                            ),
                            (
                                "Dedicated Wallet",
                                pick(
                                    ro.wallet.as_ref().is_some_and(|w| w.configured),
                                    "Configured",
                                    "Not created",
                                )
                                .into(),
                                ro.wallet
                                    .as_ref()
                                    .and_then(|w| w.wallet_address.clone())
                                    .unwrap_or_else(|| "Zero-write check".into()),
                            ),
                        ],
                        cx,
                    ))
                    .child(
                        wrap_bar()
                            .gap_1p5()
                            .child(act_btn(
                                "poidh-refresh-local",
                                "Refresh Local",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.load_poidh_state(cx)),
                            ))
                            .child(choice_btn(
                                "poidh-tor-toggle",
                                pick(self.poidh_via_tor, "Feed: Tor", "Feed: Direct HTTPS"),
                                self.poidh_via_tor,
                                cx.listener(|this, _, _, cx| {
                                    this.poidh_via_tor = !this.poidh_via_tor;
                                    cx.notify();
                                }),
                            ))
                            .child(btn(
                                "poidh-fetch-feed",
                                pick(self.refresh_busy, "Loading…", "Fetch Live Feed"),
                                Btn::Primary,
                                self.refresh_busy || sess.locked || !egress.allowed,
                                cx.listener(|this, _, _, cx| this.fetch_poidh_feed(cx)),
                            ))
                            .child(act_btn(
                                "poidh-preflight-check",
                                "Validate Link / Proof URL",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.check_poidh_input(cx)),
                            )),
                    )
                    .when_some(self.poidh_preflight_note.clone(), |el, (ok, note)| {
                        el.child(notice_banner(
                            if ok {
                                NoticeTone::InfoBlue
                            } else {
                                NoticeTone::ErrorRed
                            },
                            note,
                            None,
                            cx,
                        ))
                    })
                    .child(grouped_rows(
                        "poidh-group",
                        [
                            kv_sub(
                                "Live Bounty Feed",
                                feed_sub,
                                match &self.poidh_feed {
                                    LiveLoadState::NotLoaded => "Not loaded",
                                    LiveLoadState::Error { .. } => "Error",
                                    LiveLoadState::Loaded(f) if f.items.is_empty() => "Empty",
                                    LiveLoadState::Loaded(_) => "Loaded",
                                },
                                cx,
                            ),
                            kv_sub(
                                "IPFS Proof Pinning",
                                ro.pinning.as_ref().map_or_else(
                                    || "No pinning configuration saved in this profile.".into(),
                                    |s| format!("Provider: {:?} · configured: {}", s.provider, s.configured),
                                ),
                                pick(
                                    ro.pinning.as_ref().is_some_and(|s| s.configured),
                                    "Configured",
                                    "Not configured",
                                ),
                                cx,
                            ),
                            kv_sub(
                                "Tor Step-1 Egress Policy",
                                step1.reason.unwrap_or_else(|| {
                                    "Routing strictly through Tor SOCKS5 (zero clearnet fallback)."
                                        .into()
                                }),
                                pick(step1.allowed && step1.use_tor, "Tor Ready", "Blocked"),
                                cx,
                            ),
                        ],
                        cx,
                    ));
                out
            }
        }
    }

    fn render_arkhai_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let posture = evaluate_arkhai_network_posture(
            sess.security_profile,
            sess.offline_session_enforced,
            sess.tor_available,
        );
        let weak_tab = cx.weak_entity();
        let mut out = col().child(section_header(
            "Arkhai SCM · Alkahest Escrow, Live Orderbook & Agent Proposals",
            Some(
                format!(
                    "{DEFAULT_ARKHAI_REGISTRY_URL} · Read-only snapshots separated from owner-gated lock/reclaim."
                )
                .into(),
            ),
            cx,
        ));
        match &self.arkhai_snapshot {
            LiveLoadState::NotLoaded => out
                .child(notice_banner(
                    NoticeTone::Neutral,
                    "Arkhai SCM snapshot not loaded yet",
                    Some(
                        "Pending escrow & proposal counts are unknown until loaded. Click Load Snapshot for zero-write local inspection."
                            .into(),
                    ),
                    cx,
                ))
                .child(grouped_rows(
                    "arkhai-not-loaded",
                    [
                        kv_sub(
                            "Live Network Posture",
                            posture.block_reason.unwrap_or(posture.summary),
                            pick(posture.allowed, "Allowed", "Paused"),
                            cx,
                        ),
                        action_row(
                            "Load Live ArkhaiSnapshot",
                            format!(
                                "{} pinned contracts compiled in cloak-core; journal has not been read yet.",
                                compiled_arkhai_contracts().len()
                            ),
                            ("arkhai-load-snapshot", "Load Snapshot", Btn::Primary, false),
                            cx.listener(|this, _, _, cx| this.load_arkhai_snapshot(cx)),
                            cx,
                        ),
                    ],
                    cx,
                )),
            LiveLoadState::Error { reason } => out
                .child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Arkhai SCM snapshot could not be loaded",
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(act_btn(
                    "arkhai-retry-snapshot",
                    "Retry Load Snapshot",
                    Btn::Primary,
                    cx.listener(|this, _, _, cx| this.load_arkhai_snapshot(cx)),
                )),
            LiveLoadState::Loaded(snap) => {
                let write_ready = snap.contracts.iter().filter(|c| c.write_supported).count();
                let weak_net = cx.weak_entity();
                let sub_body = match self.arkhai_sub_tab {
                    ArkhaiSubTab::Market => self.render_arkhai_market_tab(snap, sess, cx),
                    ArkhaiSubTab::Deals => self.render_arkhai_deals_tab(snap, sess, cx),
                    ArkhaiSubTab::Sell => self.render_arkhai_sell_tab(sess, cx),
                    ArkhaiSubTab::Agents => self.render_arkhai_agents_tab(snap, sess, cx),
                };
                out = out
                    .child(
                        wrap_bar()
                            .gap_1p5()
                            .child(choice_strip(
                                "arkhai-subtab",
                                ArkhaiSubTab::ITEMS,
                                self.arkhai_sub_tab,
                                move |tab, _, cx| {
                                    let _ = weak_tab
                                        .update(cx, |this, cx| this.set_arkhai_sub_tab(tab, cx));
                                },
                            ))
                            .child(choice_btn(
                                "arkhai-mode-sim",
                                "Sim",
                                !snap.config.live_mode,
                                cx.listener(|this, _, _, cx| {
                                    this.update_arkhai_config(None, Some(false), None, cx)
                                }),
                            ))
                            .child(choice_btn(
                                "arkhai-mode-live",
                                "Live",
                                snap.config.live_mode,
                                cx.listener(|this, _, _, cx| {
                                    this.update_arkhai_config(None, Some(true), None, cx)
                                }),
                            ))
                            .child(act_btn(
                                "arkhai-load-snapshot",
                                "Refresh",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.load_arkhai_snapshot(cx)),
                            ))
                            .child(btn(
                                "arkhai-batch-reconcile",
                                "Reconcile",
                                Btn::Ghost,
                                sess.locked,
                                cx.listener(|this, _, _, cx| this.batch_reconcile_active_tab(cx)),
                            )),
                    )
                    .child(sub_body)
                    .child(metrics_rows(
                        [
                            (
                                "Active Escrows",
                                format!("{}", snap.active_deal_count),
                                format!("{} total tracked", snap.deals.len()),
                            ),
                            (
                                "Reclaimable",
                                format!("{}", snap.reclaimable_deal_count),
                                format!("{} in-flight tx", snap.action_graph.in_flight_tx_count),
                            ),
                            (
                                "Agent Proposals",
                                format!("{}", snap.pending_proposal_count),
                                "PendingOwnerApproval".into(),
                            ),
                            (
                                "Pinned Contracts",
                                format!("{}", snap.contracts.len()),
                                format!("{write_ready} write-capable"),
                            ),
                        ],
                        cx,
                    ))
                    .child(choice_strip(
                        "arkhai-net",
                        &[
                            (ArkhaiNetwork::EthereumMainnet, "Ethereum (1)"),
                            (ArkhaiNetwork::BaseSepolia, "Base Sepolia"),
                            (ArkhaiNetwork::BaseMainnet, "Base RO"),
                        ],
                        snap.config.network,
                        move |net, _, cx| {
                            let _ = weak_net.update(cx, |this, cx| {
                                this.update_arkhai_config(Some(net), None, None, cx);
                            });
                        },
                    ))
                    .child(notice_banner(
                        if snap.config.live_mode {
                            NoticeTone::SecurityOrange
                        } else {
                            NoticeTone::InfoBlue
                        },
                        snap.honesty_notice.clone(),
                        Some(
                            format!(
                                "{} · Next: {}",
                                snap.action_graph.headline, snap.action_graph.next_step
                            )
                            .into(),
                        ),
                        cx,
                    ))
                    .when_some(snap.action_graph.blockers.first().cloned(), |el, blk| {
                        el.child(notice_banner(
                            NoticeTone::SecurityOrange,
                            format!("Action Graph · {}", blk.summary),
                            Some(blk.human_action.into()),
                            cx,
                        ))
                    });
                out
            }
        }
    }

    fn render_arkhai_market_tab(
        &self,
        snap: &cloak_core::arkhai::ArkhaiSnapshot,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        let reg_url = snap
            .config
            .registry_url
            .as_deref()
            .unwrap_or("Not connected (default https://registry.arkhai.io)");
        let book_sub = match &self.arkhai_orderbook {
            LiveLoadState::NotLoaded => format!("Registry: {reg_url} · Orderbook not fetched yet."),
            LiveLoadState::Error { reason } => format!("Orderbook error: {reason}"),
            LiveLoadState::Loaded(book) => format!(
                "{} from {} (dropped {} injection, scrubbed {} secrets).",
                human_plural(book.listings.len(), "listing", "listings"),
                book.registry_url,
                book.dropped_injection_count,
                book.scrubbed_secret_count
            ),
        };
        rows.push(
            adaptive_row(
                "Live SCM Orderbook",
                Some(book_sub.into()),
                h_flex()
                    .gap_1()
                    .when(snap.config.registry_url.is_none(), |el| {
                        el.child(btn(
                            "arkhai-save-default-registry",
                            "Connect Registry",
                            Btn::Ghost,
                            sess.locked,
                            cx.listener(|this, _, _, cx| {
                                let raw = this.filter_query.trim();
                                let url =
                                    if raw.starts_with("http://") || raw.starts_with("https://") {
                                        raw.to_owned()
                                    } else {
                                        DEFAULT_ARKHAI_REGISTRY_URL.to_owned()
                                    };
                                this.update_arkhai_config(None, None, Some(Some(url)), cx);
                            }),
                        ))
                    })
                    .child(btn(
                        "arkhai-fetch-listings",
                        pick(self.refresh_busy, "Loading…", "Fetch Live Listings"),
                        Btn::Primary,
                        self.refresh_busy || sess.locked || !snap.posture.allowed,
                        cx.listener(|this, _, _, cx| this.fetch_arkhai_live_listings(cx)),
                    )),
                cx,
            )
            .into_any_element(),
        );
        if let LiveLoadState::Loaded(book) = &self.arkhai_orderbook {
            for (ix, item) in book.listings.iter().take(6).enumerate() {
                let (rf, gpu, cnt, hrs, rate, fees) = (
                    item.reference.clone(),
                    item.gpu,
                    item.gpu_count,
                    self.arkhai_router_hours.max(1).min(item.max_hours.max(1)),
                    item.hourly_vm_cents,
                    item.fees_cents,
                );
                rows.push(action_row(
                    format!(
                        "{} · {} × {}",
                        item.reference,
                        item.gpu_count,
                        item.gpu.as_str()
                    ),
                    format!(
                        "{}/h + {} fees · Alkahest: {}",
                        format_usd_cents(item.hourly_vm_cents),
                        format_usd_cents(item.fees_cents),
                        pick(item.alkahest_supported, "Supported", "Unverified")
                    ),
                    (
                        format!("arkhai-stage-listing-{ix}"),
                        "Stage Deal",
                        Btn::Ghost,
                        sess.locked,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        this.stage_arkhai_deal(rf.clone(), gpu, cnt, hrs, rate, fees, cx);
                    }),
                    cx,
                ));
            }
        }
        rows.push(
            adaptive_row(
                "Compute Intent Router (route_compute_intent)",
                Some(
                    format!(
                        "{} GB VRAM · {} h · Private weights: {} · Dedicated VM: {}",
                        self.arkhai_router_vram_gb,
                        self.arkhai_router_hours,
                        pick(self.arkhai_router_private_weights, "On", "Off"),
                        pick(self.arkhai_router_dedicated_vm, "On", "Off")
                    )
                    .into(),
                ),
                wrap_bar()
                    .gap_1()
                    .child(choice_btn(
                        "arkhai-vram-24",
                        "24 GB",
                        self.arkhai_router_vram_gb == 24,
                        cx.listener(|this, _, _, cx| {
                            this.arkhai_router_vram_gb = 24;
                            this.run_arkhai_route_intent(cx);
                        }),
                    ))
                    .child(choice_btn(
                        "arkhai-vram-80",
                        "80 GB",
                        self.arkhai_router_vram_gb == 80,
                        cx.listener(|this, _, _, cx| {
                            this.arkhai_router_vram_gb = 80;
                            this.run_arkhai_route_intent(cx);
                        }),
                    ))
                    .child(choice_btn(
                        "arkhai-vram-141",
                        "141 GB",
                        self.arkhai_router_vram_gb == 141,
                        cx.listener(|this, _, _, cx| {
                            this.arkhai_router_vram_gb = 141;
                            this.run_arkhai_route_intent(cx);
                        }),
                    ))
                    .child(choice_btn(
                        "arkhai-router-private",
                        "Private Weights",
                        self.arkhai_router_private_weights,
                        cx.listener(|this, _, _, cx| {
                            this.arkhai_router_private_weights =
                                !this.arkhai_router_private_weights;
                            this.run_arkhai_route_intent(cx);
                        }),
                    ))
                    .child(choice_btn(
                        "arkhai-router-dedicated",
                        "Dedicated VM",
                        self.arkhai_router_dedicated_vm,
                        cx.listener(|this, _, _, cx| {
                            this.arkhai_router_dedicated_vm = !this.arkhai_router_dedicated_vm;
                            this.run_arkhai_route_intent(cx);
                        }),
                    ))
                    .child(act_btn(
                        "arkhai-run-router",
                        "Route Intent",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| this.run_arkhai_route_intent(cx)),
                    )),
                cx,
            )
            .into_any_element(),
        );
        rows.push(
            adaptive_row(
                "Local Quote Scrub & Compare (extract_and_scrub_quotes)",
                Some(
                    self.arkhai_extraction.as_ref().map_or_else(
                        || "Paste raw quotes into the search bar or run a local $0 sample scrub."
                            .into(),
                        |ex| {
                            format!(
                                "{} extracted · {} secrets scrubbed · injection: {}",
                                human_plural(ex.rows.len(), "quote", "quotes"),
                                ex.scrubbed_count,
                                pick(ex.injection_flagged, "Flagged", "Clean")
                            )
                        },
                    )
                    .into(),
                ),
                h_flex()
                    .gap_1()
                    .child(act_btn(
                        "arkhai-extract-quotes",
                        "Scrub & Extract",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| this.run_arkhai_extract_quotes(true, cx)),
                    )),
                cx,
            )
            .into_any_element(),
        );
        if let Some(rec) = &self.arkhai_route {
            rows.push(kv_sub(
                format!("Recommended: {}", rec.headline),
                rec.rationale.clone(),
                format!("{} rails", rec.rails.len()),
                cx,
            ));
            for card in &rec.rails {
                rows.push(kv_sub(
                    format!("{}{}", card.title, if card.recommended { " ★" } else { "" }),
                    card.block_reason
                        .clone()
                        .unwrap_or_else(|| format!("{} · {}", card.privacy_posture, card.summary)),
                    pick(card.eligible, "Eligible", "Blocked"),
                    cx,
                ));
            }
        }
        if let Some(ex) = &self.arkhai_extraction {
            for (ix, q) in ex.rows.iter().enumerate() {
                let rf = q.reference.clone();
                let gpu = q.gpu;
                let fallback_hrs = self.arkhai_router_hours.max(1);
                let (cnt, hrs, rate, fees) = parse_canonical_arkhai_quote_line(&q.canonical_line)
                    .unwrap_or_else(|| {
                        (
                            1,
                            fallback_hrs,
                            (q.total_cents / u64::from(fallback_hrs)).max(1),
                            0,
                        )
                    });
                rows.push(action_row(
                    format!("{} · {} × {}", q.reference, cnt, q.gpu.as_str()),
                    end_truncate(&q.canonical_line, 72),
                    (
                        format!("arkhai-stage-quote-{ix}"),
                        "Stage Deal",
                        Btn::Ghost,
                        sess.locked,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        this.stage_arkhai_deal(rf.clone(), gpu, cnt, hrs, rate, fees, cx);
                    }),
                    cx,
                ));
            }
        }
        for pin in &snap.contracts {
            let check = verify_arkhai_contract(pin.chain_id, &pin.address, false);
            let write_check = verify_arkhai_contract(pin.chain_id, &pin.address, true);
            rows.push(kv_sub(
                format!("{} (chain {})", pin.name, pin.chain_id),
                format!(
                    "{} · {:?}",
                    end_truncate(&pin.address, 44),
                    pin.evidence_state
                ),
                if check.is_ok() && write_check.is_ok() {
                    "Verified R/W"
                } else if check.is_ok() {
                    "Verified RO"
                } else {
                    "Unpinned"
                },
                cx,
            ));
        }
        grouped_rows("arkhai-market-group", rows, cx).into_any_element()
    }

    fn render_arkhai_deals_tab(
        &self,
        snap: &cloak_core::arkhai::ArkhaiSnapshot,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        if snap.deals.is_empty() {
            rows.push(kv_sub(
                "No Arkhai Escrows Tracked",
                "Stage a deal from Market, Sell, or an approved Agent proposal to inspect ERC-7730 lock/reclaim.",
                "0 deals",
                cx,
            ));
        }
        let now_utc = chrono::Utc::now();
        for (ix, deal) in snap.deals.iter().enumerate() {
            let deal_lock = deal.clone();
            let deal_reclaim = deal.clone();
            let deal_plan = deal.clone();
            let id_hw = deal.deal_id.clone();
            let id_settle = deal.deal_id.clone();
            let id_dismiss = deal.deal_id.clone();
            let in_flight = is_arkhai_deal_in_flight(deal);
            let live_unconfirmed = deal.live_broadcast
                && deal.broadcast_status.as_deref() != Some("confirmed")
                && deal.escrow_uid.is_none();
            let has_tx_or_uid = deal.approve_tx_hash.is_some()
                || deal.escrow_tx_hash.is_some()
                || deal.reclaim_tx_hash.is_some()
                || deal.escrow_uid.is_some();
            let deadline_passed =
                chrono::DateTime::parse_from_rfc3339(&deal.terms.reclaim_deadline_utc)
                    .ok()
                    .is_some_and(|dl| now_utc >= dl.with_timezone(&chrono::Utc));
            let live_reclaim_blocked = deal.live_broadcast
                && (!deadline_passed
                    || deal
                        .escrow_uid
                        .as_deref()
                        .is_none_or(|u| u.trim().is_empty()));
            let actions = wrap_bar()
                .gap_1()
                .when(deal.stage == AlkahestStage::Demand, |el| {
                    el.child(btn(
                        format!("arkhai-deal-lock-{ix}"),
                        "Review & Lock",
                        Btn::Primary,
                        sess.locked || in_flight,
                        cx.listener(move |this, _, _, cx| {
                            this.open_arkhai_deal_drawer(&deal_lock, "arkhai.erc7730_lock.v3", cx);
                        }),
                    ))
                    .child(btn(
                        format!("arkhai-deal-dismiss-{ix}"),
                        "Dismiss",
                        Btn::Ghost,
                        sess.locked || in_flight || has_tx_or_uid,
                        cx.listener(move |this, _, _, cx| {
                            this.dismiss_arkhai_deal(&id_dismiss, cx)
                        }),
                    ))
                })
                .when(
                    matches!(
                        deal.stage,
                        AlkahestStage::EscrowLocked
                            | AlkahestStage::ArbiterCheck
                            | AlkahestStage::Disputed
                    ),
                    |el| {
                        el.child(btn(
                            format!("arkhai-deal-hw-{ix}"),
                            "Verify Hardware",
                            Btn::Primary,
                            sess.locked || in_flight || live_unconfirmed,
                            cx.listener(move |this, _, _, cx| {
                                this.verify_arkhai_deal_hardware(&id_hw, cx);
                            }),
                        ))
                    },
                )
                .when(
                    deal.stage == AlkahestStage::Fulfilled && !deal.live_broadcast,
                    |el| {
                        el.child(btn(
                            format!("arkhai-deal-settle-{ix}"),
                            "Settle Sim",
                            Btn::Primary,
                            sess.locked,
                            cx.listener(move |this, _, _, cx| {
                                this.settle_arkhai_simulation_deal(&id_settle, cx);
                            }),
                        ))
                    },
                )
                .when(
                    matches!(
                        deal.stage,
                        AlkahestStage::Reclaimable | AlkahestStage::Disputed
                    ),
                    |el| {
                        el.child(btn(
                            format!("arkhai-deal-reclaim-{ix}"),
                            "Review & Reclaim",
                            Btn::Primary,
                            sess.locked || in_flight || live_reclaim_blocked,
                            cx.listener(move |this, _, _, cx| {
                                this.open_arkhai_deal_drawer(
                                    &deal_reclaim,
                                    "arkhai.erc7730_reclaim.v3",
                                    cx,
                                );
                            }),
                        ))
                    },
                )
                .child(act_btn(
                    format!("arkhai-deal-plan-{ix}"),
                    "Node / Funding Plan",
                    Btn::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.inspect_arkhai_deal_plan(&deal_plan, cx)
                    }),
                ));
            let sub = format!(
                "{} · {} ({}) · {} · deadline {}",
                arkhai_stage_label(deal.stage),
                format_usd_cents(deal.terms.total_cents),
                pick(deal.live_broadcast, "Live", "Sim"),
                deal.network.label(),
                end_truncate(&deal.terms.reclaim_deadline_utc, 20)
            );
            rows.push(
                adaptive_row(
                    format!(
                        "{} · {} × {} ({} h)",
                        deal.terms.reference,
                        deal.terms.gpu_count,
                        deal.terms.gpu.as_str(),
                        deal.terms.hours
                    ),
                    Some(sub.into()),
                    actions,
                    cx,
                )
                .into_any_element(),
            );
        }
        let clear_disabled = sess.locked
            || snap.action_graph.in_flight_tx_count > 0
            || (snap.deals.is_empty() && snap.proposals.is_empty());
        if self.arkhai_confirming_clear_deals {
            rows.push(
                adaptive_row(
                    "Confirm Clear Local Arkhai Journal",
                    Some(
                        "Removes local simulation deals and proposals from disk. Blocked if any live tx is in flight."
                            .into(),
                    ),
                    h_flex()
                        .gap_1()
                        .child(act_btn(
                            "arkhai-clear-deals-cancel",
                            "Cancel",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| this.arm_clear_arkhai_deals(false, cx)),
                        ))
                        .child(btn(
                            "arkhai-clear-deals-confirm",
                            "Confirm Clear",
                            Btn::Primary,
                            clear_disabled,
                            cx.listener(|this, _, _, cx| this.confirm_clear_arkhai_deals(cx)),
                        )),
                    cx,
                )
                .into_any_element(),
            );
        } else {
            rows.push(action_row(
                "Clear Local Arkhai Journal",
                "Two-step owner confirmation required; never clears while on-chain txs are in flight.",
                ("arkhai-clear-deals-arm", "Clear Local Deals", Btn::Ghost, clear_disabled),
                cx.listener(|this, _, _, cx| this.arm_clear_arkhai_deals(true, cx)),
                cx,
            ));
        }
        grouped_rows("arkhai-deals-group", rows, cx).into_any_element()
    }

    fn render_arkhai_sell_tab(&self, sess: &AppSession, cx: &mut Context<Self>) -> AnyElement {
        let gpu = self.arkhai_sell_gpu;
        let rate = gpu.reference_hourly_cents_per_gpu();
        let hours = self.arkhai_sell_hours.max(1);
        let (total_cents, cap_hex) = checked_escrow_total_cents(rate, u64::from(hours), 0)
            .map(|(t, b)| (t, cloak_core::arkhai::be32_to_hex(&b)))
            .unwrap_or((0, "0x0".into()));
        let margin = check_bounty_compute_margin(
            "task-margin",
            self.arkhai_sell_bounty_cents.max(100),
            total_cents,
        );
        let weak_gpu = cx.weak_entity();
        let margin_sub = match &margin {
            Ok(m) => m.rationale.clone(),
            Err(e) => e.to_string(),
        };
        let margin_val = match &margin {
            Ok(m) if m.within_safe_margin => format!("{}% OK", m.compute_share_pct),
            Ok(m) => format!("{}% Over 60%", m.compute_share_pct),
            Err(_) => "Invalid".into(),
        };
        grouped_rows(
            "arkhai-sell-group",
            [
                adaptive_row(
                    "SCM Offer & Escrow Calculator",
                    Some(
                        format!(
                            "1 × {} ({} GB min VRAM) · {}/h · {} h = {} (cap {})",
                            gpu.as_str(),
                            gpu.expected_min_vram_gb(),
                            format_usd_cents(rate),
                            hours,
                            format_usd_cents(total_cents),
                            end_truncate(&cap_hex, 22)
                        )
                        .into(),
                    ),
                    wrap_bar()
                        .gap_1()
                        .child(choice_strip(
                            "arkhai-sell-gpu",
                            &[
                                (ArkhaiGpu::A100, "A100"),
                                (ArkhaiGpu::H100, "H100"),
                                (ArkhaiGpu::H200, "H200"),
                                (ArkhaiGpu::B200, "B200"),
                            ],
                            gpu,
                            move |g, _, cx| {
                                let _ = weak_gpu.update(cx, |this, cx| {
                                    this.arkhai_sell_gpu = g;
                                    cx.notify();
                                });
                            },
                        ))
                        .child(choice_btn(
                            "arkhai-sell-2h",
                            "2 h",
                            hours == 2,
                            cx.listener(|this, _, _, cx| {
                                this.arkhai_sell_hours = 2;
                                cx.notify();
                            }),
                        ))
                        .child(choice_btn(
                            "arkhai-sell-4h",
                            "4 h",
                            hours == 4,
                            cx.listener(|this, _, _, cx| {
                                this.arkhai_sell_hours = 4;
                                cx.notify();
                            }),
                        ))
                        .child(choice_btn(
                            "arkhai-sell-8h",
                            "8 h",
                            hours == 8,
                            cx.listener(|this, _, _, cx| {
                                this.arkhai_sell_hours = 8;
                                cx.notify();
                            }),
                        )),
                    cx,
                )
                .into_any_element(),
                adaptive_row(
                    "Bounty Compute Margin Guardrail (<= 60%)",
                    Some(margin_sub.into()),
                    h_flex()
                        .gap_1()
                        .child(choice_btn(
                            "arkhai-bounty-25",
                            "$25",
                            self.arkhai_sell_bounty_cents == 2_500,
                            cx.listener(|this, _, _, cx| {
                                this.arkhai_sell_bounty_cents = 2_500;
                                cx.notify();
                            }),
                        ))
                        .child(choice_btn(
                            "arkhai-bounty-40",
                            "$40",
                            self.arkhai_sell_bounty_cents == 4_000,
                            cx.listener(|this, _, _, cx| {
                                this.arkhai_sell_bounty_cents = 4_000;
                                cx.notify();
                            }),
                        ))
                        .child(choice_btn(
                            "arkhai-bounty-100",
                            "$100",
                            self.arkhai_sell_bounty_cents == 10_000,
                            cx.listener(|this, _, _, cx| {
                                this.arkhai_sell_bounty_cents = 10_000;
                                cx.notify();
                            }),
                        ))
                        .child(quiet_value(margin_val, cx)),
                    cx,
                )
                .into_any_element(),
                action_row(
                    "Stage Deal From Offer Terms",
                    "Stages a Demand record in Deals with RFC 8785 Step A & Step B digests (no funds locked).",
                    ("arkhai-sell-stage", "Stage Deal", Btn::Primary, sess.locked),
                    cx.listener(move |this, _, _, cx| {
                        let ref_label = format!("scm-{}-{}h", gpu.as_str().to_ascii_lowercase(), hours);
                        this.stage_arkhai_deal(ref_label, gpu, 1, hours, rate, 0, cx);
                    }),
                    cx,
                ),
            ],
            cx,
        )
        .into_any_element()
    }

    fn render_arkhai_agents_tab(
        &self,
        snap: &cloak_core::arkhai::ArkhaiSnapshot,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = vec![kv_sub(
            "Arkhai MCP Tools & Action Graph",
            format!(
                "{} tools defined · Callable now: {}",
                arkhai_mcp_tool_definitions().len(),
                snap.action_graph.available_agent_tools.join(", ")
            ),
            format!("{} pending", snap.pending_proposal_count),
            cx,
        )];
        for blk in &snap.action_graph.blocked_agent_tools {
            rows.push(kv_sub(
                format!("Blocked Tool · {}", blk.code),
                format!("{} Next: {}", blk.summary, blk.human_action),
                "Gated",
                cx,
            ));
        }
        if snap.proposals.is_empty() {
            rows.push(kv_sub(
                "No Agent Deal Proposals",
                "Connected agents can propose compute deals via cloak_arkhai_propose_deal; owner approval is always required.",
                "0 proposals",
                cx,
            ));
        }
        for (ix, prop) in snap.proposals.iter().enumerate() {
            let pending = prop.status == ArkhaiProposalStatus::PendingOwnerApproval;
            let prop_clone = prop.clone();
            let rej_id = prop.proposal_id.clone();
            let sub = format!(
                "From {} ({}) · {} · {} · deadline {}",
                prop.caller_label,
                pick(prop.is_remote, "Remote MCP", "Local MCP"),
                format_usd_cents(prop.terms.total_cents),
                end_truncate(&prop.rationale, 48),
                end_truncate(&prop.terms.reclaim_deadline_utc, 20)
            );
            let right = if pending {
                h_flex()
                    .gap_1()
                    .child(btn(
                        format!("arkhai-prop-review-{ix}"),
                        "Review & Approve",
                        Btn::Primary,
                        sess.locked,
                        cx.listener(move |this, _, _, cx| {
                            this.open_arkhai_proposal_drawer(&prop_clone, cx);
                        }),
                    ))
                    .child(btn(
                        format!("arkhai-prop-reject-{ix}"),
                        "Reject",
                        Btn::Ghost,
                        sess.locked,
                        cx.listener(move |this, _, _, cx| {
                            this.reject_arkhai_proposal(&rej_id, cx);
                        }),
                    ))
                    .into_any_element()
            } else {
                let status_txt = match prop.status {
                    ArkhaiProposalStatus::Approved => "Approved",
                    ArkhaiProposalStatus::Rejected => "Rejected",
                    ArkhaiProposalStatus::PendingOwnerApproval => "Pending",
                };
                quiet_value(status_txt, cx).into_any_element()
            };
            rows.push(
                adaptive_row(
                    format!(
                        "{} · {} × {} ({} h)",
                        prop.terms.reference,
                        prop.terms.gpu_count,
                        prop.terms.gpu.as_str(),
                        prop.terms.hours
                    ),
                    Some(sub.into()),
                    right,
                    cx,
                )
                .into_any_element(),
            );
        }
        grouped_rows("arkhai-agents-group", rows, cx).into_any_element()
    }

    fn render_bio_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let gate = self.evaluate_bio_gate(sess);
        let sci_sub = gate.reason.unwrap_or_else(|| {
            format!(
                "{} compiled read-only contracts verified in cloak-core.",
                COMPILED_SCIENCE_CONTRACTS.len()
            )
        });
        let gate_badge = if gate.allowed {
            pick(gate.via_tor, "Allowed (Tor)", "Research Allowed")
        } else {
            "Local Only"
        };
        let mut out = col().child(notice_banner(
            NoticeTone::SecurityOrange,
            RIGHTS_INTERPRETATION_NOT_COMPUTED,
            Some(
                format!("{LEGAL_OWNERSHIP_WARNING} Unscanned files stay Local Confidential.")
                    .into(),
            ),
            cx,
        ));
        match &self.bio_state {
            LiveLoadState::NotLoaded => out.child(grouped_rows(
                "bio-not-loaded",
                [
                    kv_sub("Science Network Gate", sci_sub, gate_badge, cx),
                    action_row(
                        "Bio & marimo Local Workspace Not Loaded",
                        format!(
                            "Inspect local notebooks, science identities, ops, and {} curated templates (zero disk writes).",
                            notebook_template_catalog().len()
                        ),
                        ("bio-load-btn", "Load Snapshot", Btn::Primary, false),
                        cx.listener(|this, _, _, cx| this.load_bio_state(cx)),
                        cx,
                    ),
                ],
                cx,
            )),
            LiveLoadState::Error { reason } => out
                .child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Bio & Molecule local state error",
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(act_btn(
                    "bio-retry-btn",
                    "Retry Load",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| this.load_bio_state(cx)),
                )),
            LiveLoadState::Loaded(ro) => {
                let configured_ids = ro.identities.iter().filter(|i| i.configured).count();
                let mut rows: Vec<AnyElement> = vec![
                    action_row(
                        "Science Network Gate & Local Workspace",
                        format!(
                            "{sci_sub} · {} local labs, {} drafts, {} cached research.",
                            ro.local_labs_count,
                            ro.openlabs_drafts_count,
                            ro.cached_research_count
                        ),
                        ("bio-refresh-local", "Refresh Local", Btn::Ghost, false),
                        cx.listener(|this, _, _, cx| this.load_bio_state(cx)),
                        cx,
                    ),
                    kv_sub(
                        "Local Notebooks & marimoHub",
                        format!(
                            "marimo {PINNED_MARIMO_VERSION} (Python {PINNED_PYTHON_VERSION}) · Hub configured: {}",
                            pick(ro.hub_config.configured, "Yes", "No (offline local-first)")
                        ),
                        human_plural(ro.notebooks.len(), "notebook", "notebooks"),
                        cx,
                    ),
                    kv_sub(
                        "Isolated Science Identities",
                        ro.identities
                            .iter()
                            .filter(|i| i.configured)
                            .map(|i| i.label.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        format!("{configured_ids}/{} ready", ro.identities.len()),
                        cx,
                    ),
                ];
                if let Some(prev) = &self.bio_template_preview {
                    rows.push(kv_sub(
                        format!("Template Preview (In-Memory) · {}", prev.title),
                        format!(
                            "{} cells · {} bytes · {} · {}",
                            prev.cell_count,
                            prev.byte_len,
                            prev.wasm_note,
                            end_truncate(&prev.source_excerpt, 72)
                        ),
                        pick(prev.wasm_compatible, "WASM OK", "Native Py"),
                        cx,
                    ));
                }
                for tpl in notebook_template_catalog() {
                    if let Some(kind) = NotebookTemplateKind::parse(&tpl.id) {
                        rows.push(
                            adaptive_row(
                                tpl.title.clone(),
                                Some(end_truncate(&tpl.subtitle, 80).into()),
                                h_flex()
                                    .gap_1()
                                    .child(act_btn(
                                        format!("bio-preview-tpl-{}", tpl.id),
                                        "Preview",
                                        Btn::Ghost,
                                        cx.listener(move |this, _, _, cx| {
                                            this.preview_bio_template(kind, cx);
                                        }),
                                    ))
                                    .child(btn(
                                        format!("bio-stage-tpl-{}", tpl.id),
                                        "Stage Notebook",
                                        Btn::Primary,
                                        sess.locked,
                                        cx.listener(move |this, _, _, cx| {
                                            this.stage_bio_template_notebook(kind, cx);
                                        }),
                                    )),
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                }
                out = out.child(grouped_rows("bio-molecule-group", rows, cx));
                out
            }
        }
    }

    fn render_pearl_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let mut out = col().child(section_header(
            "Pearl · Durable UTC Spend Ledger, Residency & Detected Coding Agents",
            Some(
                "Persisted in pearl_state.json; clearing displayed receipts never resets today's durable UTC spend."
                    .into(),
            ),
            cx,
        ));
        match &self.pearl_state {
            LiveLoadState::NotLoaded => out.child(grouped_rows(
                "pearl-not-loaded",
                [action_row(
                    "Pearl Local State Not Loaded",
                    "Read durable UTC spend, residency settings, cached model catalog, and installed coding tools (zero disk writes).",
                    ("pearl-load-btn", "Load Snapshot", Btn::Primary, false),
                    cx.listener(|this, _, _, cx| this.load_pearl_state(cx)),
                    cx,
                )],
                cx,
            )),
            LiveLoadState::Error { reason } => out
                .child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Pearl state could not be read",
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(act_btn(
                    "pearl-retry-btn",
                    "Retry Load",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| this.load_pearl_state(cx)),
                )),
            LiveLoadState::Loaded(ro) => {
                let prof = &ro.persisted.profile;
                let endpoint = match prof.residency {
                    PearlResidency::Global => PEARL_GLOBAL_BASE_URL.into(),
                    PearlResidency::EnterpriseEu => PEARL_EU_BASE_URL.into(),
                    PearlResidency::EnterpriseCustom => prof
                        .custom_base_url
                        .clone()
                        .unwrap_or_else(|| "Custom HTTPS not configured".into()),
                };
                let weak = cx.weak_entity();
                let model_count = ro
                    .persisted
                    .cached_catalog
                    .as_ref()
                    .map_or(0, |c| c.models.len());
                let receipt_count = ro.persisted.recent_receipts.len();
                let agent_rows = PEARL_FLAGSHIP_AGENTS.iter().map(|&(id, label, detail)| {
                    let hit = ro.detected_tools.iter().find(|t| t.id == id);
                    let (sub, badge) = match hit {
                        Some(t) if t.wired => (format!("{detail} · {}", t.path), "Wired"),
                        Some(t) => (format!("{detail} · {}", t.path), "Installed"),
                        None => (detail.into(), "Not detected"),
                    };
                    kv_sub(label, sub, badge, cx)
                });
                out = out
                    .child(notice_banner(
                        if ro.blocker_count == 0 {
                            NoticeTone::InfoBlue
                        } else {
                            NoticeTone::Neutral
                        },
                        format!("Readiness ({}): {}", ro.readiness_state, ro.readiness_summary),
                        (!ro.readiness_next_step.is_empty())
                            .then(|| ro.readiness_next_step.clone().into()),
                        cx,
                    ))
                    .child(metrics_rows(
                        [
                            (
                                "UTC Daily Spend",
                                format_usd_micros(ro.spend.effective_today_micro_usd),
                                format!(
                                    "{} · Cap {} · {} settled turns",
                                    ro.spend.utc_day,
                                    format_usd_micros(prof.daily_spend_cap_micro_usd),
                                    ro.spend.daily_spend.settled_turns
                                ),
                            ),
                            (
                                "Displayed Receipts",
                                format!("{receipt_count}"),
                                format!(
                                    "{} · {} · {} models",
                                    pick(ro.has_api_key, "API key stored", "No API key"),
                                    pick(ro.state_file_exists, "pearl_state.json", "Defaults only"),
                                    model_count
                                ),
                            ),
                            ("Residency", prof.residency.label().into(), endpoint),
                        ],
                        cx,
                    ))
                    .child(
                        wrap_bar()
                            .gap_1p5()
                            .child(act_btn(
                                "pearl-refresh-local",
                                "Refresh Local",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.load_pearl_state(cx)),
                            ))
                            .child(choice_strip(
                                "pearl-res",
                                &[
                                    (PearlResidency::Global, PearlResidency::Global.label()),
                                    (
                                        PearlResidency::EnterpriseEu,
                                        PearlResidency::EnterpriseEu.label(),
                                    ),
                                    (
                                        PearlResidency::EnterpriseCustom,
                                        PearlResidency::EnterpriseCustom.label(),
                                    ),
                                ],
                                prof.residency,
                                move |res, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.set_pearl_residency(res, cx);
                                    });
                                },
                            ))
                            .child(choice_btn(
                                "pearl-tor-toggle",
                                pick(prof.via_tor, "Route: Tor", "Route: Direct HTTPS"),
                                prof.via_tor,
                                cx.listener(|this, _, _, cx| this.toggle_pearl_via_tor(cx)),
                            ))
                            .child(act_btn(
                                "pearl-zero-egress-preview",
                                "$0 Local Egress Preview",
                                Btn::Primary,
                                cx.listener(|this, _, _, cx| {
                                    this.run_pearl_zero_dollar_egress_preview(cx)
                                }),
                            ))
                            .when(
                                cfg!(any(debug_assertions, feature = "fixture-pilot")),
                                |row| {
                                    row.child(btn(
                                        "pearl-add-preview-usage",
                                        "+$0.25 Durable Receipt",
                                        Btn::Ghost,
                                        sess.locked,
                                        cx.listener(|this, _, _, cx| {
                                            this.record_pearl_preview_usage(250_000, cx);
                                        }),
                                    ))
                                },
                            )
                            .child(btn(
                                "pearl-clear-ui-receipts",
                                "Clear UI Receipts (Keeps Spend)",
                                Btn::Ghost,
                                sess.locked || receipt_count == 0,
                                cx.listener(|this, _, _, cx| this.clear_pearl_ui_receipts(cx)),
                            )),
                    )
                    .child(grouped_rows("pearl-agents-group", agent_rows, cx));
                out
            }
        }
    }

    fn render_imd_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let mut out = col().child(section_header(
            "IMD Phase 2C+2D · Offline Cache, Quarantine & Permit2 Checkout",
            Some(
                "Zero disk writes on read; offline snapshots remain inspectable in Local only and Offline Session."
                    .into(),
            ),
            cx,
        ));
        match &self.imd_state {
            LiveLoadState::NotLoaded => out.child(grouped_rows(
                "imd-not-loaded",
                [action_row(
                    "IMD Local Cache Not Loaded",
                    "Inspect local watchlist, offline cached pages, quarantine folder, proposals, and Permit2 spend journal.",
                    ("imd-load-btn", "Load Snapshot", Btn::Primary, false),
                    cx.listener(|this, _, _, cx| this.load_imd_state(cx)),
                    cx,
                )],
                cx,
            )),
            LiveLoadState::Error { reason } => out
                .child(notice_banner(
                    NoticeTone::ErrorRed,
                    "IMD local state error",
                    Some(reason.clone().into()),
                    cx,
                ))
                .child(act_btn(
                    "imd-retry-btn",
                    "Retry Load",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| this.load_imd_state(cx)),
                )),
            LiveLoadState::Loaded(ro) => {
                let pending_props = ro
                    .proposals
                    .iter()
                    .filter(|p| !p.state.is_terminal())
                    .count();
                let live_sub = match &self.imd_live_inspect {
                    LiveLoadState::NotLoaded => {
                        "Not fetched this session — click Fetch Workers when network is allowed."
                            .into()
                    }
                    LiveLoadState::Error { reason } => format!("Fetch error: {reason}"),
                    LiveLoadState::Loaded(rep) => format!(
                        "{} (as of {} · cache: {})",
                        rep.summary,
                        rep.as_of,
                        pick(rep.from_cache, "Yes", "Live")
                    ),
                };
                out = out
                    .child(metrics_rows(
                        [
                            (
                                "Offline Cache",
                                format!("{}", ro.cached_pages.len()),
                                format!("{} watched targets", ro.watchlist.len()),
                            ),
                            (
                                "Quarantine",
                                format!("{}", ro.quarantined_items.len()),
                                "imd/quarantine/".into(),
                            ),
                            (
                                "Orders & Proposals",
                                format!("{} / {}", ro.journal.entries.len(), pending_props),
                                pick(ro.wallet_seal_present, "Wallet seal present", "No local wallet")
                                    .into(),
                            ),
                        ],
                        cx,
                    ))
                    .child(
                        wrap_bar()
                            .gap_1p5()
                            .child(act_btn(
                                "imd-refresh-local",
                                "Refresh Local",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.load_imd_state(cx)),
                            ))
                            .child(choice_btn(
                                "imd-tor-toggle",
                                pick(self.imd_via_tor, "IMD: Tor", "IMD: Direct HTTPS"),
                                self.imd_via_tor,
                                cx.listener(|this, _, _, cx| {
                                    this.imd_via_tor = !this.imd_via_tor;
                                    this.load_imd_state(cx);
                                }),
                            ))
                            .child(btn(
                                "imd-fetch-workers",
                                pick(self.refresh_busy, "Loading…", "Fetch Workers"),
                                Btn::Primary,
                                self.refresh_busy
                                    || sess.locked
                                    || ro.capabilities.blocked_reason.is_some(),
                                cx.listener(|this, _, _, cx| {
                                    this.fetch_imd_public_route(ImdRoute::Workers, cx);
                                }),
                            ))
                            .child(act_btn(
                                "imd-check-disclosure",
                                "Check Draft Disclosure",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| this.check_imd_draft_disclosure(cx)),
                            )),
                    )
                    .when_some(self.imd_draft_note.clone(), |el, (ok, note)| {
                        el.child(notice_banner(
                            if ok {
                                NoticeTone::InfoBlue
                            } else {
                                NoticeTone::ErrorRed
                            },
                            note,
                            None,
                            cx,
                        ))
                    })
                    .child(grouped_rows(
                        "imd-group",
                        [
                            kv_sub(
                                "Network & Capability Gate",
                                ro.capabilities
                                    .blocked_reason
                                    .clone()
                                    .unwrap_or_else(|| ro.capabilities.summary.clone()),
                                pick(ro.capabilities.public_reads_allowed, "Ready", "Paused"),
                                cx,
                            ),
                            kv_sub(
                                "Live Swarm Readout",
                                live_sub,
                                match &self.imd_live_inspect {
                                    LiveLoadState::NotLoaded => "Not loaded",
                                    LiveLoadState::Error { .. } => "Error",
                                    LiveLoadState::Loaded(_) => "Loaded",
                                },
                                cx,
                            ),
                            kv_sub(
                                "Dedicated IMD Wallet & Permit2 Policy",
                                format!(
                                    "{} token cap rule(s) · {} allowed recipient(s)",
                                    ro.journal.policy.rules.len(),
                                    ro.journal.policy.allowed_recipients.len()
                                ),
                                pick(ro.wallet_seal_present, "Wallet Sealed", "Read-Only"),
                                cx,
                            ),
                        ],
                        cx,
                    ));
                out
            }
        }
    }

    fn render_visa_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.is_network_allowed(sess);
        let locked_count = self.visa_active_tempo_tasks.len();
        col()
            .child(section_header(
                "Visa CLI Work · Verified Stdio MCP Runtime & Tempo Collision Guard",
                Some("Zero-fee (0.000000 OUSD) submissions bound with ApprovalBindingV3.".into()),
                cx,
            ))
            .child(grouped_rows(
                "visa-runtime-group",
                [
                    kv_sub(
                        "Verified Runtime Inspector",
                        "@visa/cli@5.0.1 stdio MCP · Chain 4217 wallet lock · O_NOFOLLOW visa/work.seal",
                        pick(online, "Online allowed", "Local Sealed Only"),
                        cx,
                    ),
                    action_row(
                        "Taskmarket Tempo (4217) Collision Guard",
                        format!(
                            "{} active on Tempo 4217.",
                            human_plural(locked_count, "Visa submission", "Visa submissions")
                        ),
                        (
                            "visa-clear-tempo-guard",
                            pick(locked_count == 0, "No Active Guard", "Release Tempo Guard"),
                            Btn::Ghost,
                            sess.locked || locked_count == 0,
                        ),
                        cx.listener(|this, _, _, cx| {
                            if !this.session.read(cx).locked {
                                this.visa_active_tempo_tasks.clear();
                                this.status_notice =
                                    Some("Cleared Tempo (4217) collision lock.".into());
                                cx.notify();
                            }
                        }),
                        cx,
                    ),
                ],
                cx,
            ))
    }
}
