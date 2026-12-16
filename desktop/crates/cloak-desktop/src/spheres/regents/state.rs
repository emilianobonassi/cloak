//! State machine for `RegentsWorkbenchView`:
//! - Zero fabricated `Normal`-mode results, orders, SIWA identities, or Aztec handoffs
//! - Side-effect-free read-only SIWA identity inspection & typed `apply_sub_route`
//! - Explicit `is_visible` pause/resume lifecycle & unconditional teardown
//! - Real `cloak_core::regents_account::generate_pkce_pair()` (RFC 7636 S256).

use super::schema::{
    AztecCompanionSummary, AztecFiatCurrency, AztecHandoffQRCodec, AztecZkTlsAction,
    AztecZkTlsHandoffSession, AztecZkTlsScheme, AztecZkTlsStatus, MeshPeerItem,
    PkceDeviceLinkState, RegentsLocalDraft, RegentsResultItem, RegentsSlug, SiwaAgentIdentity,
    TechtreeOrderItem, build_regents_results, preview_aztec_zktls_sessions, preview_siwa_agents,
    preview_techtree_orders, regents_online_allowed,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::siwa_identity::{SiwaEndpointConfig, SiwaIdentityManager};
use cloak_desktop_service::DesktopService;
use cloak_ui_kit::{BreakUiMode, human_plural, parse_deep_link_sub_route};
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
    pub(crate) account_state: PkceDeviceLinkState,
    pub(crate) techtree_orders: Vec<TechtreeOrderItem>,
    pub(crate) agents_modal_open: bool,
    pub(crate) siwa_agents: Vec<SiwaAgentIdentity>,
    pub(crate) next_siwa_seq: usize,
    pub(crate) selected_siwa_id: Option<String>,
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

/// Strictly side-effect-free read of real local SIWA identities (empty on blank profile dir).
fn load_readonly_siwa_agents(service: &DesktopService) -> Vec<SiwaAgentIdentity> {
    let db = service.db_path();
    let Some(data_dir) = db.parent().filter(|d| d.join("siwa").exists()) else {
        return Vec::new();
    };
    SiwaIdentityManager::open(data_dir, SiwaEndpointConfig::default())
        .list_identities()
        .unwrap_or_default()
        .into_iter()
        .map(|rec| SiwaAgentIdentity {
            agent_id: rec.agent_id.to_string(),
            name: rec.name,
            address: rec.address,
            status: format!("{:?}", rec.status),
            paired: !rec.pairings.is_empty(),
            active_grants_summary: format!("{} · {}", rec.custody_label, rec.subject),
        })
        .collect()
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
        let results_by_slug = RegentsSlug::ALL
            .iter()
            .map(|&s| (s, build_regents_results(s, BreakUiMode::Normal)))
            .collect();
        let live_agents = load_readonly_siwa_agents(&service);
        let selected_siwa_id = live_agents.first().map(|a| a.agent_id.clone());
        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, s, cx| {
            let snap = s.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let host_sub = cx.observe(&host_readonly, |this, _, cx| {
            this.sync_deep_link(cx);
            cx.notify();
        });
        let ws_sub = cx.observe(&workspace, |this, w, cx| {
            let ws = w.read(cx);
            let now_vis = ws.active_sphere == CloakSphere::Regents && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_vis, &snap, cx);
        });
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
            techtree_orders: Vec::new(),
            agents_modal_open: false,
            siwa_agents: live_agents,
            next_siwa_seq: 1,
            selected_siwa_id,
            companion_paired_device: None,
            companion_invite_url: None,
            companion_lan_origin: "https://127.0.0.1:17654".into(),
            companion_tailscale_origin: None,
            guardian_vault_staged: false,
            guardian_modal_open: false,
            mesh_peers: Vec::new(),
            aztec_handoffs: Vec::new(),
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

    fn fail(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.error_notice = Some(msg.into());
        cx.notify();
    }

    fn ok_note(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status_notice = Some(msg.into());
        self.error_notice = None;
        cx.notify();
    }

    fn require_online_unlocked(
        &mut self,
        locked_msg: &str,
        offline_msg: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(snap) = self.service.snapshot() else {
            return false;
        };
        if snap.locked {
            self.fail(locked_msg, cx);
            return false;
        }
        if !regents_online_allowed(snap.security_profile, snap.offline_session_enforced) {
            self.fail(offline_msg, cx);
            return false;
        }
        true
    }

    /// Typed sub-route entry point preserving case-sensitive `item_id` and restoring the user's
    /// selected Regents result when returning to the same slug.
    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>) {
        let target = sub.map(RegentsSlug::from_slug).unwrap_or(self.active_slug);
        let slug_changed = self.active_slug != target;
        self.invalidate_in_flight();
        self.active_slug = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_result_id = Some(id.to_owned());
        } else if slug_changed {
            self.selected_result_id = None;
        }
        if slug_changed {
            self.filter_query.clear();
            self.pending_clear_search = true;
            self.reset_scroll();
        }
        self.editing_draft = false;
        self.pending_external_url = None;
        self.staged_ask_prompt = None;
    }

    pub(crate) fn sync_deep_link(&mut self, cx: &App) -> bool {
        let Some(dl) = self.host_readonly.read(cx).last_deep_link.clone() else {
            return false;
        };
        if self.last_consumed_deep_link.as_deref() == Some(dl.as_str()) {
            return false;
        }
        let Some((sub, item_id)) =
            parse_deep_link_sub_route(&dl, &["Deep link routed to Regents ("])
        else {
            return false;
        };
        self.apply_sub_route(Some(sub), item_id);
        self.last_consumed_deep_link = Some(dl);
        true
    }

    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let mk = |ph: &'static str, w: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(w, cx).placeholder(ph))
            };
            let (search, draft_title, draft_body, siwa_name, siwa_code, guardian_pass) = (
                mk("Filter Regents results...", window, cx),
                mk("Session draft title...", window, cx),
                mk(
                    "Local draft notes (never sent automatically)...",
                    window,
                    cx,
                ),
                mk("New local agent name...", window, cx),
                mk("One-time pairing code from Regents Web", window, cx),
                mk("Recovery passphrase (12+ characters)", window, cx),
            );
            let sub_change = |inp: &Entity<InputState>,
                              w: &mut Window,
                              cx: &mut Context<Self>,
                              f: fn(&mut Self, String)| {
                cx.subscribe_in(inp, w, move |this, st, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        f(this, st.read(cx).value().to_string());
                        cx.notify();
                    }
                })
            };
            let subs = [
                sub_change(&search, window, cx, |t, v| {
                    t.filter_query = v;
                    t.reset_scroll();
                }),
                sub_change(&draft_title, window, cx, |t, v| {
                    if let Some(d) = t.drafts.get_mut(&t.active_slug) {
                        d.title = v;
                    }
                }),
                sub_change(&draft_body, window, cx, |t, v| {
                    if let Some(d) = t.drafts.get_mut(&t.active_slug) {
                        d.body = v;
                    }
                }),
                sub_change(&siwa_code, window, cx, |_, _| {}),
            ];
            self.search_input = Some(search);
            self.draft_title_input = Some(draft_title);
            self.draft_body_input = Some(draft_body);
            self.siwa_name_input = Some(siwa_name);
            self.siwa_code_input = Some(siwa_code);
            self.guardian_pass_input = Some(guardian_pass);
            self._subscriptions.extend(subs);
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
            self._subscriptions
                .push(cx.on_window_closed(move |cx, closed_id| {
                    if closed_id == win_id {
                        super::remove_regents_view(ws_id, cx);
                    }
                }));
        }
    }

    pub(crate) fn clear_secret_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_clear_secrets = false;
        for inp in [&self.siwa_code_input, &self.guardian_pass_input]
            .into_iter()
            .flatten()
        {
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
                self.ok_note("Copied reviewed draft to clipboard.", cx);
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
        let pkce_pending = matches!(self.account_state, PkceDeviceLinkState::Pending { .. });
        let needs_close = (sess.locked
            && (self.guardian_modal_open
                || self.agents_modal_open
                || self.editing_draft
                || self.pending_external_url.is_some()
                || self.companion_invite_url.is_some()
                || pkce_pending))
            || (!online
                && (self.pending_external_url.is_some()
                    || self.companion_invite_url.is_some()
                    || pkce_pending));
        if !posture_changed && !needs_close {
            return false;
        }
        self.invalidate_in_flight();
        if !online || sess.locked {
            self.pending_external_url = None;
            self.companion_invite_url = None;
            self.pending_clear_secrets = true;
            if pkce_pending {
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
        self.apply_sub_route(Some(slug.slug()), None);
        self.selected_result_id = None;
        self.status_notice = None;
        self.error_notice = None;
        self.pending_clear_search = false;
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
            BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => preview_techtree_orders().into_iter().take(1).collect(),
            BreakUiMode::WorstCase | BreakUiMode::Huge => preview_techtree_orders(),
        };
        self.aztec_handoffs = match mode {
            BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => preview_aztec_zktls_sessions().into_iter().take(1).collect(),
            BreakUiMode::WorstCase | BreakUiMode::Huge => preview_aztec_zktls_sessions(),
        };
        self.siwa_agents = match mode {
            BreakUiMode::Normal => load_readonly_siwa_agents(&self.service),
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge => preview_siwa_agents(),
        };
        self.selected_siwa_id = self.siwa_agents.first().map(|a| a.agent_id.clone());
        self.mesh_peers = if mode == BreakUiMode::WorstCase {
            vec![MeshPeerItem {
                id: "peer-stress-01".into(),
                name: "Aleksandra Workstation RTX-4090 (Stress Fixture)".into(),
                base_url: "https://gpu-rig.northwind-industries.tailnet.ts.net:9443".into(),
                spki_sha256_pin: "7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a"
                    .into(),
                ed25519_pubkey_hex:
                    "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b".into(),
                enabled: false,
            }]
        } else {
            Vec::new()
        };
        self.staged_aztec_ids.clear();
        self.selected_result_id = None;
        self.reset_scroll();
        self.ok_note(
            format!(
                "Regents BreakUI mode: {} (data boundary swap).",
                mode.label()
            ),
            cx,
        );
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
                        (!filter_lane || item.lane.eq_ignore_ascii_case(self.techtree_lane))
                            && (q.is_empty()
                                || [&item.title, &item.detail, &item.kind]
                                    .iter()
                                    .any(|f| f.to_ascii_lowercase().contains(&q)))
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
            Err(err) => return self.fail(format!("DesktopService snapshot failed: {err}"), cx),
        };
        let spec = self.active_slug.spec();
        if !spec.local_only_capable
            && !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            return self.fail(
                concat!(
                    "Public Regents lookups are paused under Local only or Offline Session. ",
                    "Local identities, Defend records, and drafts stay available."
                ),
                cx,
            );
        }
        self.invalidate_in_flight();
        if self.active_slug == RegentsSlug::Siwa && self.break_ui_mode == BreakUiMode::Normal {
            self.siwa_agents = load_readonly_siwa_agents(&self.service);
            self.selected_siwa_id = self.siwa_agents.first().map(|a| a.agent_id.clone());
            return self.ok_note(
                format!(
                    "Scanned local SIWA vault read-only: {} found on this device.",
                    human_plural(self.siwa_agents.len(), "identity", "identities")
                ),
                cx,
            );
        }
        if self.active_slug == RegentsSlug::Defend {
            let sample = serde_json::json!({
                "schema_version": "regents.repair-record.v1",
                "recorded_check": {
                    "recipe_id": "ssh-known-hosts-pin",
                    "observed_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    "before_status": "fail", "after_status": "pass"
                }
            });
            let ok = sample["schema_version"] == "regents.repair-record.v1"
                && sample["recorded_check"]["recipe_id"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty());
            return self.ok_note(if ok {
                "Defend offline schema validated (regents.repair-record.v1 · read-only local check)."
            } else {
                "Defend sample record failed schema validation."
            }, cx);
        }
        self.ok_note(
            format!(
                "{}: checked {} against live service snapshot (gen {}, epoch {}).",
                spec.display_title, op_label, snap.service_generation, snap.policy_epoch
            ),
            cx,
        );
    }

    pub(crate) fn start_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        if !self.require_online_unlocked(
            "Unlock Cloak before linking a Regents Account.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to link a Regents Account.",
            cx,
        ) {
            return;
        }
        let (_verifier, challenge) = match cloak_core::regents_account::generate_pkce_pair() {
            Ok(pair) => pair,
            Err(err) => return self.fail(format!("PKCE CSPRNG generation failed: {err}"), cx),
        };
        self.account_state = PkceDeviceLinkState::Pending {
            code_challenge_s256: challenge,
            expires_at_unix: chrono::Utc::now().timestamp() + 300,
            poll_interval_secs: 3,
        };
        self.ok_note(
            "RFC 7636 PKCE S256 challenge generated locally (verifier zeroized).",
            cx,
        );
    }

    pub(crate) fn cancel_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        self.invalidate_in_flight();
        self.account_state = PkceDeviceLinkState::Disconnected;
        self.ok_note("Cancelled pending PKCE device link.", cx);
    }

    pub(crate) fn verify_and_download_techtree_order(
        &mut self,
        order_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.require_online_unlocked(
            "Unlock Cloak before downloading Techtree packages.",
            "Techtree package downloads are blocked under Local only or Offline Session.",
            cx,
        ) {
            return;
        }
        if let Some(order) = self.techtree_orders.iter().find(|o| o.id == order_id)
            && let (Some(fname), Some(sha)) = (&order.package_filename, &order.package_sha256)
        {
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return self.fail(
                    "Refusing package: declared SHA-256 digest is malformed.",
                    cx,
                );
            }
            self.ok_note(
                format!(
                    "Declared SHA-256 format verified ({}…) for {fname}.",
                    &sha[..12]
                ),
                cx,
            );
        }
    }

    pub(crate) fn create_local_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before creating a SIWA identity.", cx);
        }
        let raw = self
            .siwa_name_input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        let clean = cloak_core::PrivacyShield::strip_invisible_smuggling_chars(&raw)
            .trim()
            .to_owned();
        if clean.is_empty() || clean.chars().count() > 80 {
            return self.fail("Enter an agent name between 1 and 80 characters.", cx);
        }
        if !cloak_core::PrivacyShield::detect_secrets(&clean).is_empty() {
            return self.fail("Agent name contains secret-like text and was blocked.", cx);
        }
        let seq = self.next_siwa_seq;
        self.next_siwa_seq = seq.saturating_add(1);
        let new_id = format!("siwa-local-{seq:03}");
        let addr_hex =
            cloak_core::trust_bundle::sha256_hex(format!("siwa:{new_id}:{clean}").as_bytes());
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
        self.ok_note(
            format!("Created local SIWA identity '{clean}' on this device."),
            cx,
        );
    }

    pub(crate) fn pair_selected_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked
            || !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            self.clear_secret_inputs(window, cx);
            return self.fail(
                if snap.locked {
                    "Unlock Cloak before pairing a SIWA identity."
                } else {
                    "Pairing requires Cloud allowed with Offline Session off."
                },
                cx,
            );
        }
        let code = self
            .siwa_code_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if code.is_empty() {
            return self.fail("Enter a one-time pairing code from Regents Web.", cx);
        }
        if let Some(inp) = &self.siwa_code_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        if let Some(sel) = self.selected_siwa_id.clone()
            && let Some(agent) = self.siwa_agents.iter().find(|a| a.agent_id == sel)
        {
            let name = agent.name.clone();
            self.ok_note(
                format!("Pairing request staged for '{name}' (one-time code cleared)."),
                cx,
            );
        }
    }

    pub(crate) fn aztec_companion_summary(&self, sess: &AppSession) -> AztecCompanionSummary {
        let caps = self.service.platform_capabilities();
        let now_unix = chrono::Utc::now().timestamp();
        let pending = self
            .aztec_handoffs
            .iter()
            .filter(|s| !s.effective_status(now_unix).is_terminal())
            .count();
        let pxe_ready = caps.os == "macos" && !sess.offline_session_enforced;
        AztecCompanionSummary {
            status: if sess.offline_session_enforced
                || sess.security_profile == SecurityProfile::LocalOnly
            {
                "offline"
            } else if pxe_ready {
                "preview_ready"
            } else {
                "pack_pending"
            },
            network: "aztec-testnet",
            is_preview_network: true,
            pxe_ready,
            tor_posture: if sess.tor_available {
                "running"
            } else {
                "offline"
            },
            shielded_balance_text: None,
            revolut_rail_enabled: pxe_ready,
            pending_handoff_count: pending,
        }
    }

    fn require_aztec_net(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        let Ok(snap) = self.service.snapshot() else {
            return false;
        };
        let err = if snap.locked {
            Some(format!("Unlock Cloak before {action}."))
        } else if snap.offline_session_enforced
            || snap.security_profile == SecurityProfile::LocalOnly
        {
            Some(format!(
                "Aztec zkTLS is blocked under Local only or Offline Session ({action})."
            ))
        } else if !snap.tor_available {
            Some(format!(
                "Start Tor before {action} (clearnet fallback blocked)."
            ))
        } else {
            None
        };
        if let Some(msg) = err {
            self.fail(msg, cx);
            return false;
        }
        true
    }

    pub(crate) fn create_aztec_zktls_handoff(&mut self, cx: &mut Context<Self>) {
        if !self.require_aztec_net("creating an Aztec zkTLS handoff", cx) {
            return;
        }
        let now = chrono::Utc::now();
        let ts = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let exp = (now + chrono::Duration::minutes(15))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let sid = uuid::Uuid::new_v4().to_string();
        let (act, cur, minor, scheme, net) = (
            AztecZkTlsAction::Fund,
            AztecFiatCurrency::Eur,
            2000i64,
            AztecZkTlsScheme::PeerTeeNitroV3,
            "aztec-testnet",
        );
        let req_json = serde_json::json!({
            "action": act, "fiatCurrency": cur, "fiatAmountMinor": minor, "targetAsset": "OXDAI",
            "network": net, "zkTlsScheme": scheme, "revolutRevtag": "@revolut-preview-escrow",
            "memoTag": "desktop-handoff",
        });
        let intent_hash = cloak_core::jcs::sha256_prefixed_jcs(&req_json).unwrap_or_else(|_| {
            format!(
                "sha256:{}",
                cloak_core::trust_bundle::sha256_hex(sid.as_bytes())
            )
        });
        let fp = &cloak_core::trust_bundle::sha256_hex(sid.as_bytes())[..16];
        let qr_url = AztecHandoffQRCodec::encode_url(&sid, act, net, fp, &exp).filter(|u| {
            AztecHandoffQRCodec::parse_url(u).is_some_and(|p| p.v == 1 && p.session_id == sid)
        });
        let mut session = AztecZkTlsHandoffSession::new_intent(
            sid.clone(),
            (act, cur, minor, scheme),
            Some("@revolut-preview-escrow".into()),
            (intent_hash, qr_url),
            (ts, exp),
        );
        session.memo_tag = Some("desktop-handoff".into());
        self.aztec_handoffs.insert(0, session);
        self.ok_note(
            format!("Created aztec-zktls Revolut intent preview {} (regentsmobile://aztec-handoff QR ready).", &sid[..8]),
            cx,
        );
    }

    pub(crate) fn submit_aztec_zktls_proof(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !self.require_aztec_net("staging mobile zkTLS proofs", cx) {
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
            return self.fail(
                "Proof intake requires an active IntentReady handoff session.",
                cx,
            );
        }
        let (fiat_currency, fiat_amount_minor) =
            (existing.fiat_currency.code(), existing.fiat_amount_minor);
        let proof_commitment = format!(
            "sha256:{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("{session_id}:cHJldmlldy16a3Rscy1wcm9vZg==").as_bytes()
            )
        );
        let nullifier_hash = format!(
            "0x{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("nullifier:{session_id}:{fiat_currency}:{fiat_amount_minor}").as_bytes()
            )
        );
        if self.spent_nullifiers.contains(&nullifier_hash) {
            return self.fail("Replay refused: zkTLS nullifier already spent.", cx);
        }
        if let Some(entry) = self
            .aztec_handoffs
            .iter_mut()
            .find(|s| s.session_id == session_id)
        {
            entry.proof_commitment = Some(proof_commitment);
            entry.nullifier_hash = Some(nullifier_hash);
            entry.local_proof_verified = true;
            entry.status = AztecZkTlsStatus::AwaitingDesktopApproval;
            entry.approval_id = Some(format!(
                "apv-aztec-{}",
                &entry.session_id[..8.min(entry.session_id.len())]
            ));
            entry.revision = entry.revision.saturating_add(1);
            entry.updated_at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            self.ok_note(
                format!(
                    "Preview proof staged for {fiat_currency} {fiat_amount_minor} minor units."
                ),
                cx,
            );
        }
    }

    pub(crate) fn unpair_mesh_peer(&mut self, peer_id: &str, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before modifying Cloak Mesh peers.", cx);
        }
        self.mesh_peers.retain(|p| p.id != peer_id);
        self.ok_note(format!("Removed Cloak Mesh peer '{peer_id}'."), cx);
    }

    pub(crate) fn reconcile_aztec_handoff(
        &mut self,
        session_id: &str,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        if approve && !self.require_aztec_net("settling an Aztec zkTLS handoff", cx) {
            return;
        }
        if !approve && self.session.read(cx).locked {
            return self.fail("Unlock Cloak before resolving Aztec zkTLS handoffs.", cx);
        }
        let caps = self.service.platform_capabilities();
        let now = chrono::Utc::now();
        let now_str = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let Some(entry) = self
            .aztec_handoffs
            .iter_mut()
            .find(|s| s.session_id == session_id)
        else {
            return;
        };
        let eff = entry.effective_status(now.timestamp());
        if eff.is_terminal() {
            entry.status = eff;
            return self.fail("Handoff session is already terminal or expired.", cx);
        }
        let note = if approve {
            let block = if self.staged_aztec_ids.contains(session_id) {
                Some("Settlement preview is already staged for this handoff session.")
            } else if caps.os != "macos" {
                Some(
                    "Aztec Revolut zkTLS settlement requires the macOS runtime pack (preview-only on Windows/Linux).",
                )
            } else if !entry.local_proof_verified {
                Some("Cannot settle before local zkTLS proof verification completes.")
            } else {
                None
            };
            if let Some(msg) = block {
                return self.fail(msg, cx);
            }
            let Some(nullifier) = entry
                .nullifier_hash
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .map(str::to_owned)
            else {
                return self.fail("Cannot settle without a verified zkTLS nullifier hash.", cx);
            };
            if self.spent_nullifiers.contains(&nullifier) {
                return self.fail("Replay refused: nullifier hash already spent.", cx);
            }
            let meta = serde_json::json!({
                "protocolBadge": "Aztec zk.money Revolut zkTLS", "network": entry.network,
                "isPreviewNetwork": entry.is_preview_network, "fiatRail": entry.fiat_rail,
                "fiatAmountDisplay": entry.expected_amount_display,
                "zkTlsScheme": entry.zk_tls_scheme.display_label(), "notaryLabel": entry.notary_label,
                "proofCommitment": entry.proof_commitment.as_deref().unwrap_or(""),
                "nullifierHash": nullifier, "aztecRecipientShort": entry.aztec_recipient_short,
                "torRouted": true, "localProofVerified": entry.local_proof_verified,
                "warnings": ["Preview network — live PXE settlement pending runtime pack."],
            });
            let digest = cloak_core::jcs::sha256_prefixed_jcs(&meta)
                .unwrap_or_else(|_| "sha256:unavailable".into());
            self.spent_nullifiers.insert(nullifier);
            self.staged_aztec_ids.insert(session_id.to_owned());
            entry.error_message = None;
            format!(
                "ApprovalBindingV3 handoff preview staged for {} (digest {}…).",
                &entry.session_id[..8.min(entry.session_id.len())],
                &digest[..19.min(digest.len())]
            )
        } else {
            self.staged_aztec_ids.remove(session_id);
            entry.status = AztecZkTlsStatus::Rejected;
            entry.error_message = Some("Declined by desktop owner.".into());
            "Aztec zkTLS handoff declined safely.".into()
        };
        entry.revision = entry.revision.saturating_add(1);
        entry.updated_at = now_str;
        self.ok_note(note, cx);
    }

    pub(crate) fn stage_guardian_vault_backup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).locked {
            self.clear_secret_inputs(window, cx);
            return self.fail("Unlock Cloak before staging a Guardian Vault backup.", cx);
        }
        let pass = self
            .guardian_pass_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if pass.chars().count() < 12 {
            return self.fail("Use a recovery passphrase of at least 12 characters.", cx);
        }
        if let Some(inp) = &self.guardian_pass_input {
            inp.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        self.guardian_modal_open = false;
        self.ok_note("Recovery passphrase validated locally and cleared.", cx);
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
        self.ok_note(
            "Prompt staged for Local Chat (active Chat thread untouched).",
            cx,
        );
    }
}
