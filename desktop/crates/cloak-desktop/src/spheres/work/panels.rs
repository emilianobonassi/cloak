//! Domain-specific detail panels plugged into `WorkWorkbenchShell` for all 12 Local Work tabs,
//! wired directly to `cloak_core` registries, posture checks, and side-effect-free disk reads.

use super::pick;
use super::schema::{
    ArkhaiSubTab, LiveLoadState, PEARL_FLAGSHIP_AGENTS, PlatformSupportKind, VisaDraft,
    WORK_TAB_SPECS, WorkTabId, arkhai_evidence_label, arkhai_stage_label, is_arkhai_deal_in_flight,
    parse_canonical_arkhai_quote_line, visa_local_action,
};
use super::state::{
    AntseedOfferSort, AntseedProjectNav, AntseedSubTab, ArkhaiDealStageParams, Cx,
    TaskDetailIntent, WorkWorkbenchView,
};
use crate::state::{AbortSlot, AppSession, GuardToken, spawn_guarded};
use cloak_core::antseed_mcp::{ANTSEED_MCP_PROPOSE_TOOLS, ANTSEED_MCP_READ_TOOLS};
use cloak_core::arkhai::{
    AlkahestStage, ArkhaiGpu, ArkhaiNetwork, ArkhaiProposalStatus, ArkhaiSnapshot,
    DEFAULT_ARKHAI_REGISTRY_URL, arkhai_mcp_tool_definitions, check_bounty_compute_margin,
    checked_escrow_total_cents, compiled_arkhai_contracts, evaluate_arkhai_network_posture,
    format_usd_cents, verify_arkhai_contract,
};
use cloak_core::imd::models::ImdRoute;
use cloak_core::notebooks::{
    NotebookTemplateKind, PINNED_MARIMO_VERSION, PINNED_PYTHON_VERSION, notebook_template_catalog,
};
use cloak_core::pearl::{PEARL_EU_BASE_URL, PEARL_GLOBAL_BASE_URL, PearlResidency};
use cloak_core::poidh::{PoidhPinningProvider, evaluate_poidh_egress};
use cloak_core::science::{
    COMPILED_SCIENCE_CONTRACTS, LEGAL_OWNERSHIP_WARNING, RIGHTS_INTERPRETATION_NOT_COMPUTED,
};
use cloak_core::taskmarket::TASKMARKET_NETWORKS;
use cloak_core::visa::Command;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_row, banner, btn, btn_pair, choice_strip, col,
    end_truncate, format_usd_micros, grouped_rows, human_plural, kv_group, kv_sub, metrics_rows,
    notice_banner, quiet_value, row_sub, row_wrap, section_header, toggle_btn, wrap_bar,
};
use gpui_kit::component::{
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const LOCAL_META: &[&str] = &[
    concat!(
        "malibu|Malibu · 3-OS Incognito Client & Apple Silicon MLX Host|",
        "Client routes through Privacy Shield on 3 OSes; local MLX host is Apple Silicon only.|",
        "Malibu Local Status Not Loaded|",
        "Inspect read-only Malibu disclosures, egress posture, and local host state (zero writes).|",
        "Malibu local inspection failed"
    ),
    concat!(
        "poidh|POIDH v3 · Chain Pins, Local Cache, Proof Preflight & Tor Step-1|",
        "Zero disk writes on read; Step-1 shield routes over Tor with zero clearnet fallback.|",
        "POIDH Local State Not Loaded|",
        "Inspect pinned v3 contracts (Ethereum, Base, Arbitrum), local ops, drafts, and IPFS pinning.|",
        "POIDH local state error"
    ),
    concat!(
        "arkhai|Arkhai SCM · Alkahest Escrow, Live Orderbook & Agent Proposals||",
        "Load Live ArkhaiSnapshot||Arkhai SCM snapshot could not be loaded"
    ),
    "bio|||Bio & marimo Local Workspace Not Loaded||Bio & Molecule local state error",
    concat!(
        "pearl|Pearl · Durable UTC Spend Ledger, Residency & Detected Coding Agents|",
        "Persisted in pearl_state.json; clearing displayed receipts never resets today's durable UTC spend.|",
        "Pearl Local State Not Loaded|",
        "Read durable UTC spend, residency, cached catalog, and installed coding tools (zero writes).|",
        "Pearl state could not be read"
    ),
    concat!(
        "imd|IMD Phase 2C+2D · Offline Cache, Quarantine & Permit2 Checkout|",
        "Zero disk writes on read; offline snapshots stay inspectable in Local only and Offline Session.|",
        "IMD Local Cache Not Loaded|",
        "Inspect watchlist, offline cached pages, quarantine folder, proposals, and Permit2 journal.|",
        "IMD local state error"
    ),
];

fn meta6(ix: usize) -> [&'static str; 6] {
    let mut p = LOCAL_META[ix].split('|');
    std::array::from_fn(|_| p.next().unwrap_or(""))
}

fn load_badge<T>(st: &LiveLoadState<T>, is_empty: fn(&T) -> bool) -> &'static str {
    match st {
        LiveLoadState::NotLoaded => "Not loaded",
        LiveLoadState::Error { .. } => "Error",
        LiveLoadState::Loaded(v) if is_empty(v) => "Empty",
        LiveLoadState::Loaded(_) => "Loaded",
    }
}

fn preflight_banner(note: Option<&(bool, String)>, cx: &App) -> Option<Div> {
    let (ok, m) = note?;
    let t = pick(*ok, NoticeTone::InfoBlue, NoticeTone::ErrorRed);
    Some(notice_banner(t, m.clone(), None, cx))
}

fn stage_row(
    id: String,
    t: String,
    s: String,
    lk: bool,
    p: ArkhaiDealStageParams,
    cx: &mut Cx,
) -> AnyElement {
    let cb = cx.listener(move |this, _, _, cx| this.stage_arkhai_deal(p.clone(), cx));
    action_row(t, s, (id, "Stage Deal", Btn::Ghost, lk), cb, cx)
}

impl WorkWorkbenchView {
    fn p_b(
        &self,
        id: &str,
        l: &str,
        st: Btn,
        dis: bool,
        f: fn(&mut Self, &mut Cx),
        cx: &mut Cx,
    ) -> AnyElement {
        let cb = cx.listener(move |this, _, _, cx| f(this, cx));
        btn(id.to_owned(), l, st, dis, cb).into_any_element()
    }
    fn p_g(&self, id: &str, l: &str, f: fn(&mut Self, &mut Cx), cx: &mut Cx) -> AnyElement {
        self.p_b(id, l, Btn::Ghost, false, f, cx)
    }
    fn p_p(
        &self,
        id: &str,
        l: &str,
        dis: bool,
        f: fn(&mut Self, &mut Cx),
        cx: &mut Cx,
    ) -> AnyElement {
        self.p_b(id, l, Btn::Primary, dis, f, cx)
    }
    fn p_tgl(
        &self,
        id: &'static str,
        l: &'static str,
        on: bool,
        f: fn(&mut Self, &mut Cx),
        cx: &mut Cx,
    ) -> AnyElement {
        let cb = cx.listener(move |this, _, _, cx| f(this, cx));
        toggle_btn(id, l, on, cb).into_any_element()
    }
    fn p_row(
        &self,
        t: &str,
        s: impl Into<SharedString>,
        (id, l, st, dis): (&str, &str, Btn, bool),
        f: fn(&mut Self, &mut Cx),
        cx: &mut Cx,
    ) -> AnyElement {
        let cb = cx.listener(move |this, _, _, cx| f(this, cx));
        action_row(t, s, (id.to_owned(), l, st, dis), cb, cx)
    }
    fn p_strip<V: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        items: &[(V, &'static str)],
        cur: V,
        f: fn(&mut Self, V, &mut Cx),
        cx: &mut Cx,
    ) -> Div {
        let w = cx.weak_entity();
        let cb = move |v, _: &mut Window, cx: &mut App| _ = w.update(cx, |this, cx| f(this, v, cx));
        choice_strip(id, items, cur, cb)
    }
    fn ant_prop(
        &self,
        (t, sub, id, l, act, pt): (
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            &'static str,
        ),
        dis: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let cb = cx.listener(move |this, _, _, cx| {
            let ps = format!("Request owner approval via cloak_antseed_propose_action ({act}).");
            this.stage_antseed_owner_proposal(act, pt, ps, cx);
        });
        action_row(t, sub, (id, l, Btn::Primary, dis), cb, cx)
    }
    fn local_top(&self, ix: usize, hs_override: Option<String>, cx: &App) -> Div {
        let m = meta6(ix);
        let sub = hs_override.unwrap_or_else(|| m[2].into());
        col().child(section_header(
            m[1],
            (!sub.is_empty()).then(|| sub.into()),
            cx,
        ))
    }
    fn local_miss<T>(
        &self,
        (ix, top): (usize, Div),
        state: &LiveLoadState<T>,
        nl_override: Option<String>,
        pre: Option<(Option<Div>, Vec<AnyElement>)>,
        on_load: fn(&mut Self, &mut Cx),
        cx: &mut Cx,
    ) -> Div {
        let m = meta6(ix);
        let pfx = m[0];
        if let LiveLoadState::Error { reason } = state {
            let b = self.p_g(&format!("{pfx}-retry-btn"), "Retry Load", on_load, cx);
            return top
                .child(banner(NoticeTone::ErrorRed, m[5], reason.clone(), cx))
                .child(b);
        }
        let (mut el, mut rows) = (top, Vec::new());
        if let Some((bn, extra)) = pre {
            if let Some(b) = bn {
                el = el.child(b);
            }
            rows.extend(extra);
        }
        let sub = nl_override.unwrap_or_else(|| m[4].into());
        let id = format!("{pfx}-load-btn");
        let b = (id.as_str(), "Load Snapshot", Btn::Primary, false);
        rows.push(self.p_row(m[3], sub, b, on_load, cx));
        el.child(grouped_rows(format!("{pfx}-not-loaded"), rows, cx))
    }

    pub(crate) fn render_domain_panel(&self, s: &AppSession, cx: &mut Cx) -> AnyElement {
        use WorkTabId as T;
        match self.active_tab {
            T::Overview => self.render_overview_panel(s, cx).into_any_element(),
            T::Darkbloom => self.render_darkbloom_panel(s, cx),
            T::Antseed => self.render_antseed_panel(s, cx).into_any_element(),
            T::Malibu => self.render_malibu_panel(s, cx).into_any_element(),
            T::Taskmarket => self.render_taskmarket_panel(s, cx).into_any_element(),
            T::Poidh => self.render_poidh_panel(s, cx).into_any_element(),
            T::Arkhai => self.render_arkhai_panel(s, cx).into_any_element(),
            T::Yukon => self.render_yukon_panel(cx).into_any_element(),
            T::Bio => self.render_bio_panel(s, cx).into_any_element(),
            T::Pearl => self.render_pearl_panel(s, cx).into_any_element(),
            T::Imd => self.render_imd_panel(s, cx).into_any_element(),
            T::Visa => self.render_visa_panel(s, cx).into_any_element(),
        }
    }

    fn render_overview_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let caps = self.service.platform_capabilities();
        let pend: usize = WorkTabId::ALL
            .iter()
            .map(|&t| self.pending_reconcile_count(t, cx))
            .sum();
        let mac_si = caps.os == "macos" && caps.arch == "aarch64";
        let shared = WORK_TAB_SPECS
            .iter()
            .filter(|x| x.support == PlatformSupportKind::CrossPlatform)
            .count();
        let (pv, ps) = match self.read_only_pearl_spend() {
            Some((sp, cap)) => {
                let c = format_usd_micros(cap);
                (
                    format_usd_micros(sp.effective_today_micro_usd),
                    format!("of {c} UTC cap"),
                )
            }
            None => (
                "Not loaded".into(),
                "Open Pearl to inspect durable spend".into(),
            ),
        };
        let quick = wrap_bar().gap_1p5().children(
            WORK_TAB_SPECS
                .iter()
                .filter(|x| x.id != WorkTabId::Overview)
                .map(|sp| {
                    let tgt = sp.id;
                    let sfx = match sp.support {
                        PlatformSupportKind::CrossPlatform => "3-OS",
                        PlatformSupportKind::MacOsAppleSiliconHostOnly => "macOS Host",
                        PlatformSupportKind::ClientAllOsHostMacSilicon => "3-OS / MLX",
                    };
                    let cb = cx.listener(move |t, _, w, cx| t.select_tab(tgt, w, cx));
                    let id = format!("work-quick-{}", sp.slug);
                    act_btn(id, format!("{} · {sfx}", sp.label), Btn::Ghost, cb)
                }),
        );
        let plat_s = pick(
            mac_si,
            "MLX & Darkbloom host capable",
            "Shared Work routes active",
        );
        let n_int = format!("{}", WORK_TAB_SPECS.len());
        let sh_s = format!("{shared} portable across 3 OSes");
        let m = [
            ("Work Integrations", n_int, sh_s),
            (
                "Pending Reconcile",
                format!("{pend}"),
                "Checked before new writes".into(),
            ),
            (
                "Host Platform",
                format!("{}/{}", caps.os, caps.arch),
                plat_s.into(),
            ),
            ("Pearl Daily Spend", pv, ps),
        ];
        let hdr_s = format!(
            "Policy epoch {} · All tabs follow Settings posture.",
            s.policy_epoch
        );
        let hdr_t = "Quick Launch & Platform Capability Legend";
        col()
            .child(metrics_rows(m, cx))
            .child(section_header(hdr_t, Some(hdr_s.into()), cx))
            .child(quick)
    }

    fn render_antseed_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let (nav, hro) = (self.antseed_nav(), self.read_only_antseed_health(s));
        let h = &hro.health;
        let inst: Vec<String> = self
            .host_readonly
            .read(cx)
            .host
            .local_models
            .iter()
            .filter(|m| m.installed)
            .map(|m| m.display_name.clone())
            .collect();
        let reuse = if inst.is_empty() {
            "0 local models installed — open Local → Models to download reusable weights.".into()
        } else {
            let nm = inst.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
            let pl = human_plural(inst.len(), "local model", "local models");
            format!("{pl} ready for reuse: {nm}")
        };
        let on = |v: &str| matches!(v, "on" | "outside" | "running" | "starting");
        let (bon, son) = (on(&h.buyer_state), on(&h.seller_state));
        let c_act = matches!(
            h.colony_phase.as_str(),
            "sharing" | "starting" | "connecting" | "waiting" | "retrying"
        );
        let con = h.external_colony_running || c_act;
        let fail =
            h.buyer_state == "failed" || h.seller_state == "failed" || h.colony_phase == "failed";
        let off = h.buyer_state == "off"
            && h.seller_state == "off"
            && matches!(h.colony_phase.as_str(), "idle" | "stopped");
        let applied = match (bon, son, con) {
            (true, true, _) => "Buyer + Seller active",
            (true, false, true) => "Buyer + Colony active",
            (true, false, false) => "Buyer (Use) active",
            (false, true, _) => "P2P Seller active",
            (false, false, true) => "Colony worker active",
            _ if h.colony_phase == "paused" => "Colony paused",
            _ if fail => "Faulted (check Plane-A health)",
            _ if off => "Off (no service mode applied)",
            _ => "Configured (standby)",
        };
        let run_s = format!(
            "Buyer: {} · Seller: {} · Colony: {} · Yield: {}",
            h.buyer_state, h.seller_state, h.colony_phase, h.serving_yield_state
        );
        let (wt, dis) = (cx.weak_entity(), !self.is_network_allowed(s) || s.locked);
        let open_local = |t: &'static str, cx: &mut Cx| {
            let cb = cx.listener(|this, _, w, cx| this.open_local_models_from_antseed(w, cx));
            let b = (
                "antseed-open-local-models",
                "Open Local → Models",
                Btn::Ghost,
                false,
            );
            action_row(t, reuse.clone(), b, cb, cx)
        };
        let sub_body: AnyElement = match nav.active_sub_tab {
            AntseedSubTab::Colony => {
                let c_lbl = pick(h.native_colony_ready, "Colony ready", "Idle");
                let pd = "Starting paid Colony serving requires owner approval.";
                let pr = (
                    "Colony Worker Lifecycle",
                    pd,
                    "antseed-propose-colony",
                    "Propose Colony Start…",
                    "colony_start_paid",
                    "Start Antseed Colony Serving",
                );
                let r0 = kv_sub(
                    "Applied Service Mode",
                    "Changes only via owner approval.",
                    applied,
                    cx,
                );
                let r1 = kv_sub("Actual Running State (Plane-A)", run_s.clone(), c_lbl, cx);
                let r2 = open_local("Downloaded-Model Reuse (Local → Models)", cx);
                grouped_rows(
                    "antseed-colony-group",
                    [r0, r1, r2, self.ant_prop(pr, dis, cx)],
                    cx,
                )
                .into_any_element()
            }
            AntseedSubTab::Network => self.render_antseed_network_tab(s, &nav, cx),
            AntseedSubTab::Use => self.render_antseed_use_tab(
                &nav,
                &hro.buyer_loopback_url,
                &h.buyer_state,
                applied,
                dis,
                cx,
            ),
            AntseedSubTab::Serve => {
                let pd = "Requires explicit owner approval via cloak_antseed_propose_action.";
                let pr = (
                    "P2P Seller Registration",
                    pd,
                    "antseed-propose-seller",
                    "Propose Seller Start…",
                    "seller_start",
                    "Start Antseed P2P Seller",
                );
                let r0 = kv_sub(
                    "Actual Seller & Yield State",
                    run_s.clone(),
                    h.seller_state.clone(),
                    cx,
                );
                let r1 = open_local("Manage Local Weights (Local → Models)", cx);
                grouped_rows(
                    "antseed-serve-group",
                    [r0, r1, self.ant_prop(pr, dis, cx)],
                    cx,
                )
                .into_any_element()
            }
            AntseedSubTab::Ants => {
                let sub =
                    "Balances stay isolated from Plane-A reads; staking requires confirmation.";
                let pd = "Stages ApprovalBindingV3 confirmation via cloak_antseed_propose_action.";
                let pr = (
                    "Stake ANTS (Owner Approval)",
                    pd,
                    "antseed-propose-stake",
                    "Propose ANTS Stake…",
                    "stake",
                    "Stake ANTS on Base",
                );
                let r0 = kv_sub(
                    "ANTS Staking & Rewards",
                    sub,
                    format!("{} pending", hro.pending_proposals),
                    cx,
                );
                grouped_rows("antseed-ants-group", [r0, self.ant_prop(pr, dis, cx)], cx)
                    .into_any_element()
            }
        };
        let rt = ANTSEED_MCP_READ_TOOLS.join(", ");
        let pt = ANTSEED_MCP_PROPOSE_TOOLS.join(", ");
        let hdr_s = format!("Read: {rt} · Approval: {pt} · Applied: {applied}");
        let on_tab = move |tab, w: &mut Window, cx: &mut App| {
            _ = wt.update(cx, |this, cx| this.set_antseed_sub_tab(tab, w, cx))
        };
        let tabs = choice_strip(
            "antseed-tab",
            AntseedSubTab::ITEMS,
            nav.active_sub_tab,
            on_tab,
        );
        let ht = "Antseed · Colony, Network Offers, Buyer Use, Serve & ANTS";
        let il = pick(h.tool_installed, "Installed", "Not installed");
        let hr = [("Plane-A Operational Health (Read-Only)", run_s, il)];
        col()
            .child(section_header(ht, Some(hdr_s.into()), cx))
            .when_some(hro.error, |el, e| {
                el.child(banner(NoticeTone::Neutral, "Antseed health readout", e, cx))
            })
            .child(tabs)
            .child(sub_body)
            .child(kv_group("antseed-health-group", hr, cx))
    }

    fn render_antseed_use_tab(
        &self,
        nav: &AntseedProjectNav,
        url: &str,
        bs: &str,
        app: &'static str,
        dis: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let ep_s = format!("{url} · Actual buyer state: {bs}");
        let mut rows = vec![kv_sub("Buyer Loopback Endpoint", ep_s, app, cx)];
        if let Some(sel) = &nav.selected_offer {
            let sd = format!(
                "Offer {} · {} · {} · {}",
                sel.offer_id, sel.provider_id, sel.model_id, sel.price_label
            );
            let t = format!("Selected Offer · {}", sel.label);
            rows.push(kv_sub(t, sd, pick(sel.is_free, "Free", "Paid"), cx));
        } else {
            let cb = cx.listener(|t, _, w, cx| t.browse_free_antseed_offers(w, cx));
            let b = (
                "antseed-browse-free-cta",
                "Browse free offers",
                Btn::Primary,
                false,
            );
            let d = "Filter offers in Network or browse free peer offers.";
            rows.push(action_row("No Offer Selected Yet", d, b, cb, cx));
        }
        let on_back =
            cx.listener(|t, _, w, cx| t.set_antseed_sub_tab(AntseedSubTab::Network, w, cx));
        let back = act_btn(
            "antseed-back-to-network",
            "← Back to Network",
            Btn::Ghost,
            on_back,
        );
        let on_prop = cx.listener(|t, _, _, cx| {
            let d = t.antseed_nav().selected_offer.map_or_else(
                || "Default buyer loopback session".into(),
                |o| format!("Selected offer {} ({})", o.offer_id, o.model_id),
            );
            let sum = format!("cloak_antseed_propose_action (buyer_start) · {d}");
            t.stage_antseed_owner_proposal("buyer_start", "Start Antseed P2P Buyer", sum, cx);
        });
        let prop = btn(
            "antseed-propose-buyer",
            "Propose Buyer Start…",
            Btn::Primary,
            dis,
            on_prop,
        );
        let nd = "Returning to Network preserves your filter, sort, and query.";
        rows.push(row_sub(
            "Buyer Navigation & Owner Approval",
            nd,
            btn_pair(back, prop),
            cx,
        ));
        grouped_rows("antseed-use-group", rows, cx).into_any_element()
    }

    fn render_antseed_network_tab(
        &self,
        s: &AppSession,
        nav: &AntseedProjectNav,
        cx: &mut Cx,
    ) -> AnyElement {
        let mkt = self.read_only_antseed_offers(s, nav, cx);
        let qt = nav.network_query.trim();
        let q = pick(qt.is_empty(), "(none)", qt);
        let fo = &[(false, "All offers"), (true, "Browse free offers")];
        let set_f = |t: &mut Self, f, cx: &mut Cx| {
            t.antseed_nav_mut().free_only = f;
            cx.notify();
        };
        let set_s = |t: &mut Self, v, cx: &mut Cx| {
            t.antseed_nav_mut().sort = v;
            cx.notify();
        };
        let flt = self.p_strip("antseed-net-filter", fo, nav.free_only, set_f, cx);
        let srt = self.p_strip(
            "antseed-net-sort",
            AntseedOfferSort::ITEMS,
            nav.sort,
            set_s,
            cx,
        );
        let fl = pick(nav.free_only, "Free offers only", "All offers");
        let n = human_plural(mkt.offers.len(), "offer", "offers");
        let sub = format!("Filter: {fl} · Query: {q} · Showing {n}");
        let mut rows = vec![row_sub(
            "Offer Filter & Sort",
            sub,
            row_wrap().child(flt).child(srt),
            cx,
        )];
        if let Some(err) = mkt.error {
            rows.push(kv_sub("Market Search Status", err, "Blocked", cx));
        } else if mkt.offers.is_empty() {
            let a = "No cached offers matched the current filter/query.";
            let b = "No cached Antseed offers yet — sync when Cloud is allowed.";
            rows.push(kv_sub(
                "Network Offers",
                pick(mkt.has_cache, a, b),
                "0 offers",
                cx,
            ));
        } else {
            for (ix, o) in mkt.offers.iter().enumerate() {
                let p = nav
                    .selected_offer
                    .as_ref()
                    .is_some_and(|x| x.offer_id == o.offer_id);
                let (oc, st, l) = (
                    o.clone(),
                    pick(p, Btn::Primary, Btn::Ghost),
                    pick(p, "Selected · Use", "Use offer"),
                );
                let det = format!("{} · {} · {}ms", o.provider_id, o.price_label, o.latency_ms);
                let cb =
                    cx.listener(move |t, _, _, cx| t.select_antseed_offer_for_use(oc.clone(), cx));
                let id = format!("antseed-offer-use-{ix}");
                let ttl = format!("{} · {}", o.label, o.model_id);
                rows.push(action_row(ttl, det, (id, l, st, false), cb, cx));
            }
        }
        grouped_rows("antseed-network-group", rows, cx).into_any_element()
    }

    fn render_malibu_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let (port, caps) = (
            self.host_readonly.read(cx).host.door_port,
            self.service.platform_capabilities(),
        );
        let mac_si = caps.os == "macos" && caps.arch == "aarch64";
        let top = self.local_top(0, None, cx);
        let Some(ro) = self.local.malibu.loaded() else {
            return self.local_miss(
                (0, top),
                &self.local.malibu,
                None,
                None,
                Self::load_malibu_state,
                cx,
            );
        };
        let host_s = if !mac_si {
            let (os, ar) = (caps.os, caps.arch);
            format!("Client-only on {os}/{ar}. Local MLX hosting requires macOS Apple Silicon.")
        } else {
            let (c, la) = (
                pick(ro.cli_present, "Present", "Missing"),
                pick(ro.launch_agent_present, "Installed", "Not installed"),
            );
            let (cf, mf) = (
                pick(ro.config_present, "Saved", "None"),
                pick(ro.install_manifest_present, "Present", "None"),
            );
            format!("CLI: {c} · LaunchAgent: {la} · Config: {cf} · Manifest: {mf}")
        };
        let host_b = if !mac_si {
            "Client only"
        } else {
            pick(ro.cli_present, "Host CLI found", "Capable (not installed)")
        };
        let route_s = format!(
            "127.0.0.1:{port} -> Privacy Shield -> {} ({})",
            ro.api_base, ro.default_model
        );
        let eg_s = ro
            .egress_reason
            .clone()
            .unwrap_or_else(|| "Direct Private Cloud HTTPS allowed.".into());
        let eg_b = pick(
            ro.egress_allowed && self.is_network_allowed(s),
            "Allowed",
            "Paused",
        );
        let pb = format!("{} {}", ro.plaintext_boundary, ro.verification_boundary);
        let ab = format!("{} {}", ro.app_attest_boundary, ro.credits_notice);
        let np = human_plural(ro.proposals.len(), "proposal", "proposals");
        let rb = ("malibu-refresh-local", "Refresh Local", Btn::Ghost, false);
        let r0 = self.p_row(
            "Cloak Incognito Client Route (3-OS)",
            route_s,
            rb,
            Self::load_malibu_state,
            cx,
        );
        let mut rows = vec![
            r0,
            kv_sub("Egress Posture", eg_s, eg_b, cx),
            kv_sub("Local MLX Host Availability", host_s, host_b, cx),
            kv_sub(
                "Plaintext & Verification Boundary",
                pb,
                "Honest disclosure",
                cx,
            ),
            kv_sub("App Attest & Beta Credits", ab, np, cx),
        ];
        if let Some(obs) = &ro.last_observed_at {
            let v = ro.last_cli_version.as_deref().unwrap_or("unknown");
            let pl = ro.last_pool_status.as_deref().unwrap_or("none");
            rows.push(kv_sub(
                "Last Host Observation",
                format!("CLI {v} · Pool {pl}"),
                obs.clone(),
                cx,
            ));
        }
        top.child(grouped_rows("malibu-route-group", rows, cx))
    }

    fn render_taskmarket_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let (sel, online) = (self.selected_row(cx), self.is_network_allowed(s));
        let net_sum = TASKMARKET_NETWORKS
            .iter()
            .filter(|n| !n.is_testnet)
            .map(|n| format!("{} ({} · {})", n.display_name, n.chain_id, n.token_symbol))
            .collect::<Vec<_>>()
            .join(", ");
        let draft_s = self.tm.last_isolated_draft.as_ref().map_or_else(
            || "Select a clean task to open an isolated Local Chat thread.".into(),
            |d| {
                format!(
                    "Last handoff: {} (return {}) · {}",
                    d.task_id,
                    d.return_tab,
                    end_truncate(&d.prompt_body, 52)
                )
            },
        );
        let hl_n = self.tm.highlighted_rows.len();
        let hl_s = if hl_n == 0 {
            "Not loaded yet — click Load Highlighted or Refresh when Cloud is allowed.".into()
        } else {
            let p = human_plural(hl_n, "highlighted listing", "highlighted listings");
            format!("{p} loaded via highlighted_tasks.")
        };
        let hl_b = (
            "tm-load-highlighted-btn",
            pick(self.refresh_busy, "Loading…", "Load Highlighted"),
            Btn::Ghost,
            self.refresh_busy || !online || s.locked,
        );
        let specs = format!("{} specs", TASKMARKET_NETWORKS.len());
        let r0 = kv_sub("Registered Mainnets (cloak-core)", net_sum, specs, cx);
        let r1 = self.p_row(
            "Highlighted Taskmarket Listings",
            hl_s,
            hl_b,
            Self::load_highlighted_tasks,
            cx,
        );
        let mut rows = vec![r0, r1];
        for (ix, hl) in self.tm.highlighted_rows.iter().enumerate() {
            let (h1, h2) = (hl.clone(), hl.clone());
            let val = hl.formatted_value().unwrap_or_else(|| "Open".into());
            let sub = format!("{val} · {}", end_truncate(&hl.subtitle, 56));
            let on_i = cx.listener(move |t, _, w, cx| {
                t.open_taskmarket_row(h1.clone(), TaskDetailIntent::Inspect, w, cx)
            });
            let mut acts = row_wrap().child(act_btn(
                format!("tm-hl-select-{ix}"),
                "Inspect",
                Btn::Ghost,
                on_i,
            ));
            if !hl.flagged_untrusted {
                let on_c = cx.listener(move |t, _, w, cx| {
                    t.open_taskmarket_row(h2.clone(), TaskDetailIntent::IsolatedChat, w, cx)
                });
                acts = acts.child(act_btn(
                    format!("tm-hl-chat-{ix}"),
                    "Isolated Chat",
                    Btn::Primary,
                    on_c,
                ));
            }
            rows.push(row_sub(end_truncate(&hl.title, 48), sub, acts, cx));
        }
        let d_dis = sel.as_ref().is_none_or(|r| r.flagged_untrusted);
        let d_cb = cx.listener(|t, _, w, cx| {
            if let Some(r) = t.selected_row(cx) {
                t.launch_isolated_taskmarket_draft(&r, w, cx);
            }
        });
        let db = (
            "tm-launch-isolated-draft",
            "Open Isolated Local Chat",
            Btn::Primary,
            d_dis,
        );
        let rd = "Clean-room dictionary inverted locally; metadata scrubbed before staging.";
        let rec_b = (
            "tm-reconcile-ops",
            "Inspect Reconcile",
            Btn::Ghost,
            !online || s.locked,
        );
        rows.push(action_row(
            "Isolated Local Chat Draft Launcher",
            draft_s,
            db,
            d_cb,
            cx,
        ));
        rows.push(self.p_row(
            "Holdout, De-Abstraction & Reconcile",
            rd,
            rec_b,
            Self::batch_reconcile_active_tab,
            cx,
        ));
        let ht = "Taskmarket 10x · Highlighted Listings & Isolated Local Chat";
        let hs = "Paste taskmarket.dev/tasks/<id> or search above; isolated drafts exclude personal context.";
        col()
            .child(section_header(ht, Some(hs.into()), cx))
            .when_some(self.tm.highlighted_partial_error.clone(), |el, w| {
                el.child(notice_banner(NoticeTone::SecurityOrange, w, None, cx))
            })
            .when_some(self.tm.pending_detail_retry.clone(), |el, r| {
                let t = format!("Full brief unavailable for {}", r.row.id);
                let bn = banner(NoticeTone::SecurityOrange, t, r.error, cx);
                let cb = cx.listener(|t, _, w, cx| t.retry_pending_taskmarket_detail(w, cx));
                let rb = act_btn("tm-detail-retry-btn", "Retry", Btn::Primary, cb);
                let row = h_flex()
                    .id("tm-detail-retry-banner")
                    .w_full()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .flex_wrap();
                el.child(row.child(div().flex_1().min_w_0().child(bn)).child(rb))
            })
            .child(grouped_rows("taskmarket-workflow-group", rows, cx))
    }

    fn render_poidh_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let tor = self.live_tor_proxy_uri(s.tor_available);
        let eg = evaluate_poidh_egress(
            s.security_profile,
            s.offline_session_enforced,
            self.local.poidh_via_tor,
            tor.as_deref(),
        );
        let s1 = evaluate_poidh_egress(
            s.security_profile,
            s.offline_session_enforced,
            true,
            tor.as_deref(),
        );
        let top = self.local_top(1, None, cx);
        let Some(ro) = self.local.poidh.loaded() else {
            return self.local_miss(
                (1, top),
                &self.local.poidh,
                None,
                None,
                Self::load_poidh_state,
                cx,
            );
        };
        let chains = ro
            .registry
            .iter()
            .map(|c| format!("{} ({})", c.display_name, c.chain_id))
            .collect::<Vec<_>>()
            .join(", ");
        let feed_s = match &self.local.poidh_feed {
            LiveLoadState::NotLoaded => {
                "Not fetched yet — click Fetch Live Feed when Cloud is allowed.".into()
            }
            LiveLoadState::Error { reason } => format!("Feed error: {reason}"),
            LiveLoadState::Loaded(f) => {
                let n = human_plural(f.items.len(), "v3 bounty", "v3 bounties");
                let vt = pick(f.verified_via_tor, "Yes", "Direct HTTPS");
                format!("{n} loaded ({} scanned, via Tor: {vt}).", f.total_scanned)
            }
        };
        let tor_l = pick(self.local.poidh_via_tor, "Feed: Tor", "Feed: Direct HTTPS");
        let fl = pick(self.refresh_busy, "Loading…", "Fetch Live Feed");
        let f_dis = self.refresh_busy || s.locked || !eg.allowed;
        let on_tor = |t: &mut Self, cx: &mut Cx| {
            t.local.poidh_via_tor = !t.local.poidh_via_tor;
            t.invalidate_in_flight();
            cx.notify();
        };
        let bar = wrap_bar()
            .gap_1p5()
            .child(self.p_g(
                "poidh-refresh-local",
                "Refresh Local",
                Self::load_poidh_state,
                cx,
            ))
            .child(self.p_tgl(
                "poidh-tor-toggle",
                tor_l,
                self.local.poidh_via_tor,
                on_tor,
                cx,
            ))
            .child(self.p_p("poidh-fetch-feed", fl, f_dis, Self::fetch_poidh_feed, cx))
            .child(self.p_g(
                "poidh-preflight-check",
                "Validate Link / Proof URL",
                Self::check_poidh_input,
                cx,
            ));
        let w_ok = ro.wallet.as_ref().is_some_and(|w| w.configured);
        let w_addr = ro
            .wallet
            .as_ref()
            .and_then(|w| w.wallet_address.clone())
            .unwrap_or_else(|| "Zero-write check".into());
        let pin_s = ro.pinning.as_ref().map_or_else(
            || "No pinning configuration saved.".into(),
            |x| {
                let prov = match x.provider {
                    Some(PoidhPinningProvider::PinataJwt) => "Pinata (JWT)",
                    Some(PoidhPinningProvider::LocalKubo) => "Local Kubo",
                    None => "None",
                };
                format!("Provider: {prov} · configured: {}", x.configured)
            },
        );
        let s1_s = s1.reason.clone().unwrap_or_else(|| {
            "Routing strictly through Tor SOCKS5 (zero clearnet fallback).".into()
        });
        let ops_v = format!("{} / {}", ro.ops.len(), ro.drafts.len());
        let m = [
            ("Pinned v3 Chains", format!("{}", ro.registry.len()), chains),
            ("Local Ops & Drafts", ops_v, "ops.json · drafts.json".into()),
            (
                "Dedicated Wallet",
                pick(w_ok, "Configured", "Not created").into(),
                w_addr,
            ),
        ];
        let p_ok = ro.pinning.as_ref().is_some_and(|x| x.configured);
        let kvs = [
            (
                "Live Bounty Feed",
                feed_s,
                load_badge(&self.local.poidh_feed, |f| f.items.is_empty()),
            ),
            (
                "IPFS Proof Pinning",
                pin_s,
                pick(p_ok, "Configured", "Not configured"),
            ),
            (
                "Tor Step-1 Egress Policy",
                s1_s,
                pick(s1.allowed && s1.use_tor, "Tor Ready", "Blocked"),
            ),
        ];
        top.child(metrics_rows(m, cx))
            .child(bar)
            .when_some(
                preflight_banner(self.local.poidh_note.as_ref(), cx),
                |el, b| el.child(b),
            )
            .child(kv_group("poidh-group", kvs, cx))
    }

    fn render_arkhai_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let pos = evaluate_arkhai_network_posture(
            s.security_profile,
            s.offline_session_enforced,
            s.tor_available,
        );
        let hs = format!(
            "{DEFAULT_ARKHAI_REGISTRY_URL} · Read-only snapshots separated from owner-gated lock/reclaim."
        );
        let top = self.local_top(2, Some(hs), cx);
        let Some(snap) = self.arkhai.snapshot.loaded() else {
            let bn = banner(
                NoticeTone::Neutral,
                "Arkhai SCM snapshot not loaded yet",
                "Click Load Snapshot for zero-write local inspection.",
                cx,
            );
            let kv = kv_sub(
                "Live Network Posture",
                pos.block_reason.unwrap_or(pos.summary),
                pick(pos.allowed, "Allowed", "Paused"),
                cx,
            );
            let nl = format!(
                "{} pinned contracts compiled in cloak-core; journal not read yet.",
                compiled_arkhai_contracts().len()
            );
            return self.local_miss(
                (2, top),
                &self.arkhai.snapshot,
                Some(nl),
                Some((Some(bn), vec![kv])),
                Self::load_arkhai_snapshot,
                cx,
            );
        };
        let rw = snap.contracts.iter().filter(|c| c.write_supported).count();
        let body = match self.arkhai.sub_tab {
            ArkhaiSubTab::Market => self.render_arkhai_market_tab(snap, s, cx),
            ArkhaiSubTab::Deals => self.render_arkhai_deals_tab(snap, s, cx),
            ArkhaiSubTab::Sell => self.render_arkhai_sell_tab(s, cx),
            ArkhaiSubTab::Agents => self.render_arkhai_agents_tab(snap, s, cx),
        };
        let set_lm =
            |t: &mut Self, lm, cx: &mut Cx| t.update_arkhai_config(None, Some(lm), None, cx);
        let set_net =
            |t: &mut Self, n, cx: &mut Cx| t.update_arkhai_config(Some(n), None, None, cx);
        let modes = &[(false, "Sim"), (true, "Live")];
        let bar = wrap_bar()
            .gap_1p5()
            .child(self.p_strip(
                "arkhai-subtab",
                ArkhaiSubTab::ITEMS,
                self.arkhai.sub_tab,
                Self::set_arkhai_sub_tab,
                cx,
            ))
            .child(self.p_strip("arkhai-mode", modes, snap.config.live_mode, set_lm, cx))
            .child(self.p_g(
                "arkhai-load-snapshot",
                "Refresh",
                Self::load_arkhai_snapshot,
                cx,
            ))
            .child(self.p_b(
                "arkhai-batch-reconcile",
                "Reconcile",
                Btn::Ghost,
                s.locked,
                Self::batch_reconcile_active_tab,
                cx,
            ));
        let nets = [
            (ArkhaiNetwork::EthereumMainnet, "Ethereum (1)"),
            (ArkhaiNetwork::BaseSepolia, "Base Sepolia"),
            (ArkhaiNetwork::BaseMainnet, "Base RO"),
        ];
        let inf = format!("{} in-flight tx", snap.action_graph.in_flight_tx_count);
        let m = [
            (
                "Active Escrows",
                format!("{}", snap.active_deal_count),
                format!("{} total tracked", snap.deals.len()),
            ),
            (
                "Reclaimable",
                format!("{}", snap.reclaimable_deal_count),
                inf,
            ),
            (
                "Agent Proposals",
                format!("{}", snap.pending_proposal_count),
                "PendingOwnerApproval".into(),
            ),
            (
                "Pinned Contracts",
                format!("{}", snap.contracts.len()),
                format!("{rw} write-capable"),
            ),
        ];
        let tone = pick(
            snap.config.live_mode,
            NoticeTone::SecurityOrange,
            NoticeTone::InfoBlue,
        );
        let hb = format!(
            "{} · Next: {}",
            snap.action_graph.headline, snap.action_graph.next_step
        );
        let n_strip = self.p_strip("arkhai-net", &nets, snap.config.network, set_net, cx);
        top.child(bar)
            .child(body)
            .child(metrics_rows(m, cx))
            .child(n_strip)
            .child(banner(tone, snap.honesty_notice.clone(), hb, cx))
            .when_some(snap.action_graph.blockers.first().cloned(), |el, blk| {
                let t = format!("Action Graph · {}", blk.summary);
                el.child(banner(NoticeTone::SecurityOrange, t, blk.human_action, cx))
            })
    }

    fn render_arkhai_market_tab(
        &self,
        snap: &ArkhaiSnapshot,
        s: &AppSession,
        cx: &mut Cx,
    ) -> AnyElement {
        let reg = snap
            .config
            .registry_url
            .as_deref()
            .unwrap_or("Not connected (default https://registry.arkhai.io)");
        let book_s = match &self.arkhai.orderbook {
            LiveLoadState::NotLoaded => format!("Registry: {reg} · Orderbook not fetched yet."),
            LiveLoadState::Error { reason } => format!("Orderbook error: {reason}"),
            LiveLoadState::Loaded(b) => {
                let n = human_plural(b.listings.len(), "listing", "listings");
                let (di, sc) = (b.dropped_injection_count, b.scrubbed_secret_count);
                format!(
                    "{n} from {} (dropped {}, scrubbed {}).",
                    b.registry_url,
                    human_plural(di, "injection", "injections"),
                    human_plural(sc, "secret", "secrets"),
                )
            }
        };
        let fl = pick(self.refresh_busy, "Loading…", "Fetch Live Listings");
        let f_dis = self.refresh_busy || s.locked || !snap.posture.allowed;
        let mut book_acts = row_wrap();
        if snap.config.registry_url.is_none() {
            let cb = cx.listener(|t, _, _, cx| {
                let raw = t.filter_query.trim();
                let ok = raw.starts_with("http://") || raw.starts_with("https://");
                let u = pick(ok, raw, DEFAULT_ARKHAI_REGISTRY_URL).to_owned();
                t.update_arkhai_config(None, None, Some(Some(u)), cx);
            });
            book_acts = book_acts.child(btn(
                "arkhai-save-default-registry",
                "Connect Registry",
                Btn::Ghost,
                s.locked,
                cb,
            ));
        }
        book_acts = book_acts.child(self.p_p(
            "arkhai-fetch-listings",
            fl,
            f_dis,
            Self::fetch_arkhai_live_listings,
            cx,
        ));
        let mut rows = vec![row_sub("Live SCM Orderbook", book_s, book_acts, cx)];
        if let LiveLoadState::Loaded(book) = &self.arkhai.orderbook {
            for (ix, it) in book.listings.iter().take(6).enumerate() {
                let hrs = self.arkhai.router_hours.max(1).min(it.max_hours.max(1));
                let t = format!("{} · {} × {}", it.reference, it.gpu_count, it.gpu.as_str());
                let (hv, fv) = (
                    format_usd_cents(it.hourly_vm_cents),
                    format_usd_cents(it.fees_cents),
                );
                let alk = pick(it.alkahest_supported, "Supported", "Unverified");
                let sub = format!("{hv}/h + {fv} fees · Alkahest: {alk}");
                let p = ArkhaiDealStageParams {
                    reference: it.reference.clone(),
                    gpu: it.gpu,
                    gpu_count: it.gpu_count,
                    hours: hrs,
                    hourly_vm_cents: it.hourly_vm_cents,
                    fees_cents: it.fees_cents,
                };
                rows.push(stage_row(
                    format!("arkhai-stage-listing-{ix}"),
                    t,
                    sub,
                    s.locked,
                    p,
                    cx,
                ));
            }
        }
        let vrams = &[(24u32, "24 GB"), (80, "80 GB"), (141, "141 GB")];
        let set_v = |t: &mut Self, v, cx: &mut Cx| {
            t.arkhai.router_vram_gb = v;
            t.run_arkhai_route_intent(cx);
        };
        let tgl_pw = |t: &mut Self, cx: &mut Cx| {
            t.arkhai.router_private_weights = !t.arkhai.router_private_weights;
            t.run_arkhai_route_intent(cx);
        };
        let tgl_vm = |t: &mut Self, cx: &mut Cx| {
            t.arkhai.router_dedicated_vm = !t.arkhai.router_dedicated_vm;
            t.run_arkhai_route_intent(cx);
        };
        let r_acts = row_wrap()
            .child(self.p_strip("arkhai-vram", vrams, self.arkhai.router_vram_gb, set_v, cx))
            .child(self.p_tgl(
                "arkhai-router-private",
                "Private Weights",
                self.arkhai.router_private_weights,
                tgl_pw,
                cx,
            ))
            .child(self.p_tgl(
                "arkhai-router-dedicated",
                "Dedicated VM",
                self.arkhai.router_dedicated_vm,
                tgl_vm,
                cx,
            ))
            .child(self.p_p(
                "arkhai-run-router",
                "Route Intent",
                false,
                Self::run_arkhai_route_intent,
                cx,
            ));
        let q_sub = self.arkhai.extraction.as_ref().map_or_else(
            || "Paste raw quotes in the search bar or run a local $0 sample scrub.".into(),
            |ex| {
                let n = human_plural(ex.rows.len(), "quote", "quotes");
                let inj = pick(ex.injection_flagged, "Flagged", "Clean");
                format!(
                    "{n} extracted · {} scrubbed · injection: {inj}",
                    human_plural(ex.scrubbed_count, "secret", "secrets")
                )
            },
        );
        let (pw, vm) = (
            pick(self.arkhai.router_private_weights, "On", "Off"),
            pick(self.arkhai.router_dedicated_vm, "On", "Off"),
        );
        let (vr, hr) = (self.arkhai.router_vram_gb, self.arkhai.router_hours);
        let r_sub = format!("{vr} GB VRAM · {hr} h · Private weights: {pw} · Dedicated VM: {vm}");
        let ex_cb = cx.listener(|t, _, _, cx| t.run_arkhai_extract_quotes(true, cx));
        let ex_b = (
            "arkhai-extract-quotes",
            "Scrub & Extract",
            Btn::Ghost,
            false,
        );
        rows.push(row_sub(
            "Compute Intent Router (route_compute_intent)",
            r_sub,
            r_acts,
            cx,
        ));
        rows.push(action_row(
            "Local Quote Scrub & Compare (extract_and_scrub_quotes)",
            q_sub,
            ex_b,
            ex_cb,
            cx,
        ));
        if let Some(rec) = &self.arkhai.route {
            let t = format!("Recommended: {}", rec.headline);
            rows.push(kv_sub(
                t,
                rec.rationale.clone(),
                format!("{} rails", rec.rails.len()),
                cx,
            ));
            for c in &rec.rails {
                let d = c
                    .block_reason
                    .clone()
                    .unwrap_or_else(|| format!("{} · {}", c.privacy_posture, c.summary));
                let t = format!("{}{}", c.title, pick(c.recommended, " ★", ""));
                rows.push(kv_sub(t, d, pick(c.eligible, "Eligible", "Blocked"), cx));
            }
        }
        if let Some(ex) = &self.arkhai.extraction {
            let fb = self.arkhai.router_hours.max(1);
            for (ix, q) in ex.rows.iter().enumerate() {
                let (cnt, hrs, rate, fees) = parse_canonical_arkhai_quote_line(&q.canonical_line)
                    .unwrap_or_else(|| (1, fb, (q.total_cents / u64::from(fb)).max(1), 0));
                let p = ArkhaiDealStageParams {
                    reference: q.reference.clone(),
                    gpu: q.gpu,
                    gpu_count: cnt,
                    hours: hrs,
                    hourly_vm_cents: rate,
                    fees_cents: fees,
                };
                let ttl = format!("{} · {} × {}", q.reference, cnt, q.gpu.as_str());
                let sub = end_truncate(&q.canonical_line, 72);
                rows.push(stage_row(
                    format!("arkhai-stage-quote-{ix}"),
                    ttl,
                    sub,
                    s.locked,
                    p,
                    cx,
                ));
            }
        }
        for pin in &snap.contracts {
            let ro = verify_arkhai_contract(pin.chain_id, &pin.address, false).is_ok();
            let rw = verify_arkhai_contract(pin.chain_id, &pin.address, true).is_ok();
            let b = if ro && rw {
                "Verified R/W"
            } else {
                pick(ro, "Verified RO", "Unpinned")
            };
            let t = format!("{} (chain {})", pin.name, pin.chain_id);
            let d = format!(
                "{} · {}",
                end_truncate(&pin.address, 44),
                arkhai_evidence_label(pin.evidence_state)
            );
            rows.push(kv_sub(t, d, b, cx));
        }
        grouped_rows("arkhai-market-group", rows, cx).into_any_element()
    }

    fn render_arkhai_deals_tab(
        &self,
        snap: &ArkhaiSnapshot,
        s: &AppSession,
        cx: &mut Cx,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        if snap.deals.is_empty() {
            let d = "Stage a deal from Market, Sell, or an Agent proposal to inspect ERC-7730 lock/reclaim.";
            rows.push(kv_sub("No Arkhai Escrows Tracked", d, "0 deals", cx));
        }
        let now = chrono::Utc::now();
        for (ix, deal) in snap.deals.iter().enumerate() {
            let in_fl = is_arkhai_deal_in_flight(deal);
            let unconf = deal.live_broadcast
                && deal.broadcast_status.as_deref() != Some("confirmed")
                && deal.escrow_uid.is_none();
            let has_tx = deal.approve_tx_hash.is_some()
                || deal.escrow_tx_hash.is_some()
                || deal.reclaim_tx_hash.is_some()
                || deal.escrow_uid.is_some();
            let past = chrono::DateTime::parse_from_rfc3339(&deal.terms.reclaim_deadline_utc)
                .ok()
                .is_some_and(|dl| now >= dl.with_timezone(&chrono::Utc));
            let no_uid = deal
                .escrow_uid
                .as_deref()
                .is_none_or(|u| u.trim().is_empty());
            let rec_blk = deal.live_broadcast && (!past || no_uid);
            let mut btns: Vec<AnyElement> = Vec::new();
            let mut push_b = |sfx: &str, l: &str, st: Btn, dis: bool, op: u8| {
                let d = deal.clone();
                let cb = cx.listener(move |t, _, _, cx| match op {
                    0 => t.open_arkhai_deal_drawer(&d, "arkhai.erc7730_lock.v3", cx),
                    1 => t.dismiss_arkhai_deal(&d.deal_id, cx),
                    2 => t.verify_arkhai_deal_hardware(&d.deal_id, cx),
                    3 => t.settle_arkhai_simulation_deal(&d.deal_id, cx),
                    4 => t.open_arkhai_deal_drawer(&d, "arkhai.erc7730_reclaim.v3", cx),
                    _ => t.inspect_arkhai_deal_plan(&d, cx),
                });
                btns.push(
                    btn(format!("arkhai-deal-{sfx}-{ix}"), l, st, dis, cb).into_any_element(),
                );
            };
            if deal.stage == AlkahestStage::Demand {
                push_b("lock", "Review & Lock", Btn::Primary, s.locked || in_fl, 0);
                push_b(
                    "dismiss",
                    "Dismiss",
                    Btn::Ghost,
                    s.locked || in_fl || has_tx,
                    1,
                );
            }
            if matches!(
                deal.stage,
                AlkahestStage::EscrowLocked | AlkahestStage::ArbiterCheck | AlkahestStage::Disputed
            ) {
                push_b(
                    "hw",
                    "Verify Hardware",
                    Btn::Primary,
                    s.locked || in_fl || unconf,
                    2,
                );
            }
            if deal.stage == AlkahestStage::Fulfilled && !deal.live_broadcast {
                push_b("settle", "Settle Sim", Btn::Primary, s.locked, 3);
            }
            if matches!(
                deal.stage,
                AlkahestStage::Reclaimable | AlkahestStage::Disputed
            ) {
                push_b(
                    "reclaim",
                    "Review & Reclaim",
                    Btn::Primary,
                    s.locked || in_fl || rec_blk,
                    4,
                );
            }
            push_b("plan", "Node / Funding Plan", Btn::Ghost, false, 5);
            let st = arkhai_stage_label(deal.stage);
            let amt = format_usd_cents(deal.terms.total_cents);
            let md = pick(deal.live_broadcast, "Live", "Sim");
            let dl = end_truncate(&deal.terms.reclaim_deadline_utc, 20);
            let sub = format!(
                "{st} · {amt} ({md}) · {} · deadline {dl}",
                deal.network.label()
            );
            let (rf, gc, gp, hr) = (
                &deal.terms.reference,
                deal.terms.gpu_count,
                deal.terms.gpu.as_str(),
                deal.terms.hours,
            );
            rows.push(row_sub(
                format!("{rf} · {gc} × {gp} ({hr} h)"),
                sub,
                row_wrap().children(btns),
                cx,
            ));
        }
        let c_dis = s.locked
            || snap.action_graph.in_flight_tx_count > 0
            || (snap.deals.is_empty() && snap.proposals.is_empty());
        if self.arkhai.confirming_clear_deals {
            let on_c = cx.listener(|t, _, _, cx| t.arm_clear_arkhai_deals(false, cx));
            let can = act_btn("arkhai-clear-deals-cancel", "Cancel", Btn::Ghost, on_c);
            let ok = self.p_p(
                "arkhai-clear-deals-confirm",
                "Confirm Clear",
                c_dis,
                Self::confirm_clear_arkhai_deals,
                cx,
            );
            let sub =
                "Removes local simulation deals/proposals. Blocked if any live tx is in flight.";
            rows.push(row_sub(
                "Confirm Clear Local Arkhai Journal",
                sub,
                btn_pair(can, ok),
                cx,
            ));
        } else {
            let cb = cx.listener(|t, _, _, cx| t.arm_clear_arkhai_deals(true, cx));
            let d = "Two-step confirmation required; never clears with in-flight txs.";
            let b = (
                "arkhai-clear-deals-arm",
                "Clear Local Deals",
                Btn::Ghost,
                c_dis,
            );
            rows.push(action_row("Clear Local Arkhai Journal", d, b, cb, cx));
        }
        grouped_rows("arkhai-deals-group", rows, cx).into_any_element()
    }

    fn render_arkhai_sell_tab(&self, s: &AppSession, cx: &mut Cx) -> AnyElement {
        let (gpu, hrs) = (self.arkhai.sell_gpu, self.arkhai.sell_hours.max(1));
        let rate = gpu.reference_hourly_cents_per_gpu();
        let (tot, cap_hex) = checked_escrow_total_cents(rate, u64::from(hrs), 0)
            .map(|(t, b)| (t, cloak_core::arkhai::be32_to_hex(&b)))
            .unwrap_or((0, "0x0".into()));
        let margin =
            check_bounty_compute_margin("task-margin", self.arkhai.sell_bounty_cents.max(100), tot);
        let m_sub = match &margin {
            Ok(m) => m.rationale.clone(),
            Err(e) => e.to_string(),
        };
        let m_val = match &margin {
            Ok(m) if m.within_safe_margin => format!("{}% OK", m.compute_share_pct),
            Ok(m) => format!("{}% Over 60%", m.compute_share_pct),
            Err(_) => "Invalid".into(),
        };
        let gpus = [
            (ArkhaiGpu::A100, "A100"),
            (ArkhaiGpu::H100, "H100"),
            (ArkhaiGpu::H200, "H200"),
            (ArkhaiGpu::B200, "B200"),
        ];
        let set_g = |t: &mut Self, g, cx: &mut Cx| {
            t.arkhai.sell_gpu = g;
            cx.notify();
        };
        let set_h = |t: &mut Self, h, cx: &mut Cx| {
            t.arkhai.sell_hours = h;
            cx.notify();
        };
        let set_b = |t: &mut Self, b, cx: &mut Cx| {
            t.arkhai.sell_bounty_cents = b;
            cx.notify();
        };
        let o_acts = row_wrap()
            .child(self.p_strip("arkhai-sell-gpu", &gpus, gpu, set_g, cx))
            .child(self.p_strip(
                "arkhai-sell-hrs",
                &[(2u32, "2 h"), (4, "4 h"), (8, "8 h")],
                hrs,
                set_h,
                cx,
            ));
        let b_opts = &[(2_500u64, "$25"), (4_000, "$40"), (10_000, "$100")];
        let m_acts = row_wrap()
            .child(self.p_strip(
                "arkhai-bounty",
                b_opts,
                self.arkhai.sell_bounty_cents,
                set_b,
                cx,
            ))
            .child(quiet_value(m_val, cx));
        let (rn, tn, ch) = (
            format_usd_cents(rate),
            format_usd_cents(tot),
            end_truncate(&cap_hex, 22),
        );
        let (gn, mv) = (gpu.as_str(), gpu.expected_min_vram_gb());
        let calc_s = format!("1 × {gn} ({mv} GB min VRAM) · {rn}/h · {hrs} h = {tn} (cap {ch})");
        let st_cb = cx.listener(move |t, _, _, cx| {
            let rf = format!("scm-{}-{}h", gpu.as_str().to_ascii_lowercase(), hrs);
            let p = ArkhaiDealStageParams {
                reference: rf,
                gpu,
                gpu_count: 1,
                hours: hrs,
                hourly_vm_cents: rate,
                fees_cents: 0,
            };
            t.stage_arkhai_deal(p, cx);
        });
        let sd = "Stages a Demand record with RFC 8785 Step A & Step B digests (no funds locked).";
        let sb = ("arkhai-sell-stage", "Stage Deal", Btn::Primary, s.locked);
        let rows = [
            row_sub("SCM Offer & Escrow Calculator", calc_s, o_acts, cx),
            row_sub(
                "Bounty Compute Margin Guardrail (<= 60%)",
                m_sub,
                m_acts,
                cx,
            ),
            action_row("Stage Deal From Offer Terms", sd, sb, st_cb, cx),
        ];
        grouped_rows("arkhai-sell-group", rows, cx).into_any_element()
    }

    fn render_arkhai_agents_tab(
        &self,
        snap: &ArkhaiSnapshot,
        s: &AppSession,
        cx: &mut Cx,
    ) -> AnyElement {
        let tn = human_plural(arkhai_mcp_tool_definitions().len(), "tool", "tools");
        let ts = format!(
            "{tn} defined · Callable: {}",
            snap.action_graph.available_agent_tools.join(", ")
        );
        let pend = format!("{} pending", snap.pending_proposal_count);
        let mut rows = vec![kv_sub("Arkhai MCP Tools & Action Graph", ts, pend, cx)];
        for blk in &snap.action_graph.blocked_agent_tools {
            let t = format!("Blocked Tool · {}", blk.code);
            let d = format!("{} Next: {}", blk.summary, blk.human_action);
            rows.push(kv_sub(t, d, "Gated", cx));
        }
        if snap.proposals.is_empty() {
            let d = "Agents can propose deals via cloak_arkhai_propose_deal; owner approval always required.";
            rows.push(kv_sub("No Agent Deal Proposals", d, "0 proposals", cx));
        }
        for (ix, prop) in snap.proposals.iter().enumerate() {
            let (pc, rid) = (prop.clone(), prop.proposal_id.clone());
            let mcp = pick(prop.is_remote, "Remote MCP", "Local MCP");
            let amt = format_usd_cents(prop.terms.total_cents);
            let (rat, dl) = (
                end_truncate(&prop.rationale, 48),
                end_truncate(&prop.terms.reclaim_deadline_utc, 20),
            );
            let sub = format!(
                "From {} ({mcp}) · {amt} · {rat} · deadline {dl}",
                prop.caller_label
            );
            let right = if prop.status == ArkhaiProposalStatus::PendingOwnerApproval {
                let on_a = cx.listener(move |t, _, _, cx| t.open_arkhai_proposal_drawer(&pc, cx));
                let on_r = cx.listener(move |t, _, _, cx| t.reject_arkhai_proposal(&rid, cx));
                let b1 = btn(
                    format!("arkhai-prop-review-{ix}"),
                    "Review & Approve",
                    Btn::Primary,
                    s.locked,
                    on_a,
                );
                let b2 = btn(
                    format!("arkhai-prop-reject-{ix}"),
                    "Reject",
                    Btn::Ghost,
                    s.locked,
                    on_r,
                );
                btn_pair(b1, b2).into_any_element()
            } else {
                let st = match prop.status {
                    ArkhaiProposalStatus::Approved => "Approved",
                    ArkhaiProposalStatus::Rejected => "Rejected",
                    ArkhaiProposalStatus::PendingOwnerApproval => "Pending",
                };
                quiet_value(st, cx).into_any_element()
            };
            let (rf, gc, gp, hr) = (
                &prop.terms.reference,
                prop.terms.gpu_count,
                prop.terms.gpu.as_str(),
                prop.terms.hours,
            );
            rows.push(row_sub(
                format!("{rf} · {gc} × {gp} ({hr} h)"),
                sub,
                right,
                cx,
            ));
        }
        grouped_rows("arkhai-agents-group", rows, cx).into_any_element()
    }

    fn render_bio_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let gate = self.evaluate_bio_gate(s);
        let sci_s = gate.reason.unwrap_or_else(|| {
            let n = COMPILED_SCIENCE_CONTRACTS.len();
            format!("{n} compiled read-only contracts verified in cloak-core.")
        });
        let badge = if gate.allowed {
            pick(gate.via_tor, "Allowed (Tor)", "Research Allowed")
        } else {
            "Local Only"
        };
        let warn = format!("{LEGAL_OWNERSHIP_WARNING} Unscanned files stay Local Confidential.");
        let top = col()
            .child(banner(
                NoticeTone::SecurityOrange,
                RIGHTS_INTERPRETATION_NOT_COMPUTED,
                warn,
                cx,
            ))
            .child(self.render_bio_molecule_viewer(s, cx));
        let Some(ro) = self.local.bio.loaded() else {
            let pre_kv = kv_sub("Science Network Gate", sci_s, badge, cx);
            let n = notebook_template_catalog().len();
            let nl = format!(
                "Inspect local notebooks, identities, ops, and {n} templates (zero writes)."
            );
            return self.local_miss(
                (3, top),
                &self.local.bio,
                Some(nl),
                Some((None, vec![pre_kv])),
                Self::load_bio_state,
                cx,
            );
        };
        let ids: Vec<&str> = ro
            .identities
            .iter()
            .filter(|i| i.configured)
            .map(|i| i.label.as_str())
            .collect();
        let (lc, dc, cc) = (
            ro.local_labs_count,
            ro.openlabs_drafts_count,
            ro.cached_research_count,
        );
        let ws_s = format!(
            "{sci_s} · {}, {}, {cc} cached research.",
            human_plural(lc, "local lab", "local labs"),
            human_plural(dc, "draft", "drafts"),
        );
        let hub = pick(ro.hub_config.configured, "Yes", "No (offline local-first)");
        let nb_s =
            format!("marimo {PINNED_MARIMO_VERSION} (Python {PINNED_PYTHON_VERSION}) · Hub: {hub}");
        let rb = ("bio-refresh-local", "Refresh Local", Btn::Ghost, false);
        let r0 = self.p_row(
            "Science Network Gate & Local Workspace",
            ws_s,
            rb,
            Self::load_bio_state,
            cx,
        );
        let nb_n = human_plural(ro.notebooks.len(), "notebook", "notebooks");
        let id_n = format!("{}/{} ready", ids.len(), ro.identities.len());
        let mut rows = vec![
            r0,
            kv_sub("Local Notebooks & marimoHub", nb_s, nb_n, cx),
            kv_sub("Isolated Science Identities", ids.join(", "), id_n, cx),
        ];
        if let Some(p) = &self.local.bio_preview {
            let ex = end_truncate(&p.source_excerpt, 72);
            let ps = format!(
                "{} · {} · {} · {ex}",
                human_plural(p.cell_count, "cell", "cells"),
                human_plural(p.byte_len, "byte", "bytes"),
                p.wasm_note
            );
            let pt = format!("Template Preview (In-Memory) · {}", p.title);
            rows.push(kv_sub(
                pt,
                ps,
                pick(p.wasm_compatible, "WASM OK", "Native Py"),
                cx,
            ));
        }
        for tpl in notebook_template_catalog() {
            if let Some(kind) = NotebookTemplateKind::parse(&tpl.id) {
                let on_p = cx.listener(move |t, _, _, cx| t.preview_bio_template(kind, cx));
                let on_s = cx.listener(move |t, _, _, cx| t.stage_bio_template_notebook(kind, cx));
                let b1 = act_btn(
                    format!("bio-preview-tpl-{}", tpl.id),
                    "Preview",
                    Btn::Ghost,
                    on_p,
                );
                let b2 = btn(
                    format!("bio-stage-tpl-{}", tpl.id),
                    "Stage Notebook",
                    Btn::Primary,
                    s.locked,
                    on_s,
                );
                let sub = end_truncate(&tpl.subtitle, 80);
                rows.push(row_sub(tpl.title.clone(), sub, btn_pair(b1, b2), cx));
            }
        }
        top.child(grouped_rows("bio-molecule-group", rows, cx))
    }

    fn render_pearl_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let top = self.local_top(4, None, cx);
        let Some(ro) = self.local.pearl.loaded() else {
            return self.local_miss(
                (4, top),
                &self.local.pearl,
                None,
                None,
                Self::load_pearl_state,
                cx,
            );
        };
        let prof = &ro.persisted.profile;
        let ep = match prof.residency {
            PearlResidency::Global => PEARL_GLOBAL_BASE_URL.into(),
            PearlResidency::EnterpriseEu => PEARL_EU_BASE_URL.into(),
            PearlResidency::EnterpriseCustom => prof
                .custom_base_url
                .clone()
                .unwrap_or_else(|| "Custom HTTPS not configured".into()),
        };
        let models = ro
            .persisted
            .cached_catalog
            .as_ref()
            .map_or(0, |c| c.models.len());
        let rcpts = ro.persisted.recent_receipts.len();
        let res_o = [
            (PearlResidency::Global, PearlResidency::Global.label()),
            (
                PearlResidency::EnterpriseEu,
                PearlResidency::EnterpriseEu.label(),
            ),
            (
                PearlResidency::EnterpriseCustom,
                PearlResidency::EnterpriseCustom.label(),
            ),
        ];
        let tor_l = pick(prof.via_tor, "Route: Tor", "Route: Direct HTTPS");
        let zp = "$0 Local Egress Preview";
        let mut bar = wrap_bar()
            .gap_1p5()
            .child(self.p_g(
                "pearl-refresh-local",
                "Refresh Local",
                Self::load_pearl_state,
                cx,
            ))
            .child(self.p_strip(
                "pearl-res",
                &res_o,
                prof.residency,
                Self::set_pearl_residency,
                cx,
            ))
            .child(self.p_tgl(
                "pearl-tor-toggle",
                tor_l,
                prof.via_tor,
                Self::toggle_pearl_via_tor,
                cx,
            ))
            .child(self.p_p(
                "pearl-zero-egress-preview",
                zp,
                false,
                Self::run_pearl_zero_dollar_egress_preview,
                cx,
            ));
        #[cfg(any(debug_assertions, feature = "fixture-pilot"))]
        {
            let cb = cx.listener(|t, _, _, cx| t.record_pearl_preview_usage(250_000, cx));
            bar = bar.child(btn(
                "pearl-add-preview-usage",
                "+$0.25 Durable Receipt",
                Btn::Ghost,
                s.locked,
                cb,
            ));
        }
        let clr_l = "Clear UI Receipts (Keeps Spend)";
        bar = bar.child(self.p_b(
            "pearl-clear-ui-receipts",
            clr_l,
            Btn::Ghost,
            s.locked || rcpts == 0,
            Self::clear_pearl_ui_receipts,
            cx,
        ));
        let agents: Vec<AnyElement> = PEARL_FLAGSHIP_AGENTS
            .iter()
            .map(
                |&(id, lbl, det)| match ro.detected_tools.iter().find(|t| t.id == id) {
                    Some(t) => kv_sub(
                        lbl,
                        format!("{det} · {}", t.path),
                        pick(t.wired, "Wired", "Installed"),
                        cx,
                    ),
                    None => kv_sub(lbl, det, "Not detected", cx),
                },
            )
            .collect();
        let tone = pick(
            ro.blocker_count == 0,
            NoticeTone::InfoBlue,
            NoticeTone::Neutral,
        );
        let rh = format!(
            "Readiness ({}): {}",
            ro.readiness_state, ro.readiness_summary
        );
        let rn =
            (!ro.readiness_next_step.is_empty()).then(|| ro.readiness_next_step.clone().into());
        let cap = format_usd_micros(prof.daily_spend_cap_micro_usd);
        let sp_s = format!(
            "{} · Cap {cap} · {} settled turns",
            ro.spend.utc_day, ro.spend.daily_spend.settled_turns
        );
        let k_s = pick(ro.has_api_key, "API key stored", "No API key");
        let f_s = pick(ro.state_file_exists, "pearl_state.json", "Defaults only");
        let sp_v = format_usd_micros(ro.spend.effective_today_micro_usd);
        let m = [
            ("UTC Daily Spend", sp_v, sp_s),
            (
                "Displayed Receipts",
                format!("{rcpts}"),
                format!(
                    "{k_s} · {f_s} · {}",
                    human_plural(models, "model", "models")
                ),
            ),
            ("Residency", prof.residency.label().into(), ep),
        ];
        top.child(notice_banner(tone, rh, rn, cx))
            .child(metrics_rows(m, cx))
            .child(bar)
            .child(grouped_rows("pearl-agents-group", agents, cx))
    }

    fn render_imd_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let top = self.local_top(5, None, cx);
        let Some(ro) = self.local.imd.loaded() else {
            return self.local_miss(
                (5, top),
                &self.local.imd,
                None,
                None,
                Self::load_imd_state,
                cx,
            );
        };
        let pend = ro
            .proposals
            .iter()
            .filter(|p| !p.state.is_terminal())
            .count();
        let live_s = match &self.local.imd_live {
            LiveLoadState::NotLoaded => {
                "Not fetched this session — click Fetch Workers when network is allowed.".into()
            }
            LiveLoadState::Error { reason } => format!("Fetch error: {reason}"),
            LiveLoadState::Loaded(r) => {
                let c = pick(r.from_cache, "Yes", "Live");
                format!("{} (as of {} · cache: {c})", r.summary, r.as_of)
            }
        };
        let f_dis = self.refresh_busy || s.locked || ro.capabilities.blocked_reason.is_some();
        let fl = pick(self.refresh_busy, "Loading…", "Fetch Workers");
        let tor_l = pick(self.local.imd_via_tor, "IMD: Tor", "IMD: Direct HTTPS");
        let on_tor = |t: &mut Self, cx: &mut Cx| {
            t.local.imd_via_tor = !t.local.imd_via_tor;
            t.invalidate_in_flight();
            t.load_imd_state(cx);
        };
        let on_f = cx.listener(|t, _, _, cx| t.fetch_imd_public_route(ImdRoute::Workers, cx));
        let bar = wrap_bar()
            .gap_1p5()
            .child(self.p_g(
                "imd-refresh-local",
                "Refresh Local",
                Self::load_imd_state,
                cx,
            ))
            .child(self.p_tgl("imd-tor-toggle", tor_l, self.local.imd_via_tor, on_tor, cx))
            .child(btn("imd-fetch-workers", fl, Btn::Primary, f_dis, on_f))
            .child(self.p_g(
                "imd-check-disclosure",
                "Check Draft Disclosure",
                Self::check_imd_draft_disclosure,
                cx,
            ));
        let cap_s = ro
            .capabilities
            .blocked_reason
            .clone()
            .unwrap_or_else(|| ro.capabilities.summary.clone());
        let (rl, al) = (
            ro.journal.policy.rules.len(),
            ro.journal.policy.allowed_recipients.len(),
        );
        let pol_s = format!("{rl} token cap rule(s) · {al} allowed recipient(s)");
        let w_sub = pick(
            ro.wallet_seal_present,
            "Wallet seal present",
            "No local wallet",
        );
        let op_v = format!("{} / {}", ro.journal.entries.len(), pend);
        let m = [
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
            ("Orders & Proposals", op_v, w_sub.into()),
        ];
        let kvs = [
            (
                "Network & Capability Gate",
                cap_s,
                pick(ro.capabilities.public_reads_allowed, "Ready", "Paused"),
            ),
            (
                "Live Swarm Readout",
                live_s,
                load_badge(&self.local.imd_live, |_| false),
            ),
            (
                "Dedicated IMD Wallet & Permit2 Policy",
                pol_s,
                pick(ro.wallet_seal_present, "Wallet Sealed", "Read-Only"),
            ),
        ];
        top.child(metrics_rows(m, cx))
            .child(bar)
            .when_some(
                preflight_banner(self.local.imd_note.as_ref(), cx),
                |el, b| el.child(b),
            )
            .child(kv_group("imd-group", kvs, cx))
    }

    fn render_visa_panel(&self, s: &AppSession, cx: &mut Cx) -> impl IntoElement {
        let scope = "Drafts stay on this device. Submissions and purchases are unavailable.";
        let panel = col().child(section_header("Visa drafts", Some(scope.into()), cx));
        if s.locked || self.break_ui_mode(cx) != BreakUiMode::Normal {
            let reason = pick(s.locked, "Unlock to see drafts.", "Exit preview to edit.");
            return panel.child(notice_banner(NoticeTone::Neutral, reason, None, cx));
        }
        panel.child(VisaDraftRows(cx.entity()))
    }

    fn run_visa_local(&mut self, editor: &Entity<VisaEditor>, command: Command, cx: &mut Cx) {
        if self.refresh_busy {
            return;
        }
        let (text, draft, slot) = editor.update(cx, |e, cx| {
            e.note = None;
            let text = e.input.read(cx).value().to_string();
            (text, e.saved.clone(), e.slot.clone())
        });
        let editor = editor.downgrade();
        let service = self.service.clone();
        let generation = self.session.read(cx).service_generation;
        let started = spawn_guarded(
            self,
            cx,
            &self.service,
            (&slot, None),
            |this, cx| {
                if !this.is_visible
                    || this.active_tab != WorkTabId::Visa
                    || this.break_ui_mode(cx) != BreakUiMode::Normal
                {
                    return None;
                }
                let generation = this.fetch_token.generation;
                GuardToken::from_session(this.session.read(cx), generation, Some("visa"), false)
            },
            async move { visa_local_action(&service, generation, command, draft, text).await },
            move |this, result, cx| {
                this.refresh_busy = false;
                let mut result = match result {
                    Ok(result) => result,
                    Err(e) => return this.fail(e, cx),
                };
                this.visa_active_tempo_tasks = result.active;
                let _ = editor.update(cx, |e, cx| {
                    if command == Command::State {
                        e.choices = result.drafts.into_values().collect();
                    } else {
                        e.saved = result.drafts.pop_first().map(|(_, d)| d);
                        e.choices.clear();
                    }
                    e.note = Some(result.message);
                    cx.notify();
                });
                cx.notify();
            },
        );
        self.refresh_busy = started;
        self.error_notice = None;
        cx.notify();
    }
}

struct VisaEditor {
    input: Entity<TextareaState>,
    saved: Option<VisaDraft>,
    choices: Vec<VisaDraft>,
    note: Option<String>,
    slot: AbortSlot,
}

// Window-owned inputs disappear with the panel on lock, preview, or navigation.
#[derive(IntoElement)]
struct VisaDraftRows(Entity<WorkWorkbenchView>);

impl RenderOnce for VisaDraftRows {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let work = self.0.read(cx);
        let busy = work.refresh_busy;
        let key = format!("visa-draft-{}", work.session.read(cx).service_generation);
        let count = work.visa_active_tempo_tasks.len();
        let read_only = work.service.has_external_readonly_host();
        let editor = window.use_keyed_state(key, cx, |w, cx: &mut Context<VisaEditor>| {
            let input = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .rows(4)
                    .soft_wrap(true)
                    .placeholder("Write a local draft…")
            });
            cx.subscribe(&input, |e, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    e.note = None;
                    cx.notify();
                }
            })
            .detach();
            VisaEditor {
                input,
                saved: None,
                choices: vec![],
                note: None,
                slot: AbortSlot::default(),
            }
        });
        let e = editor.read(cx);
        let text = e.input.read(cx).value();
        let saved = e.saved.as_ref();
        let dirty = saved.map_or(!text.is_empty(), |d| d.text.as_str() != &*text);
        let files = saved.map_or(&[][..], |d| d.files.as_slice());
        let mut rows = Vec::new();
        if count > 0 {
            let tempo = human_plural(count, "reserved task", "reserved tasks");
            rows.push(kv_sub("Tempo", "Existing Visa submissions", tempo, cx));
        }
        if files.is_empty() {
            rows.push(
                Textarea::new(&e.input)
                    .h(px(112.))
                    .disabled(busy || read_only)
                    .into_any_element(),
            );
        }
        for file in files {
            let name = file["name"].as_str().unwrap_or("Saved file").to_owned();
            rows.push(kv_sub(name, "Saved attachment", "Read only", cx));
        }
        let no_save = read_only || !dirty || text.trim().is_empty() || !files.is_empty();
        let no_review = dirty || saved.is_none();
        let actions = [
            ("visa-save", "Save draft", Command::Save, no_save),
            ("visa-review", "Review", Command::Review, no_review),
            ("visa-reopen", "Saved drafts", Command::State, dirty),
        ];
        let buttons = row_wrap().children(actions.map(|(id, label, command, disabled)| {
            let (work, editor) = (self.0.clone(), editor.clone());
            let style = pick(command == Command::Save, Btn::Primary, Btn::Ghost);
            btn(id, label, style, busy || disabled, move |_, _, cx| {
                work.update(cx, |w, cx| w.run_visa_local(&editor, command, cx))
            })
        }));
        let name = saved.map_or("New draft".to_owned(), |d| {
            format!("{} · Version {}", d.task.title, d.revision)
        });
        let idle = pick(read_only, "Read-only workspace", "Nothing is sent to Visa.");
        let note = e.note.as_deref().unwrap_or(pick(busy, "Checking…", idle));
        let open = |draft: Option<VisaDraft>| {
            let editor = editor.clone();
            move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                editor.update(cx, |e, cx| {
                    if !dirty {
                        let text = draft.as_ref().map(|d| d.text.clone()).unwrap_or_default();
                        e.input.update(cx, |input, cx| input.set_value(text, w, cx));
                    }
                    e.saved = draft.clone();
                    e.choices.clear();
                    e.note = None;
                    cx.notify();
                })
            }
        };
        let buttons = buttons.when(saved.is_some() && !read_only, |buttons| {
            let label = pick(dirty, "Edit as copy", "New draft");
            buttons.child(btn("visa-new", label, Btn::Ghost, busy, open(None)))
        });
        rows.push(row_sub(name, note.to_owned(), buttons, cx));
        for (i, draft) in e.choices.iter().enumerate() {
            rows.push(action_row(
                end_truncate(&draft.task.title, 60),
                format!("Version {}", draft.revision),
                (("visa-open", i), "Reopen", Btn::Ghost, busy || dirty),
                open(Some(draft.clone())),
                cx,
            ));
        }
        grouped_rows("visa-runtime-group", rows, cx)
    }
}
