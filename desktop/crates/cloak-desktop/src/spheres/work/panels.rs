//! Domain-specific detail panels plugged into `WorkWorkbenchShell` for all 12 Local Work tabs,
//! wired directly to `cloak_core` registries, posture checks, and side-effect-free disk reads.

use super::schema::{PEARL_FLAGSHIP_AGENTS, PlatformSupportKind, WORK_TAB_SPECS, WorkTabId};
use super::state::{AntseedOfferSort, AntseedSubTab, TaskDetailIntent, WorkWorkbenchView};
use crate::state::AppSession;
use cloak_core::antseed_mcp::{ANTSEED_MCP_PROPOSE_TOOLS, ANTSEED_MCP_READ_TOOLS};
use cloak_core::arkhai::{
    DEFAULT_ARKHAI_REGISTRY_URL, compiled_arkhai_contracts, evaluate_arkhai_network_posture,
    verify_arkhai_contract,
};
use cloak_core::notebooks::{
    PINNED_MARIMO_VERSION, PINNED_PYTHON_VERSION, notebook_template_catalog,
};
use cloak_core::pearl::{PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency};
use cloak_core::poidh::{PoidhNetwork, evaluate_poidh_egress};
use cloak_core::science::{
    COMPILED_SCIENCE_CONTRACTS, LEGAL_OWNERSHIP_WARNING, RIGHTS_INTERPRETATION_NOT_COMPUTED,
    ScienceNetworkGate, SciencePrivacyProfile,
};
use cloak_core::taskmarket::TASKMARKET_NETWORKS;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_group, action_row, adaptive_row, btn,
    choice_strip, col, end_truncate, format_usd_micros, grouped_rows, human_plural, kv_sub,
    metrics_rows, notice_banner, pick, section_header, section_kv,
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
            T::Imd => self.render_imd_panel(cx).into_any_element(),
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
        let daily_spent = self
            .read_only_pearl_spend()
            .map_or(self.pearl_spend.durable_daily_spent_micro_usd, |s| {
                s.effective_today_micro_usd
            });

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
                        format_usd_micros(daily_spent),
                        format!(
                            "of {} UTC cap",
                            format_usd_micros(self.pearl_spend.daily_cap_micro_usd)
                        ),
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
        section_kv(
            "malibu-route-group",
            "Malibu 10x · Live Pool, HF Alias Bridge & Cloak Incognito Route",
            Some(
                "Serving hosts see masked prompt text; Privacy Shield scrubs locally first.".into(),
            ),
            [
                (
                    "Cloak Incognito Agent Route Plan",
                    format!("127.0.0.1:{port} -> Privacy Shield -> api.malibu.tech/v1"),
                    pick(self.is_network_allowed(sess), "Route allowed", "Paused"),
                ),
                (
                    "MLX Compute Host Console (macprovider-cli)",
                    if mac_silicon {
                        "Apple Silicon macOS detected — local MLX hosting supported.".into()
                    } else {
                        format!(
                            "Client-only on {}/{}. MLX host requires macOS Apple Silicon.",
                            caps.os, caps.arch
                        )
                    },
                    pick(mac_silicon, "Host capable", "Client only"),
                ),
            ],
            cx,
        )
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
        let (tor_port, tor_unix) = self.live_managed_tor_endpoint();
        let tor_proxy = sess.tor_available.then(|| {
            tor_port
                .map(|p| format!("socks5h://127.0.0.1:{p}"))
                .or(tor_unix)
        });
        let egress = evaluate_poidh_egress(
            sess.security_profile,
            sess.offline_session_enforced,
            true,
            tor_proxy.flatten().as_deref(),
        );
        let pin = self.read_only_poidh_pinning();
        let chains = PoidhNetwork::ALL
            .iter()
            .map(|n| format!("{n:?} ({})", n.chain_id()))
            .collect::<Vec<_>>()
            .join(", ");
        let v3 = PoidhNetwork::ALL
            .iter()
            .filter(|n| !n.v3_core_contract().is_empty())
            .count();
        section_kv(
            "poidh-group",
            "POIDH · EXIF Preflight, IPFS Pinning & Tor Step-1 Shield",
            Some(
                "Local EXIF/GPS scrub runs before IPFS pinning; Step-1 shield requires Tor.".into(),
            ),
            [
                (
                    "Canonical POIDH v3 Networks",
                    format!("{chains} ({v3} v3 contracts pinned in cloak-core)."),
                    "Registry pinned",
                ),
                (
                    "IPFS Proof Pinning",
                    pin.as_ref().map_or_else(
                        || "No pinning configuration saved in this profile.".into(),
                        |s| format!("Provider: {:?} · configured: {}", s.provider, s.configured),
                    ),
                    pick(
                        pin.is_some_and(|s| s.configured),
                        "Configured",
                        "Not configured",
                    ),
                ),
                (
                    "Tor Step-1 Egress Policy",
                    egress.reason.unwrap_or_else(|| {
                        pick(
                            egress.use_tor,
                            "Routing strictly through Tor SOCKS5 (zero clearnet fallback).",
                            "Direct HTTPS allowed under Private Cloud.",
                        )
                        .into()
                    }),
                    pick(egress.allowed && egress.use_tor, "Tor Ready", "Blocked"),
                ),
            ],
            cx,
        )
    }

    fn render_arkhai_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let posture = evaluate_arkhai_network_posture(
            sess.security_profile,
            sess.offline_session_enforced,
            sess.tor_available,
        );
        let pending = self.pending_reconcile_count(WorkTabId::Arkhai);
        let contracts = compiled_arkhai_contracts();
        let write_ready = contracts.iter().filter(|c| c.write_supported).count();
        let reg_sub = self
            .selected_row()
            .and_then(|r| {
                let cid = r.chain_id?;
                Some(match verify_arkhai_contract(cid, &r.identifier, false) {
                    Ok(pin) => format!("Verified pin: {} (chain {})", pin.name, pin.chain_id),
                    Err(err) => format!("Registry check: {err}"),
                })
            })
            .unwrap_or_else(|| {
                format!(
                    "{} pinned contracts ({write_ready} write-capable) in cloak-core.",
                    contracts.len()
                )
            });

        action_group(
            "arkhai-registry-group",
            "Arkhai SCM 10x · Pinned Registry & Batch Reconcile",
            Some(
                format!("{DEFAULT_ARKHAI_REGISTRY_URL} · ERC-7730 clear-sign lock/reclaim.").into(),
            ),
            [
                kv_sub(
                    "Compiled Contract Registry",
                    reg_sub,
                    format!("{} pinned", contracts.len()),
                    cx,
                ),
                kv_sub(
                    "Live Network Posture",
                    posture.block_reason.unwrap_or(posture.summary),
                    pick(posture.allowed, "Allowed", "Paused"),
                    cx,
                ),
                action_row(
                    "Batch Reconcile Pending Escrows",
                    format!(
                        "{} awaiting on-chain lock/reclaim check.",
                        human_plural(pending, "escrow", "escrows")
                    ),
                    (
                        "arkhai-batch-reconcile",
                        "Inspect Reconcile",
                        Btn::Primary,
                        !posture.allowed || sess.locked || pending == 0,
                    ),
                    cx.listener(|this, _, _, cx| this.batch_reconcile_active_tab(cx)),
                    cx,
                ),
            ],
            cx,
        )
    }

    fn render_yukon_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = matches!(
            self.break_ui_mode,
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge
        );
        let (f_val, f_sub, p_val) = if preview {
            ("1.82 ms", "arm-matmul-q4 (preview)", "6 / 19")
        } else {
            ("Not loaded", "No local Yukon runs recorded", "0 / 0")
        };
        col()
            .child(section_header(
                "Yukon Research Workbench · Frontier, Pareto & O_NOFOLLOW Inspector",
                Some(
                    "Checkout refuses symlinks; Privacy Shield preflight scans diffs locally."
                        .into(),
                ),
                cx,
            ))
            .child(metrics_rows(
                [
                    ("Frontier", f_val, f_sub),
                    ("Pareto Frontier", p_val, "Accuracy vs memory"),
                    ("Checkout Guard", "O_NOFOLLOW", "0 symlink escapes"),
                ],
                cx,
            ))
    }

    fn render_bio_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let (tor_port, tor_unix) = self.live_managed_tor_endpoint();
        let gate = ScienceNetworkGate::evaluate(
            sess.security_profile,
            sess.offline_session_enforced,
            SciencePrivacyProfile::ResearchNetwork,
            false,
            sess.tor_available.then_some(tor_port).flatten(),
            sess.tor_available.then_some(tor_unix.as_deref()).flatten(),
            false,
        );
        let nb_count = notebook_template_catalog().len();
        let sci_sub = gate.reason.unwrap_or_else(|| {
            format!(
                "{} compiled read-only contracts verified in cloak-core.",
                COMPILED_SCIENCE_CONTRACTS.len()
            )
        });
        col()
            .child(notice_banner(
                NoticeTone::SecurityOrange,
                RIGHTS_INTERPRETATION_NOT_COMPUTED,
                Some(
                    format!("{LEGAL_OWNERSHIP_WARNING} Unscanned files stay Local Confidential.")
                        .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "bio-molecule-group",
                [
                    kv_sub(
                        "Science Network Gate & Contracts",
                        sci_sub,
                        pick(gate.allowed, "Research Allowed", "Local Only"),
                        cx,
                    ),
                    kv_sub(
                        "IP X-Ray Airlock",
                        "Scans local files for secrets and disclosures before Molecule upload.",
                        pick(self.bio_ip_xray_clean, "Airlock Ready", "Review Needed"),
                        cx,
                    ),
                    action_row(
                        format!(
                            "BioEmu2 & marimo {PINNED_MARIMO_VERSION} (Python {PINNED_PYTHON_VERSION})"
                        ),
                        format!(
                            "{nb_count} offline reactive notebook templates ready with no account."
                        ),
                        ("bio-launch-marimo", "Stage BioEmu2 Notebook", Btn::Ghost, false),
                        cx.listener(|this, _, _, cx| {
                            this.status_notice = Some(format!(
                                "Prepared BioEmu2 marimo {PINNED_MARIMO_VERSION} notebook template (opens in external browser)."
                            ));
                            cx.notify();
                        }),
                        cx,
                    ),
                ],
                cx,
            ))
    }

    fn render_pearl_panel(&self, sess: &AppSession, cx: &mut Context<Self>) -> impl IntoElement {
        let spend = &self.pearl_spend;
        let daily_display = self
            .read_only_pearl_spend()
            .map_or(spend.durable_daily_spent_micro_usd, |s| {
                s.effective_today_micro_usd
            });
        let endpoint = match self.pearl_residency {
            PearlResidency::Global => PEARL_GLOBAL_BASE_URL,
            PearlResidency::EnterpriseEu => PEARL_EU_BASE_URL,
            PearlResidency::EnterpriseCustom => "Validated HTTPS custom endpoint",
        };
        let agent_rows = PEARL_FLAGSHIP_AGENTS.iter().map(|&(id, label, detail)| {
            let staged = self.pearl_staged_agents.contains(id);
            let id_owned = id.to_owned();
            action_row(
                label,
                detail,
                (
                    format!("pearl-wire-{id}"),
                    pick(staged, "Staged", "Stage Wire"),
                    Btn::Ghost,
                    sess.locked,
                ),
                cx.listener(move |this, _, _, cx| {
                    if !this.pearl_staged_agents.remove(&id_owned) {
                        this.pearl_staged_agents.insert(id_owned.clone());
                    }
                    this.status_notice = Some("Updated Pearl coding-agent wiring plan.".into());
                    cx.notify();
                }),
                cx,
            )
        });
        let weak = cx.weak_entity();
        let sess_sub = format!(
            "of {} · {}",
            format_usd_micros(spend.session_cap_micro_usd),
            human_plural(spend.ui_receipt_count, "UI receipt", "UI receipts")
        );
        col()
            .child(section_header(
                "Pearl 10x · 8 Flagship Coding Agents, Residency & Durable UTC Spend",
                Some(
                    "$0 local egress preview validates JSON offline; durable UTC spend survives receipt clears."
                        .into(),
                ),
                cx,
            ))
            .child(metrics_rows(
                [
                    (
                        "UTC Daily Spend",
                        format_usd_micros(daily_display),
                        format!(
                            "{} · Cap {}",
                            spend.utc_day,
                            format_usd_micros(spend.daily_cap_micro_usd)
                        ),
                    ),
                    (
                        "Session Cap",
                        format_usd_micros(spend.durable_session_spent_micro_usd),
                        sess_sub,
                    ),
                    ("Residency", self.pearl_residency.label().into(), endpoint.into()),
                ],
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap_1p5()
                    .flex_wrap()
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
                        self.pearl_residency,
                        move |res, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.pearl_residency = res;
                                this.status_notice =
                                    Some(format!("Pearl residency set to {}.", res.label()));
                                cx.notify();
                            });
                        },
                    ))
                    .child(act_btn(
                        "pearl-zero-egress-preview",
                        "$0 Local Egress Preview",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| this.run_pearl_zero_dollar_egress_preview(cx)),
                    ))
                    .when(
                        cfg!(any(debug_assertions, feature = "fixture-pilot")),
                        |row| {
                            row.child(btn(
                                "pearl-add-preview-usage",
                                "+$0.25 Preview Usage",
                                Btn::Ghost,
                                sess.locked,
                                cx.listener(|this, _, _, cx| {
                                    this.pearl_spend.record_preview_usage(250_000);
                                    this.status_notice = Some(
                                        "Recorded $0.25 local preview usage (durable UTC spend)."
                                            .into(),
                                    );
                                    cx.notify();
                                }),
                            ))
                        },
                    )
                    .child(act_btn(
                        "pearl-clear-ui-receipts",
                        "Clear UI Receipts (Keeps Spend)",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.pearl_spend.clear_ui_receipts_preserving_spend();
                            this.status_notice = Some(
                                "Cleared UI receipt list; durable UTC daily & session spend preserved."
                                    .into(),
                            );
                            cx.notify();
                        }),
                    )),
            )
            .child(grouped_rows("pearl-agents-group", agent_rows, cx))
    }

    fn render_imd_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        section_kv(
            "imd-group",
            "IMD Phase 2C+2D · Offline Cache, Quarantine & Permit2 Checkout",
            Some("Offline cache stays readable; checkout runs preflight -> quote -> approve -> reconcile.".into()),
            [
                (
                    "Offline Disk Cache",
                    "Cached snapshots remain inspectable in Local only and Offline Session.",
                    pick(self.imd_cache_offline_ready, "Cache Ready", "Stale"),
                ),
                (
                    "Dedicated IMD Wallet & Permit2 Cap",
                    "Exact micro-USD Permit2 quote cap bound before signature approval.",
                    "Quarantine Guard Active",
                ),
            ],
            cx,
        )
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
