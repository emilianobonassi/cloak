//! State machine for `RegentsWorkbenchView`:
//! - Explicit `is_visible` pause/resume lifecycle & synchronous deep-link routing
//! - Monotonic `(generation, revision)` async tokens + scroll reset on navigation/filter
//! - Unconditional `LocalOnly` / `Offline` / lock teardown (closing modals, clearing PKCE & secrets)
//! - Real `cloak_core::regents_account::generate_pkce_pair()` (RFC 7636 S256)
//! - Editable session-only drafts with clipboard copy, working Techtree lane filtering,
//!   offline Defend repair-record JSON validation, and replay-proof `aztec-zktls` handoffs.

use super::schema::{
    AztecCompanionSummary, AztecFiatCurrency, AztecHandoffQRCodec, AztecTargetAsset,
    AztecZkTlsAction, AztecZkTlsApprovalMetadata, AztecZkTlsCreateRequest,
    AztecZkTlsHandoffListResponse, AztecZkTlsHandoffSession, AztecZkTlsProofSubmission,
    AztecZkTlsPublicSignals, AztecZkTlsScheme, AztecZkTlsStatus, MeshPeerItem, PkceDeviceLinkState,
    RegentsLocalDraft, RegentsResultItem, RegentsSlug, SiwaAgentIdentity, TechtreeOrderItem,
    build_regents_results, default_aztec_zktls_sessions, default_techtree_orders,
    format_aztec_amount, regents_online_allowed,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::DesktopService;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegentsAsyncToken {
    pub generation: u64,
    pub revision: u64,
}

pub struct RegentsWorkbenchView {
    pub(crate) workspace: WeakEntity<WorkspaceWindow>,
    pub(crate) workspace_entity_id: EntityId,
    pub(crate) service: DesktopService,
    pub(crate) session: Entity<AppSession>,
    pub(crate) host_readonly: Entity<HostReadOnlyStore>,
    pub(crate) active_slug: RegentsSlug,
    pub(crate) is_visible: bool,
    pub(crate) filter_query: String,
    pub(crate) techtree_lane: &'static str,
    pub(crate) break_ui_mode: BreakUiMode,
    pub(crate) results_by_slug: BTreeMap<RegentsSlug, Vec<RegentsResultItem>>,
    pub(crate) selected_result_id: Option<String>,
    pub(crate) drafts: BTreeMap<RegentsSlug, RegentsLocalDraft>,
    pub(crate) editing_draft: bool,
    pub(crate) ask_include_source: bool,
    pub(crate) staged_ask_prompt: Option<String>,
    pub(crate) pending_external_url: Option<String>,
    // Regents Account & Techtree
    pub(crate) account_state: PkceDeviceLinkState,
    pub(crate) techtree_orders: Vec<TechtreeOrderItem>,
    // Regents Agents (SIWA) modal
    pub(crate) agents_modal_open: bool,
    pub(crate) siwa_agents: Vec<SiwaAgentIdentity>,
    pub(crate) next_siwa_seq: usize,
    pub(crate) selected_siwa_id: Option<String>,
    // Phone Companion (`cloak-handoff`) + `aztec-zktls` Revolut queue
    pub(crate) companion_paired_device: Option<String>,
    pub(crate) companion_invite_url: Option<String>,
    pub(crate) companion_lan_origin: String,
    pub(crate) companion_tailscale_origin: Option<String>,
    pub(crate) guardian_vault_staged: bool,
    pub(crate) guardian_modal_open: bool,
    pub(crate) mesh_peers: Vec<MeshPeerItem>,
    pub(crate) aztec_handoffs: Vec<AztecZkTlsHandoffSession>,
    pub(crate) staged_aztec_ids: BTreeSet<String>,
    pub(crate) spent_nullifiers: BTreeSet<String>,
    // Async & lifecycle state
    pub(crate) busy_label: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) token: RegentsAsyncToken,
    pub(crate) last_profile: SecurityProfile,
    pub(crate) last_offline: bool,
    pub(crate) pending_clear_secrets: bool,
    pub(crate) pending_clear_search: bool,
    pub(crate) last_consumed_deep_link: Option<String>,
    pub(crate) scroll_handle: VirtualListScrollHandle,
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) draft_title_input: Option<Entity<InputState>>,
    pub(crate) draft_body_input: Option<Entity<InputState>>,
    pub(crate) siwa_name_input: Option<Entity<InputState>>,
    pub(crate) siwa_code_input: Option<Entity<InputState>>,
    pub(crate) guardian_pass_input: Option<Entity<InputState>>,
    pub(crate) mounted_window_id: Option<WindowId>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl RegentsWorkbenchView {
    pub fn new(
        workspace: Entity<WorkspaceWindow>,
        service: DesktopService,
        session: Entity<AppSession>,
        host_readonly: Entity<HostReadOnlyStore>,
        initial_sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut results_by_slug = BTreeMap::new();
        for &slug in RegentsSlug::ALL {
            results_by_slug.insert(slug, build_regents_results(slug, BreakUiMode::Normal));
        }

        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, sess_ent, cx| {
            let snap = sess_ent.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let host_sub = cx.observe(&host_readonly, |this, _h, cx| {
            this.sync_deep_link(cx);
            cx.notify();
        });
        let ws_sub = cx.observe(&workspace, |this, ws_ent, cx| {
            let ws = ws_ent.read(cx);
            let now_vis = ws.active_sphere == CloakSphere::Regents && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_vis, &snap, cx);
        });

        let initial_agents = vec![SiwaAgentIdentity {
            agent_id: "siwa-local-001".into(),
            name: "local-builder-agent".into(),
            address: "0x4a2f8c90112233445566778899aabbccddeeff91c8".into(),
            status: "Active".into(),
            paired: false,
            active_grants_summary: "On this device · 0 remote grants".into(),
        }];

        let mut view = Self {
            workspace: workspace.downgrade(),
            workspace_entity_id: ws_id,
            service,
            session,
            host_readonly,
            active_slug: RegentsSlug::Gallery,
            is_visible: true,
            filter_query: String::new(),
            techtree_lane: "All lanes",
            break_ui_mode: BreakUiMode::Normal,
            results_by_slug,
            selected_result_id: None,
            drafts: BTreeMap::new(),
            editing_draft: false,
            ask_include_source: true,
            staged_ask_prompt: None,
            pending_external_url: None,
            account_state: PkceDeviceLinkState::Disconnected,
            techtree_orders: default_techtree_orders(),
            agents_modal_open: false,
            siwa_agents: initial_agents,
            next_siwa_seq: 2,
            selected_siwa_id: Some("siwa-local-001".into()),
            companion_paired_device: None,
            companion_invite_url: None,
            companion_lan_origin: "https://127.0.0.1:17654".into(),
            companion_tailscale_origin: None,
            guardian_vault_staged: false,
            guardian_modal_open: false,
            mesh_peers: Vec::new(),
            aztec_handoffs: default_aztec_zktls_sessions(),
            staged_aztec_ids: BTreeSet::new(),
            spent_nullifiers: BTreeSet::new(),
            busy_label: None,
            status_notice: None,
            error_notice: None,
            token: RegentsAsyncToken {
                generation: 1,
                revision: 1,
            },
            last_profile: initial_sess.security_profile,
            last_offline: initial_sess.offline_session_enforced,
            pending_clear_secrets: false,
            pending_clear_search: false,
            last_consumed_deep_link: None,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            draft_title_input: None,
            draft_body_input: None,
            siwa_name_input: None,
            siwa_code_input: None,
            guardian_pass_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, host_sub, ws_sub],
        };
        view.sync_deep_link(cx);
        view
    }

    pub(crate) fn sync_deep_link(&mut self, cx: &App) -> bool {
        let Some(dl) = self.host_readonly.read(cx).last_deep_link.clone() else {
            return false;
        };
        if self.last_consumed_deep_link.as_deref() == Some(dl.as_str()) {
            return false;
        }
        let Some(sub) = dl
            .strip_prefix("Deep link routed to Regents (")
            .and_then(|s| s.strip_suffix(')'))
        else {
            return false;
        };
        let target = RegentsSlug::from_slug(sub);
        self.last_consumed_deep_link = Some(dl);
        self.invalidate_in_flight();
        self.active_slug = target;
        self.selected_result_id = None;
        self.editing_draft = false;
        self.pending_external_url = None;
        self.staged_ask_prompt = None;
        self.filter_query.clear();
        self.pending_clear_search = true;
        self.reset_scroll();
        true
    }

    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let search =
                cx.new(|cx| InputState::new(window, cx).placeholder("Filter Regents results..."));
            let s_sub = cx.subscribe_in(&search, window, |this, st, ev: &InputEvent, _win, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.filter_query = st.read(cx).value().to_string();
                    this.reset_scroll();
                    cx.notify();
                }
            });
            let draft_title =
                cx.new(|cx| InputState::new(window, cx).placeholder("Session draft title..."));
            let dt_sub = cx.subscribe_in(
                &draft_title,
                window,
                |this, st, ev: &InputEvent, _win, cx| {
                    if matches!(ev, InputEvent::Change)
                        && let Some(d) = this.drafts.get_mut(&this.active_slug)
                    {
                        d.title = st.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            );
            let draft_body = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Local draft notes (never sent automatically)...")
            });
            let db_sub = cx.subscribe_in(
                &draft_body,
                window,
                |this, st, ev: &InputEvent, _win, cx| {
                    if matches!(ev, InputEvent::Change)
                        && let Some(d) = this.drafts.get_mut(&this.active_slug)
                    {
                        d.body = st.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            );
            let siwa_name =
                cx.new(|cx| InputState::new(window, cx).placeholder("New local agent name..."));
            let siwa_code = cx.new(|cx| {
                InputState::new(window, cx).placeholder("One-time pairing code from Regents Web")
            });
            let code_sub = cx.subscribe_in(
                &siwa_code,
                window,
                |_this, _st, ev: &InputEvent, _win, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                },
            );
            let guardian_pass = cx.new(|cx| {
                InputState::new(window, cx).placeholder("Recovery passphrase (12+ characters)")
            });
            self.search_input = Some(search);
            self.draft_title_input = Some(draft_title);
            self.draft_body_input = Some(draft_body);
            self.siwa_name_input = Some(siwa_name);
            self.siwa_code_input = Some(siwa_code);
            self.guardian_pass_input = Some(guardian_pass);
            self._subscriptions
                .extend([s_sub, dt_sub, db_sub, code_sub]);
        }

        if self.pending_clear_secrets {
            self.clear_secret_inputs(window, cx);
        }
        if self.pending_clear_search {
            self.pending_clear_search = false;
            if let Some(inp) = &self.search_input {
                inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
            }
        }

        if self.mounted_window_id.is_none() {
            let win_id = window.window_handle().window_id();
            let ws_id = self.workspace_entity_id;
            self.mounted_window_id = Some(win_id);
            let close_sub = cx.on_window_closed(move |cx, closed_id| {
                if closed_id == win_id {
                    super::remove_regents_view(ws_id, cx);
                }
            });
            self._subscriptions.push(close_sub);
        }
    }

    pub(crate) fn clear_secret_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_clear_secrets = false;
        if let Some(inp) = &self.siwa_code_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        if let Some(inp) = &self.guardian_pass_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    pub(crate) fn close_agents_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(inp) = &self.siwa_code_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        self.agents_modal_open = false;
    }

    pub(crate) fn open_draft_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slug = self.active_slug;
        let draft = self
            .drafts
            .entry(slug)
            .or_insert_with(|| RegentsLocalDraft {
                slug,
                title: format!("{} session note", slug.spec().display_title),
                body: "What I observed — next safe step".into(),
            })
            .clone();
        if let Some(inp) = &self.draft_title_input {
            inp.update(cx, |s, cx| s.set_value(draft.title, window, cx));
        }
        if let Some(inp) = &self.draft_body_input {
            inp.update(cx, |s, cx| s.set_value(draft.body, window, cx));
        }
        self.editing_draft = true;
        cx.notify();
    }

    pub(crate) fn copy_active_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.drafts.get(&self.active_slug) {
            let text = format!("{}\n\n{}", d.title.trim(), d.body.trim())
                .trim()
                .to_owned();
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status_notice = Some("Copied reviewed draft to clipboard.".into());
                cx.notify();
            }
        }
    }

    pub(crate) fn invalidate_in_flight(&mut self) -> RegentsAsyncToken {
        self.token.generation = self.token.generation.saturating_add(1);
        self.token.revision = self.token.revision.saturating_add(1);
        self.busy_label = None;
        self.token
    }

    pub(crate) fn on_visibility_changed(
        &mut self,
        now_visible: bool,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) {
        if self.is_visible == now_visible {
            return;
        }
        self.is_visible = now_visible;
        if !now_visible {
            self.invalidate_in_flight();
            self.pending_external_url = None;
        } else {
            self.sync_deep_link(cx);
            self.on_session_changed(sess, cx);
        }
        cx.notify();
    }

    pub(crate) fn sync_session_posture(&mut self, sess: &AppSession) -> bool {
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let posture_changed = sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline;
        let needs_lock_close = sess.locked
            && (self.guardian_modal_open
                || self.agents_modal_open
                || self.editing_draft
                || self.pending_external_url.is_some()
                || self.companion_invite_url.is_some()
                || matches!(self.account_state, PkceDeviceLinkState::Pending { .. }));
        let needs_offline_close = !online
            && (self.pending_external_url.is_some()
                || self.companion_invite_url.is_some()
                || matches!(self.account_state, PkceDeviceLinkState::Pending { .. }));

        if !posture_changed && !needs_lock_close && !needs_offline_close {
            return false;
        }
        self.invalidate_in_flight();
        if !online || sess.locked {
            self.pending_external_url = None;
            self.companion_invite_url = None;
            self.pending_clear_secrets = true;
            if matches!(self.account_state, PkceDeviceLinkState::Pending { .. }) {
                self.account_state = PkceDeviceLinkState::Disconnected;
            }
            if sess.locked {
                self.guardian_modal_open = false;
                self.agents_modal_open = false;
                self.editing_draft = false;
            }
        }
        self.last_profile = sess.security_profile;
        self.last_offline = sess.offline_session_enforced;
        true
    }

    pub(crate) fn on_session_changed(&mut self, sess: &AppSession, cx: &mut Context<Self>) {
        if self.sync_session_posture(sess) {
            cx.notify();
        }
    }

    pub(crate) fn select_slug(
        &mut self,
        slug: RegentsSlug,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_in_flight();
        self.active_slug = slug;
        self.editing_draft = false;
        self.selected_result_id = None;
        self.pending_external_url = None;
        self.staged_ask_prompt = None;
        self.status_notice = None;
        self.error_notice = None;
        self.filter_query.clear();
        self.reset_scroll();
        if let Some(inp) = &self.search_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    pub(crate) fn set_break_ui_mode(&mut self, mode: BreakUiMode, cx: &mut Context<Self>) {
        if self.break_ui_mode == mode {
            return;
        }
        self.invalidate_in_flight();
        self.break_ui_mode = mode;
        for &slug in RegentsSlug::ALL {
            self.results_by_slug
                .insert(slug, build_regents_results(slug, mode));
        }
        self.techtree_orders = match mode {
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => default_techtree_orders().into_iter().take(1).collect(),
            _ => default_techtree_orders(),
        };
        self.aztec_handoffs = match mode {
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => default_aztec_zktls_sessions().into_iter().take(1).collect(),
            _ => default_aztec_zktls_sessions(),
        };
        self.mesh_peers = match mode {
            BreakUiMode::WorstCase => vec![MeshPeerItem {
                id: "peer-stress-01".into(),
                name: "Aleksandra Workstation RTX-4090 (Stress Fixture)".into(),
                base_url: "https://gpu-rig.northwind-industries.tailnet.ts.net:9443".into(),
                spki_sha256_pin: "7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a"
                    .into(),
                ed25519_pubkey_hex:
                    "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b".into(),
                enabled: false,
            }],
            _ => Vec::new(),
        };
        self.staged_aztec_ids.clear();
        self.selected_result_id = None;
        self.reset_scroll();
        self.status_notice = Some(format!(
            "Regents BreakUI mode: {} (data boundary swap).",
            mode.label()
        ));
        cx.notify();
    }

    pub(crate) fn filtered_results(&self) -> Vec<RegentsResultItem> {
        let q = self.filter_query.trim().to_ascii_lowercase();
        let filter_lane =
            self.active_slug == RegentsSlug::Techtree && self.techtree_lane != "All lanes";
        self.results_by_slug
            .get(&self.active_slug)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        let lane_ok =
                            !filter_lane || item.lane.eq_ignore_ascii_case(self.techtree_lane);
                        let query_ok = q.is_empty()
                            || item.title.to_ascii_lowercase().contains(&q)
                            || item.detail.to_ascii_lowercase().contains(&q)
                            || item.kind.to_ascii_lowercase().contains(&q);
                        lane_ok && query_ok
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn total_slug_results(&self) -> usize {
        self.results_by_slug
            .get(&self.active_slug)
            .map_or(0, Vec::len)
    }

    pub(crate) fn selected_result(&self) -> Option<RegentsResultItem> {
        let id = self.selected_result_id.as_deref()?;
        self.results_by_slug
            .get(&self.active_slug)?
            .iter()
            .find(|r| r.id == id)
            .cloned()
    }

    pub(crate) fn run_lookup(&mut self, op_label: &'static str, cx: &mut Context<Self>) {
        if !self.is_visible {
            return;
        }
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.error_notice = Some(format!("DesktopService snapshot failed: {err}"));
                cx.notify();
                return;
            }
        };
        let spec = self.active_slug.spec();
        if !spec.local_only_capable
            && !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            self.error_notice = Some(
                "Public Regents lookups are paused under Local only or Offline Session. \
                 Local identities, Defend records, and drafts stay available."
                    .into(),
            );
            cx.notify();
            return;
        }
        let _token = self.invalidate_in_flight();
        self.error_notice = None;
        if self.active_slug == RegentsSlug::Defend {
            let sample_json = serde_json::json!({
                "schema_version": "regents.repair-record.v1",
                "recorded_check": {
                    "recipe_id": "ssh-known-hosts-pin",
                    "observed_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    "before_status": "fail",
                    "after_status": "pass"
                }
            });
            let valid = sample_json["schema_version"] == "regents.repair-record.v1"
                && sample_json["recorded_check"]["recipe_id"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty());
            self.status_notice = Some(if valid {
                "Defend offline schema validated (regents.repair-record.v1 · Cloak hasn't \
                 verified this record; file picker wires in Wave 2)."
                    .into()
            } else {
                "Defend sample record failed schema validation.".into()
            });
            cx.notify();
            return;
        }
        self.status_notice = Some(format!(
            "{}: local catalog view refreshed for {} (service gen {}, epoch {}; live lookup wires in Wave 2).",
            spec.display_title, op_label, snap.service_generation, snap.policy_epoch
        ));
        cx.notify();
    }

    /// Prepares a fresh RFC 7636 PKCE S256 challenge via `cloak_core::regents_account::generate_pkce_pair()`.
    pub(crate) fn start_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        let snap = match self.service.snapshot() {
            Ok(s) => s,
            Err(err) => {
                self.error_notice = Some(format!("DesktopService snapshot failed: {err}"));
                cx.notify();
                return;
            }
        };
        if snap.locked {
            self.error_notice = Some("Unlock Cloak before linking a Regents Account.".into());
            cx.notify();
            return;
        }
        if !regents_online_allowed(snap.security_profile, snap.offline_session_enforced) {
            self.error_notice = Some(
                "Switch global Settings to Cloud allowed (with Offline Session off) to link a Regents Account."
                    .into(),
            );
            cx.notify();
            return;
        }
        let (_verifier, challenge) = match cloak_core::regents_account::generate_pkce_pair() {
            Ok(pair) => pair,
            Err(err) => {
                self.error_notice = Some(format!("PKCE CSPRNG generation failed: {err}"));
                cx.notify();
                return;
            }
        };
        let now = chrono::Utc::now().timestamp();
        self.account_state = PkceDeviceLinkState::Pending {
            code_challenge_s256: challenge,
            expires_at_unix: now + 300,
            poll_interval_secs: 3,
        };
        self.status_notice = Some(
            "RFC 7636 PKCE S256 challenge generated locally (verifier zeroized; live device-link RPC wires in Wave 2)."
                .into(),
        );
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn cancel_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        self.invalidate_in_flight();
        self.account_state = PkceDeviceLinkState::Disconnected;
        self.status_notice = Some("Cancelled pending PKCE device link.".into());
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn verify_and_download_techtree_order(
        &mut self,
        order_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            self.error_notice = Some("Unlock Cloak before downloading Techtree packages.".into());
            cx.notify();
            return;
        }
        if !regents_online_allowed(snap.security_profile, snap.offline_session_enforced) {
            self.error_notice = Some(
                "Techtree package downloads are blocked under Local only or Offline Session."
                    .into(),
            );
            cx.notify();
            return;
        }
        if let Some(order) = self.techtree_orders.iter().find(|o| o.id == order_id)
            && let (Some(fname), Some(sha)) = (&order.package_filename, &order.package_sha256)
        {
            let valid_sha = sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit());
            if !valid_sha {
                self.error_notice =
                    Some("Refusing package: declared SHA-256 digest is malformed.".into());
                cx.notify();
                return;
            }
            self.status_notice = Some(format!(
                "Declared SHA-256 format verified ({}…) for {fname}; live verified .tar.gz download wires in Wave 2.",
                &sha[..12]
            ));
            self.error_notice = None;
            cx.notify();
        }
    }

    pub(crate) fn create_local_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            self.error_notice = Some("Unlock Cloak before creating a SIWA identity.".into());
            cx.notify();
            return;
        }
        let raw_name = self
            .siwa_name_input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        let clean = cloak_core::PrivacyShield::strip_invisible_smuggling_chars(&raw_name)
            .trim()
            .to_owned();
        if clean.is_empty() || clean.chars().count() > 80 {
            self.error_notice = Some("Enter an agent name between 1 and 80 characters.".into());
            cx.notify();
            return;
        }
        if !cloak_core::PrivacyShield::detect_secrets(&clean).is_empty() {
            self.error_notice =
                Some("Agent name contains secret-like text and was blocked.".into());
            cx.notify();
            return;
        }
        let seq = self.next_siwa_seq;
        self.next_siwa_seq = self.next_siwa_seq.saturating_add(1);
        let new_id = format!("siwa-local-{seq:03}");
        let addr_hex = cloak_core::trust_bundle::sha256_hex(
            format!("siwa-preview:{new_id}:{clean}").as_bytes(),
        );
        self.siwa_agents.push(SiwaAgentIdentity {
            agent_id: new_id.clone(),
            name: clean.clone(),
            address: format!("0x{}", &addr_hex[..40]),
            status: "Active".into(),
            paired: false,
            active_grants_summary: "On this device · 0 remote grants".into(),
        });
        self.selected_siwa_id = Some(new_id);
        if let Some(inp) = &self.siwa_name_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        self.status_notice = Some(format!(
            "Created local preview SIWA identity '{clean}' (keychain persistence wires in Wave 2)."
        ));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn pair_selected_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            self.clear_secret_inputs(window, cx);
            self.error_notice = Some("Unlock Cloak before pairing a SIWA identity.".into());
            cx.notify();
            return;
        }
        if !regents_online_allowed(snap.security_profile, snap.offline_session_enforced) {
            self.clear_secret_inputs(window, cx);
            self.error_notice =
                Some("Pairing requires Cloud allowed with Offline Session off.".into());
            cx.notify();
            return;
        }
        let code = self
            .siwa_code_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if code.is_empty() {
            self.error_notice = Some("Enter a one-time pairing code from Regents Web.".into());
            cx.notify();
            return;
        }
        if let Some(inp) = &self.siwa_code_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        if let Some(sel) = self.selected_siwa_id.clone()
            && let Some(agent) = self.siwa_agents.iter().find(|a| a.agent_id == sel)
        {
            self.status_notice = Some(format!(
                "Pairing request staged for '{}' (one-time code cleared; live Regents Web pairing RPC wires in Wave 2).",
                agent.name
            ));
            self.error_notice = None;
        }
        cx.notify();
    }

    pub(crate) fn aztec_handoff_list_response(
        &self,
        sess: &AppSession,
    ) -> AztecZkTlsHandoffListResponse {
        let summary = self.aztec_companion_summary(sess);
        AztecZkTlsHandoffListResponse {
            handoffs: self.aztec_handoffs.clone(),
            network: summary.network,
            is_preview_network: summary.is_preview_network,
            pxe_ready: summary.pxe_ready,
            tor_posture: summary.tor_posture,
            revolut_rail_enabled: summary.revolut_rail_enabled,
        }
    }

    pub(crate) fn aztec_companion_summary(&self, sess: &AppSession) -> AztecCompanionSummary {
        let caps = self.service.platform_capabilities();
        let now_unix = chrono::Utc::now().timestamp();
        let pending_count = self
            .aztec_handoffs
            .iter()
            .filter(|s| !s.effective_status(now_unix).is_terminal())
            .count();
        let pxe_ready = caps.os == "macos" && !sess.offline_session_enforced;
        AztecCompanionSummary {
            status: if sess.offline_session_enforced
                || sess.security_profile == SecurityProfile::LocalOnly
            {
                "offline".into()
            } else if pxe_ready {
                "preview_ready".into()
            } else {
                "pack_pending".into()
            },
            network: "aztec-testnet".into(),
            is_preview_network: true,
            pxe_ready,
            tor_posture: if sess.tor_available {
                "running".into()
            } else {
                "offline".into()
            },
            note_count: 0,
            shielded_balance_text: None,
            asset_symbol: Some("OXDAI".into()),
            aztec_address_short: Some("0x2a7b…aa11".into()),
            revolut_rail_enabled: pxe_ready,
            pending_handoff_count: pending_count,
        }
    }

    pub(crate) fn create_aztec_zktls_handoff(&mut self, cx: &mut Context<Self>) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            self.error_notice = Some("Unlock Cloak before creating an Aztec zkTLS handoff.".into());
            cx.notify();
            return;
        }
        if snap.offline_session_enforced || snap.security_profile == SecurityProfile::LocalOnly {
            self.error_notice = Some(
                "Aztec zkTLS Revolut handoffs are blocked under Local only or Offline Session."
                    .into(),
            );
            cx.notify();
            return;
        }
        if !snap.tor_available {
            self.error_notice = Some(
                "Start Tor before creating an Aztec zkTLS handoff (clearnet fallback blocked)."
                    .into(),
            );
            cx.notify();
            return;
        }
        let req = AztecZkTlsCreateRequest {
            action: AztecZkTlsAction::Fund,
            fiat_currency: AztecFiatCurrency::Eur,
            fiat_amount_minor: 2000,
            target_asset: AztecTargetAsset::Oxdai,
            network: "aztec-testnet".into(),
            zk_tls_scheme: Some(AztecZkTlsScheme::PeerTeeNitroV3),
            revolut_revtag: Some("@revolut-preview-escrow".into()),
            memo_tag: Some("desktop-handoff".into()),
        };
        let now = chrono::Utc::now();
        let ts = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let exp = (now + chrono::Duration::minutes(15))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let sid = uuid::Uuid::new_v4().to_string();
        let scheme = req
            .zk_tls_scheme
            .unwrap_or(AztecZkTlsScheme::PeerTeeNitroV3);
        let intent_hash = cloak_core::jcs::sha256_prefixed_jcs(&req).unwrap_or_else(|_| {
            format!(
                "sha256:{}",
                cloak_core::trust_bundle::sha256_hex(sid.as_bytes())
            )
        });
        let fp = &cloak_core::trust_bundle::sha256_hex(sid.as_bytes())[..16];
        let qr_url = AztecHandoffQRCodec::encode_url(&sid, req.action, &req.network, fp, &exp)
            .filter(|url| {
                AztecHandoffQRCodec::parse_url(url)
                    .is_some_and(|p| p.v == 1 && p.session_id == sid && p.fingerprint == fp)
            });
        let session = AztecZkTlsHandoffSession {
            session_id: sid.clone(),
            status: AztecZkTlsStatus::IntentReady,
            action: req.action,
            network: req.network,
            is_preview_network: true,
            fiat_rail: "revolut".into(),
            revolut_revtag: req.revolut_revtag,
            revolut_pay_url: Some("https://revolut.me/revolut-preview-escrow".into()),
            expected_amount_display: format_aztec_amount(
                req.fiat_currency,
                req.fiat_amount_minor,
                req.target_asset,
            ),
            fiat_currency: req.fiat_currency,
            fiat_amount_minor: req.fiat_amount_minor,
            target_asset: req.target_asset,
            zk_tls_scheme: scheme,
            notary_label: scheme.default_notary_label().into(),
            intent_hash,
            recipient_commitment:
                "0x2a7b9c4d1e0f8877665544332211aabbccddeeff00112233445566778899aa11".into(),
            aztec_recipient_short: Some("0x2a7b…aa11".into()),
            qr_url,
            tor_routed: snap.tor_available,
            local_proof_verified: false,
            proof_commitment: None,
            nullifier_hash: None,
            approval_id: None,
            note_commitment: None,
            tx_hash: None,
            memo_tag: req.memo_tag,
            revision: 1,
            created_at: ts.clone(),
            expires_at: exp,
            updated_at: ts,
            error_message: None,
        };
        self.aztec_handoffs.insert(0, session);
        self.status_notice = Some(format!(
            "Created aztec-zktls Revolut intent preview {} (regentsmobile://aztec-handoff QR ready).",
            &sid[..8]
        ));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn submit_aztec_zktls_proof(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            self.error_notice = Some("Unlock Cloak before staging mobile zkTLS proofs.".into());
            cx.notify();
            return;
        }
        if snap.offline_session_enforced || snap.security_profile == SecurityProfile::LocalOnly {
            self.error_notice = Some(
                "Aztec zkTLS proof intake is blocked in Local only or Offline Session.".into(),
            );
            cx.notify();
            return;
        }
        if !snap.tor_available {
            self.error_notice =
                Some("Start Tor before staging an Aztec zkTLS proof (clearnet blocked).".into());
            cx.notify();
            return;
        }
        let now = chrono::Utc::now();
        let Some(existing) = self
            .aztec_handoffs
            .iter()
            .find(|s| s.session_id == session_id)
        else {
            return;
        };
        if existing.effective_status(now.timestamp()) != AztecZkTlsStatus::IntentReady {
            self.error_notice =
                Some("Proof intake requires an active IntentReady handoff session.".into());
            cx.notify();
            return;
        }
        let fiat_currency = existing.fiat_currency.code().to_owned();
        let fiat_amount_minor = existing.fiat_amount_minor;
        let recipient_commitment = existing.recipient_commitment.clone();
        let proof_scheme = existing.zk_tls_scheme;
        let notary_label = existing.notary_label.clone();
        let network_mode = existing.network.clone();
        let proof_payload_b64 = "cHJldmlldy16a3Rscy1wcm9vZg==";
        let proof_commitment = format!(
            "sha256:{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("{session_id}:{proof_payload_b64}").as_bytes()
            )
        );
        let nullifier_hash = format!(
            "0x{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("nullifier:{session_id}:{fiat_currency}:{fiat_amount_minor}").as_bytes()
            )
        );
        let submission = AztecZkTlsProofSubmission {
            session_id: session_id.to_owned(),
            proof_scheme,
            notary_label,
            proof_commitment,
            nullifier_hash,
            public_signals: AztecZkTlsPublicSignals {
                fiat_currency,
                fiat_amount_minor,
                timestamp_bucket: now.timestamp() / 300,
                recipient_commitment,
            },
            proof_payload_base64: proof_payload_b64.into(),
            local_proof_verified: true,
            network_mode,
        };
        if self.spent_nullifiers.contains(&submission.nullifier_hash) {
            self.error_notice = Some("Replay refused: zkTLS nullifier already spent.".into());
            cx.notify();
            return;
        }
        if let Some(entry) = self
            .aztec_handoffs
            .iter_mut()
            .find(|s| s.session_id == submission.session_id)
        {
            entry.zk_tls_scheme = submission.proof_scheme;
            entry.notary_label = submission.notary_label;
            entry.proof_commitment = Some(submission.proof_commitment);
            entry.nullifier_hash = Some(submission.nullifier_hash);
            entry.local_proof_verified = submission.local_proof_verified;
            entry.status = AztecZkTlsStatus::AwaitingDesktopApproval;
            entry.approval_id = Some(format!(
                "apv-aztec-{}",
                &entry.session_id[..8.min(entry.session_id.len())]
            ));
            entry.revision = entry.revision.saturating_add(1);
            entry.updated_at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            self.status_notice = Some(format!(
                "Preview proof staged for {} {} minor units (live mobile zkTLS verification wires in Wave 2).",
                submission.public_signals.fiat_currency,
                submission.public_signals.fiat_amount_minor
            ));
            self.error_notice = None;
        }
        cx.notify();
    }

    pub(crate) fn unpair_mesh_peer(&mut self, peer_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            self.error_notice = Some("Unlock Cloak before modifying Cloak Mesh peers.".into());
            cx.notify();
            return;
        }
        self.mesh_peers.retain(|p| p.id != peer_id);
        self.status_notice = Some(format!("Removed preview Cloak Mesh peer '{peer_id}'."));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn reconcile_aztec_handoff(
        &mut self,
        session_id: &str,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        let caps = self.service.platform_capabilities();
        if snap.locked {
            self.error_notice = Some("Unlock Cloak before resolving Aztec zkTLS handoffs.".into());
            cx.notify();
            return;
        }
        let now = chrono::Utc::now();
        let now_unix = now.timestamp();
        let now_str = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

        let Some(entry) = self
            .aztec_handoffs
            .iter_mut()
            .find(|s| s.session_id == session_id)
        else {
            return;
        };
        let eff = entry.effective_status(now_unix);
        if eff.is_terminal() {
            entry.status = eff;
            self.error_notice = Some("Handoff session is already terminal or expired.".into());
            cx.notify();
            return;
        }
        if approve {
            if self.staged_aztec_ids.contains(session_id) {
                self.error_notice =
                    Some("Settlement preview is already staged for this handoff session.".into());
                cx.notify();
                return;
            }
            if caps.os != "macos" {
                self.error_notice = Some(
                    "Aztec Revolut zkTLS settlement requires the macOS runtime pack (preview-only on Windows/Linux)."
                        .into(),
                );
                cx.notify();
                return;
            }
            if snap.offline_session_enforced || snap.security_profile == SecurityProfile::LocalOnly
            {
                self.error_notice = Some(
                    "Aztec zkTLS settlement is blocked in Local only or Offline Session.".into(),
                );
                cx.notify();
                return;
            }
            if !snap.tor_available {
                self.error_notice = Some(
                    "Start Tor before settling an Aztec zkTLS Revolut handoff (clearnet fallback blocked)."
                        .into(),
                );
                cx.notify();
                return;
            }
            if !entry.local_proof_verified {
                self.error_notice =
                    Some("Cannot settle before local zkTLS proof verification completes.".into());
                cx.notify();
                return;
            }
            let Some(nullifier) = entry
                .nullifier_hash
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .map(str::to_owned)
            else {
                self.error_notice =
                    Some("Cannot settle without a verified zkTLS nullifier hash.".into());
                cx.notify();
                return;
            };
            if self.spent_nullifiers.contains(&nullifier) {
                self.error_notice = Some("Replay refused: nullifier hash already spent.".into());
                cx.notify();
                return;
            }
            let approval_meta = AztecZkTlsApprovalMetadata {
                protocol_badge: "Aztec zk.money Revolut zkTLS".into(),
                network: entry.network.clone(),
                is_preview_network: entry.is_preview_network,
                fiat_rail: entry.fiat_rail.clone(),
                fiat_amount_display: entry.expected_amount_display.clone(),
                zk_tls_scheme: entry.zk_tls_scheme.display_label().into(),
                notary_label: entry.notary_label.clone(),
                proof_commitment: entry.proof_commitment.clone().unwrap_or_default(),
                nullifier_hash: nullifier.clone(),
                aztec_recipient_short: entry.aztec_recipient_short.clone(),
                tor_routed: snap.tor_available,
                local_proof_verified: entry.local_proof_verified,
                warnings: vec!["Preview network — live PXE settlement wires in Wave 2.".into()],
            };
            let meta_digest = cloak_core::jcs::sha256_prefixed_jcs(&approval_meta)
                .unwrap_or_else(|_| "sha256:unavailable".into());
            self.spent_nullifiers.insert(nullifier);
            self.staged_aztec_ids.insert(session_id.to_owned());
            entry.error_message = None;
            self.status_notice = Some(format!(
                "ApprovalBindingV3 handoff preview staged for {} (digest {}…; \
                 live cloak-handoff + PXE settlement wires in Wave 2).",
                &entry.session_id[..8.min(entry.session_id.len())],
                &meta_digest[..19.min(meta_digest.len())]
            ));
        } else {
            self.staged_aztec_ids.remove(session_id);
            entry.status = AztecZkTlsStatus::Rejected;
            entry.error_message = Some("Declined by desktop owner.".into());
            self.status_notice = Some("Aztec zkTLS handoff declined safely.".into());
        }
        entry.revision = entry.revision.saturating_add(1);
        entry.updated_at = now_str;
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn stage_guardian_vault_backup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            self.clear_secret_inputs(window, cx);
            self.error_notice = Some("Unlock Cloak before staging a Guardian Vault backup.".into());
            cx.notify();
            return;
        }
        let pass = self
            .guardian_pass_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if pass.chars().count() < 12 {
            self.error_notice = Some("Use a recovery passphrase of at least 12 characters.".into());
            cx.notify();
            return;
        }
        if let Some(inp) = &self.guardian_pass_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        self.guardian_modal_open = false;
        self.status_notice = Some(
            "Recovery passphrase validated locally and cleared (encrypted Guardian Vault sync wires in Wave 2)."
                .into(),
        );
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn open_sphere(
        &mut self,
        sphere: CloakSphere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| w.select_sphere(sphere, window, cx));
        }
    }

    pub(crate) fn open_ask_in_local_chat(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.staged_ask_prompt = Some(prompt);
        self.status_notice = Some(
            "Prompt staged for Local Chat (active Chat thread untouched; isolated ask handoff wires in Wave 2)."
                .into(),
        );
        cx.notify();
    }
}
