//! Work -> Yukon Research Workbench panel (`Challenges`, `Runs`, `Submissions`, `Settings`).
//!
//! Strictly separates:
//! 1. **Discovery** (`Challenges`): read-only public catalog, history receipts, real GPUI
//!    Frontier progression & Pareto trade-off charts from `rank_leaderboard`, and offline cache.
//! 2. **Supervised Local Execution & Prep** (`Runs`): owner-only local research ledger, isolated
//!    Local Chat brief handoff, and hardened `O_NOFOLLOW` checkout inspection + candidate freeze.
//! 3. **Submission Review** (`Submissions`): trace-capture privacy preflight, Privacy Shield scan,
//!    explicit owner confirmation + `ApprovalBindingV3` local approval, and at-most-once reconcile.
//!
//! Per-window state lives in a GPUI `Global` (`YukonUiGlobal`) with `cx.on_window_closed` eviction
//! so selected track & sub-tab persist across Work tab and sphere switches without touching
//! `work/state.rs`.

use super::schema::WorkTabId;
use super::state::WorkWorkbenchView;
use crate::state::{AppSession, CloakSphere};
use crate::workspace::WorkspaceWindow;
use chrono::{DateTime, Duration, Utc};
use cloak_core::security_profile::SecurityProfile;
#[cfg(unix)]
use cloak_core::storage::reject_symlink_path;
#[cfg(unix)]
use cloak_core::tor::default_tor_unix_socket_path;
use cloak_desktop_service::DesktopService;
use cloak_desktop_service::domains::yukon::{
    ActiveYukonFetch, YukonCheckoutInspectReply, YukonCheckoutInspectRequest, YukonFetchEvent,
    YukonFetchKind, YukonFrontierPoint, YukonLeaderboard, YukonLedgerEntry, YukonLoadState,
    YukonOfflineCache, YukonOpPhase, YukonParetoPoint, YukonPreflightFile, YukonPreflightReply,
    YukonPreflightRequest, YukonProposeSubmissionInput, YukonReceipt, YukonReply,
    YukonStageCandidateInput, YukonSubmissionOp, YukonTracePolicyVerdict, YukonTrack,
    classify_yukon_load_state, decode_and_ingest_catalog_bytes, decode_and_ingest_history_bytes,
    ingest_catalog_into_cache, ingest_history_into_cache,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, act_btn, action_group, action_row,
    adaptive_row, btn, capped_input, card_box, choice_btn, choice_strip, col, empty_state_card,
    end_truncate, format_bytes, human_plural, kv_sub, metrics_rows, notice_banner, pick,
    privacy_pill, quiet_value, section_header, status_pill, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum YukonSubTab {
    #[default]
    Challenges,
    Runs,
    Submissions,
    Settings,
}

impl YukonSubTab {
    const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::Challenges, "Challenges"),
        (Self::Runs, "Runs"),
        (Self::Submissions, "Submissions"),
        (Self::Settings, "Settings"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum YukonTrackFilter {
    #[default]
    All,
    Open,
    Crypto,
}

impl YukonTrackFilter {
    const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::All, "All"),
        (Self::Open, "Open"),
        (Self::Crypto, "Crypto"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum YukonLedgerLens {
    #[default]
    Profiler,
    Transfer,
    Systems,
    Contrarian,
}

impl YukonLedgerLens {
    const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::Profiler, "Profiler"),
        (Self::Transfer, "Transfer"),
        (Self::Systems, "Systems"),
        (Self::Contrarian, "Contrarian"),
    ];

    const fn wire(self) -> &'static str {
        match self {
            Self::Profiler => "profiler",
            Self::Transfer => "transfer",
            Self::Systems => "systems",
            Self::Contrarian => "contrarian",
        }
    }
}

#[derive(Default)]
struct YukonUiGlobal {
    windows: BTreeMap<String, Entity<YukonPanelView>>,
}

impl Global for YukonUiGlobal {}

struct YukonPanelInputs {
    track_search: Entity<InputState>,
    checkout_dir: Entity<InputState>,
    editable_paths: Entity<InputState>,
    ledger_hypothesis: Entity<InputState>,
    ledger_target: Entity<InputState>,
    ledger_baseline: Entity<InputState>,
    ledger_trials: Entity<InputState>,
    proposal_model: Entity<InputState>,
    proposal_harness: Entity<InputState>,
    proposal_note: Entity<InputState>,
    trace_version: Entity<InputState>,
    trace_json: Entity<InputState>,
}

pub(crate) struct YukonPanelView {
    window_id: String,
    service: DesktopService,
    session: Entity<AppSession>,
    workspace: WeakEntity<WorkspaceWindow>,
    work_view: WeakEntity<WorkWorkbenchView>,
    active_sub_tab: YukonSubTab,
    track_filter: YukonTrackFilter,
    selected_track_id: Option<Uuid>,
    selected_receipt_id: Option<Uuid>,
    cache: YukonOfflineCache,
    ledger: Vec<YukonLedgerEntry>,
    ops: Vec<YukonSubmissionOp>,
    load_state: YukonLoadState,
    live_synced_at: Option<String>,
    via_tor: bool,
    rate_limited_until: Option<DateTime<Utc>>,
    fetch_gen: u64,
    browse_gen: u64,
    active_fetch: Option<ActiveYukonFetch>,
    busy_label: Option<String>,
    notice: Option<String>,
    error: Option<String>,
    partial_warning: Option<String>,
    ledger_lens: YukonLedgerLens,
    checkout_arm: bool,
    last_inspection: Option<YukonCheckoutInspectReply>,
    last_preflight: Option<YukonPreflightReply>,
    trace_verdict: Option<YukonTracePolicyVerdict>,
    owner_confirmed_ops: BTreeSet<Uuid>,
    confirm_clear_armed: bool,
    last_policy_epoch: u64,
    last_service_generation: u64,
    last_profile: SecurityProfile,
    last_offline: bool,
    last_locked: bool,
    last_tor_available: bool,
    is_visible: bool,
    inputs: Option<YukonPanelInputs>,
    bound_window_id: Option<WindowId>,
    _subscriptions: Vec<Subscription>,
}

impl Drop for YukonPanelView {
    fn drop(&mut self) {
        self.cancel_active_fetch();
    }
}

struct YukonViewDataset {
    tracks: Vec<YukonTrack>,
    selected: Option<YukonTrack>,
    submissions: Vec<YukonReceipt>,
    leaderboard: Option<YukonLeaderboard>,
    load_state: YukonLoadState,
}

impl YukonPanelView {
    fn new(
        window_id: String,
        service: DesktopService,
        session: Entity<AppSession>,
        workspace: WeakEntity<WorkspaceWindow>,
        work_view: WeakEntity<WorkWorkbenchView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = session.read(cx).clone();
        // Strictly side-effect-free disk read on mount (creates 0 files/dirs on blank profiles).
        let offline_state = service.yukon_load_offline_state(None);
        let default_track = offline_state.cache.tracks.first().map(|t| t.id);
        let load_state = classify_yukon_load_state(
            &offline_state.cache,
            default_track,
            offline_state.error.as_deref(),
            None,
        );

        let sess_sub = cx.observe(&session, |this, s, cx| {
            let next = s.read(cx).clone();
            if this.sync_session_posture(&next) {
                cx.notify();
            }
        });
        let mut subs = vec![sess_sub];
        if let Some(ws) = workspace.upgrade() {
            let ws_sub = cx.observe(&ws, |this, _, cx| {
                let now_vis = this.compute_visibility(cx);
                this.on_visibility_changed(now_vis, cx);
            });
            subs.push(ws_sub);
        }
        if let Some(wb) = work_view.upgrade() {
            let wb_sub = cx.observe(&wb, |this, _, cx| {
                let now_vis = this.compute_visibility(cx);
                this.on_visibility_changed(now_vis, cx);
            });
            subs.push(wb_sub);
        }

        Self {
            window_id,
            service,
            session,
            workspace,
            work_view,
            active_sub_tab: YukonSubTab::Challenges,
            track_filter: YukonTrackFilter::All,
            selected_track_id: default_track,
            selected_receipt_id: None,
            cache: offline_state.cache,
            ledger: offline_state.ledger,
            ops: offline_state.ops,
            load_state,
            live_synced_at: None,
            via_tor: false,
            rate_limited_until: None,
            fetch_gen: 1,
            browse_gen: 1,
            active_fetch: None,
            busy_label: None,
            notice: None,
            error: offline_state.error,
            partial_warning: None,
            ledger_lens: YukonLedgerLens::Profiler,
            checkout_arm: true,
            last_inspection: None,
            last_preflight: None,
            trace_verdict: None,
            owner_confirmed_ops: BTreeSet::new(),
            confirm_clear_armed: false,
            last_policy_epoch: snap.policy_epoch,
            last_service_generation: snap.service_generation,
            last_profile: snap.security_profile,
            last_offline: snap.offline_session_enforced,
            last_locked: snap.locked,
            last_tor_available: snap.tor_available,
            is_visible: true,
            inputs: None,
            bound_window_id: None,
            _subscriptions: subs,
        }
    }

    fn compute_visibility(&self, cx: &App) -> bool {
        let sphere_vis = self.workspace.upgrade().is_none_or(|ws| {
            let wref = ws.read(cx);
            wref.active_sphere == CloakSphere::Work && !wref.help_open
        });
        let tab_vis = self.work_view.upgrade().is_none_or(|wb| {
            let wref = wb.read(cx);
            wref.active_tab == WorkTabId::Yukon && wref.is_visible
        });
        sphere_vis && tab_vis
    }

    fn break_ui_mode(&self, cx: &App) -> BreakUiMode {
        cloak_ui_kit::break_ui_mode_for(&self.window_id, cx)
    }

    fn on_break_ui_mode_changed(&mut self, mode: BreakUiMode, cx: &mut Context<Self>) {
        if mode != BreakUiMode::Normal {
            self.cancel_active_fetch();
        }
        cx.notify();
    }

    fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live_win_id = window.window_handle().window_id();
        if self.inputs.is_none() {
            let mk =
                |ph: &'static str, init: &'static str, max: usize, w: &mut Window, cx: &mut App| {
                    cx.new(|cx| {
                        let mut st = capped_input(w, cx, ph, max);
                        if !init.is_empty() {
                            st.set_value(init.to_owned(), w, cx);
                        }
                        st
                    })
                };
            let track_search = mk(
                "Filter Yukon tracks by title, ID, or rule...",
                "",
                256,
                window,
                cx,
            );
            let search_sub = cx.subscribe(&track_search, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });
            self._subscriptions.push(search_sub);
            self.inputs = Some(YukonPanelInputs {
                track_search,
                checkout_dir: mk(
                    "Choose a local Yukon checkout directory…",
                    "",
                    4_096,
                    window,
                    cx,
                ),
                editable_paths: mk(
                    "Optional comma-separated editablePaths (blank = labinius.fast pinned scope)",
                    "",
                    2_048,
                    window,
                    cx,
                ),
                ledger_hypothesis: mk(
                    "Hypothesis (e.g. Unroll inner GF(2^128) loop with NEON pmull)",
                    "",
                    1_024,
                    window,
                    cx,
                ),
                ledger_target: mk(
                    "Target file (e.g. solution-arm/src/lib.rs)",
                    "",
                    512,
                    window,
                    cx,
                ),
                ledger_baseline: mk(
                    "Baseline ms (unverified local estimate)",
                    "",
                    64,
                    window,
                    cx,
                ),
                ledger_trials: mk(
                    "Optional comma-separated local trial ms (e.g. 1.91, 1.88, 1.85)",
                    "",
                    512,
                    window,
                    cx,
                ),
                proposal_model: mk(
                    "Model attribution (e.g. claude-opus-4-6)",
                    "",
                    128,
                    window,
                    cx,
                ),
                proposal_harness: mk(
                    "Harness attribution (e.g. cloak-agent-v1)",
                    "",
                    128,
                    window,
                    cx,
                ),
                proposal_note: mk(
                    "Public submission note (scanned by Privacy Shield before staging)",
                    "",
                    4_096,
                    window,
                    cx,
                ),
                trace_version: mk(
                    "Yukon CLI version (e.g. yukon 0.4.2)",
                    "yukon 0.4.2",
                    128,
                    window,
                    cx,
                ),
                trace_json: mk(
                    "{\"traceCapture\": false, \"telemetry\": false}",
                    "{\"traceCapture\": false, \"telemetry\": false}",
                    16_384,
                    window,
                    cx,
                ),
            });
        }
        if self.bound_window_id != Some(live_win_id) {
            self.bound_window_id = Some(live_win_id);
            let win_key = self.window_id.clone();
            let close_sub = cx.on_window_closed(move |cx, closed_id| {
                if closed_id == live_win_id && cx.has_global::<YukonUiGlobal>() {
                    let should_evict = cx
                        .global::<YukonUiGlobal>()
                        .windows
                        .get(&win_key)
                        .is_some_and(|e| e.read(cx).bound_window_id == Some(closed_id));
                    if should_evict
                        && let Some(ent) = cx.global_mut::<YukonUiGlobal>().windows.remove(&win_key)
                    {
                        ent.update(cx, |v, _| v.cancel_active_fetch());
                    }
                }
            });
            self._subscriptions.push(close_sub);
        }
    }

    fn cancel_active_fetch(&mut self) {
        self.fetch_gen = self.fetch_gen.saturating_add(1);
        if let Some(mut handle) = self.active_fetch.take() {
            handle.cancel();
        }
        self.busy_label = None;
    }

    fn reclassify(&mut self) {
        self.load_state = classify_yukon_load_state(
            &self.cache,
            self.selected_track_id,
            self.error.as_deref(),
            self.partial_warning.as_deref(),
        );
    }

    fn on_visibility_changed(&mut self, now_visible: bool, cx: &mut Context<Self>) {
        if self.is_visible == now_visible {
            return;
        }
        self.is_visible = now_visible;
        if !now_visible {
            // Unconditionally cancel background fetches on leave; preserve selected track & tab!
            self.cancel_active_fetch();
            self.confirm_clear_armed = false;
        } else {
            self.reload_offline_readonly();
        }
        cx.notify();
    }

    fn sync_session_posture(&mut self, sess: &AppSession) -> bool {
        let tightened = sess.locked
            || sess.offline_session_enforced
            || sess.security_profile != SecurityProfile::PrivateCloud;
        let tor_dropped = self.via_tor && !sess.tor_available && self.last_tor_available;
        let drifted = sess.policy_epoch != self.last_policy_epoch
            || sess.service_generation != self.last_service_generation
            || sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline
            || sess.locked != self.last_locked
            || sess.tor_available != self.last_tor_available;
        if !drifted {
            return false;
        }
        let posture_or_gen_changed = sess.policy_epoch != self.last_policy_epoch
            || sess.service_generation != self.last_service_generation
            || sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline
            || sess.locked != self.last_locked;
        self.last_policy_epoch = sess.policy_epoch;
        self.last_service_generation = sess.service_generation;
        self.last_profile = sess.security_profile;
        self.last_offline = sess.offline_session_enforced;
        self.last_locked = sess.locked;
        self.last_tor_available = sess.tor_available;
        let had_active = self.active_fetch.is_some();
        if posture_or_gen_changed || tor_dropped {
            self.cancel_active_fetch();
        }
        if had_active && tor_dropped {
            self.notice = Some(
                concat!(
                    "Active Yukon Tor read cancelled because managed Tor stopped. ",
                    "Saved offline cache remains readable."
                )
                .into(),
            );
        } else if had_active && tightened {
            self.notice = Some(
                concat!(
                    "Active Yukon read cancelled due to privacy posture change. ",
                    "Saved offline cache remains readable."
                )
                .into(),
            );
        }
        if drifted || tightened {
            self.confirm_clear_armed = false;
        }
        if sess.locked {
            self.owner_confirmed_ops.clear();
            self.last_inspection = None;
            self.last_preflight = None;
            self.trace_verdict = None;
        }
        self.reclassify();
        true
    }

    fn reload_offline_readonly(&mut self) {
        let state = self
            .service
            .yukon_load_offline_state(self.selected_track_id);
        if let Some(err) = state.error {
            self.error = Some(err);
            if !state.cache.tracks.is_empty() {
                self.cache = state.cache;
            }
            if !state.ledger.is_empty() {
                self.ledger = state.ledger;
            }
            if !state.ops.is_empty() {
                self.ops = state.ops;
            }
        } else {
            self.cache = state.cache;
            self.ledger = state.ledger;
            self.ops = state.ops;
        }
        if self.selected_track_id.is_none()
            || !self
                .cache
                .tracks
                .iter()
                .any(|t| Some(t.id) == self.selected_track_id)
        {
            self.selected_track_id = self.cache.tracks.first().map(|t| t.id);
        }
        self.reclassify();
    }

    fn live_tor_proxy(&self, sess: &AppSession) -> Option<String> {
        if !sess.tor_available {
            return None;
        }
        if let Some(port) = std::env::var("CLOAK_TOR_SOCKS_PORT")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|&p| p > 0)
        {
            return Some(format!("socks5h://127.0.0.1:{port}"));
        }
        #[cfg(unix)]
        {
            if let Some(unix) = std::env::var("CLOAK_TOR_SOCKS_UNIX")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| {
                    let p = std::path::Path::new(s);
                    !s.is_empty() && p.exists() && reject_symlink_path(p).is_ok()
                })
            {
                return Some(unix);
            }
            let sock = default_tor_unix_socket_path(&self.service.data_dir());
            if sock.exists() && reject_symlink_path(&sock).is_ok() {
                return sock.to_str().map(str::to_owned);
            }
        }
        None
    }

    fn is_rate_limited(&self) -> bool {
        self.rate_limited_until.is_some_and(|u| Utc::now() < u)
    }

    fn is_online_allowed(&self, sess: &AppSession) -> bool {
        !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile == SecurityProfile::PrivateCloud
    }

    fn start_fetch(&mut self, kind: YukonFetchKind, label: &'static str, cx: &mut Context<Self>) {
        if let Some(until) = self.rate_limited_until {
            let rem = (until - Utc::now()).num_seconds();
            if rem > 0 {
                self.partial_warning = Some(format!(
                    "Yukon API rate limit active — wait {rem}s before refreshing again."
                ));
                self.reclassify();
                cx.notify();
                return;
            }
            self.rate_limited_until = None;
        }
        let sess = self.session.read(cx).clone();
        let captured_via_tor = self.via_tor;
        let tor_proxy = if captured_via_tor {
            self.live_tor_proxy(&sess)
        } else {
            None
        };
        self.cancel_active_fetch();
        let captured_gen = self.fetch_gen;
        let captured_epoch = sess.policy_epoch;
        let captured_sgen = sess.service_generation;
        let res = self
            .service
            .yukon_start_fetch(captured_gen, kind, captured_via_tor, tor_proxy);
        match res {
            Ok((handle, rx)) => {
                self.active_fetch = Some(handle);
                self.busy_label = Some(label.into());
                self.error = None;
                self.notice = None;
                cx.spawn(async move |weak, cx| {
                    let Ok(ev) = rx.recv().await else { return };
                    let _ = weak.update(cx, |this, cx| {
                        this.handle_fetch_event(
                            captured_gen,
                            captured_epoch,
                            captured_sgen,
                            captured_via_tor,
                            ev,
                            cx,
                        );
                    });
                })
                .detach();
            }
            Err(err) => {
                self.error = Some(err.message);
                self.reclassify();
            }
        }
        cx.notify();
    }

    fn handle_fetch_event(
        &mut self,
        captured_gen: u64,
        captured_epoch: u64,
        captured_sgen: u64,
        captured_via_tor: bool,
        ev: YukonFetchEvent,
        cx: &mut Context<Self>,
    ) {
        let live = self.session.read(cx).clone();
        if self.fetch_gen != captured_gen
            || live.policy_epoch != captured_epoch
            || live.service_generation != captured_sgen
            || !self.is_online_allowed(&live)
            || (captured_via_tor && (!self.via_tor || !live.tor_available))
        {
            return;
        }
        if let Some(mut handle) = self.active_fetch.take() {
            handle.mark_finished();
        }
        self.busy_label = None;

        match ev {
            YukonFetchEvent::Completed { generation, reply } if generation == captured_gen => {
                match *reply {
                    YukonReply::Catalog { tracks, fetched_at } => {
                        let count = tracks.len();
                        ingest_catalog_into_cache(&mut self.cache, tracks, fetched_at.clone());
                        if self.selected_track_id.is_none()
                            || !self
                                .cache
                                .tracks
                                .iter()
                                .any(|t| Some(t.id) == self.selected_track_id)
                        {
                            self.selected_track_id = self.cache.tracks.first().map(|t| t.id);
                        }
                        self.live_synced_at = Some(fetched_at);
                        self.error = None;
                        self.partial_warning = None;
                        match self.service.yukon_save_offline_cache(&self.cache) {
                            Ok(()) => {
                                self.notice = Some(format!(
                                    "Loaded {} from Yukon (saved to offline cache).",
                                    human_plural(count, "track", "tracks")
                                ));
                            }
                            Err(e) => {
                                self.partial_warning = Some(format!(
                                    "Loaded {count} track(s), but offline cache save failed: {}",
                                    e.message
                                ));
                            }
                        }
                    }
                    YukonReply::History {
                        track_id,
                        submissions,
                        leaderboard,
                        fetched_at,
                    } => {
                        let count = submissions.len();
                        ingest_history_into_cache(
                            &mut self.cache,
                            track_id,
                            submissions,
                            leaderboard,
                            fetched_at.clone(),
                        );
                        self.live_synced_at = Some(fetched_at);
                        self.error = None;
                        self.partial_warning = None;
                        match self.service.yukon_save_offline_cache(&self.cache) {
                            Ok(()) => {
                                self.notice = Some(format!(
                                    "Loaded {} and computed frontier/Pareto leaderboard.",
                                    human_plural(count, "public submission", "public submissions")
                                ));
                            }
                            Err(e) => {
                                self.partial_warning = Some(format!(
                                    "Loaded {count} submission(s), but offline cache save failed: {}",
                                    e.message
                                ));
                            }
                        }
                    }
                    YukonReply::Guidance { content } => {
                        self.notice = Some(format!(
                            "Verified pinned Yukon guidance ({}, SHA-256 matched).",
                            human_plural(content.len(), "byte", "bytes")
                        ));
                    }
                    YukonReply::Cancelled => {
                        self.notice = Some("Yukon read cancelled cleanly.".into());
                    }
                    YukonReply::RateLimited {
                        retry_after_secs,
                        message,
                    } => {
                        let clamped = retry_after_secs.clamp(1, 3600) as i64;
                        self.rate_limited_until = Some(Utc::now() + Duration::seconds(clamped));
                        self.partial_warning =
                            Some(format!("{message} (retry after {retry_after_secs}s)."));
                    }
                }
            }
            YukonFetchEvent::Failed {
                generation,
                message,
                ..
            } if generation == captured_gen => {
                self.error = Some(message);
            }
            _ => return,
        }
        self.reclassify();
        cx.notify();
    }

    fn effective_dataset(&self, mode: BreakUiMode) -> YukonViewDataset {
        if mode == BreakUiMode::Normal {
            let tracks = self.cache.tracks.clone();
            let selected = self
                .selected_track_id
                .and_then(|id| tracks.iter().find(|t| t.id == id).cloned())
                .or_else(|| tracks.first().cloned());
            let (submissions, leaderboard) = selected
                .as_ref()
                .and_then(|t| self.cache.track_history(t.id))
                .map(|h| (h.submissions.clone(), h.leaderboard.clone()))
                .unwrap_or_default();
            return YukonViewDataset {
                tracks,
                selected,
                submissions,
                leaderboard,
                load_state: self.load_state.clone(),
            };
        }
        if mode == BreakUiMode::Empty {
            return YukonViewDataset {
                tracks: Vec::new(),
                selected: None,
                submissions: Vec::new(),
                leaderboard: None,
                load_state: YukonLoadState::Empty,
            };
        }
        let preview_cache = build_break_ui_preview_cache(mode);
        let tracks = preview_cache.tracks.clone();
        let selected = self
            .selected_track_id
            .and_then(|id| tracks.iter().find(|t| t.id == id).cloned())
            .or_else(|| tracks.first().cloned());
        let (submissions, leaderboard) = selected
            .as_ref()
            .and_then(|t| preview_cache.track_history(t.id))
            .map(|h| (h.submissions.clone(), h.leaderboard.clone()))
            .unwrap_or_default();
        YukonViewDataset {
            tracks,
            selected,
            submissions,
            leaderboard,
            load_state: YukonLoadState::OfflineCached,
        }
    }

    fn select_track(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected_track_id = Some(id);
        self.selected_receipt_id = None;
        self.reclassify();
        cx.notify();
    }

    fn run_checkout_inspection(&mut self, cx: &mut Context<Self>) {
        let Some(inputs) = &self.inputs else { return };
        let dir_raw = inputs.checkout_dir.read(cx).value().to_string();
        let dir_trim = dir_raw.trim();
        if dir_trim.is_empty() {
            self.error = Some("Enter an absolute local checkout directory path to inspect.".into());
            cx.notify();
            return;
        }
        let ep_raw = inputs.editable_paths.read(cx).value().to_string();
        let editable_paths: Vec<String> = ep_raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let req = YukonCheckoutInspectRequest {
            root_dir: PathBuf::from(dir_trim),
            arm: editable_paths.is_empty().then_some(self.checkout_arm),
            editable_paths,
        };
        match self.service.yukon_inspect_checkout(req) {
            Ok(reply) => {
                let count = reply.files.len();
                let findings = reply.preflight_findings.len();
                self.last_inspection = Some(reply);
                self.error = None;
                self.notice = Some(if findings == 0 {
                    format!(
                        "O_NOFOLLOW checkout inspection clean: {} inspected, 0 secrets found.",
                        human_plural(count, "file", "files")
                    )
                } else {
                    format!(
                        "O_NOFOLLOW inspection flagged {} potential secret(s) across {}. Remove before staging.",
                        findings,
                        human_plural(count, "file", "files")
                    )
                });
            }
            Err(err) => {
                self.last_inspection = None;
                self.error = Some(err.message);
            }
        }
        cx.notify();
    }

    fn stage_inspected_candidate(&mut self, track: Option<YukonTrack>, cx: &mut Context<Self>) {
        let Some(insp) = self.last_inspection.clone() else {
            self.error = Some("Inspect a local checkout before staging a candidate.".into());
            cx.notify();
            return;
        };
        let (track_id, track_name, track_title, eval_id, closes_at, base_rev, max_bytes) =
            match track {
                Some(t) => {
                    let eval_id = t
                        .eval_key
                        .split(':')
                        .next()
                        .and_then(|raw| Uuid::parse_str(raw.trim()).ok());
                    let base_rev = t.rule_lines.iter().find_map(|line| {
                        line.text
                            .strip_prefix("Revision · ")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    });
                    (
                        t.id,
                        t.name,
                        Some(t.title),
                        eval_id,
                        t.closes_at,
                        base_rev,
                        t.max_submission_bytes.and_then(|n| usize::try_from(n).ok()),
                    )
                }
                None => (
                    Uuid::new_v4(),
                    "local-staging".into(),
                    Some("Local Staging Candidate".into()),
                    None,
                    None,
                    None,
                    None,
                ),
            };
        let input = YukonStageCandidateInput {
            track_id,
            track_name,
            track_title,
            evaluation_id: eval_id,
            closes_at,
            base_rev,
            max_submission_bytes: max_bytes,
            inspection: insp,
        };
        match self
            .service
            .yukon_stage_candidate(input, Some("Owner".into()))
        {
            Ok(op) => {
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.active_sub_tab = YukonSubTab::Submissions;
                self.error = None;
                self.notice = Some(format!(
                    "Staged candidate {} (SHA-256 {}…). Add attribution & confirm in Submissions.",
                    op.op_id,
                    end_truncate(&op.candidate_sha256, 18)
                ));
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn add_ledger_entry(
        &mut self,
        track: Option<YukonTrack>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(inputs) = &self.inputs else { return };
        let hyp = inputs.ledger_hypothesis.read(cx).value().trim().to_owned();
        if hyp.is_empty() {
            self.error = Some("Enter a research hypothesis before recording to the ledger.".into());
            cx.notify();
            return;
        }
        let target = inputs.ledger_target.read(cx).value().trim().to_owned();
        let baseline_raw = inputs.ledger_baseline.read(cx).value().trim().to_owned();
        let baseline = match parse_optional_positive_ms(&baseline_raw) {
            Ok(v) => v,
            Err(bad) => {
                self.error = Some(format!(
                    concat!(
                        "Invalid baseline ms value '{}'. ",
                        "Enter a positive number in ms (e.g. 2.40) — your inputs were preserved."
                    ),
                    bad
                ));
                cx.notify();
                return;
            }
        };
        let trials_raw = inputs.ledger_trials.read(cx).value().to_string();
        let trials_ms = match parse_trial_ms_tokens(&trials_raw) {
            Ok(v) => v,
            Err(bad) => {
                self.error = Some(format!(
                    concat!(
                        "Invalid trial ms token '{}'. Enter positive comma-separated numbers in ",
                        "ms (e.g. 1.91, 1.88, 1.85) — your inputs were preserved."
                    ),
                    bad
                ));
                cx.notify();
                return;
            }
        };
        let trial_count = trials_ms.len();
        let status = if trial_count == 0 {
            "planned"
        } else {
            "measured"
        };
        let track_id = track
            .as_ref()
            .map(|t| t.id.hyphenated().to_string())
            .unwrap_or_else(|| "general".into());
        let entry = YukonLedgerEntry {
            id: Uuid::new_v4(),
            track_id,
            created_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            lens: self.ledger_lens.wire().into(),
            hypothesis: hyp,
            target_file: target,
            baseline_ms: baseline,
            trials_ms,
            status: status.into(),
            notes: String::new(),
            recorded_by: Some("Owner".into()),
        };
        match self.service.yukon_upsert_shared_ledger(entry) {
            Ok(saved) => {
                if let Some(inps) = &self.inputs {
                    inps.ledger_hypothesis
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                    inps.ledger_target
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                    inps.ledger_baseline
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                    inps.ledger_trials
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                }
                self.ledger = self
                    .service
                    .yukon_list_shared_ledger(None)
                    .unwrap_or_default();
                self.error = None;
                let base_note = saved
                    .baseline_ms
                    .map(|b| format!(", baseline {b:.2} ms"))
                    .unwrap_or_default();
                self.notice = Some(if let Some(p50) = saved.median_ms() {
                    format!(
                        "Recorded hypothesis ({}, local dev p50 {p50:.2} ms{base_note}) to local Yukon ledger.",
                        human_plural(trial_count, "trial", "trials")
                    )
                } else {
                    format!(
                        "Recorded hypothesis as planned (0 trials{base_note}) to local Yukon ledger."
                    )
                });
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn delete_ledger_entry(&mut self, entry_id: Uuid, cx: &mut Context<Self>) {
        if self.break_ui_mode(cx) != BreakUiMode::Normal
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
        {
            return;
        }
        match self.service.yukon_delete_shared_ledger(entry_id) {
            Ok(_) => {
                self.ledger = self
                    .service
                    .yukon_list_shared_ledger(None)
                    .unwrap_or_default();
                self.error = None;
                self.notice = Some("Removed entry from local Yukon ledger.".into());
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn open_isolated_local_chat(
        &mut self,
        track: Option<YukonTrack>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (tid, title, measure, reqs) = match track {
            Some(t) => (
                t.id.hyphenated().to_string(),
                t.title,
                t.measure,
                t.requirements,
            ),
            None => (
                "general".into(),
                "Yukon Research Track".into(),
                "Local optimization".into(),
                "Offline local research session".into(),
            ),
        };
        let prompt = format!(
            concat!(
                "Isolated Yukon research brief (personal AI Profile & Memory excluded):\n",
                "Track: {} ({})\n",
                "Measure: {}\n",
                "Hardware notes: {}\n",
                "Help design a falsifiable optimization hypothesis and local 5-trial test plan."
            ),
            title, tid, measure, reqs
        );
        let _ = self
            .service
            .workspace_open_isolated_work_thread("yukon", &tid, &prompt);
        self.notice = Some(format!(
            "Opened isolated Local Chat brief for {title} (returning to Work → Yukon keeps this track selected)."
        ));
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| w.select_sphere(CloakSphere::Chat, window, cx));
        }
        cx.notify();
    }

    fn run_trace_and_note_preflight(&mut self, cx: &mut Context<Self>) {
        let Some(inputs) = &self.inputs else { return };
        let ver = inputs.trace_version.read(cx).value().to_string();
        let json = inputs.trace_json.read(cx).value().to_string();
        let note = inputs.proposal_note.read(cx).value().to_string();
        match self.service.yukon_verify_trace_policy(&ver, &json) {
            Ok(verdict) => {
                self.trace_verdict = Some(verdict.clone());
                let pre = self.service.yukon_preflight_scan(YukonPreflightRequest {
                    files: Vec::<YukonPreflightFile>::new(),
                    notes: (!note.trim().is_empty()).then_some(note),
                    private_terms: Vec::new(),
                });
                match pre {
                    Ok(reply) => {
                        let scrubbed = reply.scrubbed_count;
                        self.last_preflight = Some(reply);
                        self.error = None;
                        self.notice = Some(if verdict.verified_off {
                            format!(
                                "Trace policy verified OFF (CLI {}) · Note Privacy Shield scrubbed {scrubbed} item(s).",
                                verdict.cli_version
                            )
                        } else {
                            format!(
                                "Trace capture is ENABLED on CLI {} — external submission remains blocked.",
                                verdict.cli_version
                            )
                        });
                    }
                    Err(e) => self.error = Some(e.message),
                }
            }
            Err(err) => {
                self.trace_verdict = None;
                self.error = Some(err.message);
            }
        }
        cx.notify();
    }

    fn propose_staged_op(&mut self, op_id: Uuid, cx: &mut Context<Self>) {
        let Some(inputs) = &self.inputs else { return };
        let model = inputs.proposal_model.read(cx).value().trim().to_owned();
        let harness = inputs.proposal_harness.read(cx).value().trim().to_owned();
        let note = inputs.proposal_note.read(cx).value().trim().to_owned();
        let req = YukonProposeSubmissionInput {
            op_id,
            model,
            harness,
            public_note: note,
            reused_submission_ids: Vec::new(),
            coauthors: Vec::new(),
            disclosures: Vec::new(),
        };
        match self
            .service
            .yukon_propose_submission(req, &[], Some("Owner".into()))
        {
            Ok(_) => {
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.error = None;
                self.notice = Some(
                    "Proposal prepared with Privacy Shield check. Tick owner confirmation below to approve locally."
                        .into(),
                );
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn approve_pending_op(&mut self, op_id: Uuid, cx: &mut Context<Self>) {
        if self.break_ui_mode(cx) != BreakUiMode::Normal
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
        {
            return;
        }
        if !self.owner_confirmed_ops.contains(&op_id) {
            self.error = Some(
                "Tick the explicit owner confirmation checkbox before approving this submission."
                    .into(),
            );
            cx.notify();
            return;
        }
        let device = format!("cloak-desktop-{}", self.window_id);
        match self
            .service
            .yukon_approve_proposal(op_id, Uuid::new_v4(), &device, 300)
        {
            Ok(op) => {
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.owner_confirmed_ops.remove(&op_id);
                self.error = None;
                let digest = op
                    .approval_digest
                    .as_deref()
                    .map(|d| end_truncate(d, 18))
                    .unwrap_or_else(|| "minted".into());
                self.notice = Some(format!(
                    "ApprovalBindingV3 minted locally ({digest}…). Native CLI dispatch remains off unless verified."
                ));
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn withdraw_op(&mut self, op_id: Uuid, cx: &mut Context<Self>) {
        match self.service.yukon_withdraw_proposal(op_id) {
            Ok(_) => {
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.owner_confirmed_ops.remove(&op_id);
                self.error = None;
                self.notice = Some("Withdrew proposal locally before dispatch.".into());
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn reconcile_op(&mut self, op_id: Uuid, receipts: &[YukonReceipt], cx: &mut Context<Self>) {
        match self
            .service
            .yukon_reconcile_submission(op_id, receipts, None)
        {
            Ok(op) => {
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.error = None;
                self.notice = Some(format!(
                    "Reconciled {} -> {}.",
                    op.op_id,
                    yukon_op_phase_label(op.phase)
                ));
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn resolve_attention_op(&mut self, op_id: Uuid, cx: &mut Context<Self>) {
        match self.service.yukon_resolve_needs_attention(
            op_id,
            None,
            "Owner verified external submission status manually.",
        ) {
            Ok(op) => {
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.error = None;
                self.notice = Some(format!(
                    "Resolved {} -> {}.",
                    op.op_id,
                    yukon_op_phase_label(op.phase)
                ));
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn clear_saved_data(&mut self, cx: &mut Context<Self>) {
        if self.break_ui_mode(cx) != BreakUiMode::Normal
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
        {
            return;
        }
        if !self.confirm_clear_armed {
            self.confirm_clear_armed = true;
            self.notice = Some(
                "Click 'Confirm Clear Cache' to erase saved catalog/history cache (dispatched locks are preserved)."
                    .into(),
            );
            cx.notify();
            return;
        }
        self.confirm_clear_armed = false;
        self.cancel_active_fetch();
        self.owner_confirmed_ops.clear();
        self.last_inspection = None;
        self.last_preflight = None;
        self.trace_verdict = None;
        match self.service.yukon_clear_offline_data(false) {
            Ok(cleared_ops) => {
                self.cache = YukonOfflineCache::default();
                self.selected_track_id = None;
                self.selected_receipt_id = None;
                self.live_synced_at = None;
                self.ops = self.service.yukon_list_ops(None).unwrap_or_default();
                self.error = None;
                self.partial_warning = None;
                self.reclassify();
                self.notice = Some(format!(
                    "Cleared saved Yukon offline cache and {} non-dispatched local op(s).",
                    cleared_ops
                ));
            }
            Err(err) => self.error = Some(err.message),
        }
        cx.notify();
    }

    fn render_frontier_chart(
        &self,
        track: &YukonTrack,
        leaderboard: Option<&YukonLeaderboard>,
        local_p50_ms: Option<f64>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let points: Vec<&YukonFrontierPoint> = leaderboard
            .map(|lb| {
                lb.frontier
                    .iter()
                    .filter(|p| p.score_value.is_finite())
                    .collect()
            })
            .unwrap_or_default();
        if points.is_empty() {
            let title = if leaderboard.is_some() {
                "Frontier Progression (No Ranked Scalar Scores)"
            } else {
                "Frontier Progression (Not Loaded)"
            };
            let reason = leaderboard
                .and_then(|lb| lb.unranked_reason.clone())
                .unwrap_or_else(|| {
                    "No comparable accepted scalar scores loaded yet. Refresh track history to plot frontier progression."
                        .into()
                });
            return empty_state_card("yukon-frontier-empty", title, reason, None, cx)
                .into_any_element();
        }

        let is_time_metric = track
            .pilot
            .as_deref()
            .is_some_and(|p| p == "arm" || p == "x86");
        let unit = if is_time_metric { " ms" } else { "" };
        let higher_wins = track.higher_is_better == Some(true);
        let record = points.iter().rev().find(|p| p.is_record).copied();
        // Official range strictly reflects official accepted scores (never polluted by local dev ms).
        let lo = points
            .iter()
            .map(|p| p.score_value)
            .fold(f64::INFINITY, f64::min);
        let hi = points
            .iter()
            .map(|p| p.score_value)
            .fold(f64::NEG_INFINITY, f64::max);
        let span = hi - lo;
        let max_bars = if compact { 8 } else { 14 };
        let shown = downsample_frontier_points(&points, max_bars, self.selected_receipt_id);

        let active_pt = self
            .selected_receipt_id
            .and_then(|rid| points.iter().find(|p| p.id == rid).copied())
            .or(record);
        let summary = match active_pt {
            Some(pt) => format!(
                "{} · {}{unit}{}",
                pt.solver,
                pt.score_text,
                if pt.promoted {
                    " · Promoted"
                } else if pt.is_record {
                    " · Record"
                } else {
                    ""
                }
            ),
            None => format!("{} accepted", points.len()),
        };

        let norm_in_range = |val: f64, lo: f64, span: f64| -> f64 {
            if !span.is_finite() || span.abs() < 1e-12 {
                0.5
            } else {
                let n = (val - lo) / span;
                if n.is_finite() {
                    n.clamp(0.0, 1.0)
                } else {
                    0.5
                }
            }
        };
        let bars = shown.into_iter().enumerate().map(|(ix, pt)| {
            let norm = norm_in_range(pt.score_value, lo, span);
            let fill_frac = if higher_wins {
                0.20 + 0.80 * norm
            } else {
                0.20 + 0.80 * (1.0 - norm)
            };
            let bar_h = (fill_frac * 64.0).round() as f32;
            let bar_color = if pt.promoted {
                rgb(0x16a34a)
            } else if pt.is_record {
                rgb(0x007aff)
            } else {
                rgb(0x6b7280)
            };
            let selected = self.selected_receipt_id == Some(pt.id);
            let rid = pt.id;
            v_flex()
                .id(SharedString::from(format!("yukon-fbar-{ix}")))
                .flex_1()
                .min_w(px(14.))
                .items_center()
                .justify_end()
                .gap_0p5()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_receipt_id = Some(rid);
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .max_w(px(28.))
                        .h(px(bar_h))
                        .rounded_sm()
                        .bg(bar_color)
                        .when(selected, |d| {
                            d.border_2().border_color(cx.theme().foreground)
                        }),
                )
                .child(quiet_value(if pt.is_record { "★" } else { "·" }, cx))
                .into_any_element()
        });

        card_box("yukon-frontier-chart", cx)
            .p_3()
            .gap_2()
            .child(
                wrap_bar()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child("Frontier Progression (Official Accepted)"),
                    )
                    .child(quiet_value(summary, cx)),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(px(86.))
                    .px_1()
                    .pt_2()
                    .gap_1()
                    .items_end()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(bars),
            )
            .child(
                wrap_bar()
                    .gap_2()
                    .child(quiet_value(
                        format!(
                            "Direction: {} · {} accepted · Range {lo:.3}–{hi:.3}{unit}",
                            pick(higher_wins, "Higher wins", "Lower wins"),
                            points.len()
                        ),
                        cx,
                    ))
                    .when_some(local_p50_ms, |bar, est| {
                        let label = if is_time_metric {
                            format!("Local dev p50 {est:.2} ms (unverified)")
                        } else {
                            format!(
                                "Local dev p50 {est:.2} ms (unverified · non-time metric, not directly comparable)"
                            )
                        };
                        bar.child(privacy_pill(label, PrivacyBadgeTone::Caution, cx))
                    }),
            )
            .into_any_element()
    }

    fn render_pareto_chart(
        &self,
        track: &YukonTrack,
        leaderboard: Option<&YukonLeaderboard>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let points: Vec<&YukonParetoPoint> = leaderboard
            .map(|lb| {
                lb.pareto_points
                    .iter()
                    .filter(|p| p.x.is_finite() && p.y.is_finite())
                    .collect()
            })
            .unwrap_or_default();
        if points.is_empty() {
            let is_pareto_track = track.objectives.as_deref().is_some_and(|o| o.len() >= 2)
                || track.measure.contains("Pareto");
            if is_pareto_track {
                return empty_state_card(
                    "yukon-pareto-empty",
                    "Pareto Trade-Off Frontier",
                    "No comparable accepted multi-objective submissions loaded yet.",
                    None,
                    cx,
                )
                .into_any_element();
            }
            return div().into_any_element();
        }
        let front_count = points.iter().filter(|p| p.on_frontier).count();
        let obj_a = track
            .objectives
            .as_deref()
            .and_then(|o| o.first())
            .map(|o| format!("{} ({})", o.name, o.direction))
            .unwrap_or_else(|| "Objective X".into());
        let obj_b = track
            .objectives
            .as_deref()
            .and_then(|o| o.get(1))
            .map(|o| format!("{} ({})", o.name, o.direction))
            .unwrap_or_else(|| "Objective Y".into());

        let x_lo = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let x_hi = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let x_span = x_hi - x_lo;
        let y_lo = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let y_hi = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        let y_span = y_hi - y_lo;

        let norm_axis = |val: f64, lo: f64, span: f64| -> f64 {
            if !span.is_finite() || span.abs() < 1e-12 {
                0.5
            } else {
                let n = (val - lo) / span;
                if n.is_finite() {
                    n.clamp(0.0, 1.0)
                } else {
                    0.5
                }
            }
        };
        let rows = points.iter().take(8).enumerate().map(|(ix, pt)| {
            let x_norm = norm_axis(pt.x, x_lo, x_span);
            let y_norm = norm_axis(pt.y, y_lo, y_span);
            let x_pct = (12.0 + 88.0 * x_norm).round() as f32;
            let y_pct = (12.0 + 88.0 * y_norm).round() as f32;
            let dot_color = if pt.promoted {
                rgb(0x16a34a)
            } else if pt.on_frontier {
                rgb(0x007aff)
            } else {
                rgb(0x6b7280)
            };
            let rid = pt.id;
            v_flex()
                .id(SharedString::from(format!("yukon-pareto-{ix}")))
                .w_full()
                .gap_1()
                .p_1p5()
                .rounded_sm()
                .border_1()
                .border_color(if self.selected_receipt_id == Some(pt.id) {
                    cx.theme().foreground
                } else {
                    cx.theme().border
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_receipt_id = Some(rid);
                    cx.notify();
                }))
                .child(
                    wrap_bar()
                        .justify_between()
                        .child(div().text_xs().font_medium().child(format!(
                            "{} · ({:.3}, {:.3})",
                            end_truncate(&pt.solver, 28),
                            pt.x,
                            pt.y
                        )))
                        .child(status_pill(
                            if pt.promoted {
                                "Promoted"
                            } else if pt.on_frontier {
                                "Non-dominated"
                            } else {
                                "Dominated"
                            },
                            if pt.on_frontier {
                                NoticeTone::LiveGreen
                            } else {
                                NoticeTone::Neutral
                            },
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .h(px(6.))
                                .rounded_sm()
                                .bg(cx.theme().border)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(x_pct / 100.0))
                                        .rounded_sm()
                                        .bg(dot_color),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(6.))
                                .rounded_sm()
                                .bg(cx.theme().border)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(y_pct / 100.0))
                                        .rounded_sm()
                                        .bg(rgb(0xe69f00)),
                                ),
                        ),
                )
                .into_any_element()
        });

        card_box("yukon-pareto-chart", cx)
            .p_3()
            .gap_2()
            .child(
                wrap_bar()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child("Pareto Trade-Off Frontier"),
                    )
                    .child(quiet_value(
                        format!(
                            "{front_count} non-dominated of {} · {obj_a} vs {obj_b}",
                            points.len()
                        ),
                        cx,
                    )),
            )
            .children(rows)
            .into_any_element()
    }

    fn render_challenges_tab(
        &self,
        sess: &AppSession,
        ds: &YukonViewDataset,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tracks = ds.tracks.as_slice();
        let selected = ds.selected.as_ref();
        let submissions = ds.submissions.as_slice();
        let leaderboard = ds.leaderboard.as_ref();
        let load_state = &ds.load_state;
        let online = self.is_online_allowed(sess);
        let rate_limited = self.is_rate_limited();
        let search_q = self
            .inputs
            .as_ref()
            .map(|i| i.track_search.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();
        let filtered: Vec<&YukonTrack> = tracks
            .iter()
            .filter(|t| match self.track_filter {
                YukonTrackFilter::All => true,
                YukonTrackFilter::Open => t.status.eq_ignore_ascii_case("open"),
                YukonTrackFilter::Crypto => t.crypto,
            })
            .filter(|t| {
                search_q.is_empty()
                    || t.title.to_ascii_lowercase().contains(&search_q)
                    || t.name.to_ascii_lowercase().contains(&search_q)
                    || t.id.hyphenated().to_string().contains(&search_q)
            })
            .collect();

        let (frontier_val, frontier_sub) = match leaderboard.and_then(|lb| {
            lb.frontier
                .iter()
                .rev()
                .find(|p| p.is_record)
                .map(|p| (p.score_text.clone(), p.solver.clone()))
        }) {
            Some((score, solver)) => (score, format!("Official record · {solver}")),
            None => (
                load_state.label().to_owned(),
                if selected.is_some() {
                    "Refresh track history for frontier".to_owned()
                } else {
                    "No Yukon catalog loaded yet".to_owned()
                },
            ),
        };
        let (pareto_val, pareto_sub) = match leaderboard {
            Some(lb) if !lb.pareto_points.is_empty() => {
                let nd = lb.pareto_points.iter().filter(|p| p.on_frontier).count();
                (
                    format!("{nd} / {}", lb.pareto_points.len()),
                    "Non-dominated Pareto points".to_owned(),
                )
            }
            Some(_) => (
                "Scalar track".to_owned(),
                "Single-objective evaluation".to_owned(),
            ),
            None => (
                load_state.label().to_owned(),
                "History not loaded".to_owned(),
            ),
        };

        let weak = cx.weak_entity();
        let mut body = col()
            .child(metrics_rows(
                [
                    (
                        "Discovery State",
                        load_state.label().to_owned(),
                        human_plural(tracks.len(), "track", "tracks"),
                    ),
                    ("Frontier", frontier_val, frontier_sub),
                    ("Pareto", pareto_val, pareto_sub),
                ],
                cx,
            ))
            .child(
                wrap_bar()
                    .gap_2()
                    .child(btn(
                        "yukon-refresh-catalog",
                        pick(self.busy_label.is_some(), "Loading…", "Refresh Challenges"),
                        Btn::Primary,
                        !online
                            || rate_limited
                            || self.busy_label.is_some()
                            || self.break_ui_mode(cx) != BreakUiMode::Normal,
                        cx.listener(|this, _, _, cx| {
                            this.start_fetch(
                                YukonFetchKind::Catalog,
                                "Loading public Yukon catalog…",
                                cx,
                            );
                        }),
                    ))
                    .when_some(selected.cloned(), |bar, tr| {
                        bar.child(btn(
                            "yukon-refresh-history",
                            "Refresh Track History",
                            Btn::Ghost,
                            !online
                                || rate_limited
                                || self.busy_label.is_some()
                                || self.break_ui_mode(cx) != BreakUiMode::Normal,
                            cx.listener(move |this, _, _, cx| {
                                this.start_fetch(
                                    YukonFetchKind::History {
                                        track_id: tr.id,
                                        eval_key: tr.eval_key.clone(),
                                    },
                                    "Loading track submissions & computing frontier…",
                                    cx,
                                );
                            }),
                        ))
                    })
                    .when(self.active_fetch.is_some(), |bar| {
                        bar.child(act_btn(
                            "yukon-cancel-fetch",
                            "Cancel",
                            Btn::Danger,
                            cx.listener(|this, _, _, cx| {
                                this.cancel_active_fetch();
                                this.notice = Some("Cancelled Yukon request.".into());
                                this.reclassify();
                                cx.notify();
                            }),
                        ))
                    })
                    .child(choice_strip(
                        "yukon-track-filter",
                        YukonTrackFilter::ITEMS,
                        self.track_filter,
                        move |f, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.track_filter = f;
                                cx.notify();
                            });
                        },
                    )),
            );

        if let Some(inp) = self.inputs.as_ref().map(|i| &i.track_search) {
            body = body.child(Input::new(inp));
        }

        if filtered.is_empty() {
            let (title, msg) = match load_state {
                YukonLoadState::NotLoaded => (
                    "Public Yukon Catalog Not Loaded",
                    concat!(
                        "Click Refresh Challenges (when Cloud is allowed) to discover public ",
                        "Yukon tracks. No account or wallet is required for discovery."
                    )
                    .to_owned(),
                ),
                YukonLoadState::Failed { reason } => ("Yukon Catalog Load Failed", reason.clone()),
                YukonLoadState::Empty => (
                    "No Public Tracks Returned",
                    "The Yukon catalog returned 0 active visible tracks.".to_owned(),
                ),
                _ => (
                    "No Matching Tracks",
                    "Clear or relax the track search filter above.".to_owned(),
                ),
            };
            body = body.child(empty_state_card("yukon-tracks-empty", title, msg, None, cx));
        } else {
            let track_rows = filtered.into_iter().take(24).enumerate().map(|(ix, tr)| {
                let is_sel = selected.is_some_and(|s| s.id == tr.id);
                let tid = tr.id;
                let sub = format!(
                    "{} · {} · {}",
                    tr.status,
                    tr.measure,
                    tr.summary_lines
                        .first()
                        .map(String::as_str)
                        .unwrap_or("Public discovery")
                );
                action_row(
                    end_truncate(&tr.title, 48),
                    end_truncate(&sub, 88),
                    (
                        format!("yukon-select-track-{ix}"),
                        pick(is_sel, "Selected", "Select"),
                        if is_sel { Btn::Primary } else { Btn::Ghost },
                        false,
                    ),
                    cx.listener(move |this, _, _, cx| this.select_track(tid, cx)),
                    cx,
                )
            });
            body = body.child(action_group(
                "yukon-track-list",
                "Public Discovery Tracks (Read-Only)",
                Some("Selecting a track persists across Work tabs and sphere switches.".into()),
                track_rows,
                cx,
            ));
        }

        if let Some(tr) = selected {
            let track_id_str = tr.id.hyphenated().to_string();
            let local_p50 = self
                .ledger
                .iter()
                .filter(|e| e.track_id.eq_ignore_ascii_case(&track_id_str))
                .filter_map(YukonLedgerEntry::median_ms)
                .min_by(f64::total_cmp);
            let mut detail_rows = vec![
                kv_sub("Track & Evaluation", &tr.requirements, &tr.measure, cx),
                kv_sub(
                    "Editable Scope",
                    tr.editable_paths
                        .as_deref()
                        .filter(|p| !p.is_empty())
                        .map(|p| p.join(", "))
                        .unwrap_or_else(|| "Inspect repository rules".into()),
                    format!("{} cached receipts", submissions.len()),
                    cx,
                ),
            ];
            for line in tr.summary_lines.iter().take(3) {
                detail_rows.push(kv_sub("Catalog Note", line, "Public", cx));
            }
            body = body
                .child(action_group(
                    "yukon-selected-track-detail",
                    format!("Selected Track · {}", tr.title),
                    Some(format!("Track ID: {track_id_str}").into()),
                    detail_rows,
                    cx,
                ))
                .child(self.render_frontier_chart(tr, leaderboard, local_p50, compact, cx))
                .child(self.render_pareto_chart(tr, leaderboard, cx));
            if let Some(rid) = self.selected_receipt_id
                && let Some(rcpt) = submissions.iter().find(|r| r.id == rid)
            {
                let mut r_rows = vec![kv_sub(
                    format!("{} · {}", rcpt.solver, rcpt.decision),
                    format!(
                        "Receipt {} · {}",
                        rcpt.id,
                        rcpt.created_at.as_deref().unwrap_or("timestamp unknown")
                    ),
                    rcpt.score.as_deref().unwrap_or("Unscored"),
                    cx,
                )];
                if let Some(ref claimed) = rcpt.claimed_score_text {
                    r_rows.push(kv_sub("Claimed Score", claimed, "Unverified claim", cx));
                }
                if let Some(ref promo) = rcpt.promotion_status {
                    r_rows.push(kv_sub("Promotion Status", promo, "Official", cx));
                }
                for d in rcpt.details.iter().take(3) {
                    r_rows.push(kv_sub(
                        "Receipt Detail",
                        &d.text,
                        pick(d.mono, "Ref", "Info"),
                        cx,
                    ));
                }
                body = body.child(action_group(
                    "yukon-selected-receipt-detail",
                    "Selected Chart Point Receipt",
                    Some(
                        "Click any Frontier bar or Pareto row to inspect its public receipt."
                            .into(),
                    ),
                    r_rows,
                    cx,
                ));
            }
        }
        body.into_any_element()
    }

    fn render_runs_tab(&self, selected: Option<&YukonTrack>, cx: &mut Context<Self>) -> AnyElement {
        let track_key = selected.map(|t| t.id.hyphenated().to_string());
        let matching_ledger: Vec<&YukonLedgerEntry> = self
            .ledger
            .iter()
            .filter(|e| {
                track_key
                    .as_deref()
                    .is_none_or(|k| e.track_id.eq_ignore_ascii_case(k) || e.track_id == "general")
            })
            .collect();
        let weak = cx.weak_entity();
        let selected_c1 = selected.cloned();
        let selected_c2 = selected.cloned();
        let selected_c3 = selected.cloned();

        let mut body = col()
            .child(notice_banner(
                NoticeTone::Neutral,
                "Supervised Local Prep & Research Ledger (Never Auto-Runs CLI)",
                Some(
                    "Cloak never executes the yukon CLI or coding agents automatically. All local timings are unverified dev estimates."
                        .into(),
                ),
                cx,
            ))
            .child(action_group(
                "yukon-local-handoff",
                "Supervised Execution & Isolated Local Chat",
                Some(
                    "Launches a clean Local Chat thread excluding your personal AI Profile & Memory."
                        .into(),
                ),
                [action_row(
                    selected
                        .map(|t| format!("Research Brief · {}", t.title))
                        .unwrap_or_else(|| "Research Brief · General Yukon".into()),
                    "Switching back from Chat returns to this exact selected track.",
                    ("yukon-open-isolated-chat", "Open Isolated Local Chat", Btn::Primary, false),
                    cx.listener(move |this, _, w, cx| {
                        this.open_isolated_local_chat(selected_c1.clone(), w, cx);
                    }),
                    cx,
                )],
                cx,
            ));

        // Hardened O_NOFOLLOW Checkout Inspector + Candidate Staging
        let mut inspect_rows: Vec<AnyElement> = Vec::new();
        if let Some(inputs) = &self.inputs {
            inspect_rows.push(
                v_flex()
                    .p_3()
                    .gap_2()
                    .child(quiet_value("Checkout root directory (O_NOFOLLOW enforced; symlinks, .env, .git refused)", cx))
                    .child({
                        let dir_inp = inputs.checkout_dir.clone();
                        let global_break = self
                            .workspace
                            .update(cx, |w, cx| w.is_any_break_ui_active(cx))
                            .unwrap_or(false);
                        let browse_disabled = self.session.read(cx).locked
                            || self.break_ui_mode(cx) != BreakUiMode::Normal
                            || global_break;
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&inputs.checkout_dir).w_full()),
                            )
                            .child(btn(
                                "yukon-checkout-browse-btn",
                                "Browse…",
                                Btn::Ghost,
                                browse_disabled,
                                cx.listener(move |this, _, window, cx| {
                                    let any_break = this
                                        .workspace
                                        .update(cx, |w, cx| w.is_any_break_ui_active(cx))
                                        .unwrap_or(false);
                                    if this.session.read(cx).locked
                                        || this.break_ui_mode(cx) != BreakUiMode::Normal
                                        || any_break
                                    {
                                        return;
                                    }
                                    let Some(svc_gen) = this
                                        .service
                                        .snapshot()
                                        .ok()
                                        .filter(|s| !s.locked)
                                        .map(|s| s.service_generation)
                                    else {
                                        return;
                                    };
                                    this.browse_gen = this.browse_gen.saturating_add(1);
                                    let browse_gen = this.browse_gen;
                                    let track_id = this.selected_track_id;
                                    let inp_c = dir_inp.clone();
                                    let win_handle = window.window_handle();
                                    let rx = cx.prompt_for_paths(PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some(
                                            "Choose a local Yukon checkout directory".into(),
                                        ),
                                    });
                                    cx.spawn(async move |weak, cx| {
                                        let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
                                        let Some(path) = picked.and_then(|mut v| v.pop()) else {
                                            return;
                                        };
                                        let display = path.to_string_lossy().into_owned();
                                        let _ = cx.update_window(win_handle, |_, window, cx| {
                                            let allowed = weak
                                                .update(cx, |v, cx| {
                                                    let ws_break = v
                                                        .workspace
                                                        .update(cx, |w, cx| {
                                                            w.is_any_break_ui_active(cx)
                                                        })
                                                        .unwrap_or(true);
                                                    v.is_visible
                                                        && v.service.snapshot().is_ok_and(|s| {
                                                            !s.locked
                                                                && s.service_generation == svc_gen
                                                        })
                                                        && v.selected_track_id == track_id
                                                        && v.browse_gen == browse_gen
                                                        && v.break_ui_mode(cx)
                                                            == BreakUiMode::Normal
                                                        && !ws_break
                                                })
                                                .unwrap_or(false);
                                            if allowed {
                                                inp_c.update(cx, |st, cx| {
                                                    st.set_value(display, window, cx);
                                                });
                                            }
                                        });
                                        let _ = weak.update(cx, |_, cx| cx.notify());
                                    })
                                    .detach();
                                }),
                            ))
                    })
                    .child(Input::new(&inputs.editable_paths))
                    .child(
                        wrap_bar()
                            .gap_1p5()
                            .child(choice_btn(
                                "yukon-scope-arm",
                                "Pinned ARM (solution-arm)",
                                self.checkout_arm,
                                cx.listener(|this, _, _, cx| {
                                    this.checkout_arm = true;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_btn(
                                "yukon-scope-x86",
                                "Pinned x86 (solution)",
                                !self.checkout_arm,
                                cx.listener(|this, _, _, cx| {
                                    this.checkout_arm = false;
                                    cx.notify();
                                }),
                            ))
                            .child(act_btn(
                                "yukon-inspect-checkout-btn",
                                "Inspect Checkout (O_NOFOLLOW)",
                                Btn::Primary,
                                cx.listener(|this, _, _, cx| this.run_checkout_inspection(cx)),
                            ))
                            .when_some(self.last_inspection.as_ref(), |bar, insp| {
                                bar.child(btn(
                                    "yukon-stage-candidate-btn",
                                    "Freeze & Stage Candidate",
                                    Btn::Ghost,
                                    !insp.preflight_findings.is_empty(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.stage_inspected_candidate(selected_c2.clone(), cx);
                                    }),
                                ))
                            }),
                    )
                    .into_any_element(),
            );
        }
        if let Some(insp) = &self.last_inspection {
            inspect_rows.push(kv_sub(
                format!("Inspected Scope · {}", insp.scope_label),
                format!(
                    "{} · {} · Manifest {}",
                    human_plural(insp.files.len(), "file", "files"),
                    format_bytes(insp.total_bytes as u64),
                    pick(
                        insp.manifest_verified,
                        "SHA-256 verified",
                        "Unpinned editablePaths"
                    )
                ),
                if insp.preflight_findings.is_empty() {
                    "0 secrets"
                } else {
                    "Secrets blocked"
                },
                cx,
            ));
            for f in insp.preflight_findings.iter().take(6) {
                inspect_rows.push(kv_sub(
                    format!("Secret Finding · {}", f.kind),
                    format!("{}:{} (raw value never stored)", f.path, f.line),
                    "Blocked",
                    cx,
                ));
            }
        }
        body = body.child(action_group(
            "yukon-checkout-inspector",
            "O_NOFOLLOW Local Checkout Inspector & Candidate Freeze",
            Some(
                "Reads regular files only; refuses symlinks, hardlinks, .env, and .git metadata."
                    .into(),
            ),
            inspect_rows,
            cx,
        ));

        // Shared Local Research Ledger
        let mut ledger_rows: Vec<AnyElement> = Vec::new();
        if let Some(inputs) = &self.inputs {
            ledger_rows.push(
                v_flex()
                    .p_3()
                    .gap_2()
                    .child(choice_strip(
                        "yukon-ledger-lens",
                        YukonLedgerLens::ITEMS,
                        self.ledger_lens,
                        move |lens, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.ledger_lens = lens;
                                cx.notify();
                            });
                        },
                    ))
                    .child(Input::new(&inputs.ledger_hypothesis))
                    .child(Input::new(&inputs.ledger_target))
                    .child(Input::new(&inputs.ledger_baseline))
                    .child(Input::new(&inputs.ledger_trials))
                    .child(act_btn(
                        "yukon-add-ledger-btn",
                        "Record Hypothesis to Local Ledger",
                        Btn::Primary,
                        cx.listener(move |this, _, w, cx| {
                            this.add_ledger_entry(selected_c3.clone(), w, cx);
                        }),
                    ))
                    .into_any_element(),
            );
        }
        if matching_ledger.is_empty() {
            ledger_rows.push(kv_sub(
                "Shared Research Ledger (yukon/ledger.json)",
                "No local hypotheses recorded for this track yet.",
                "0 entries",
                cx,
            ));
        } else {
            for (ix, entry) in matching_ledger.iter().take(12).enumerate() {
                let eid = entry.id;
                let timing = entry
                    .median_ms()
                    .map(|m| format!("p50 {m:.2} ms (unverified)"))
                    .or_else(|| entry.baseline_ms.map(|b| format!("base {b:.2} ms")))
                    .unwrap_or_else(|| "no trials".into());
                ledger_rows.push(action_row(
                    end_truncate(&entry.hypothesis, 52),
                    format!(
                        "{} · {} · {} · {}",
                        entry.lens, entry.status, timing, entry.target_file
                    ),
                    (
                        format!("yukon-del-ledger-{ix}"),
                        "Remove",
                        Btn::Ghost,
                        false,
                    ),
                    cx.listener(move |this, _, _, cx| this.delete_ledger_entry(eid, cx)),
                    cx,
                ));
            }
        }
        body = body.child(action_group(
            "yukon-shared-ledger",
            "Local Owner-Only Research Ledger",
            Some("Persisted locally in yukon/ledger.json; readable offline.".into()),
            ledger_rows,
            cx,
        ));
        body.into_any_element()
    }

    fn render_submissions_tab(
        &self,
        sess: &AppSession,
        selected: Option<&YukonTrack>,
        submissions: &[YukonReceipt],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let online = self.is_online_allowed(sess);
        let matching_ops: Vec<&YukonSubmissionOp> = if self.break_ui_mode(cx) == BreakUiMode::Empty
        {
            Vec::new()
        } else {
            self.ops
                .iter()
                .filter(|o| selected.is_none_or(|t| o.track_id == t.id))
                .collect()
        };

        let mut body = col().child(notice_banner(
            NoticeTone::SecurityOrange,
            "Public Submission Review & Owner Confirmation Gate",
            Some(
                concat!(
                    "Strictly separate from discovery and local prep. External dispatch requires ",
                    "Privacy Shield preflight, verified trace-capture OFF, and explicit owner approval."
                )
                .into(),
            ),
            cx,
        ));

        // Trace Privacy Preflight + Public Note Scrubbing
        let mut pre_rows: Vec<AnyElement> = Vec::new();
        if let Some(inputs) = &self.inputs {
            pre_rows.push(
                v_flex()
                    .p_3()
                    .gap_2()
                    .child(quiet_value(
                        "Verify Yukon CLI trace-capture policy & scan submission attribution/note offline",
                        cx,
                    ))
                    .child(Input::new(&inputs.trace_version))
                    .child(Input::new(&inputs.trace_json))
                    .child(Input::new(&inputs.proposal_model))
                    .child(Input::new(&inputs.proposal_harness))
                    .child(Input::new(&inputs.proposal_note))
                    .child(act_btn(
                        "yukon-verify-preflight-btn",
                        "Run Trace Policy & Privacy Preflight",
                        Btn::Primary,
                        cx.listener(|this, _, _, cx| this.run_trace_and_note_preflight(cx)),
                    ))
                    .into_any_element(),
            );
        }
        if let Some(v) = &self.trace_verdict {
            pre_rows.push(kv_sub(
                format!("Trace Policy Verdict (CLI {})", v.cli_version),
                if v.verified_off {
                    "Trace capture verified OFF — trace privacy prerequisite satisfied."
                } else {
                    "Trace capture is ON or unverified — external submission stays blocked."
                },
                pick(v.verified_off, "Verified OFF", "Blocked"),
                cx,
            ));
        } else {
            pre_rows.push(kv_sub(
                "Trace Capture Disclosure",
                "Unknown until verified via structured CLI policy JSON above.",
                "Unverified",
                cx,
            ));
        }
        if let Some(pre) = &self.last_preflight {
            pre_rows.push(kv_sub(
                "Privacy Shield Note Preflight",
                pre.scrubbed_notes
                    .as_deref()
                    .map(|n| end_truncate(n, 84))
                    .unwrap_or_else(|| "No note provided.".into()),
                format!(
                    "{} scrubbed · {}",
                    pre.scrubbed_count,
                    human_plural(pre.findings.len(), "secret", "secrets")
                ),
                cx,
            ));
        }
        body = body.child(action_group(
            "yukon-trace-preflight",
            "Trace Privacy & Public Note Preflight",
            Some("Never executes the yukon CLI automatically; validates policy JSON and scrubs notes offline.".into()),
            pre_rows,
            cx,
        ));

        // Staged & Pending Submission Ops (`list_ops`)
        let mut op_rows: Vec<AnyElement> = Vec::new();
        if matching_ops.is_empty() {
            op_rows.push(kv_sub(
                "Submission Operations (yukon/ops.json)",
                "No staged candidates or proposals yet. Inspect & stage a clean checkout in Runs.",
                "0 ops",
                cx,
            ));
        } else {
            let subs_owned = submissions.to_vec();
            for (ix, op) in matching_ops.iter().take(12).enumerate() {
                let op_id = op.op_id;
                let sha_short = end_truncate(&op.candidate_sha256, 18);
                let attr = match (&op.model, &op.harness) {
                    (Some(m), Some(h)) => format!("{m} / {h}"),
                    _ => "Attribution pending".into(),
                };
                let confirmed = self.owner_confirmed_ops.contains(&op_id);
                let expired = op.is_approval_expired(Utc::now());
                let trace_ok = self.trace_verdict.as_ref().is_some_and(|v| v.verified_off);
                let subs_c = subs_owned.clone();
                let actions = v_flex()
                    .gap_1p5()
                    .p_2()
                    .child(
                        wrap_bar()
                            .justify_between()
                            .child(div().text_xs().font_semibold().child(format!(
                                "{} · {} · {sha_short}…",
                                op.track_title,
                                yukon_op_phase_label(op.phase)
                            )))
                            .child(quiet_value(
                                format!(
                                    "{} · {} · {attr}",
                                    format_bytes(op.total_bytes as u64),
                                    human_plural(op.files.len(), "file", "files")
                                ),
                                cx,
                            )),
                    )
                    .when_some(op.approval_digest.as_deref(), |c, digest| {
                        let short_d = end_truncate(digest, 18);
                        let gate = if expired {
                            "Approval EXPIRED — re-approve required"
                        } else if trace_ok {
                            "Trace policy OFF · CLI submit off by default"
                        } else {
                            "Verify trace policy OFF above before external submit"
                        };
                        c.child(quiet_value(
                            format!("ApprovalBindingV3 {short_d}… · {gate}"),
                            cx,
                        ))
                    })
                    .when_some(op.status_note.clone(), |c, note| {
                        c.child(quiet_value(note, cx))
                    })
                    .when(op.phase == YukonOpPhase::PendingOwnerApproval, |c| {
                        c.child(
                            Checkbox::new(SharedString::from(format!("yukon-owner-ack-{ix}")))
                                .checked(confirmed)
                                .label(concat!(
                                    "Owner confirmation: I reviewed the frozen candidate SHA-256, ",
                                    "attribution, and public disclosure scope."
                                ))
                                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                    if *checked {
                                        this.owner_confirmed_ops.insert(op_id);
                                    } else {
                                        this.owner_confirmed_ops.remove(&op_id);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        wrap_bar()
                            .gap_1p5()
                            .when(op.phase == YukonOpPhase::Staged, |b| {
                                b.child(act_btn(
                                    format!("yukon-propose-op-{ix}"),
                                    "Attach Attribution & Propose",
                                    Btn::Primary,
                                    cx.listener(move |this, _, _, cx| {
                                        this.propose_staged_op(op_id, cx);
                                    }),
                                ))
                            })
                            .when(op.phase == YukonOpPhase::PendingOwnerApproval, |b| {
                                b.child(btn(
                                    format!("yukon-approve-op-{ix}"),
                                    "Approve Locally (ApprovalBindingV3)",
                                    Btn::Primary,
                                    !confirmed || !online,
                                    cx.listener(move |this, _, _, cx| {
                                        this.approve_pending_op(op_id, cx);
                                    }),
                                ))
                            })
                            .when(op.phase.is_dispatched_or_later(), |b| {
                                b.child(act_btn(
                                    format!("yukon-reconcile-op-{ix}"),
                                    "Reconcile Against History",
                                    Btn::Primary,
                                    cx.listener(move |this, _, _, cx| {
                                        this.reconcile_op(op_id, &subs_c, cx);
                                    }),
                                ))
                            })
                            .when(op.phase == YukonOpPhase::NeedsAttention, |b| {
                                b.child(act_btn(
                                    format!("yukon-resolve-op-{ix}"),
                                    "Mark Verified Manually",
                                    Btn::Ghost,
                                    cx.listener(move |this, _, _, cx| {
                                        this.resolve_attention_op(op_id, cx);
                                    }),
                                ))
                            })
                            .when(
                                !op.phase.is_dispatched_or_later()
                                    && op.phase != YukonOpPhase::Withdrawn,
                                |b| {
                                    b.child(act_btn(
                                        format!("yukon-withdraw-op-{ix}"),
                                        "Withdraw",
                                        Btn::Ghost,
                                        cx.listener(move |this, _, _, cx| {
                                            this.withdraw_op(op_id, cx);
                                        }),
                                    ))
                                },
                            ),
                    );
                op_rows.push(actions.into_any_element());
            }
        }
        body = body.child(action_group(
            "yukon-submission-ops",
            "Staged Candidates & Owner Approval Queue",
            Some(
                "At-most-once dispatch locks; never auto-retries ambiguous network attempts."
                    .into(),
            ),
            op_rows,
            cx,
        ));

        // Public History Receipts
        let receipt_rows: Vec<AnyElement> = if submissions.is_empty() {
            vec![kv_sub(
                "Public History Receipts",
                "No public receipts loaded for the selected track yet.",
                "0 receipts",
                cx,
            )]
        } else {
            submissions
                .iter()
                .take(15)
                .map(|r| {
                    let score = r.score.as_deref().unwrap_or("Unscored");
                    let promo = r.promotion_status.as_deref().unwrap_or("");
                    kv_sub(
                        format!("{} · {}", r.solver, r.decision),
                        format!(
                            "Receipt {} · {}",
                            r.id,
                            r.created_at.as_deref().unwrap_or("timestamp unknown")
                        ),
                        if promo.is_empty() {
                            score.to_owned()
                        } else {
                            format!("{score} · {promo}")
                        },
                        cx,
                    )
                })
                .collect()
        };
        body = body.child(action_group(
            "yukon-public-receipts",
            "Public Track Submission History (Read-Only)",
            Some("Decoded directly via cloak_core::yukon::decode_history_bytes.".into()),
            receipt_rows,
            cx,
        ));
        body.into_any_element()
    }

    fn render_settings_tab(&self, sess: &AppSession, cx: &mut Context<Self>) -> AnyElement {
        let tor_live = self.live_tor_proxy(sess);
        let posture_label = match sess.security_profile {
            SecurityProfile::LocalOnly => "Local only (network paused)",
            SecurityProfile::AnonCloud => "Anonymous Cloud (public Yukon reads paused)",
            SecurityProfile::PrivateCloud => pick(
                sess.offline_session_enforced,
                "Offline Session active",
                "Cloud allowed",
            ),
        };
        col()
            .child(action_group(
                "yukon-settings-transport",
                "Yukon Transport & Privacy Controls",
                Some("Public catalog/history reads follow Settings security posture and optional managed Tor.".into()),
                [
                    kv_sub("Global Security Posture", posture_label, format!("Epoch {}", sess.policy_epoch), cx),
                    adaptive_row(
                        "Route Public Yukon Reads via Managed Tor",
                        Some(
                            match &tor_live {
                                Some(ep) => format!("Live managed Tor endpoint detected ({ep})."),
                                None => "Managed Tor is not running (never falls back to hardcoded port 9050)."
                                    .into(),
                            }
                            .into(),
                        ),
                        h_flex()
                            .gap_1()
                            .child(choice_btn(
                                "yukon-tor-off",
                                "Direct HTTPS",
                                !self.via_tor,
                                cx.listener(|this, _, _, cx| {
                                    if this.via_tor {
                                        this.via_tor = false;
                                        this.cancel_active_fetch();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(choice_btn(
                                "yukon-tor-on",
                                "Via Managed Tor",
                                self.via_tor,
                                cx.listener(|this, _, _, cx| {
                                    if !this.via_tor {
                                        this.via_tor = true;
                                        this.cancel_active_fetch();
                                        cx.notify();
                                    }
                                }),
                            )),
                        cx,
                    )
                    .into_any_element(),
                    kv_sub(
                        "Offline Storage Summary",
                        format!(
                            "Catalog: {} · Histories: {} · Ledger: {} · Ops: {}",
                            self.cache
                                .catalog_fetched_at
                                .as_deref()
                                .unwrap_or("Not saved"),
                            self.cache.histories.len(),
                            self.ledger.len(),
                            self.ops.len()
                        ),
                        self.load_state.label(),
                        cx,
                    ),
                    action_row(
                        "Clear Saved Yukon Offline Cache",
                        "Removes cached tracks/histories and non-dispatched local ops. Preserves dispatched recovery locks.",
                        (
                            "yukon-clear-cache-btn",
                            pick(self.confirm_clear_armed, "Confirm Clear Cache", "Clear Saved Cache"),
                            if self.confirm_clear_armed {
                                Btn::Danger
                            } else {
                                Btn::Ghost
                            },
                            sess.locked,
                        ),
                        cx.listener(|this, _, _, cx| this.clear_saved_data(cx)),
                        cx,
                    ),
                ],
                cx,
            ))
            .into_any_element()
    }
}

impl Render for YukonPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_mounted(window, cx);
        let sess = self.session.read(cx).clone();
        let _ = self.sync_session_posture(&sess);
        let compact = window.viewport_size().width < px(640.);
        let ds = self.effective_dataset(self.break_ui_mode(cx));
        let weak = cx.weak_entity();

        let state_tone = match &ds.load_state {
            YukonLoadState::OfflineCached => PrivacyBadgeTone::LocalOnly,
            YukonLoadState::Partial => PrivacyBadgeTone::PrivateCloud,
            YukonLoadState::Failed { .. } => PrivacyBadgeTone::Caution,
            YukonLoadState::NotLoaded | YukonLoadState::Empty => PrivacyBadgeTone::Neutral,
        };
        let sync_badge = match (&self.live_synced_at, self.is_online_allowed(&sess)) {
            (Some(_), true) => "Live synced · Cached offline",
            (None, false) => "Offline mode · Cache readable",
            _ => ds.load_state.label(),
        };

        let sub_body = match self.active_sub_tab {
            YukonSubTab::Challenges => self.render_challenges_tab(&sess, &ds, compact, cx),
            YukonSubTab::Runs => self.render_runs_tab(ds.selected.as_ref(), cx),
            YukonSubTab::Submissions => {
                self.render_submissions_tab(&sess, ds.selected.as_ref(), &ds.submissions, cx)
            }
            YukonSubTab::Settings => self.render_settings_tab(&sess, cx),
        };

        col()
            .id("yukon-workbench-panel")
            .child(section_header(
                "Yukon Research Workbench",
                Some(
                    "Discovery, supervised local prep, and explicit owner-confirmed submission review."
                        .into(),
                ),
                cx,
            ))
            .child(
                wrap_bar()
                    .gap_1p5()
                    .child(privacy_pill(
                        format!("State: {}", ds.load_state.label()),
                        state_tone,
                        cx,
                    ))
                    .child(status_pill(sync_badge, NoticeTone::Neutral, cx))
                    .when_some(ds.selected.as_ref(), |bar, t| {
                        bar.child(status_pill(
                            format!("Track: {}", end_truncate(&t.title, 28)),
                            NoticeTone::InfoBlue,
                            cx,
                        ))
                    }),
            )
            .when_some(self.error.clone(), |el, err| {
                el.child(notice_banner(NoticeTone::ErrorRed, err, None, cx))
            })
            .when_some(self.partial_warning.clone(), |el, warn| {
                el.child(notice_banner(NoticeTone::SecurityOrange, warn, None, cx))
            })
            .when_some(self.notice.clone(), |el, note| {
                el.child(notice_banner(NoticeTone::InfoBlue, note, None, cx))
            })
            .child(choice_strip(
                "yukon-subtabs",
                YukonSubTab::ITEMS,
                self.active_sub_tab,
                move |tab, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.active_sub_tab = tab;
                        this.confirm_clear_armed = false;
                        cx.notify();
                    });
                },
            ))
            .child(sub_body)
    }
}

/// Builds a BreakUI preview cache strictly through the real `decode_catalog_bytes`,
/// `decode_history_bytes`, and `rank_leaderboard` pipeline (NEVER used in `BreakUiMode::Normal`).
fn build_break_ui_preview_cache(mode: BreakUiMode) -> YukonOfflineCache {
    let mut cache = YukonOfflineCache::default();
    let arm_id = Uuid::parse_str("7fad96f1-b6aa-4799-9fa9-39ea77e9ebf6").expect("arm uuid");
    let eval_id = Uuid::parse_str("11111111-1111-1111-1111-111111111111").expect("eval uuid");
    let pareto_id = Uuid::parse_str("22222222-2222-2222-2222-222222222222").expect("pareto uuid");
    let pareto_eval = Uuid::parse_str("33333333-3333-3333-3333-333333333333").expect("peval uuid");
    let catalog_json = serde_json::json!({
        "benchmarks": [
            {
                "id": arm_id,
                "name": if mode == BreakUiMode::WorstCase {
                    "labinius-fast-arm-preview-with-very-long-unbreakable-benchmark-identifier"
                } else {
                    "labinius-fast-arm"
                },
                "status": "open",
                "hidden": false,
                "activeEvaluationId": eval_id,
                "mode": "scalar",
                "direction": "-",
                "currentBestScoreExact": "1.82",
                "editablePaths": ["solution-arm"]
            },
            {
                "id": pareto_id,
                "name": "kv-cache-pareto-preview",
                "status": "open",
                "hidden": false,
                "activeEvaluationId": pareto_eval,
                "mode": "pareto",
                "objectives": [
                    { "name": "Latency (ms)", "direction": "-" },
                    { "name": "Accuracy (%)", "direction": "+" }
                ],
                "editablePaths": ["solution"]
            }
        ]
    });
    let fetched_at = "2026-01-01T00:00:00Z".to_owned();
    let _ = decode_and_ingest_catalog_bytes(
        &mut cache,
        &serde_json::to_vec(&catalog_json).unwrap_or_default(),
        fetched_at.clone(),
    );
    let hist_arm = serde_json::json!({
        "submissions": [
            {
                "id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa1",
                "benchmarkId": arm_id,
                "evaluationId": eval_id,
                "solverAccountId": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb1",
                "solverUsername": "preview-alice",
                "status": "accepted",
                "createdAt": "2026-01-01T00:01:00Z",
                "officialScoreExact": "2.45"
            },
            {
                "id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa2",
                "benchmarkId": arm_id,
                "evaluationId": eval_id,
                "solverAccountId": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb2",
                "solverUsername": "preview-bob",
                "status": "accepted",
                "promotionStatus": "promoted",
                "createdAt": "2026-01-01T00:02:00Z",
                "officialScoreExact": "1.82"
            }
        ]
    });
    let arm_eval_key = format!("{eval_id}:scalar:-");
    let _ = decode_and_ingest_history_bytes(
        &mut cache,
        arm_id,
        &arm_eval_key,
        &serde_json::to_vec(&hist_arm).unwrap_or_default(),
        fetched_at.clone(),
    );
    let hist_pareto = serde_json::json!({
        "submissions": [
            {
                "id": "cccccccc-cccc-cccc-cccc-ccccccccccc1",
                "benchmarkId": pareto_id,
                "evaluationId": pareto_eval,
                "solverAccountId": "dddddddd-dddd-dddd-dddd-ddddddddddd1",
                "solverUsername": "pareto-fast",
                "status": "accepted",
                "promotionStatus": "promoted",
                "createdAt": "2026-01-01T00:01:00Z",
                "objectiveScores": [1.4, 92.5]
            },
            {
                "id": "cccccccc-cccc-cccc-cccc-ccccccccccc2",
                "benchmarkId": pareto_id,
                "evaluationId": pareto_eval,
                "solverAccountId": "dddddddd-dddd-dddd-dddd-ddddddddddd2",
                "solverUsername": "pareto-accurate",
                "status": "accepted",
                "createdAt": "2026-01-01T00:02:00Z",
                "objectiveScores": [2.8, 97.1]
            },
            {
                "id": "cccccccc-cccc-cccc-cccc-ccccccccccc3",
                "benchmarkId": pareto_id,
                "evaluationId": pareto_eval,
                "solverAccountId": "dddddddd-dddd-dddd-dddd-ddddddddddd3",
                "solverUsername": "pareto-dominated",
                "status": "accepted",
                "createdAt": "2026-01-01T00:03:00Z",
                "objectiveScores": [3.5, 90.0]
            }
        ]
    });
    let pareto_eval_key = format!("{pareto_eval}:pareto:-+");
    let _ = decode_and_ingest_history_bytes(
        &mut cache,
        pareto_id,
        &pareto_eval_key,
        &serde_json::to_vec(&hist_pareto).unwrap_or_default(),
        fetched_at,
    );
    cache
}

fn parse_positive_ms_token(raw: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    match trimmed.parse::<f64>() {
        Ok(v) if v.is_finite() && v > 0.0 => Ok(v),
        _ => Err(trimmed.to_owned()),
    }
}

fn parse_optional_positive_ms(raw: &str) -> Result<Option<f64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    parse_positive_ms_token(trimmed).map(Some)
}

fn parse_trial_ms_tokens(raw: &str) -> Result<Vec<f64>, String> {
    let mut parsed = Vec::new();
    for tok in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        if tok.is_empty() {
            continue;
        }
        parsed.push(parse_positive_ms_token(tok)?);
    }
    Ok(parsed)
}

/// Downsamples frontier progression points while ALWAYS preserving the selected receipt (if any),
/// the first point, the latest frontier record, and the final point in the timeline.
fn downsample_frontier_points<'a>(
    points: &[&'a YukonFrontierPoint],
    max_bars: usize,
    selected_receipt_id: Option<Uuid>,
) -> Vec<&'a YukonFrontierPoint> {
    if points.len() <= max_bars || max_bars == 0 {
        return points.to_vec();
    }
    let selected_idx = selected_receipt_id.and_then(|rid| points.iter().position(|p| p.id == rid));
    if max_bars == 1 {
        return selected_idx
            .map(|i| points[i])
            .or_else(|| points.iter().rev().find(|p| p.is_record).copied())
            .or_else(|| points.last().copied())
            .into_iter()
            .collect();
    }
    let last_idx = points.len() - 1;
    let latest_rec_idx = points.iter().rposition(|p| p.is_record);
    let mut keep = BTreeSet::new();
    if let Some(si) = selected_idx {
        keep.insert(si);
    }
    if keep.len() < max_bars {
        keep.insert(last_idx);
    }
    if keep.len() < max_bars
        && let Some(ri) = latest_rec_idx
    {
        keep.insert(ri);
    }
    if keep.len() < max_bars {
        keep.insert(0usize);
    }
    // Prefer promoted & record points in reverse chronological order so recent milestones stay.
    for idx in (0..points.len()).rev() {
        if keep.len() >= max_bars {
            break;
        }
        if points[idx].promoted || points[idx].is_record {
            keep.insert(idx);
        }
    }
    // Fill remaining slots evenly across the timeline.
    if keep.len() < max_bars {
        let slots = max_bars - keep.len();
        for s in 1..=slots {
            let idx = (s * last_idx) / (slots + 1);
            keep.insert(idx);
        }
        for idx in (0..points.len()).rev() {
            if keep.len() >= max_bars {
                break;
            }
            keep.insert(idx);
        }
    }
    keep.into_iter().map(|i| points[i]).collect()
}

const fn yukon_op_phase_label(phase: YukonOpPhase) -> &'static str {
    match phase {
        YukonOpPhase::Staged => "Staged",
        YukonOpPhase::PendingOwnerApproval => "Pending owner approval",
        YukonOpPhase::Approved => "Approved",
        YukonOpPhase::Dispatched => "Dispatched",
        YukonOpPhase::CheckingSubmission => "Checking submission",
        YukonOpPhase::NeedsAttention => "Needs attention",
        YukonOpPhase::Accepted => "Accepted",
        YukonOpPhase::Rejected => "Rejected",
        YukonOpPhase::Promoted => "Promoted",
        YukonOpPhase::Cancelled => "Cancelled",
        YukonOpPhase::Withdrawn => "Withdrawn",
    }
}

pub(super) fn on_yukon_break_ui_changed(window_id: &str, mode: BreakUiMode, cx: &mut App) {
    if !cx.has_global::<YukonUiGlobal>() {
        return;
    }
    if let Some(existing) = cx.global::<YukonUiGlobal>().windows.get(window_id).cloned() {
        existing.update(cx, |v, cx| v.on_break_ui_mode_changed(mode, cx));
    }
}

fn yukon_panel_entity(
    window_id: &str,
    service: DesktopService,
    session: Entity<AppSession>,
    workspace: WeakEntity<WorkspaceWindow>,
    work_view: WeakEntity<WorkWorkbenchView>,
    cx: &mut App,
) -> Entity<YukonPanelView> {
    if !cx.has_global::<YukonUiGlobal>() {
        cx.set_global(YukonUiGlobal::default());
    }
    if let Some(existing) = cx.global::<YukonUiGlobal>().windows.get(window_id).cloned() {
        return existing;
    }
    let wid = window_id.to_owned();
    let created =
        cx.new(|cx| YukonPanelView::new(wid.clone(), service, session, workspace, work_view, cx));
    cx.global_mut::<YukonUiGlobal>()
        .windows
        .insert(wid, created.clone());
    created
}

impl WorkWorkbenchView {
    pub(super) fn render_yukon_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        yukon_panel_entity(
            &self.window_id,
            self.service.clone(),
            self.session.clone(),
            self.workspace.clone(),
            cx.entity().downgrade(),
            cx,
        )
    }
}
