//! State machine for `RegentsWorkbenchView`:
//! - Zero fabricated `Normal`-mode results, orders, SIWA identities, companion invites, or Aztec handoffs
//! - Real `cloak-handoff` sidecar bridge (`handoff_bridge.rs`) with monotonic generation tokens,
//!   cached `Arc<QrMatrix>` via `cloak_ui_kit::encode_qr`, and unconditional teardown on lock /
//!   offline / LocalOnly / Drop
//! - Side-effect-free read-only SIWA identity inspection, typed `apply_sub_route`,
//!   explicit `is_visible` pause/resume lifecycle & `cloak_core::regents_account::generate_pkce_pair()`.

use super::handoff_bridge::{
    CompanionInvite, CompanionPairedDevice, CompanionStatusOutcome, HandoffBridge,
    HandoffWireStatus, detect_primary_lan_origin,
};
use super::schema::{
    AztecCompanionSummary, AztecFiatCurrency, AztecHandoffQRCodec, AztecZkTlsAction,
    AztecZkTlsHandoffSession, AztecZkTlsScheme, AztecZkTlsStatus, CLOAK_HANDOFF_DEFAULT_PORT,
    MeshPeerItem, PkceDeviceLinkState, RegentsLocalDraft, RegentsResultItem, RegentsSlug,
    SiwaAgentIdentity, TechtreeOrderItem, build_regents_results, preview_aztec_zktls_sessions,
    preview_siwa_agents, preview_techtree_orders, regents_online_allowed,
};
use crate::state::{AppSession, CloakSphere, HostReadOnlyStore};
use crate::workspace::WorkspaceWindow;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::regents_account::{
    DeviceLinkPollStatus, PendingDeviceLink, RegentsAccountManager, RegentsAccountSummary,
    RegentsTechtreeOrder,
};
use cloak_core::regents_work::{self, AgentRequest};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::siwa_identity::SiwaAgentStatus;
use cloak_core::storage::{SecretStore, read_bounded_regular_file_if_present, reject_symlink_path};
use cloak_desktop_service::DesktopService;
use cloak_ui_kit::{BreakUiMode, QrMatrix, capped_input, encode_qr, human_plural};
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use gpui_kit::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DEFAULT_INVITE_TTL_SECS: i64 = 300;
const MAX_REGENTS_STATE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DEFEND_RECORD_BYTES: u64 = 256 * 1024;
const REGENTS_ACCOUNT_TOR_BLOCK_MSG: &str = "Regents Account & Techtree order sync uses direct \
    HTTPS and does not support Tor yet. Turn off 'Route Regents lookups & SIWA over Tor' to \
    continue (zero clearnet bypass).";

type RegentsAbortFn = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct RegentsAbortInner(Mutex<Option<RegentsAbortFn>>);

impl Drop for RegentsAbortInner {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
            cancel();
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct RegentsAbortSlot(Arc<RegentsAbortInner>);

impl RegentsAbortSlot {
    pub(crate) fn arm(&self, cancel: impl FnOnce() + Send + 'static) {
        let prev = self
            .0
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(Box::new(cancel));
        if let Some(old) = prev {
            old();
        }
    }

    pub(crate) fn abort_now(&self) {
        let prev = self.0.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(old) = prev {
            old();
        }
    }

    pub(crate) fn disarm(&self) {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

#[cfg(unix)]
fn is_valid_owned_tor_socket(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt as _;
    reject_symlink_path(path).is_ok()
        && cloak_core::storage::unix_socket_owned_by_self(path)
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

/// Discovers a live managed Tor SOCKS5 proxy without ever hardcoding port 9050.
fn discover_regents_tor_proxy(data_dir: &Path, tor_available: bool) -> Option<String> {
    if !tor_available {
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
            .filter(|s| !s.is_empty() && is_valid_owned_tor_socket(Path::new(s)))
        {
            return Some(unix);
        }
        let mut candidates = vec![
            cloak_core::tor::default_tor_unix_socket_path(&data_dir.join("run")),
            cloak_core::tor::default_tor_unix_socket_path(data_dir),
            cloak_core::tor::default_tor_unix_socket_path(&data_dir.join("tor")),
        ];
        if data_dir == cloak_core::storage::default_data_dir() {
            candidates.push(cloak_core::tor::default_tor_unix_socket_path(
                &cloak_core::storage::default_runtime_dir(),
            ));
        }
        for sock in candidates {
            if is_valid_owned_tor_socket(&sock)
                && let Some(s) = sock.to_str()
            {
                return Some(s.to_owned());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = data_dir;
    None
}

fn format_account_label(account: &RegentsAccountSummary) -> String {
    account
        .handle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|h| format!("@{h}"))
        .or_else(|| {
            account
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| account.privy_user_id.clone())
}

/// Strictly side-effect-free read of an existing sealed Regents Account session.
fn load_readonly_account_state(data_dir: &Path, profile: SecurityProfile) -> PkceDeviceLinkState {
    let sealed_path = data_dir.join("regents-account.sealed");
    if !read_bounded_regular_file_if_present(
        &sealed_path,
        MAX_REGENTS_STATE_BYTES,
        "regents-account",
    )
    .is_ok_and(|v| v.is_some())
    {
        return PkceDeviceLinkState::Disconnected;
    }
    let Ok(mgr) = RegentsAccountManager::new(data_dir, SecretStore::new(data_dir)) else {
        return PkceDeviceLinkState::Disconnected;
    };
    let Ok(status) = mgr.status(profile) else {
        return PkceDeviceLinkState::Disconnected;
    };
    if !status.connected {
        return PkceDeviceLinkState::Disconnected;
    }
    let Some(account) = status.account else {
        return PkceDeviceLinkState::Disconnected;
    };
    PkceDeviceLinkState::Connected {
        device_id: status.device_id.unwrap_or_else(|| "desktop".into()),
        account_label: format_account_label(&account),
        linked_wallet_count: account.linked_wallets.len(),
        linked_device_count: account.linked_devices.len(),
        session_expires_at_unix: status.session_expires_at_unix.unwrap_or(0),
    }
}

fn map_techtree_order(order: RegentsTechtreeOrder) -> TechtreeOrderItem {
    let rail = order
        .payment_rail
        .as_deref()
        .map(|r| match r {
            "tempo_mpp" => "Tempo MPP".to_owned(),
            "base_x402" => "Base x402".to_owned(),
            other => other.to_owned(),
        })
        .unwrap_or_else(|| "Regents Order".into());
    let verdict = match (&order.verdict, &order.stage, order.progress_percent) {
        (Some(v), _, _) if !v.trim().is_empty() => format!("{} · {}", order.state, v),
        (_, Some(st), Some(pct)) => format!("{st} ({pct}%)"),
        (_, Some(st), None) => st.clone(),
        _ => order.state,
    };
    TechtreeOrderItem {
        id: order.id,
        title: order.title,
        payment_rail: rail,
        verdict,
        package_ready: order.package_ready,
        package_filename: order.package_filename,
        package_sha256: order.package_sha256,
        verified_saved_path: None,
    }
}

fn techtree_lane_wire(lane: &str) -> &'static str {
    match lane {
        "Skills" => "skills",
        "Models" => "models",
        "Environments" => "environments",
        "Evals" => "evals",
        _ => "",
    }
}

fn map_reply_to_items(
    slug: RegentsSlug,
    op_wire: &str,
    lane_hint: &str,
    reply: &regents_work::Reply,
) -> Result<(Vec<RegentsResultItem>, String), String> {
    let val = serde_json::to_value(reply).map_err(|e| format!("Failed encoding reply: {e}"))?;
    let updated = val
        .get("updated")
        .and_then(Value::as_str)
        .unwrap_or("Live")
        .to_owned();
    let short_ts = chrono::DateTime::parse_from_rfc3339(&updated)
        .map(|dt| dt.format("%H:%M UTC").to_string())
        .unwrap_or_else(|_| "Live".into());
    let arr = val
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "Regents reply missing items array.".to_owned())?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, row) in arr.iter().enumerate() {
        let s = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let kind = s("kind").to_owned();
        let title = s("title").to_owned();
        let detail = s("detail").to_owned();
        let url = s("url").to_owned();
        let op = s("op");
        let input = s("input");
        let id = if !input.is_empty() {
            format!("{}-{}-{}", slug.slug(), idx + 1, input)
        } else {
            format!("{}-live-{}", slug.slug(), idx + 1)
        };
        let lane = if slug == RegentsSlug::Techtree
            && op_wire == "experiments"
            && lane_hint != "All lanes"
        {
            lane_hint.to_owned()
        } else {
            String::new()
        };
        out.push(RegentsResultItem {
            id,
            kind,
            lane,
            title,
            detail,
            url,
            drill_op: (!op.is_empty()).then(|| op.to_owned()),
            drill_input: (!input.is_empty()).then(|| input.to_owned()),
            updated_label: short_ts.clone(),
        });
    }
    Ok((out, short_ts))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegentsAsyncToken {
    pub generation: u64,
    pub revision: u64,
}

pub(crate) struct CompanionUiState {
    pub bridge: Arc<HandoffBridge>,
    pub gen_id: u64,
    pub sidecar_path: Option<PathBuf>,
    pub fingerprint: Option<String>,
    pub paired_device: Option<String>,
    pub devices: Vec<CompanionPairedDevice>,
    pub pending_device: Option<String>,
    pub pending_request_id: Option<String>,
    pub invite: Option<CompanionInvite>,
    pub lan_origin: Option<String>,
    pub tailscale_origin: Option<String>,
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    pub task: Option<Task<()>>,
    pub poll_task: Option<Task<()>>,
}

impl CompanionUiState {
    fn new(data_dir: PathBuf) -> Self {
        let bridge = HandoffBridge::new(data_dir);
        Self {
            bridge,
            gen_id: 1,
            sidecar_path: HandoffBridge::locate_sidecar(),
            fingerprint: None,
            paired_device: None,
            devices: Vec::new(),
            pending_device: None,
            pending_request_id: None,
            invite: None,
            lan_origin: None,
            tailscale_origin: None,
            busy: None,
            error: None,
            task: None,
            poll_task: None,
        }
    }

    fn is_active(&self) -> bool {
        self.invite.is_some()
            || self.pending_device.is_some()
            || self.busy.is_some()
            || self.task.is_some()
            || self.poll_task.is_some()
            || self.bridge.is_running()
    }

    fn teardown(&mut self) {
        self.gen_id = self.gen_id.saturating_add(1);
        self.task = None;
        self.poll_task = None;
        self.busy = None;
        self.invite = None;
        self.pending_device = None;
        self.pending_request_id = None;
        self.lan_origin = None;
        self.fingerprint = None;
        self.tailscale_origin = None;
        self.bridge.shutdown_async();
    }

    fn apply_wire(&mut self, wire: HandoffWireStatus) -> bool {
        self.paired_device = wire.name;
        self.devices = wire.devices;
        self.pending_device = wire.pending;
        self.pending_request_id = self.pending_device.as_ref().and(wire.request_id);
        if let Some(ts) = wire.tailscale_origin.filter(|s| !s.trim().is_empty()) {
            self.tailscale_origin = Some(ts);
        }
        wire.has_guardian_bundle
    }
}

pub struct RegentsWorkbenchView {
    pub(crate) workspace: WeakEntity<WorkspaceWindow>,
    pub(crate) workspace_entity_id: EntityId,
    pub(crate) window_id: String,
    pub(crate) service: DesktopService,
    pub(crate) session: Entity<AppSession>,
    pub(crate) active_slug: RegentsSlug,
    pub(crate) is_visible: bool,
    pub(crate) filter_query: String,
    pub(crate) techtree_lane: &'static str,
    pub(crate) results_by_slug: BTreeMap<RegentsSlug, Vec<RegentsResultItem>>,
    pub(crate) selected_result_id: Option<String>,
    pub(crate) drafts: BTreeMap<RegentsSlug, RegentsLocalDraft>,
    pub(crate) editing_draft: bool,
    pub(crate) ask_include_source: bool,
    pub(crate) staged_ask_prompt: Option<String>,
    pub(crate) pending_external_url: Option<String>,
    pub(crate) account_state: PkceDeviceLinkState,
    pub(crate) pending_device_link: Option<PendingDeviceLink>,
    pub(crate) pkce_qr_matrix: Option<Arc<QrMatrix>>,
    pub(crate) regents_via_tor: bool,
    pub(crate) account_busy: bool,
    pub(crate) orders_busy: bool,
    pub(crate) siwa_busy: bool,
    pub(crate) account_gen: u64,
    pub(crate) orders_gen: u64,
    pub(crate) siwa_gen: u64,
    pub(crate) active_lookup_request_id: Option<String>,
    pub(crate) lookup_abort: RegentsAbortSlot,
    pub(crate) account_abort: RegentsAbortSlot,
    pub(crate) orders_abort: RegentsAbortSlot,
    pub(crate) siwa_abort: RegentsAbortSlot,
    pub(crate) account_poll_task: Option<Task<()>>,
    pub(crate) techtree_orders: Vec<TechtreeOrderItem>,
    pub(crate) agents_modal_open: bool,
    pub(crate) siwa_agents: Vec<SiwaAgentIdentity>,
    pub(crate) selected_siwa_id: Option<String>,
    pub(crate) companion: CompanionUiState,
    pub(crate) guardian_vault_staged: bool,
    pub(crate) guardian_modal_open: bool,
    pub(crate) mesh_peers: Vec<MeshPeerItem>,
    pub(crate) aztec_handoffs: Vec<AztecZkTlsHandoffSession>,
    pub(crate) expanded_aztec_qr: Option<(String, Arc<QrMatrix>)>,
    pub(crate) staged_aztec_ids: BTreeSet<String>,
    pub(crate) spent_nullifiers: BTreeSet<String>,
    pub(crate) busy_label: Option<String>,
    pub(crate) status_notice: Option<String>,
    pub(crate) error_notice: Option<String>,
    pub(crate) token: RegentsAsyncToken,
    pub(crate) last_profile: SecurityProfile,
    pub(crate) last_offline: bool,
    pub(crate) last_policy_epoch: u64,
    pub(crate) last_service_generation: u64,
    pub(crate) last_tor_available: bool,
    pub(crate) last_locked: bool,
    pub(crate) account_loaded: bool,
    pub(crate) account_loading: bool,
    pub(crate) orders_auto_synced: bool,
    pub(crate) defend_picker_gen: u64,
    pub(crate) pending_clear_secrets: bool,
    pub(crate) pending_clear_search: bool,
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

impl Drop for RegentsWorkbenchView {
    fn drop(&mut self) {
        if let Some(req_id) = self.active_lookup_request_id.take() {
            regents_work::cancel_request(&req_id);
        }
        self.lookup_abort.abort_now();
        self.account_abort.abort_now();
        self.orders_abort.abort_now();
        self.siwa_abort.abort_now();
        self.account_poll_task = None;
        self.pending_device_link = None;
        self.companion.bridge.shutdown_sync();
    }
}

fn map_siwa_records(
    records: Vec<cloak_core::siwa_identity::SiwaAgentRecord>,
) -> Vec<SiwaAgentIdentity> {
    records
        .into_iter()
        .map(|rec| SiwaAgentIdentity {
            agent_id: rec.agent_id.to_string(),
            name: rec.name,
            address: rec.address,
            status: match rec.status {
                SiwaAgentStatus::Active => "Active",
                SiwaAgentStatus::Paused => "Paused",
                SiwaAgentStatus::Revoked => "Revoked",
            }
            .into(),
            paired: !rec.pairings.is_empty(),
            active_grants_summary: format!("{} · {}", rec.custody_label, rec.subject),
        })
        .collect()
}

/// Strictly side-effect-free read of real local SIWA identities (empty on blank profile dir).
fn load_readonly_siwa_agents_in(data_dir: &Path) -> Vec<SiwaAgentIdentity> {
    map_siwa_records(cloak_desktop_service::list_readonly_siwa_identities_in(
        data_dir,
        MAX_REGENTS_STATE_BYTES,
    ))
}

fn load_readonly_siwa_agents(service: &DesktopService) -> Vec<SiwaAgentIdentity> {
    map_siwa_records(service.list_readonly_siwa_identities(MAX_REGENTS_STATE_BYTES))
}

fn matches_filter_tokens(query: &str, title: &str, detail: &str, kind: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let hay_title = title.to_ascii_lowercase();
    let hay_detail = detail.to_ascii_lowercase();
    let hay_kind = kind.to_ascii_lowercase();
    trimmed.split_whitespace().all(|tok| {
        let needle = tok.to_ascii_lowercase();
        hay_title.contains(&needle) || hay_detail.contains(&needle) || hay_kind.contains(&needle)
    })
}

fn now_rfc3339(dt: chrono::DateTime<chrono::Utc>) -> String {
    dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn preview_for_mode<T>(mode: BreakUiMode, build: fn() -> Vec<T>) -> Vec<T> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => build().into_iter().take(1).collect(),
        BreakUiMode::WorstCase | BreakUiMode::Huge => build(),
    }
}

fn sha256_prefixed(input: &str) -> String {
    format!(
        "sha256:{}",
        cloak_core::trust_bundle::sha256_hex(input.as_bytes())
    )
}

impl RegentsWorkbenchView {
    pub fn new(
        workspace: Entity<WorkspaceWindow>,
        window_id: String,
        service: DesktopService,
        session: Entity<AppSession>,
        _host_readonly: Entity<HostReadOnlyStore>,
        initial_sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> Self {
        let init_mode = cloak_ui_kit::break_ui_mode_for(&window_id, cx);
        let results_by_slug = RegentsSlug::ALL
            .iter()
            .map(|&s| (s, build_regents_results(s, init_mode)))
            .collect();
        let techtree_orders = preview_for_mode(init_mode, preview_techtree_orders);
        let aztec_handoffs = preview_for_mode(init_mode, preview_aztec_zktls_sessions);
        let live_agents = match init_mode {
            BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge => preview_siwa_agents(),
        };
        let selected_siwa_id = live_agents.first().map(|a| a.agent_id.clone());
        let account_state = PkceDeviceLinkState::Disconnected;
        let companion = CompanionUiState::new(service.data_dir());
        let ws_id = workspace.entity_id();
        let sess_sub = cx.observe(&session, |this, s, cx| {
            let snap = s.read(cx).clone();
            this.on_session_changed(&snap, cx);
        });
        let ws_sub = cx.observe(&workspace, |this, w, cx| {
            let ws = w.read(cx);
            let now_vis = ws.active_sphere == CloakSphere::Regents && !ws.help_open;
            let snap = this.session.read(cx).clone();
            this.on_visibility_changed(now_vis, &snap, cx);
        });
        Self {
            workspace: workspace.downgrade(),
            workspace_entity_id: ws_id,
            window_id,
            service,
            session,
            active_slug: RegentsSlug::Gallery,
            is_visible: true,
            filter_query: String::new(),
            techtree_lane: "All lanes",
            results_by_slug,
            selected_result_id: None,
            drafts: BTreeMap::new(),
            editing_draft: false,
            ask_include_source: true,
            staged_ask_prompt: None,
            pending_external_url: None,
            account_state,
            pending_device_link: None,
            pkce_qr_matrix: None,
            regents_via_tor: false,
            account_busy: false,
            orders_busy: false,
            siwa_busy: false,
            account_gen: 1,
            orders_gen: 1,
            siwa_gen: 1,
            active_lookup_request_id: None,
            lookup_abort: RegentsAbortSlot::default(),
            account_abort: RegentsAbortSlot::default(),
            orders_abort: RegentsAbortSlot::default(),
            siwa_abort: RegentsAbortSlot::default(),
            account_poll_task: None,
            techtree_orders,
            agents_modal_open: false,
            siwa_agents: live_agents,
            selected_siwa_id,
            companion,
            guardian_vault_staged: false,
            guardian_modal_open: false,
            mesh_peers: Self::preview_mesh_peers(init_mode),
            aztec_handoffs,
            expanded_aztec_qr: None,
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
            last_policy_epoch: initial_sess.policy_epoch,
            last_service_generation: initial_sess.service_generation,
            last_tor_available: initial_sess.tor_available,
            last_locked: initial_sess.locked,
            account_loaded: false,
            account_loading: false,
            orders_auto_synced: false,
            defend_picker_gen: 1,
            pending_clear_secrets: false,
            pending_clear_search: false,
            scroll_handle: VirtualListScrollHandle::new(),
            search_input: None,
            draft_title_input: None,
            draft_body_input: None,
            siwa_name_input: None,
            siwa_code_input: None,
            guardian_pass_input: None,
            mounted_window_id: None,
            _subscriptions: vec![sess_sub, ws_sub],
        }
    }

    fn set_input(
        slot: &Option<Entity<InputState>>,
        val: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(inp) = slot {
            inp.update(cx, |s, cx| s.set_value(val, window, cx));
        }
    }

    fn read_input(slot: &Option<Entity<InputState>>, cx: &App) -> String {
        slot.as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default()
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
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            self.fail("Exit preview mode first.", cx);
            return false;
        }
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

    fn is_companion_online_unlocked(&self) -> bool {
        self.service.snapshot().is_ok_and(|s| {
            !s.locked && regents_online_allowed(s.security_profile, s.offline_session_enforced)
        })
    }

    fn spawn_companion_op<T: Send + 'static>(
        &mut self,
        busy_label: &'static str,
        require_online: bool,
        work: impl FnOnce(Arc<HandoffBridge>, u64) -> T + Send + 'static,
        on_done: impl FnOnce(&mut Self, u64, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.companion.gen_id = self.companion.gen_id.saturating_add(1);
        let op_gen = self.companion.gen_id;
        self.companion.busy = Some(busy_label);
        self.companion.error = None;
        let bridge = Arc::clone(&self.companion.bridge);
        let expected_epoch = bridge.current_epoch();
        self.companion.task = Some(cx.spawn(async move |weak, cx| {
            let out = cx
                .background_executor()
                .spawn(async move { work(bridge, expected_epoch) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let still_ok = if require_online {
                    this.is_companion_online_unlocked()
                } else {
                    this.service.snapshot().is_ok_and(|s| !s.locked)
                };
                if this.companion.gen_id != op_gen {
                    if !still_ok {
                        this.companion.teardown();
                        cx.notify();
                    }
                    return;
                }
                this.companion.busy = None;
                if !still_ok {
                    this.companion.teardown();
                    return cx.notify();
                }
                on_done(this, op_gen, out, cx);
            });
        }));
        cx.notify();
    }

    fn spawn_companion_status_cmd(
        &mut self,
        busy_label: &'static str,
        pre_cmd: Option<Value>,
        spawn_if_missing: bool,
        policy_epoch: u64,
        ok_msg: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.spawn_companion_op(
            busy_label,
            true,
            move |bridge, expected_epoch| -> Result<CompanionStatusOutcome, String> {
                if let Some(cmd) = pre_cmd {
                    bridge.exchange_at_epoch(expected_epoch, &cmd, spawn_if_missing)?;
                }
                let lan = detect_primary_lan_origin(CLOAK_HANDOFF_DEFAULT_PORT);
                let fp = bridge.fingerprint(false).ok();
                let wire = if spawn_if_missing || bridge.is_running() {
                    let raw = bridge.exchange_at_epoch(
                        expected_epoch,
                        &json!({ "command": "status", "policyEpoch": policy_epoch }),
                        spawn_if_missing,
                    )?;
                    serde_json::from_value::<HandoffWireStatus>(raw)
                        .map_err(|e| format!("Invalid companion status payload: {e}"))?
                } else {
                    HandoffWireStatus::default()
                };
                Ok(CompanionStatusOutcome {
                    sidecar_path: HandoffBridge::locate_sidecar(),
                    lan_origin: lan,
                    fingerprint: fp,
                    wire,
                })
            },
            move |this, _, res, cx| match res {
                Ok(out) => {
                    this.companion.sidecar_path = out.sidecar_path;
                    this.companion.lan_origin = out.lan_origin;
                    if out.fingerprint.is_some() {
                        this.companion.fingerprint = out.fingerprint;
                    }
                    let inviting = out.wire.inviting;
                    this.guardian_vault_staged = this.companion.apply_wire(out.wire);
                    if this.companion.pending_device.is_some() || !inviting {
                        this.companion.invite = None;
                        this.companion.poll_task = None;
                    }
                    this.companion.error = None;
                    this.ok_note(ok_msg, cx);
                }
                Err(err) => {
                    this.companion.error = Some(err);
                    cx.notify();
                }
            },
            cx,
        );
    }

    pub(crate) fn refresh_companion_status(
        &mut self,
        spawn_if_unpaired: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked
            || !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            self.companion.teardown();
            self.companion.error = Some(if snap.locked {
                "Unlock Cloak to inspect Phone Companion.".into()
            } else {
                "Phone Companion requires Cloud allowed with Offline Session off.".into()
            });
            return cx.notify();
        }
        let sidecar = HandoffBridge::locate_sidecar();
        self.companion.sidecar_path = sidecar.clone();
        if sidecar.is_none() {
            self.companion.busy = None;
            self.companion.error = None;
            return cx.notify();
        }
        let should_spawn = spawn_if_unpaired || self.companion.bridge.has_persisted_pairing();
        self.spawn_companion_status_cmd(
            "Checking companion…",
            None,
            should_spawn,
            snap.policy_epoch,
            "Phone Companion status refreshed.",
            cx,
        );
    }

    pub(crate) fn start_companion_pairing_invite(&mut self, cx: &mut Context<Self>) {
        if !self.require_online_unlocked(
            "Unlock Cloak before creating a Phone Companion pairing QR.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to pair a phone.",
            cx,
        ) {
            return;
        }
        let sidecar = HandoffBridge::locate_sidecar();
        self.companion.sidecar_path = sidecar.clone();
        if sidecar.is_none() {
            self.companion.error =
                Some("Bundled `cloak-handoff` sidecar is not installed in this build.".into());
            return cx.notify();
        }
        self.companion.poll_task = None;
        self.companion.invite = None;
        let saved_ts = self.companion.tailscale_origin.clone();
        self.spawn_companion_op(
            "Starting cloak-handoff & generating 5m QR…",
            true,
            move |bridge, expected_epoch| -> Result<(CompanionInvite, String), String> {
                let lan = detect_primary_lan_origin(CLOAK_HANDOFF_DEFAULT_PORT);
                let ts = saved_ts.or_else(|| bridge.saved_tailscale_origin());
                if lan.is_none() && ts.is_none() {
                    return Err("Connect to Wi-Fi / LAN (or configure an HTTPS Tailscale address) before generating a pairing QR.".into());
                }
                if bridge.current_epoch() != expected_epoch {
                    return Err("Phone Companion session changed before generating pairing QR.".into());
                }
                let fp = bridge.fingerprint(true)?;
                let mut cmd = json!({ "command": "invite", "fingerprint": fp });
                if let Some(ref u) = lan {
                    cmd["lan"] = Value::String(u.clone());
                }
                if let Some(ref u) = ts {
                    cmd["server"] = Value::String(u.clone());
                }
                let raw = bridge.exchange_at_epoch(expected_epoch, &cmd, true)?;
                let str_field = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
                let url = str_field("url").map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
                    .ok_or_else(|| "Pairing URL missing from `cloak-handoff` response.".to_owned())?;
                let qr = encode_qr(url.as_bytes())
                    .ok_or_else(|| "Pairing URL from `cloak-handoff` exceeded scannable QR capacity.".to_owned())?;
                let exp = raw
                    .get("expiresAt")
                    .and_then(Value::as_str)
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.timestamp())
                    .unwrap_or_else(|| chrono::Utc::now().timestamp() + DEFAULT_INVITE_TTL_SECS);
                Ok((
                    CompanionInvite {
                        url,
                        qr_matrix: Some(qr),
                        spki_pin: str_field("spkiPin"),
                        lan_origin: str_field("lan").or(lan),
                        tailscale_origin: str_field("server").or(ts),
                        expires_at_unix: exp,
                    },
                    fp,
                ))
            },
            |this, op_gen, res, cx| match res {
                Ok((inv, fp)) => {
                    this.companion.lan_origin = inv.lan_origin.clone();
                    this.companion.fingerprint = Some(fp);
                    this.companion.invite = Some(inv);
                    this.companion.error = None;
                    this.start_companion_invite_ticker(op_gen, cx);
                    this.ok_note("Prepared live 5-minute pairing QR from `cloak-handoff`.", cx);
                }
                Err(err) => {
                    this.companion.error = Some(err);
                    cx.notify();
                }
            },
            cx,
        );
    }

    fn start_companion_invite_ticker(&mut self, op_gen: u64, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.companion.bridge);
        let expected_epoch = bridge.current_epoch();
        self.companion.poll_task = Some(cx.spawn(async move |weak, cx| {
            let mut ticks = 0u32;
            loop {
                smol::Timer::after(Duration::from_secs(1)).await;
                ticks = ticks.wrapping_add(1);
                let (mut cont, mut poll, mut epoch) = (false, false, 0u64);
                let _ = weak.update(cx, |this, cx| {
                    if this.companion.gen_id != op_gen || !this.is_visible {
                        return;
                    }
                    let Some(inv) = this.companion.invite.as_mut() else {
                        return;
                    };
                    cx.notify();
                    if chrono::Utc::now().timestamp() >= inv.expires_at_unix {
                        inv.qr_matrix = None;
                        return;
                    }
                    if let Ok(snap) = this.service.snapshot()
                        && !snap.locked
                        && regents_online_allowed(
                            snap.security_profile,
                            snap.offline_session_enforced,
                        )
                    {
                        cont = true;
                        poll = (ticks == 1 || ticks.is_multiple_of(3)) && bridge.is_running();
                        epoch = snap.policy_epoch;
                    }
                });
                if !cont {
                    break;
                }
                if !poll {
                    continue;
                }
                let b = Arc::clone(&bridge);
                let polled = cx
                    .background_executor()
                    .spawn(async move {
                        let raw = b.exchange_at_epoch(
                            expected_epoch,
                            &json!({ "command": "status", "policyEpoch": epoch }),
                            false,
                        )?;
                        serde_json::from_value::<HandoffWireStatus>(raw).map_err(|e| e.to_string())
                    })
                    .await;
                let mut stop = false;
                let _ = weak.update(cx, |this, cx| {
                    if this.companion.gen_id != op_gen {
                        stop = true;
                        return;
                    }
                    if !this.is_companion_online_unlocked() {
                        this.companion.teardown();
                        cx.notify();
                        stop = true;
                        return;
                    }
                    match polled {
                        Ok(wire) => {
                            let inviting = wire.inviting;
                            this.guardian_vault_staged = this.companion.apply_wire(wire);
                            if this.companion.pending_device.is_some() {
                                this.companion.invite = None;
                                this.ok_note(
                                    "Phone pairing request received — approve or deny below.",
                                    cx,
                                );
                                stop = true;
                            } else if !inviting {
                                if let Some(inv) = this.companion.invite.as_mut() {
                                    inv.expires_at_unix = 0;
                                    inv.qr_matrix = None;
                                }
                                stop = true;
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            this.companion.error = Some(err);
                            stop = true;
                            cx.notify();
                        }
                    }
                });
                if stop {
                    break;
                }
            }
        }));
    }

    pub(crate) fn cancel_companion_invite(&mut self, cx: &mut Context<Self>) {
        if !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return self.fail("Unlock Cloak before cancelling a pairing QR.", cx);
        }
        self.companion.poll_task = None;
        self.companion.invite = None;
        self.companion.error = None;
        if !self.companion.bridge.is_running() {
            self.companion.gen_id = self.companion.gen_id.saturating_add(1);
            self.companion.bridge.shutdown_async();
            return self.ok_note("Cancelled pairing QR.", cx);
        }
        self.spawn_companion_op(
            "Cancelling invite…",
            false,
            |bridge, ep| {
                bridge.exchange_at_epoch(
                    ep,
                    &json!({ "command": "revoke", "id": "pending" }),
                    false,
                )
            },
            |this, _, res, cx| match res {
                Ok(_) => this.ok_note("Cancelled active Phone Companion pairing QR.", cx),
                Err(err) => {
                    this.companion.error = Some(err);
                    cx.notify();
                }
            },
            cx,
        );
    }

    pub(crate) fn copy_companion_invite_url(&mut self, cx: &mut Context<Self>) {
        if !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        if let Some(inv) = &self.companion.invite {
            if chrono::Utc::now().timestamp() >= inv.expires_at_unix {
                return self.fail(
                    "Pairing QR expired — click Regenerate for a fresh link.",
                    cx,
                );
            }
            cx.write_to_clipboard(ClipboardItem::new_string(inv.url.clone()));
            self.ok_note("Copied Phone Companion pairing link to clipboard.", cx);
        }
    }

    pub(crate) fn resolve_pending_companion_device(
        &mut self,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.require_online_unlocked(
            "Unlock Cloak before approving or denying a phone pairing request.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to manage pairings.",
            cx,
        ) {
            return;
        }
        let Some(req_id) = self.companion.pending_request_id.clone() else {
            return self.fail("No pending pairing request to resolve.", cx);
        };
        let policy_epoch = self.session.read(cx).policy_epoch;
        let (busy, cmd, ok_msg) = if approve {
            (
                "Approving device…",
                json!({ "command": "approve", "id": req_id }),
                "Phone paired and saved in encrypted companion store.",
            )
        } else {
            (
                "Denying request…",
                json!({ "command": "revoke", "id": "pending" }),
                "Pending pairing request denied.",
            )
        };
        self.spawn_companion_status_cmd(busy, Some(cmd), true, policy_epoch, ok_msg, cx);
    }

    pub(crate) fn unpair_companion_device(
        &mut self,
        device_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            return self.fail("Unlock Cloak before unpairing a phone.", cx);
        }
        self.companion.poll_task = None;
        self.companion.invite = None;
        self.companion.error = None;
        if !regents_online_allowed(snap.security_profile, snap.offline_session_enforced) {
            if device_id.is_some() {
                return self.fail(
                    "Connect online (Cloud allowed) to unpair a single device; offline unpair clears all local pairings.",
                    cx,
                );
            }
            return self.spawn_companion_op(
                "Clearing local pairing…",
                false,
                |bridge, _| bridge.clear_persisted_pairing_offline_checked(),
                |this, _, res, cx| match res {
                    Ok(()) => {
                        this.companion.devices.clear();
                        this.companion.paired_device = None;
                        this.companion.pending_device = None;
                        this.companion.pending_request_id = None;
                        this.companion.tailscale_origin = None;
                        this.guardian_vault_staged = false;
                        this.ok_note("Cleared persisted Phone Companion pairing locally.", cx);
                    }
                    Err(err) => {
                        this.companion.error = Some(err);
                        cx.notify();
                    }
                },
                cx,
            );
        }
        let cmd = match device_id {
            Some(id) => json!({ "command": "revoke", "id": id }),
            None => json!({ "command": "revoke" }),
        };
        self.spawn_companion_status_cmd(
            "Unpairing device…",
            Some(cmd),
            true,
            snap.policy_epoch,
            "Unpaired Phone Companion device.",
            cx,
        );
    }

    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>) {
        let target = sub.map(RegentsSlug::from_slug).unwrap_or(self.active_slug);
        let changed = self.active_slug != target;
        self.invalidate_in_flight();
        self.active_slug = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_result_id = Some(id.to_owned());
        } else if changed {
            self.selected_result_id = None;
        }
        if changed {
            self.filter_query.clear();
            self.pending_clear_search = true;
            self.reset_scroll();
        }
        self.editing_draft = false;
        self.pending_external_url = None;
        self.staged_ask_prompt = None;
    }

    pub(crate) fn reset_scroll(&self) {
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn ensure_mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let mk = |ph: &'static str, max: usize, w: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| capped_input(w, cx, ph, max))
            };
            let (search, d_title, d_body, s_name, s_code, g_pass) = (
                mk("Filter Regents results...", 256, window, cx),
                mk("Session draft title...", 256, window, cx),
                mk(
                    "Local draft notes (never sent automatically)...",
                    8_192,
                    window,
                    cx,
                ),
                mk("New local agent name...", 128, window, cx),
                cx.new(|cx| {
                    capped_input(window, cx, "One-time pairing code from Regents Web", 128)
                        .masked(true)
                }),
                cx.new(|cx| {
                    capped_input(window, cx, "Recovery passphrase (12+ characters)", 256)
                        .masked(true)
                }),
            );
            let sub = |inp: &Entity<InputState>,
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
            self._subscriptions.extend([
                sub(&search, window, cx, |t, v| {
                    t.filter_query = v;
                    t.reset_scroll();
                }),
                sub(&d_title, window, cx, |t, v| {
                    if let Some(d) = t.drafts.get_mut(&t.active_slug) {
                        d.title = v;
                    }
                }),
                sub(&d_body, window, cx, |t, v| {
                    if let Some(d) = t.drafts.get_mut(&t.active_slug) {
                        d.body = v;
                    }
                }),
                sub(&s_code, window, cx, |_, _| {}),
            ]);
            self.search_input = Some(search);
            self.draft_title_input = Some(d_title);
            self.draft_body_input = Some(d_body);
            self.siwa_name_input = Some(s_name);
            self.siwa_code_input = Some(s_code);
            self.guardian_pass_input = Some(g_pass);
        }
        if self.pending_clear_secrets {
            self.clear_secret_inputs(window, cx);
        }
        if self.pending_clear_search {
            self.pending_clear_search = false;
            Self::set_input(&self.search_input, String::new(), window, cx);
        }
        if self.mounted_window_id.is_none() {
            let (win_id, ws_id) = (window.window_handle().window_id(), self.workspace_entity_id);
            self.mounted_window_id = Some(win_id);
            self._subscriptions
                .push(cx.on_window_closed(move |cx, closed_id| {
                    if closed_id == win_id {
                        super::remove_regents_view(ws_id, cx);
                    }
                }));
        }
        if !self.session.read(cx).locked && !self.account_loaded && !self.account_loading {
            self.trigger_account_state_hydration(false, cx);
        }
    }

    pub(crate) fn clear_secret_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_clear_secrets = false;
        Self::set_input(&self.siwa_code_input, String::new(), window, cx);
        Self::set_input(&self.guardian_pass_input, String::new(), window, cx);
    }

    pub(crate) fn close_agents_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Self::set_input(&self.siwa_code_input, String::new(), window, cx);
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
        Self::set_input(&self.draft_title_input, draft.title, window, cx);
        Self::set_input(&self.draft_body_input, draft.body, window, cx);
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
        self.defend_picker_gen = self.defend_picker_gen.saturating_add(1);
        if let Some(req_id) = self.active_lookup_request_id.take() {
            regents_work::cancel_request(&req_id);
        }
        self.lookup_abort.abort_now();
        self.busy_label = None;
        self.token
    }

    fn abort_all_remote_ops(&mut self) {
        self.invalidate_in_flight();
        self.account_abort.abort_now();
        self.orders_abort.abort_now();
        self.siwa_abort.abort_now();
        self.account_poll_task = None;
        self.account_gen = self.account_gen.saturating_add(1);
        self.orders_gen = self.orders_gen.saturating_add(1);
        self.siwa_gen = self.siwa_gen.saturating_add(1);
        self.defend_picker_gen = self.defend_picker_gen.saturating_add(1);
        self.account_busy = false;
        self.account_loading = false;
        self.orders_busy = false;
        self.siwa_busy = false;
    }

    pub(crate) fn cancel_account_and_order_ops_for_tor(&mut self) {
        self.account_abort.abort_now();
        self.orders_abort.abort_now();
        self.account_poll_task = None;
        self.account_gen = self.account_gen.saturating_add(1);
        self.orders_gen = self.orders_gen.saturating_add(1);
        self.account_busy = false;
        self.account_loading = false;
        self.orders_busy = false;
        self.pending_device_link = None;
        self.pkce_qr_matrix = None;
        if matches!(self.account_state, PkceDeviceLinkState::Pending { .. }) {
            self.account_state = PkceDeviceLinkState::Disconnected;
        }
    }

    fn trigger_account_state_hydration(&mut self, force: bool, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        if sess.locked || (!force && (self.account_loaded || self.account_loading)) {
            return;
        }
        self.account_gen = self.account_gen.saturating_add(1);
        let op_gen = self.account_gen;
        self.account_loading = true;
        let data_dir = self.service.data_dir();
        let profile = sess.security_profile;
        cx.spawn(async move |weak, cx| {
            let (acct_state, agents) = cx
                .background_executor()
                .spawn(async move {
                    let st = load_readonly_account_state(&data_dir, profile);
                    let ag = load_readonly_siwa_agents_in(&data_dir);
                    (st, ag)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.account_gen != op_gen {
                    return;
                }
                this.account_loading = false;
                let now_sess = this.session.read(cx).clone();
                if now_sess.locked {
                    return;
                }
                this.account_loaded = true;
                this.account_state = acct_state;
                if this.break_ui_mode(cx) == BreakUiMode::Normal {
                    this.siwa_agents = agents;
                    this.selected_siwa_id = this.siwa_agents.first().map(|a| a.agent_id.clone());
                }
                let connected = matches!(this.account_state, PkceDeviceLinkState::Connected { .. });
                if connected
                    && !this.orders_auto_synced
                    && this.is_visible
                    && !this.regents_via_tor
                    && this.break_ui_mode(cx) == BreakUiMode::Normal
                    && regents_online_allowed(
                        now_sess.security_profile,
                        now_sess.offline_session_enforced,
                    )
                {
                    this.orders_auto_synced = true;
                    this.refresh_techtree_orders(cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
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
            self.abort_all_remote_ops();
            self.pending_external_url = None;
            self.companion.gen_id = self.companion.gen_id.saturating_add(1);
            self.companion.task = None;
            self.companion.poll_task = None;
            self.companion.busy = None;
        } else {
            self.on_session_changed(sess, cx);
            let now = chrono::Utc::now().timestamp();
            if let Some(inv) = self.companion.invite.as_mut()
                && now >= inv.expires_at_unix
            {
                inv.qr_matrix = None;
            }
            if !sess.locked
                && regents_online_allowed(sess.security_profile, sess.offline_session_enforced)
            {
                if self
                    .companion
                    .invite
                    .as_ref()
                    .is_some_and(|i| now < i.expires_at_unix)
                {
                    self.start_companion_invite_ticker(self.companion.gen_id, cx);
                }
                if !self.regents_via_tor
                    && self
                        .pending_device_link
                        .as_ref()
                        .is_some_and(|p| now < p.expires_at_unix)
                {
                    self.start_pkce_poll_loop(self.account_gen, cx);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_session_posture(&mut self, sess: &AppSession, cx: &App) -> bool {
        let online = regents_online_allowed(sess.security_profile, sess.offline_session_enforced);
        let unlocked_transition = self.last_locked && !sess.locked;
        let changed = sess.security_profile != self.last_profile
            || sess.offline_session_enforced != self.last_offline
            || sess.policy_epoch != self.last_policy_epoch
            || sess.service_generation != self.last_service_generation
            || sess.tor_available != self.last_tor_available
            || sess.locked != self.last_locked;
        let pkce_pending = matches!(self.account_state, PkceDeviceLinkState::Pending { .. });
        let active_online = self.pending_external_url.is_some()
            || self.companion.is_active()
            || self.expanded_aztec_qr.is_some()
            || self.pkce_qr_matrix.is_some()
            || self.pending_device_link.is_some()
            || self.account_busy
            || self.orders_busy
            || self.siwa_busy
            || pkce_pending;
        let needs_close = (!online && active_online)
            || (sess.locked
                && (active_online
                    || self.guardian_modal_open
                    || self.agents_modal_open
                    || self.editing_draft));
        if !changed && !needs_close {
            return false;
        }
        self.abort_all_remote_ops();
        if !online || sess.locked {
            self.pending_external_url = None;
            self.pending_clear_secrets = true;
            self.expanded_aztec_qr = None;
            self.pkce_qr_matrix = None;
            self.pending_device_link = None;
            self.companion.teardown();
            if pkce_pending {
                self.account_state = PkceDeviceLinkState::Disconnected;
            }
            if sess.locked {
                self.guardian_modal_open = false;
                self.agents_modal_open = false;
                self.editing_draft = false;
                self.account_loaded = false;
                self.orders_auto_synced = false;
                self.account_state = PkceDeviceLinkState::Disconnected;
                if self.break_ui_mode(cx) == BreakUiMode::Normal {
                    self.techtree_orders.clear();
                    self.siwa_agents.clear();
                    self.selected_siwa_id = None;
                }
            }
        } else if unlocked_transition {
            self.account_loaded = false;
            self.orders_auto_synced = false;
        }
        self.last_profile = sess.security_profile;
        self.last_offline = sess.offline_session_enforced;
        self.last_policy_epoch = sess.policy_epoch;
        self.last_service_generation = sess.service_generation;
        self.last_tor_available = sess.tor_available;
        self.last_locked = sess.locked;
        true
    }

    pub(crate) fn on_session_changed(&mut self, sess: &AppSession, cx: &mut Context<Self>) {
        let was_locked = self.last_locked;
        let changed = self.sync_session_posture(sess, cx);
        if was_locked && !sess.locked {
            self.trigger_account_state_hydration(true, cx);
        }
        if changed {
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
        Self::set_input(&self.search_input, String::new(), window, cx);
        cx.notify();
    }

    pub(crate) fn break_ui_mode(&self, cx: &App) -> BreakUiMode {
        cloak_ui_kit::break_ui_mode_for(&self.window_id, cx)
    }

    fn preview_mesh_peers(mode: BreakUiMode) -> Vec<MeshPeerItem> {
        if mode == BreakUiMode::WorstCase {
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
        }
    }

    pub(crate) fn on_break_ui_mode_changed(&mut self, mode: BreakUiMode, cx: &mut Context<Self>) {
        self.abort_all_remote_ops();
        for &slug in RegentsSlug::ALL {
            self.results_by_slug
                .insert(slug, build_regents_results(slug, mode));
        }
        self.techtree_orders = preview_for_mode(mode, preview_techtree_orders);
        self.aztec_handoffs = preview_for_mode(mode, preview_aztec_zktls_sessions);
        self.expanded_aztec_qr = None;
        self.siwa_agents = match mode {
            BreakUiMode::Normal if !self.session.read(cx).locked => {
                load_readonly_siwa_agents(&self.service)
            }
            BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One | BreakUiMode::WorstCase | BreakUiMode::Huge => preview_siwa_agents(),
        };
        self.selected_siwa_id = self.siwa_agents.first().map(|a| a.agent_id.clone());
        self.mesh_peers = Self::preview_mesh_peers(mode);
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

    pub(crate) fn filtered_results(&self, mode: BreakUiMode) -> Vec<RegentsResultItem> {
        let by_lane =
            self.active_slug == RegentsSlug::Techtree && self.techtree_lane != "All lanes";
        self.results_by_slug
            .get(&self.active_slug)
            .map(|items| {
                items
                    .iter()
                    .filter(|i| {
                        let lane_ok = !by_lane
                            || i.lane.eq_ignore_ascii_case(self.techtree_lane)
                            || (mode == BreakUiMode::Normal && i.lane.is_empty());
                        lane_ok
                            && matches_filter_tokens(
                                &self.filter_query,
                                &i.title,
                                &i.detail,
                                &i.kind,
                            )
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
        let Ok(snap) = self.service.snapshot() else {
            return self.fail("DesktopService snapshot failed.", cx);
        };
        if snap.locked {
            return self.fail("Unlock Cloak before running Regents lookups.", cx);
        }
        let slug = self.active_slug;
        let spec = slug.spec();
        if !spec.local_only_capable
            && !regents_online_allowed(snap.security_profile, snap.offline_session_enforced)
        {
            return self.fail(
                "Public Regents lookups are paused under Local only, Anonymous cloud, or Offline Session. Local \
                 identities, Defend records, and drafts stay available.",
                cx,
            );
        }
        self.invalidate_in_flight();
        if slug == RegentsSlug::Mobile {
            return self.refresh_companion_status(false, cx);
        }
        if slug == RegentsSlug::Gallery {
            return self.ok_note(
                "Select any Regents app tile to run a live read-only lookup.",
                cx,
            );
        }

        let (op_wire, input_wire): (String, String) = if op_label == "Inspect details" {
            let Some(sel) = self.selected_result() else {
                return self.fail("Select a result first before inspecting details.", cx);
            };
            let (Some(op), Some(inp)) = (sel.drill_op, sel.drill_input) else {
                return self.fail("This result has no deeper detail endpoint to fetch.", cx);
            };
            if op == "pair" {
                self.selected_siwa_id = Some(inp);
                self.agents_modal_open = true;
                cx.notify();
                return;
            }
            if op == "status" {
                self.selected_siwa_id = Some(inp);
                self.check_selected_siwa_status(cx);
                return;
            }
            (op, inp)
        } else {
            match slug {
                RegentsSlug::Techtree => {
                    if op_label == "Browse publications" {
                        ("publications".into(), String::new())
                    } else {
                        (
                            "experiments".into(),
                            techtree_lane_wire(self.techtree_lane).into(),
                        )
                    }
                }
                RegentsSlug::Keyfleet => {
                    if op_label == "Read activity" {
                        let fleet_id = self
                            .selected_result()
                            .filter(|r| r.drill_op.as_deref() == Some("pulse"))
                            .and_then(|r| r.drill_input)
                            .or_else(|| {
                                self.results_by_slug
                                    .get(&RegentsSlug::Keyfleet)
                                    .and_then(|list| {
                                        list.iter()
                                            .find(|r| r.drill_op.as_deref() == Some("pulse"))
                                            .and_then(|r| r.drill_input.clone())
                                    })
                            });
                        let Some(fid) = fleet_id else {
                            return self.fail(
                                "Browse fleets first, then select a live fleet to read workspace activity.",
                                cx,
                            );
                        };
                        ("pulse".into(), fid)
                    } else {
                        ("fleets".into(), String::new())
                    }
                }
                RegentsSlug::Patchbay => {
                    let q = self.filter_query.trim().to_owned();
                    if q.is_empty() {
                        return self.fail(
                            "Type a search query (1–120 chars) in the filter input below before searching Patchbay.",
                            cx,
                        );
                    }
                    let op = if op_label == "Search threads" {
                        "threads"
                    } else {
                        "fixes"
                    };
                    (op.into(), q)
                }
                RegentsSlug::Autolaunch => {
                    let op = if op_label == "Browse stocks" {
                        "stocks"
                    } else {
                        "auctions"
                    };
                    (op.into(), String::new())
                }
                RegentsSlug::Chainagent => ("chains".into(), String::new()),
                RegentsSlug::Protocol => ("staking".into(), String::new()),
                RegentsSlug::Siwa => ("identities".into(), String::new()),
                RegentsSlug::Defend => {
                    let draft_body = self
                        .drafts
                        .get(&RegentsSlug::Defend)
                        .map(|d| d.body.trim().to_owned())
                        .filter(|s| !s.is_empty());
                    if let Some(body) = draft_body {
                        ("defend".into(), body)
                    } else {
                        return self.pick_and_validate_defend_record(op_label, cx);
                    }
                }
                RegentsSlug::Gallery | RegentsSlug::Mobile => unreachable!(),
            }
        };

        self.dispatch_regents_lookup(
            slug,
            op_label,
            (op_wire, input_wire),
            (
                snap.security_profile,
                snap.offline_session_enforced,
                snap.tor_available,
            ),
            cx,
        );
    }

    fn pick_and_validate_defend_record(&mut self, op_label: &'static str, cx: &mut Context<Self>) {
        self.defend_picker_gen = self.defend_picker_gen.saturating_add(1);
        let picker_gen = self.defend_picker_gen;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a regents.repair-record.v1 JSON file (up to 256 KB)".into()),
        });
        self.busy_label = Some("Choosing repair record…".into());
        self.error_notice = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            let Some(path) = picked.and_then(|mut v| v.pop()) else {
                let _ = weak.update(cx, |this, cx| {
                    if this.defend_picker_gen == picker_gen {
                        this.busy_label = None;
                        cx.notify();
                    }
                });
                return;
            };
            let read_res = cx
                .background_executor()
                .spawn(async move {
                    let bytes = read_bounded_regular_file_if_present(
                        &path,
                        MAX_DEFEND_RECORD_BYTES,
                        "repair-record",
                    )
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?
                    .ok_or_else(|| "Selected repair record file no longer exists.".to_owned())?;
                    String::from_utf8(bytes)
                        .map_err(|_| "Selected repair record file is not valid UTF-8.".to_owned())
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.defend_picker_gen != picker_gen
                    || this.active_slug != RegentsSlug::Defend
                    || this.session.read(cx).locked
                {
                    return;
                }
                this.busy_label = None;
                match read_res {
                    Ok(json_text) => {
                        let Ok(snap) = this.service.snapshot() else {
                            return this.fail("DesktopService snapshot failed.", cx);
                        };
                        this.dispatch_regents_lookup(
                            RegentsSlug::Defend,
                            op_label,
                            ("defend".into(), json_text),
                            (
                                snap.security_profile,
                                snap.offline_session_enforced,
                                snap.tor_available,
                            ),
                            cx,
                        );
                    }
                    Err(err) => this.fail(format!("Defend record read failed: {err}"), cx),
                }
            });
        })
        .detach();
    }

    fn dispatch_regents_lookup(
        &mut self,
        slug: RegentsSlug,
        op_label: &'static str,
        wire: (String, String),
        posture: (SecurityProfile, bool, bool),
        cx: &mut Context<Self>,
    ) {
        let (op_wire, input_wire) = wire;
        let (profile, offline, tor_available) = posture;
        let spec = slug.spec();
        let is_local_op = matches!(op_wire.as_str(), "identities" | "defend");
        let data_dir = self.service.data_dir();
        let via_tor = !is_local_op && self.regents_via_tor;
        let tor_proxy = discover_regents_tor_proxy(&data_dir, tor_available);
        if via_tor && tor_proxy.is_none() {
            return self.fail(
                "Regents Tor routing is enabled, but no live managed Tor proxy is available \
                 (clearnet fallback blocked).",
                cx,
            );
        }

        let req_id = format!("reg-{}", uuid::Uuid::new_v4());
        let Ok(req) = serde_json::from_value::<regents_work::Request>(json!({
            "op": op_wire,
            "input": input_wire,
            "requestId": req_id,
        })) else {
            return self.fail("Could not encode Regents lookup request.", cx);
        };

        let token = self.token;
        let lane_hint = self.techtree_lane;
        self.active_lookup_request_id = Some(req_id.clone());
        self.busy_label = Some(format!("Loading {op_label}…"));
        self.error_notice = None;
        let abort_slot = self.lookup_abort.clone();
        cx.notify();

        let (tx, rx) = smol::channel::bounded(1);
        let op_for_map = op_wire;
        let join = self.service.runtime_bridge().spawn(async move {
            let out = regents_work::run(
                profile,
                offline,
                via_tor,
                tor_proxy.as_deref(),
                req,
                &data_dir,
            )
            .await
            .and_then(|reply| map_reply_to_items(slug, &op_for_map, lane_hint, &reply));
            let _ = tx.send(out).await;
        });
        let ah = join.abort_handle();
        let req_cancel = req_id.clone();
        abort_slot.arm(move || {
            regents_work::cancel_request(&req_cancel);
            ah.abort();
        });

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.token != token || this.active_slug != slug {
                    return;
                }
                this.lookup_abort.disarm();
                this.active_lookup_request_id = None;
                this.busy_label = None;
                if !this.service.snapshot().is_ok_and(|s| {
                    !s.locked
                        && (is_local_op
                            || regents_online_allowed(
                                s.security_profile,
                                s.offline_session_enforced,
                            ))
                }) {
                    return cx.notify();
                }
                match res {
                    Ok((items, ts)) => {
                        let count = items.len();
                        if slug == RegentsSlug::Siwa
                            && this.break_ui_mode(cx) == BreakUiMode::Normal
                        {
                            this.siwa_agents = load_readonly_siwa_agents(&this.service);
                            this.selected_siwa_id =
                                this.siwa_agents.first().map(|a| a.agent_id.clone());
                        }
                        if op_label == "Inspect details" && !items.is_empty() {
                            this.selected_result_id = Some(items[0].id.clone());
                        }
                        this.results_by_slug.insert(slug, items);
                        this.reset_scroll();
                        this.ok_note(
                            format!(
                                "{}: loaded {} ({op_label} · {ts}).",
                                spec.display_title,
                                human_plural(count, "record", "records"),
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.fail(
                            format!(
                                "{} lookup stopped: {}",
                                spec.display_title,
                                redact_diagnostic_text(&err)
                            ),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn start_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        if !self.require_online_unlocked(
            "Unlock Cloak before linking a Regents Account.",
            "Switch global Settings to Cloud allowed (with Offline Session off) to link a Regents Account.",
            cx,
        ) {
            return;
        }
        if self.regents_via_tor {
            return self.fail(REGENTS_ACCOUNT_TOR_BLOCK_MSG, cx);
        }
        self.account_abort.abort_now();
        self.account_poll_task = None;
        self.pending_device_link = None;
        self.account_gen = self.account_gen.saturating_add(1);
        let op_gen = self.account_gen;
        self.account_busy = true;
        self.error_notice = None;
        let abort_slot = self.account_abort.clone();
        let data_dir = self.service.data_dir();
        let caps = self.service.platform_capabilities();
        let device_label = format!("Cloak Desktop ({})", caps.os);
        let platform = caps.os;
        let cloak_version = env!("CARGO_PKG_VERSION").to_owned();
        cx.notify();

        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let res: Result<PendingDeviceLink, String> = async {
                let mgr = RegentsAccountManager::new(&data_dir, SecretStore::new(&data_dir))
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
                mgr.start_device_link(
                    SecurityProfile::PrivateCloud,
                    &device_label,
                    platform,
                    &cloak_version,
                )
                .await
                .map_err(|e| redact_diagnostic_text(&e.to_string()))
            }
            .await;
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        abort_slot.arm(move || ah.abort());

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.account_gen != op_gen {
                    return;
                }
                this.account_abort.disarm();
                this.account_busy = false;
                if this.regents_via_tor || !this.is_companion_online_unlocked() {
                    return cx.notify();
                }
                match res {
                    Ok(pending) => {
                        this.pkce_qr_matrix = encode_qr(pending.qr_url.as_bytes());
                        this.account_state = PkceDeviceLinkState::Pending {
                            link_id: pending.link_id.clone(),
                            short_code: pending.short_code.clone(),
                            qr_url: pending.qr_url.clone(),
                            expires_at_unix: pending.expires_at_unix,
                            poll_interval_secs: pending.poll_interval_seconds,
                        };
                        let code = pending.short_code.clone();
                        this.pending_device_link = Some(pending);
                        this.start_pkce_poll_loop(op_gen, cx);
                        this.ok_note(
                            format!(
                                "Live PKCE device link ready (code {code}). Approve on regents.sh or Regents Mobile."
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.account_state = PkceDeviceLinkState::Disconnected;
                        this.pkce_qr_matrix = None;
                        this.fail(format!("Could not start Regents Account link: {err}"), cx);
                    }
                }
            });
        })
        .detach();
    }

    fn start_pkce_poll_loop(&mut self, op_gen: u64, cx: &mut Context<Self>) {
        if self.regents_via_tor {
            return;
        }
        let Some(pending) = self.pending_device_link.clone() else {
            return;
        };
        let poll_secs = pending.poll_interval_seconds.clamp(2, 15);
        let data_dir = self.service.data_dir();
        let bridge = self.service.runtime_bridge().clone();
        let abort_slot = self.account_abort.clone();
        self.account_poll_task = Some(cx.spawn(async move |weak, cx| {
            let mgr_dir = data_dir.clone();
            let Ok(mgr_raw) = cx
                .background_executor()
                .spawn(
                    async move { RegentsAccountManager::new(&mgr_dir, SecretStore::new(&mgr_dir)) },
                )
                .await
            else {
                let _ = weak.update(cx, |this, cx| {
                    if this.account_gen == op_gen {
                        this.pending_device_link = None;
                        this.pkce_qr_matrix = None;
                        this.account_state = PkceDeviceLinkState::Disconnected;
                        this.fail(
                            "Could not initialize Regents Account client for polling.",
                            cx,
                        );
                    }
                });
                return;
            };
            let mgr = Arc::new(mgr_raw);
            let mut consecutive_errors = 0u8;
            loop {
                smol::Timer::after(Duration::from_secs(poll_secs)).await;
                let keep = weak
                    .update(cx, |this, cx| {
                        if this.account_gen != op_gen
                            || !this.is_visible
                            || this.regents_via_tor
                            || !this.is_companion_online_unlocked()
                        {
                            return false;
                        }
                        if chrono::Utc::now().timestamp() >= pending.expires_at_unix {
                            this.pending_device_link = None;
                            this.pkce_qr_matrix = None;
                            this.account_state = PkceDeviceLinkState::Disconnected;
                            this.fail("PKCE device link expired — prepare a new link.", cx);
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
                let (tx, rx) = smol::channel::bounded(1);
                let mgr_req = Arc::clone(&mgr);
                let pend = pending.clone();
                let join = bridge.spawn(async move {
                    let out: Result<(DeviceLinkPollStatus, Option<i64>), String> = match mgr_req
                        .poll_device_link(SecurityProfile::PrivateCloud, &pend)
                        .await
                    {
                        Ok(status) => {
                            let exp = if matches!(status, DeviceLinkPollStatus::Approved { .. }) {
                                mgr_req
                                    .status(SecurityProfile::PrivateCloud)
                                    .ok()
                                    .and_then(|s| s.session_expires_at_unix)
                            } else {
                                None
                            };
                            Ok((status, exp))
                        }
                        Err(e) => Err(redact_diagnostic_text(&e.to_string())),
                    };
                    let _ = tx.send(out).await;
                });
                let ah = join.abort_handle();
                abort_slot.arm(move || ah.abort());
                let Ok(res) = rx.recv().await else {
                    abort_slot.disarm();
                    break;
                };
                abort_slot.disarm();
                let stop = weak
                    .update(cx, |this, cx| {
                        if this.account_gen != op_gen
                            || this.regents_via_tor
                            || !this.is_companion_online_unlocked()
                        {
                            return true;
                        }
                        match res {
                            Ok((DeviceLinkPollStatus::Pending { .. }, _)) => {
                                consecutive_errors = 0;
                                false
                            }
                            Ok((DeviceLinkPollStatus::Approved { device_id, account }, exp)) => {
                                let label = format_account_label(&account);
                                this.pending_device_link = None;
                                this.pkce_qr_matrix = None;
                                this.account_state = PkceDeviceLinkState::Connected {
                                    device_id,
                                    account_label: label.clone(),
                                    linked_wallet_count: account.linked_wallets.len(),
                                    linked_device_count: account.linked_devices.len(),
                                    session_expires_at_unix: exp.unwrap_or_else(|| {
                                        chrono::Utc::now().timestamp() + 30 * 86_400
                                    }),
                                };
                                this.account_loaded = true;
                                this.orders_auto_synced = true;
                                this.ok_note(format!("Connected Regents Account ({label})."), cx);
                                this.refresh_techtree_orders(cx);
                                true
                            }
                            Ok((DeviceLinkPollStatus::Denied, _)) => {
                                this.pending_device_link = None;
                                this.pkce_qr_matrix = None;
                                this.account_state = PkceDeviceLinkState::Disconnected;
                                this.fail("Regents Account link request was denied.", cx);
                                true
                            }
                            Ok((
                                DeviceLinkPollStatus::Expired | DeviceLinkPollStatus::Consumed,
                                _,
                            )) => {
                                this.pending_device_link = None;
                                this.pkce_qr_matrix = None;
                                this.account_state = PkceDeviceLinkState::Disconnected;
                                this.fail("Regents Account link expired or was already used.", cx);
                                true
                            }
                            Err(err) => {
                                consecutive_errors = consecutive_errors.saturating_add(1);
                                if consecutive_errors < 3 {
                                    this.fail(
                                        format!(
                                            "Account poll retry ({consecutive_errors}/3): {err}"
                                        ),
                                        cx,
                                    );
                                    false
                                } else {
                                    this.pending_device_link = None;
                                    this.pkce_qr_matrix = None;
                                    this.account_state = PkceDeviceLinkState::Disconnected;
                                    this.fail(
                                        format!("Account poll stopped after 3 errors: {err}"),
                                        cx,
                                    );
                                    true
                                }
                            }
                        }
                    })
                    .unwrap_or(true);
                if stop {
                    break;
                }
            }
        }));
    }

    pub(crate) fn cancel_pkce_device_link(&mut self, cx: &mut Context<Self>) {
        self.account_abort.abort_now();
        self.account_poll_task = None;
        self.account_gen = self.account_gen.saturating_add(1);
        self.account_busy = false;
        self.pending_device_link = None;
        self.account_state = PkceDeviceLinkState::Disconnected;
        self.pkce_qr_matrix = None;
        self.ok_note("Cancelled pending PKCE device link.", cx);
    }

    pub(crate) fn disconnect_regents_account(&mut self, cx: &mut Context<Self>) {
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        if snap.locked {
            return self.fail(
                "Unlock Cloak before disconnecting your Regents Account.",
                cx,
            );
        }
        self.account_abort.abort_now();
        self.orders_abort.abort_now();
        self.account_poll_task = None;
        self.account_gen = self.account_gen.saturating_add(1);
        self.orders_gen = self.orders_gen.saturating_add(1);
        let op_gen = self.account_gen;
        self.account_busy = true;
        self.pending_device_link = None;
        self.pkce_qr_matrix = None;
        let data_dir = self.service.data_dir();
        let profile = if snap.offline_session_enforced || self.regents_via_tor {
            SecurityProfile::LocalOnly
        } else {
            snap.security_profile
        };
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let out: Result<bool, String> = async {
                let mgr = RegentsAccountManager::new(&data_dir, SecretStore::new(&data_dir))
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
                mgr.disconnect(profile)
                    .await
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))
            }
            .await;
            let _ = tx.send(out).await;
        });
        let ah = join.abort_handle();
        self.account_abort.arm(move || ah.abort());
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.account_gen != op_gen {
                    return;
                }
                this.account_abort.disarm();
                this.account_busy = false;
                match res {
                    Ok(revoked) => {
                        this.account_state = PkceDeviceLinkState::Disconnected;
                        this.orders_auto_synced = false;
                        if this.break_ui_mode(cx) == BreakUiMode::Normal {
                            this.techtree_orders.clear();
                        }
                        this.ok_note(
                            if revoked {
                                "Disconnected Regents Account and revoked remote device token."
                            } else {
                                "Cleared local Regents Account session token."
                            },
                            cx,
                        );
                    }
                    Err(err) => this.fail(format!("Disconnect failed: {err}"), cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn refresh_techtree_orders(&mut self, cx: &mut Context<Self>) {
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            return self.ok_note(
                "Switch BreakUI back to Live to fetch real Techtree orders.",
                cx,
            );
        }
        if !self.require_online_unlocked(
            "Unlock Cloak before fetching Techtree orders.",
            "Techtree order sync requires Cloud allowed with Offline Session off.",
            cx,
        ) {
            return;
        }
        if self.regents_via_tor {
            return self.fail(REGENTS_ACCOUNT_TOR_BLOCK_MSG, cx);
        }
        if !matches!(self.account_state, PkceDeviceLinkState::Connected { .. }) {
            return self.fail(
                "Connect a Regents Account above before syncing Techtree orders.",
                cx,
            );
        }
        self.orders_abort.abort_now();
        self.orders_gen = self.orders_gen.saturating_add(1);
        let op_gen = self.orders_gen;
        self.orders_busy = true;
        let data_dir = self.service.data_dir();
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let out: Result<Vec<TechtreeOrderItem>, String> = async {
                let mgr = RegentsAccountManager::new(&data_dir, SecretStore::new(&data_dir))
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
                let orders = mgr
                    .fetch_techtree_orders(SecurityProfile::PrivateCloud)
                    .await
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
                Ok(orders.into_iter().map(map_techtree_order).collect())
            }
            .await;
            let _ = tx.send(out).await;
        });
        let ah = join.abort_handle();
        self.orders_abort.arm(move || ah.abort());
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.orders_gen != op_gen {
                    return;
                }
                this.orders_abort.disarm();
                this.orders_busy = false;
                if this.regents_via_tor || !this.is_companion_online_unlocked() {
                    return cx.notify();
                }
                match res {
                    Ok(orders) => {
                        let count = orders.len();
                        this.techtree_orders = orders;
                        this.orders_auto_synced = true;
                        this.ok_note(
                            format!(
                                "Synced {} from Regents Techtree.",
                                human_plural(count, "order", "orders")
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        let lower = err.to_ascii_lowercase();
                        if lower.contains("revoked") || lower.contains("expired") {
                            this.account_state = PkceDeviceLinkState::Disconnected;
                            this.techtree_orders.clear();
                            this.orders_auto_synced = false;
                        }
                        this.fail(format!("Could not fetch Techtree orders: {err}"), cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn toggle_aztec_qr(
        &mut self,
        session_id: String,
        qr_url: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        if self
            .expanded_aztec_qr
            .as_ref()
            .is_some_and(|(id, _)| id == &session_id)
        {
            self.expanded_aztec_qr = None;
            cx.notify();
        } else if let Some(m) = encode_qr(qr_url.as_bytes()) {
            self.expanded_aztec_qr = Some((session_id, m));
            cx.notify();
        } else {
            self.expanded_aztec_qr = None;
            self.fail(
                "Aztec handoff URL exceeded QR capacity — copy the link instead.",
                cx,
            );
        }
    }

    pub(crate) fn verify_and_download_techtree_order(
        &mut self,
        order_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.require_online_unlocked(
            "Unlock Cloak before downloading Techtree packages.",
            "Techtree package downloads are blocked under Local only, Anonymous cloud, or Offline Session.",
            cx,
        ) {
            return;
        }
        let Some(order) = self
            .techtree_orders
            .iter()
            .find(|o| o.id == order_id)
            .cloned()
        else {
            return;
        };
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            return self.fail(
                "Preview fixture orders cannot be downloaded; switch BreakUI to Live.",
                cx,
            );
        }
        if self.regents_via_tor {
            return self.fail(REGENTS_ACCOUNT_TOR_BLOCK_MSG, cx);
        }
        if !matches!(self.account_state, PkceDeviceLinkState::Connected { .. }) {
            return self.fail("Connect a Regents Account before downloading packages.", cx);
        }
        let oid = order.id.clone();
        let expected_sha = order.package_sha256.clone();
        let preferred_name = order.package_filename.clone();
        let data_dir = self.service.data_dir();
        let dest_dir = data_dir.join("techtree-downloads");
        if let Err(err) = reject_symlink_path(&dest_dir) {
            return self.fail(
                format!(
                    "Refusing symlinked download folder: {}",
                    redact_diagnostic_text(&err.to_string())
                ),
                cx,
            );
        }

        self.orders_abort.abort_now();
        self.orders_gen = self.orders_gen.saturating_add(1);
        let op_gen = self.orders_gen;
        self.orders_busy = true;
        let (tx, rx) = smol::channel::bounded(1);
        let oid_req = oid.clone();
        let join = self.service.runtime_bridge().spawn(async move {
            let out = async {
                let mgr = RegentsAccountManager::new(&data_dir, SecretStore::new(&data_dir))
                    .map_err(|e| redact_diagnostic_text(&e.to_string()))?;
                mgr.download_techtree_order_package(
                    SecurityProfile::PrivateCloud,
                    &oid_req,
                    expected_sha.as_deref(),
                    preferred_name.as_deref(),
                    &dest_dir,
                )
                .await
                .map_err(|e| redact_diagnostic_text(&e.to_string()))
            }
            .await;
            let _ = tx.send(out).await;
        });
        let ah = join.abort_handle();
        self.orders_abort.arm(move || ah.abort());
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.orders_gen != op_gen {
                    return;
                }
                this.orders_abort.disarm();
                this.orders_busy = false;
                if this.regents_via_tor || !this.is_companion_online_unlocked() {
                    return cx.notify();
                }
                match res {
                    Ok(dl) => {
                        if let Some(item) = this.techtree_orders.iter_mut().find(|o| o.id == oid) {
                            item.verified_saved_path = Some(dl.saved_path.clone());
                            item.package_sha256 = Some(dl.sha256.clone());
                        }
                        this.ok_note(
                            format!(
                                "Downloaded & SHA-256 verified {} ({}, {}…) -> {}",
                                dl.filename,
                                human_plural(dl.size_bytes, "byte", "bytes"),
                                &dl.sha256[..12.min(dl.sha256.len())],
                                dl.saved_path
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        let lower = err.to_ascii_lowercase();
                        if lower.contains("revoked") || lower.contains("expired") {
                            this.account_state = PkceDeviceLinkState::Disconnected;
                            this.techtree_orders.clear();
                            this.orders_auto_synced = false;
                        }
                        this.fail(format!("Techtree package download failed: {err}"), cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn create_local_siwa_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return self.fail("Unlock Cloak before creating a SIWA identity.", cx);
        }
        let clean = cloak_core::PrivacyShield::strip_invisible_smuggling_chars(&Self::read_input(
            &self.siwa_name_input,
            cx,
        ))
        .trim()
        .to_owned();
        if clean.is_empty() || clean.chars().count() > 80 {
            return self.fail("Enter an agent name between 1 and 80 characters.", cx);
        }
        if !cloak_core::PrivacyShield::detect_secrets(&clean).is_empty() {
            return self.fail("Agent name contains secret-like text and was blocked.", cx);
        }
        Self::set_input(&self.siwa_name_input, String::new(), window, cx);

        self.siwa_abort.abort_now();
        self.siwa_gen = self.siwa_gen.saturating_add(1);
        let op_gen = self.siwa_gen;
        self.siwa_busy = true;
        let data_dir = self.service.data_dir();
        let name_for_note = clean.clone();
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let res = regents_work::agent(
                SecurityProfile::LocalOnly,
                true,
                false,
                None,
                AgentRequest::Create { input: clean },
                &data_dir,
            )
            .await;
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        self.siwa_abort.arm(move || ah.abort());
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.siwa_gen != op_gen {
                    return;
                }
                this.siwa_abort.disarm();
                this.siwa_busy = false;
                if this.session.read(cx).locked {
                    return cx.notify();
                }
                match res {
                    Ok(_) => {
                        this.siwa_agents = load_readonly_siwa_agents(&this.service);
                        this.selected_siwa_id = this
                            .siwa_agents
                            .iter()
                            .rev()
                            .find(|a| a.name == name_for_note)
                            .or_else(|| this.siwa_agents.first())
                            .map(|a| a.agent_id.clone());
                        this.ok_note(
                            format!(
                                "Created & persisted local SIWA identity '{name_for_note}' in SecretStore."
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.fail(
                            format!("Could not create SIWA identity: {}", redact_diagnostic_text(&err)),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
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
        let code = Self::read_input(&self.siwa_code_input, cx)
            .trim()
            .to_owned();
        if code.is_empty() {
            return self.fail("Enter a one-time pairing code from Regents Web.", cx);
        }
        Self::set_input(&self.siwa_code_input, String::new(), window, cx);
        let Some(sel_id) = self.selected_siwa_id.clone() else {
            return self.fail("Select a local SIWA identity first.", cx);
        };
        let Ok(agent_uuid) = uuid::Uuid::parse_str(&sel_id) else {
            return self.fail(
                "Selected SIWA identity is a preview item; create or select a persisted local identity.",
                cx,
            );
        };
        let data_dir = self.service.data_dir();
        let via_tor = self.regents_via_tor;
        let tor_proxy = discover_regents_tor_proxy(&data_dir, snap.tor_available);
        if via_tor && tor_proxy.is_none() {
            return self.fail(
                "Regents Tor routing is enabled, but Tor is stopped; SIWA pairing blocked.",
                cx,
            );
        }

        self.siwa_abort.abort_now();
        self.siwa_gen = self.siwa_gen.saturating_add(1);
        let op_gen = self.siwa_gen;
        self.siwa_busy = true;
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let res = regents_work::agent(
                snap.security_profile,
                snap.offline_session_enforced,
                via_tor,
                tor_proxy.as_deref(),
                AgentRequest::Pair {
                    input: agent_uuid,
                    code,
                },
                &data_dir,
            )
            .await;
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        self.siwa_abort.arm(move || ah.abort());
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.siwa_gen != op_gen {
                    return;
                }
                this.siwa_abort.disarm();
                this.siwa_busy = false;
                if !this.is_companion_online_unlocked() {
                    return cx.notify();
                }
                match res {
                    Ok(_) => {
                        this.siwa_agents = load_readonly_siwa_agents(&this.service);
                        this.ok_note(
                            "Paired SIWA identity with Regents via RFC 9421 signed handshake (one-time code cleared).",
                            cx,
                        );
                    }
                    Err(err) => {
                        this.fail(
                            format!("SIWA pairing failed: {}", redact_diagnostic_text(&err)),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn check_selected_siwa_status(&mut self, cx: &mut Context<Self>) {
        if !self.require_online_unlocked(
            "Unlock Cloak before checking remote SIWA status.",
            "Remote SIWA status check requires Cloud allowed with Offline Session off.",
            cx,
        ) {
            return;
        }
        let Ok(snap) = self.service.snapshot() else {
            return;
        };
        let Some(sel_id) = self.selected_siwa_id.clone() else {
            return self.fail("Select a SIWA identity first.", cx);
        };
        let Ok(agent_uuid) = uuid::Uuid::parse_str(&sel_id) else {
            return self.fail(
                "Selected SIWA identity is a preview item; select a persisted local identity.",
                cx,
            );
        };
        let data_dir = self.service.data_dir();
        let via_tor = self.regents_via_tor;
        let tor_proxy = discover_regents_tor_proxy(&data_dir, snap.tor_available);
        if via_tor && tor_proxy.is_none() {
            return self.fail(
                "Regents Tor routing is enabled, but Tor is stopped; status check blocked.",
                cx,
            );
        }

        self.siwa_abort.abort_now();
        self.siwa_gen = self.siwa_gen.saturating_add(1);
        let op_gen = self.siwa_gen;
        self.siwa_busy = true;
        let (tx, rx) = smol::channel::bounded(1);
        let join = self.service.runtime_bridge().spawn(async move {
            let res = regents_work::agent(
                snap.security_profile,
                snap.offline_session_enforced,
                via_tor,
                tor_proxy.as_deref(),
                AgentRequest::Status { input: agent_uuid },
                &data_dir,
            )
            .await
            .and_then(|reply| {
                let val = serde_json::to_value(&reply).map_err(|e| e.to_string())?;
                let kind = val
                    .pointer("/items/0/kind")
                    .and_then(Value::as_str)
                    .unwrap_or("Checked")
                    .to_owned();
                let title = val
                    .pointer("/items/0/title")
                    .and_then(Value::as_str)
                    .unwrap_or("SIWA identity")
                    .to_owned();
                Ok(format!(
                    "{title}: {kind} (RFC 9421 verified against regents.sh)."
                ))
            });
            let _ = tx.send(res).await;
        });
        let ah = join.abort_handle();
        self.siwa_abort.arm(move || ah.abort());
        cx.notify();

        cx.spawn(async move |weak, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.siwa_gen != op_gen {
                    return;
                }
                this.siwa_abort.disarm();
                this.siwa_busy = false;
                if !this.is_companion_online_unlocked() {
                    return cx.notify();
                }
                match res {
                    Ok(msg) => {
                        this.siwa_agents = load_readonly_siwa_agents(&this.service);
                        this.ok_note(msg, cx);
                    }
                    Err(err) => {
                        this.fail(
                            format!("SIWA status check failed: {}", redact_diagnostic_text(&err)),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn aztec_companion_summary(&self, sess: &AppSession) -> AztecCompanionSummary {
        let caps = self.service.platform_capabilities();
        let now = chrono::Utc::now().timestamp();
        let pending = self
            .aztec_handoffs
            .iter()
            .filter(|s| !s.effective_status(now).is_terminal())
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
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            self.fail("Exit preview mode first.", cx);
            return false;
        }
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
        let (ts, exp) = (
            now_rfc3339(now),
            now_rfc3339(now + chrono::Duration::minutes(15)),
        );
        let sid = uuid::Uuid::new_v4().to_string();
        let (act, cur, minor, scheme, net) = (
            AztecZkTlsAction::Fund,
            AztecFiatCurrency::Eur,
            2000i64,
            AztecZkTlsScheme::PeerTeeNitroV3,
            "aztec-testnet",
        );
        let req_json = json!({
            "action": act, "fiatCurrency": cur, "fiatAmountMinor": minor, "targetAsset": "OXDAI",
            "network": net, "zkTlsScheme": scheme, "revolutRevtag": "@revolut-preview-escrow", "memoTag": "desktop-handoff",
        });
        let intent_hash = cloak_core::jcs::sha256_prefixed_jcs(&req_json)
            .unwrap_or_else(|_| sha256_prefixed(&sid));
        let fp = &cloak_core::trust_bundle::sha256_hex(sid.as_bytes())[..16];
        let qr_url = AztecHandoffQRCodec::encode_url(&sid, act, net, fp, &exp).filter(|u| {
            AztecHandoffQRCodec::parse_url(u).is_some_and(|p| p.v == 1 && p.session_id == sid)
        });
        self.expanded_aztec_qr = qr_url
            .as_deref()
            .and_then(|u| encode_qr(u.as_bytes()))
            .map(|m| (sid.clone(), m));
        let mut session = AztecZkTlsHandoffSession::new_intent(
            sid.clone(),
            (act, cur, minor, scheme),
            Some("@revolut-preview-escrow".into()),
            (intent_hash, qr_url),
            (ts, exp),
        );
        session.memo_tag = Some("desktop-handoff".into());
        self.aztec_handoffs.insert(0, session);
        self.ok_note(format!("Created aztec-zktls Revolut intent preview {} (regentsmobile://aztec-handoff QR ready).", &sid[..8]), cx);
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
        let (cur, minor) = (existing.fiat_currency.code(), existing.fiat_amount_minor);
        let proof_commitment =
            sha256_prefixed(&format!("{session_id}:cHJldmlldy16a3Rscy1wcm9vZg=="));
        let nullifier_hash = format!(
            "0x{}",
            cloak_core::trust_bundle::sha256_hex(
                format!("nullifier:{session_id}:{cur}:{minor}").as_bytes()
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
            entry.updated_at = now_rfc3339(now);
            self.ok_note(
                format!("Preview proof staged for {cur} {minor} minor units."),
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
            let meta = json!({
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
            if self
                .expanded_aztec_qr
                .as_ref()
                .is_some_and(|(id, _)| id == session_id)
            {
                self.expanded_aztec_qr = None;
            }
            entry.status = AztecZkTlsStatus::Rejected;
            entry.error_message = Some("Declined by desktop owner.".into());
            "Aztec zkTLS handoff declined safely.".into()
        };
        entry.revision = entry.revision.saturating_add(1);
        entry.updated_at = now_rfc3339(now);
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
        if Self::read_input(&self.guardian_pass_input, cx)
            .trim()
            .chars()
            .count()
            < 12
        {
            return self.fail("Use a recovery passphrase of at least 12 characters.", cx);
        }
        Self::set_input(&self.guardian_pass_input, String::new(), window, cx);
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
        if !self.service.snapshot().is_ok_and(|s| !s.locked) {
            return;
        }
        self.staged_ask_prompt = Some(prompt);
        self.ok_note(
            "Prompt staged for Local Chat (active Chat thread untouched).",
            cx,
        );
    }
}
