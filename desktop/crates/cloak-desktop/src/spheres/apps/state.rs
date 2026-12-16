//! Per-window Connected Apps & Agent Home UI state stored in `AppsSphereGlobal`, read-only
//! disk loaders (symlink-checked, size-bounded, zero writes on open/list), one-time Remote MCP
//! bearer token wiping on dismiss/lock/sleep/drop, field-scoped `door-gateway-policy.json` merge,
//! and cancellation handles for in-flight background operations.

use super::break_ui::{ContextPackUiRow, JobJournalUiRow, LiveActivityRow, UnifiedProposalRow};
use crate::state::AppSession;
use crate::workspace::WorkspaceWindow;
use chrono::{DateTime, Utc};
use cloak_core::agent_home::{JobState, ProjectContextPack};
use cloak_core::agents::{AgentAutoWirer, LocalToolDetector, TargetShell};
use cloak_core::app_platform::{
    DEFAULT_JOURNAL_MAX_BYTES, PendingProposalStatus, read_bounded_json,
};
use cloak_core::firewall_demo::SecretFirewallDemoResult;
use cloak_core::hermes::{
    detect_hermes_installation, hermes_home_for_profile, wired_hermes_api_key_for_profile,
};
use cloak_core::neural_pii::NeuralPiiManager;
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration, PermissionGrant};
use cloak_core::remote_mcp::{RemoteMcpCreateOutcome, remote_mcp_status};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::{ConnectedAppRecord, DEFAULT_DOOR_PORT};
use cloak_core::storage;
use cloak_desktop_service::DesktopService;
use cloak_platform::chrome::CloakDestination;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, WindowStateStore, WindowStoreGlobal, ensure_global_window_eviction,
    format_usd_micros,
};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, BackgroundExecutor, ClipboardItem, Context, Entity, Global, Window, WindowId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{Ordering, compiler_fence};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

pub const DOOR_POLICY_FILE: &str = "door-gateway-policy.json";
const MAX_DOOR_POLICY_BYTES: u64 = 64 * 1024;
const REMOTE_MCP_PRIMARY_FILE: &str = "remote_mcp_leases.json";
const REMOTE_MCP_LEGACY_FILE: &str = "hermes_remote_mcp_leases.json";
const AGENT_ENV_EXTS: &[&str] = &["env", "fish", "ps1", "cmd"];

pub fn effective_door_port(host_port: u16) -> u16 {
    if host_port == 0 {
        DEFAULT_DOOR_PORT
    } else {
        host_port
    }
}

pub fn zeroize_string(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    bytes.fill(0);
    compiler_fence(Ordering::SeqCst);
    std::hint::black_box(bytes.as_ptr());
}

/// Rejects symlinks on both `path` and the companion `.<file>.lock` file used by `with_file_lock`.
pub fn reject_store_and_lock_symlink(path: &Path, label: &str) -> Result<(), String> {
    storage::reject_symlink_path(path).map_err(|e| format!("Refused symlink {label}: {e}"))?;
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) {
        let lock_path = parent.join(format!(".{name}.lock"));
        if fs::symlink_metadata(&lock_path)
            .ok()
            .is_some_and(|m| m.file_type().is_symlink())
        {
            return Err(format!("Refused symlink lockfile for {label}."));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppsSubTab {
    #[default]
    AppsAndRules,
    AgentHome,
    LiveActivity,
    Permissions,
}

impl AppsSubTab {
    pub const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::AppsAndRules, "apps-tab-rules", "Apps & Rules"),
        (Self::AgentHome, "apps-tab-agent-home", "Agent Home"),
        (Self::LiveActivity, "apps-tab-activity", "Live Activity"),
        (Self::Permissions, "apps-tab-permissions", "Permissions"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppsPostureStamp {
    pub policy_epoch: u64,
    pub service_generation: u64,
    pub effective_profile: SecurityProfile,
    pub offline: bool,
    pub locked: bool,
}

/// Shared `#[serde(default)]` schema with Wave 8A for `<data_dir>/door-gateway-policy.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DoorGatewayPolicy {
    #[serde(default = "default_policy_version")]
    pub version: u32,
    #[serde(default = "default_true")]
    pub block_secrets: bool,
    #[serde(default = "default_true")]
    pub mask_entities: bool,
    pub neural_pii_enabled: bool,
    pub cover_traffic: bool,
    pub rewrite_enabled: bool,
}

fn default_policy_version() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

impl Default for DoorGatewayPolicy {
    fn default() -> Self {
        Self {
            version: 1,
            block_secrets: true,
            mask_entities: true,
            neural_pii_enabled: false,
            cover_traffic: false,
            rewrite_enabled: false,
        }
    }
}

/// Shared one-shot cancellation handle backed by `Drop` on the last clone.
struct CancelOnDrop(Mutex<Option<Box<dyn FnOnce() + Send + Sync>>>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.lock()
            && let Some(cancel_fn) = guard.take()
        {
            cancel_fn();
        }
    }
}

#[derive(Clone)]
pub struct CancelHandle(Arc<CancelOnDrop>);

impl fmt::Debug for CancelHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CancelHandle(..)")
    }
}

impl CancelHandle {
    pub fn new(cancel_fn: impl FnOnce() + Send + Sync + 'static) -> Self {
        Self(Arc::new(CancelOnDrop(Mutex::new(Some(Box::new(
            cancel_fn,
        ))))))
    }

    pub fn cancel(&self) {
        if let Ok(mut guard) = self.0.0.lock()
            && let Some(cancel_fn) = guard.take()
        {
            cancel_fn();
        }
    }
}

#[derive(Default)]
struct OneTimeLeaseSecretInner {
    token: String,
    json_snippet: String,
}

impl OneTimeLeaseSecretInner {
    fn wipe(&mut self) {
        zeroize_string(&mut self.token);
        zeroize_string(&mut self.json_snippet);
    }
}

impl Drop for OneTimeLeaseSecretInner {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// Ephemeral one-time Remote MCP bearer token shown once in memory and wiped in place across
/// all clones on dismiss, lock, sleep, revocation, preview-mode change, or final drop.
#[derive(Clone)]
pub struct OneTimeLeaseBanner {
    pub lease_id: String,
    pub label: String,
    pub expires_at: String,
    pub ssh_tunnel_command: String,
    secret: Arc<Mutex<OneTimeLeaseSecretInner>>,
}

impl fmt::Debug for OneTimeLeaseBanner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OneTimeLeaseBanner")
            .field("lease_id", &self.lease_id)
            .field("label", &self.label)
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl OneTimeLeaseBanner {
    pub fn from_outcome(mut out: RemoteMcpCreateOutcome) -> Self {
        zeroize_string(&mut out.remote_hermes_yaml_snippet);
        let inner = OneTimeLeaseSecretInner {
            token: std::mem::take(&mut out.one_time_token),
            json_snippet: std::mem::take(&mut out.remote_mcp_json_snippet),
        };
        Self {
            lease_id: out.lease.id,
            label: out.lease.label,
            expires_at: out.lease.expires_at,
            ssh_tunnel_command: out.ssh_tunnel_command,
            secret: Arc::new(Mutex::new(inner)),
        }
    }

    pub fn token_snapshot(&self) -> Option<String> {
        let guard = self.secret.lock().ok()?;
        (!guard.token.is_empty()).then(|| guard.token.clone())
    }

    pub fn json_snippet_snapshot(&self) -> Option<String> {
        let guard = self.secret.lock().ok()?;
        (!guard.json_snippet.is_empty()).then(|| guard.json_snippet.clone())
    }

    pub fn is_wiped(&self) -> bool {
        self.secret
            .lock()
            .map(|g| g.token.is_empty())
            .unwrap_or(true)
    }

    pub fn matches_clipboard(&self, text: &str) -> bool {
        self.secret.lock().is_ok_and(|g| {
            (!g.token.is_empty() && g.token == text)
                || (!g.json_snippet.is_empty() && g.json_snippet == text)
        })
    }

    pub fn wipe(&self) {
        if let Ok(mut guard) = self.secret.lock() {
            guard.wipe();
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CodingToolUiRow {
    pub id: &'static str,
    pub name: &'static str,
    pub detected: bool,
    pub path: String,
    pub wired: bool,
    pub context_mcp_wired: bool,
    pub wsl: bool,
    pub per_app_local_only: bool,
    pub per_app_paused: bool,
    pub request_count: u64,
    pub connected_app_registered: bool,
    pub primary_config_path: String,
    pub primary_symlink_blocked: bool,
    pub preflight_summary: String,
}

#[derive(Debug, Clone)]
pub struct RemoteLeaseUiRow {
    pub id: String,
    pub label: String,
    pub token_prefix: String,
    pub remaining_minutes: i64,
    pub allowed_tool_count: usize,
    pub call_count: u64,
    pub secrets_redacted: u64,
}

#[derive(Debug, Clone, Default)]
pub struct RemoteLeaseMeta {
    pub expires_at: String,
    pub allowed_tools: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PermissionGrantUiRow {
    pub id: String,
    pub app_name: String,
    pub scope: ContextPermissionScope,
    pub duration: PermissionDuration,
    pub remaining_uses: Option<u32>,
    pub budget_label: String,
}

#[derive(Debug, Clone)]
pub struct HermesAuditUiSummary {
    pub stamp: AppsPostureStamp,
    pub profile_name: String,
    pub scanned_files: usize,
    pub secret_count: usize,
    pub pii_count: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Default)]
pub struct NeuralPiiDiskSnapshot {
    pub is_installed_on_disk: bool,
    pub formatted_size: String,
    pub model_version: String,
}

#[derive(Debug, Clone)]
pub enum ProposalActionKind {
    Wallet,
    Handoff {
        proposal_id: Uuid,
        proposal_hash: String,
        policy_epoch: u64,
        is_handoff: bool,
        missing_v3_binding: bool,
        can_approve: bool,
        can_deny: bool,
    },
    SiwaGrant {
        proposal_id: Uuid,
        proposal_hash: String,
        policy_epoch: u64,
        agent_name: String,
        can_approve: bool,
        can_deny: bool,
    },
    CrossDomainRoute {
        dest: CloakDestination,
        label: &'static str,
    },
    ReadOnly,
}

#[derive(Debug, Clone)]
pub struct AgentHomeProposalEntry {
    pub row: UnifiedProposalRow,
    pub action: ProposalActionKind,
}

#[derive(Debug, Clone)]
pub struct AgentHomeJobEntry {
    pub row: JobJournalUiRow,
    pub full_job_id: Option<Uuid>,
    pub proposal_id: Option<Uuid>,
    pub can_recover_handoff: bool,
    pub can_request_stop: bool,
    pub can_confirm_stop: bool,
}

#[derive(Debug, Clone)]
pub struct AgentHomeReceiptRow {
    pub receipt_id: String,
    pub op_id: String,
    pub policy_epoch: u64,
    pub verified: bool,
    pub recorded_label: String,
}

#[derive(Debug, Clone)]
pub struct StagedDraftPreviewUi {
    pub title: String,
    pub proposer: String,
    pub content_sha256: String,
    pub excerpt: String,
    pub exact_effect: String,
    pub has_v3_binding: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AgentHomeDiskSnapshot {
    pub persisted_policy_epoch: Option<u64>,
    pub policy_epoch_error: Option<String>,
    pub proposals: Vec<AgentHomeProposalEntry>,
    pub packs: Vec<ContextPackUiRow>,
    pub packs_error: Option<String>,
    pub siwa_error: Option<String>,
    pub jobs: Vec<AgentHomeJobEntry>,
    pub jobs_error: Option<String>,
    pub receipts: Vec<AgentHomeReceiptRow>,
    pub receipts_error: Option<String>,
    pub abandoned_job_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ToolScanSnapshot {
    pub tools: Vec<CodingToolUiRow>,
    pub detected_count: usize,
    pub hermes_profile: String,
    pub hermes_provider_wired: bool,
    pub hermes_active_model_routed: bool,
    pub hermes_local_aux: bool,
    pub hermes_context_mcp: bool,
    pub apps_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AppsUiState {
    pub active_tab: AppsSubTab,
    pub break_ui_mode: BreakUiMode,
    pub inbox_rail_collapsed: bool,
    pub initial_disk_load_started: bool,
    pub lifecycle_bound_window: Option<WindowId>,
    pub last_door_port: u16,
    pub last_stamp: Option<AppsPostureStamp>,
    pub scan_gen: u64,
    pub scan_in_flight: bool,
    pub audit_gen: u64,
    pub wire_gen: u64,
    pub wire_in_flight: Option<String>,
    pub lease_gen: u64,
    pub lease_busy: bool,
    pub firewall_gen: u64,
    pub firewall_busy: bool,
    pub neural_pii_gen: u64,
    pub neural_pii_busy: bool,
    pub neural_pii_abort: Option<CancelHandle>,
    pub perm_gen: u64,
    pub perm_busy: bool,
    pub agent_home_gen: u64,
    pub agent_home_inspect_gen: u64,
    pub agent_home_action_gen: u64,
    pub agent_home_busy: Option<String>,
    pub agent_home_presence_gen: Option<u64>,
    pub tools_scanned: bool,
    pub tools: Vec<CodingToolUiRow>,
    pub expanded_tool_preflight: Option<&'static str>,
    pub apps_store_error: Option<String>,
    pub hermes_profile: String,
    pub hermes_provider_wired: bool,
    pub hermes_active_model_routed: bool,
    pub hermes_local_aux: bool,
    pub hermes_context_mcp: bool,
    pub hermes_context_mcp_on_disk: bool,
    pub hermes_cloud_audit: Option<HermesAuditUiSummary>,
    pub lease_ttl_minutes: u32,
    pub lease_allow_memory: bool,
    pub lease_allow_write_draft: bool,
    pub remote_leases: Vec<RemoteLeaseUiRow>,
    pub lease_meta: BTreeMap<String, RemoteLeaseMeta>,
    pub remote_leases_error: Option<String>,
    pub one_time_lease: Option<OneTimeLeaseBanner>,
    pub one_time_lease_copied: bool,
    pub block_secrets: bool,
    pub mask_entities: bool,
    pub neural_pii_enabled: bool,
    pub neural_pii_installed: bool,
    pub neural_pii_size_label: String,
    pub neural_pii_version: String,
    pub firewall_policy_error: Option<String>,
    pub firewall_demo: Option<SecretFirewallDemoResult>,
    pub agent_home: AgentHomeDiskSnapshot,
    pub draft_preview: Option<StagedDraftPreviewUi>,
    pub selected_domain_filter: Option<String>,
    pub approval_binding_drawer_open: bool,
    pub activity_category_filter: &'static str,
    pub activity_search_query: String,
    pub activity_search_input: Option<Entity<InputState>>,
    pub cached_audit_seq: Option<u64>,
    pub cached_audit_rows: Vec<LiveActivityRow>,
    pub perm_grants: Vec<PermissionGrantUiRow>,
    pub perm_grants_error: Option<String>,
    pub expanded_mcp_domain: Option<String>,
    pub dismissed_preview_ids: BTreeSet<String>,
    pub selected_item_id: Option<String>,
    pub status_notice: Option<String>,
    pub status_notice_tone: NoticeTone,
}

impl Default for AppsUiState {
    fn default() -> Self {
        let tools = LocalToolDetector::KNOWN_SPECS
            .iter()
            .map(|s| CodingToolUiRow {
                id: s.id,
                name: s.name,
                path: "Not scanned yet".into(),
                ..CodingToolUiRow::default()
            })
            .collect();
        Self {
            active_tab: AppsSubTab::AppsAndRules,
            break_ui_mode: BreakUiMode::Normal,
            inbox_rail_collapsed: false,
            initial_disk_load_started: false,
            lifecycle_bound_window: None,
            last_door_port: 0,
            last_stamp: None,
            scan_gen: 0,
            scan_in_flight: false,
            audit_gen: 0,
            wire_gen: 0,
            wire_in_flight: None,
            lease_gen: 0,
            lease_busy: false,
            firewall_gen: 0,
            firewall_busy: false,
            neural_pii_gen: 0,
            neural_pii_busy: false,
            neural_pii_abort: None,
            perm_gen: 0,
            perm_busy: false,
            agent_home_gen: 0,
            agent_home_inspect_gen: 0,
            agent_home_action_gen: 0,
            agent_home_busy: None,
            agent_home_presence_gen: None,
            tools_scanned: false,
            tools,
            expanded_tool_preflight: None,
            apps_store_error: None,
            hermes_profile: "default".into(),
            hermes_provider_wired: false,
            hermes_active_model_routed: false,
            hermes_local_aux: false,
            hermes_context_mcp: false,
            hermes_context_mcp_on_disk: false,
            hermes_cloud_audit: None,
            lease_ttl_minutes: 60,
            lease_allow_memory: false,
            lease_allow_write_draft: false,
            remote_leases: Vec::new(),
            lease_meta: BTreeMap::new(),
            remote_leases_error: None,
            one_time_lease: None,
            one_time_lease_copied: false,
            block_secrets: true,
            mask_entities: true,
            neural_pii_enabled: false,
            neural_pii_installed: false,
            neural_pii_size_label: "12.1 MB".into(),
            neural_pii_version: String::new(),
            firewall_policy_error: None,
            firewall_demo: None,
            agent_home: AgentHomeDiskSnapshot::default(),
            draft_preview: None,
            selected_domain_filter: None,
            approval_binding_drawer_open: false,
            activity_category_filter: "All",
            activity_search_query: String::new(),
            activity_search_input: None,
            cached_audit_seq: None,
            cached_audit_rows: Vec::new(),
            perm_grants: Vec::new(),
            perm_grants_error: None,
            expanded_mcp_domain: None,
            dismissed_preview_ids: BTreeSet::new(),
            selected_item_id: None,
            status_notice: None,
            status_notice_tone: NoticeTone::InfoBlue,
        }
    }
}

impl AppsUiState {
    pub fn set_notice(&mut self, tone: NoticeTone, msg: impl Into<String>) {
        self.status_notice_tone = tone;
        self.status_notice = Some(msg.into());
    }

    pub fn clear_notice(&mut self) {
        self.status_notice = None;
    }

    pub fn next_scan_gen(&mut self) -> u64 {
        self.scan_gen = self.scan_gen.saturating_add(1);
        self.scan_gen
    }

    pub fn next_audit_gen(&mut self) -> u64 {
        self.audit_gen = self.audit_gen.saturating_add(1);
        self.audit_gen
    }

    pub fn next_wire_gen(&mut self) -> u64 {
        self.wire_gen = self.wire_gen.saturating_add(1);
        self.wire_gen
    }

    pub fn next_lease_gen(&mut self) -> u64 {
        self.lease_gen = self.lease_gen.saturating_add(1);
        self.lease_gen
    }

    pub fn next_firewall_gen(&mut self) -> u64 {
        self.firewall_gen = self.firewall_gen.saturating_add(1);
        self.firewall_gen
    }

    pub fn next_neural_pii_gen(&mut self) -> u64 {
        self.neural_pii_gen = self.neural_pii_gen.saturating_add(1);
        self.neural_pii_gen
    }

    pub fn next_perm_gen(&mut self) -> u64 {
        self.perm_gen = self.perm_gen.saturating_add(1);
        self.perm_gen
    }

    pub fn next_agent_home_gen(&mut self) -> u64 {
        self.agent_home_gen = self.agent_home_gen.saturating_add(1);
        self.agent_home_gen
    }

    pub fn next_agent_home_inspect_gen(&mut self) -> u64 {
        self.agent_home_inspect_gen = self.agent_home_inspect_gen.saturating_add(1);
        self.agent_home_inspect_gen
    }

    pub fn next_agent_home_action_gen(&mut self) -> u64 {
        self.agent_home_action_gen = self.agent_home_action_gen.saturating_add(1);
        self.agent_home_action_gen
    }

    pub fn cancel_neural_pii_download(&mut self) -> bool {
        if let Some(handle) = self.neural_pii_abort.take() {
            handle.cancel();
            self.neural_pii_busy = false;
            self.next_neural_pii_gen();
            true
        } else {
            false
        }
    }

    pub fn should_probe_lease_clipboard(&self) -> bool {
        self.one_time_lease_copied && self.one_time_lease.is_some()
    }

    pub fn clear_stale_agent_home_presence(&mut self, active_gen: u64, has_pending_task: bool) {
        if let Some(waiting) = self.agent_home_presence_gen
            && (!has_pending_task || waiting != active_gen)
        {
            self.agent_home_presence_gen = None;
            self.agent_home_busy = None;
            self.next_agent_home_action_gen();
        }
    }

    /// Wipes one-time secrets and clears sensitive in-memory previews across all clones.
    /// Returns the removed banner (if any) so the caller can scrub the OS clipboard if needed.
    pub fn wipe_sensitive_state(&mut self) -> Option<OneTimeLeaseBanner> {
        let banner = self.one_time_lease.take();
        if let Some(ref b) = banner {
            b.wipe();
        }
        self.one_time_lease_copied = false;
        self.hermes_cloud_audit = None;
        self.draft_preview = None;
        self.scan_in_flight = false;
        self.wire_in_flight = None;
        self.agent_home_busy = None;
        self.agent_home_presence_gen = None;
        self.lease_busy = false;
        self.firewall_busy = false;
        self.perm_busy = false;
        self.next_scan_gen();
        self.next_audit_gen();
        self.next_wire_gen();
        self.next_lease_gen();
        self.next_firewall_gen();
        self.next_perm_gen();
        self.next_agent_home_inspect_gen();
        self.next_agent_home_action_gen();
        banner
    }

    pub fn apply_sub_route(&mut self, sub: Option<&str>, item_id: Option<&str>) {
        let target = match sub.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some(
                "agent-home" | "agent_home" | "home" | "proposals" | "inbox" | "packs" | "jobs",
            ) => AppsSubTab::AgentHome,
            Some("activity" | "live-activity" | "live_activity" | "audit") => {
                AppsSubTab::LiveActivity
            }
            Some("permissions" | "mcp" | "matrix" | "authz") => AppsSubTab::Permissions,
            Some("rules" | "apps" | "apps-rules" | "wirers" | "hermes" | "") => {
                AppsSubTab::AppsAndRules
            }
            _ => self.active_tab,
        };
        let tab_changed = self.active_tab != target;
        self.active_tab = target;
        if let Some(id) = item_id.filter(|s| !s.is_empty()) {
            self.selected_item_id = Some(id.to_owned());
        } else if tab_changed {
            self.selected_item_id = None;
        }
        if tab_changed {
            self.status_notice = None;
        }
    }

    pub fn needs_reconcile(&self, stamp: AppsPostureStamp) -> bool {
        if self.last_stamp != Some(stamp) {
            return true;
        }
        if stamp.locked && (self.one_time_lease.is_some() || self.draft_preview.is_some()) {
            return true;
        }
        let audit_stale = self.hermes_cloud_audit.as_ref().is_some_and(|a| {
            stamp.offline
                || stamp.effective_profile != SecurityProfile::PrivateCloud
                || a.stamp != stamp
        });
        let download_disallowed = self.neural_pii_abort.is_some()
            && (stamp.locked
                || stamp.offline
                || stamp.effective_profile != SecurityProfile::PrivateCloud);
        audit_stale
            || download_disallowed
            || (!self.neural_pii_installed && self.neural_pii_enabled)
    }

    pub fn reconcile_posture_persistent(&mut self, stamp: AppsPostureStamp) -> bool {
        let prev = self.last_stamp;
        let gen_changed = prev.is_some_and(|p| p.service_generation != stamp.service_generation);
        let mut wiped_copied_secret = false;
        if stamp.locked || gen_changed {
            if self.one_time_lease_copied && self.one_time_lease.is_some() {
                wiped_copied_secret = true;
            }
            let _ = self.wipe_sensitive_state();
            if !self.cancel_neural_pii_download() && self.neural_pii_busy {
                self.neural_pii_busy = false;
                self.next_neural_pii_gen();
            }
        }
        let clearnet_blocked =
            stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud;
        if clearnet_blocked
            || self
                .hermes_cloud_audit
                .as_ref()
                .is_some_and(|a| a.stamp != stamp)
        {
            self.hermes_cloud_audit = None;
        }
        if clearnet_blocked {
            self.cancel_neural_pii_download();
        }
        if !self.neural_pii_installed && self.neural_pii_enabled {
            self.neural_pii_enabled = false;
        }
        self.last_stamp = Some(stamp);
        wiped_copied_secret
    }

    pub fn apply_tool_scan(&mut self, scan: ToolScanSnapshot, show_notice: bool) {
        self.tools = scan.tools;
        self.hermes_profile = scan.hermes_profile;
        self.hermes_provider_wired = scan.hermes_provider_wired;
        self.hermes_active_model_routed = scan.hermes_active_model_routed;
        if scan.hermes_provider_wired {
            self.hermes_local_aux = scan.hermes_local_aux;
        }
        let was_mcp_on_disk = self.hermes_context_mcp_on_disk;
        self.hermes_context_mcp_on_disk = scan.hermes_context_mcp;
        if scan.hermes_provider_wired || scan.hermes_context_mcp || was_mcp_on_disk {
            self.hermes_context_mcp = scan.hermes_context_mcp;
        }
        self.apps_store_error = scan.apps_error;
        self.tools_scanned = true;
        self.scan_in_flight = false;
        if show_notice {
            self.set_notice(
                NoticeTone::InfoBlue,
                format!(
                    "Read-only tool scan complete: detected {} of {} supported coding tools.",
                    scan.detected_count,
                    self.tools.len()
                ),
            );
        }
    }

    pub fn apply_firewall_policy(
        &mut self,
        policy: Option<DoorGatewayPolicy>,
        neural: Option<NeuralPiiDiskSnapshot>,
    ) {
        if let Some(n) = neural {
            self.neural_pii_installed = n.is_installed_on_disk;
            if !n.formatted_size.is_empty() {
                self.neural_pii_size_label = n.formatted_size;
            }
            self.neural_pii_version = n.model_version;
        }
        if let Some(p) = policy {
            self.block_secrets = p.block_secrets;
            self.mask_entities = p.mask_entities;
            self.neural_pii_enabled = p.neural_pii_enabled && self.neural_pii_installed;
        } else if !self.neural_pii_installed {
            self.neural_pii_enabled = false;
        }
    }

    pub fn hermes_status_pill(
        &self,
        wired: bool,
        active_routed: bool,
        door_paused: bool,
        offline: bool,
    ) -> (&'static str, NoticeTone) {
        if !wired {
            return ("Ready to wire", NoticeTone::Neutral);
        }
        let hermes_paused = self
            .tools
            .iter()
            .find(|t| t.id == "hermes")
            .is_some_and(|t| t.per_app_paused);
        if door_paused || hermes_paused {
            ("Paused", NoticeTone::SecurityOrange)
        } else if !active_routed {
            ("Model not routed", NoticeTone::SecurityOrange)
        } else if !self.block_secrets && !self.mask_entities {
            ("Mask off", NoticeTone::SecurityOrange)
        } else if offline {
            ("Protected (Local only)", NoticeTone::LiveGreen)
        } else {
            ("Protected", NoticeTone::LiveGreen)
        }
    }
}

pub fn stamp_from_session(sess: &AppSession) -> AppsPostureStamp {
    let offline = sess.offline_session_enforced;
    let effective_profile = if offline {
        SecurityProfile::LocalOnly
    } else {
        sess.security_profile
    };
    AppsPostureStamp {
        policy_epoch: sess.policy_epoch,
        service_generation: sess.service_generation,
        effective_profile,
        offline,
        locked: sess.locked,
    }
}

/// Reads the OS clipboard only when a copied one-time lease banner is active for `window_id`.
pub fn probe_lease_clipboard_if_needed(window_id: &str, cx: &App) -> Option<String> {
    let should = cx
        .try_global::<AppsSphereGlobal>()
        .and_then(|g| g.0.windows.get(window_id))
        .is_some_and(AppsUiState::should_probe_lease_clipboard);
    if should {
        cx.read_from_clipboard().and_then(|item| item.text())
    } else {
        None
    }
}

/// Scrubs the OS clipboard and owned-secret marker only if the clipboard still holds our secret.
pub fn clear_clipboard_if_matches(
    banner: Option<&OneTimeLeaseBanner>,
    was_copied: bool,
    this: &WorkspaceWindow,
    cx: &mut Context<WorkspaceWindow>,
) {
    if !was_copied {
        return;
    }
    if let Some(b) = banner
        && let Some(clip) = cx.read_from_clipboard().and_then(|item| item.text())
        && b.matches_clipboard(&clip)
    {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        let _ = this.service.set_owned_clipboard_secret(None);
    }
}

#[derive(Default)]
pub struct AppsSphereGlobal(pub WindowStateStore<AppsUiState>);

impl Global for AppsSphereGlobal {}

impl WindowStoreGlobal<AppsUiState> for AppsSphereGlobal {
    fn store(&self) -> &WindowStateStore<AppsUiState> {
        &self.0
    }
    fn store_mut(&mut self) -> &mut WindowStateStore<AppsUiState> {
        &mut self.0
    }
}

impl AppsSphereGlobal {
    pub fn ensure_window_eviction(window_id: &str, window: &mut Window, cx: &mut App) {
        ensure_global_window_eviction::<AppsUiState, Self>(window_id, window, cx);
    }

    pub fn bind_window_lifecycle(
        window_id: &str,
        session_entity: &Entity<AppSession>,
        service: &DesktopService,
        window: &mut Window,
        cx: &mut Context<WorkspaceWindow>,
    ) {
        let live_id = window.window_handle().window_id();
        ensure_global_window_eviction::<AppsUiState, Self>(window_id, window, cx);
        let already_bound = cx
            .default_global::<Self>()
            .0
            .entry_mut(window_id)
            .lifecycle_bound_window
            == Some(live_id);
        if already_bound {
            return;
        }
        cx.default_global::<Self>()
            .0
            .entry_mut(window_id)
            .lifecycle_bound_window = Some(live_id);
        let wid_close = window_id.to_owned();
        let svc_close = service.clone();
        let close_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id != live_id {
                return;
            }
            let clip_now = probe_lease_clipboard_if_needed(&wid_close, cx);
            let mut matched = false;
            if let Some(g) = cx.try_global::<Self>()
                && let Some(st) = g.0.windows.get(&wid_close)
                && let Some(ref b) = st.one_time_lease
            {
                matched = st.one_time_lease_copied
                    && clip_now.as_deref().is_some_and(|c| b.matches_clipboard(c));
                b.wipe();
            }
            if matched {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                let _ = svc_close.set_owned_clipboard_secret(None);
            }
        });
        let wid = window_id.to_owned();
        let sub = cx.observe(session_entity, move |this, sess_ent, cx| {
            let sess = sess_ent.read(cx).clone();
            let stamp = stamp_from_session(&sess);
            let clip_now = probe_lease_clipboard_if_needed(&wid, cx);
            let (clip_matched_before, unlocked_now, epoch_changed, should_notify) = {
                let st = cx.default_global::<Self>().0.entry_mut(&wid);
                let prev = st.last_stamp;
                let was_copied = st.one_time_lease_copied;
                let had_banner = st.one_time_lease.is_some();
                let clip_matched = was_copied
                    && clip_now.as_deref().is_some_and(|c| {
                        st.one_time_lease
                            .as_ref()
                            .is_some_and(|b| b.matches_clipboard(c))
                    });
                let needs = st.needs_reconcile(stamp);
                if needs {
                    st.reconcile_posture_persistent(stamp);
                }
                let wiped_now = had_banner && st.one_time_lease.is_none();
                let unlocked_now = prev.is_some_and(|p| p.locked) && !stamp.locked;
                let epoch_changed = prev.is_some_and(|p| p.policy_epoch != stamp.policy_epoch);
                (
                    wiped_now && clip_matched,
                    unlocked_now,
                    epoch_changed,
                    needs,
                )
            };
            if clip_matched_before {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                let _ = this.service.set_owned_clipboard_secret(None);
            }
            if unlocked_now || epoch_changed {
                this.refresh_apps_disk_state(false, cx);
            }
            if should_notify {
                cx.notify();
            }
        });
        let store = &mut cx.default_global::<Self>().0;
        store.add_subscription(window_id, close_sub);
        store.add_subscription(window_id, sub);
    }
}

// ---------------------------------------------------------------------------
// Strictly read-only, symlink-safe disk loaders & atomic field-scoped helpers
// ---------------------------------------------------------------------------

pub fn neural_pii_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models").join("newmean-pii")
}

pub fn load_firewall_policy_readonly(data_dir: &Path) -> Result<Option<DoorGatewayPolicy>, String> {
    let path = data_dir.join(DOOR_POLICY_FILE);
    read_bounded_json::<DoorGatewayPolicy>(&path, MAX_DOOR_POLICY_BYTES)
        .map_err(|e| format!("Could not read {DOOR_POLICY_FILE} safely (no changes made): {e}"))
}

/// Atomically updates only the provided fields inside `<data_dir>/door-gateway-policy.json`,
/// preserving Wave 8A's `cover_traffic`/`rewrite_enabled` keys and all unknown keys.
pub fn update_firewall_policy_fields(
    data_dir: &Path,
    block_secrets: Option<bool>,
    mask_entities: Option<bool>,
    neural_pii_enabled: Option<bool>,
) -> Result<DoorGatewayPolicy, String> {
    let path = data_dir.join(DOOR_POLICY_FILE);
    reject_store_and_lock_symlink(&path, DOOR_POLICY_FILE)?;
    storage::with_file_lock::<DoorGatewayPolicy, io::Error>(&path, || {
        storage::reject_symlink_path(&path)?;
        let existing = read_bounded_json::<Value>(&path, MAX_DOOR_POLICY_BYTES)?;
        let mut map: Map<String, Value> = match existing {
            None => Map::new(),
            Some(Value::Object(obj)) => obj,
            Some(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{DOOR_POLICY_FILE} must contain a JSON object"),
                ));
            }
        };
        map.entry("version").or_insert_with(|| Value::from(1));
        if let Some(v) = block_secrets {
            map.insert("block_secrets".into(), Value::Bool(v));
        } else {
            map.entry("block_secrets").or_insert(Value::Bool(true));
        }
        if let Some(v) = mask_entities {
            map.insert("mask_entities".into(), Value::Bool(v));
        } else {
            map.entry("mask_entities").or_insert(Value::Bool(true));
        }
        if let Some(v) = neural_pii_enabled {
            map.insert("neural_pii_enabled".into(), Value::Bool(v));
        } else {
            map.entry("neural_pii_enabled")
                .or_insert(Value::Bool(false));
        }
        let val = Value::Object(map);
        let parsed: DoorGatewayPolicy = serde_json::from_value(val.clone())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let mut bytes = serde_json::to_vec_pretty(&val)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        bytes.push(b'\n');
        storage::write_owner_only_atomically(&path, &bytes)?;
        Ok(parsed)
    })
    .map_err(|e| format!("Could not save {DOOR_POLICY_FILE}: {e}"))
}

pub fn inspect_neural_pii_readonly(data_dir: &Path) -> Result<NeuralPiiDiskSnapshot, String> {
    let dir = neural_pii_dir(data_dir);
    storage::reject_symlink_path(&dir)
        .map_err(|e| format!("Refused symlink Neural PII directory: {e}"))?;
    let mgr = NeuralPiiManager::new(&dir);
    let model_dir = mgr.model_directory();
    storage::reject_symlink_path(&model_dir)
        .map_err(|e| format!("Refused symlink Neural PII model directory: {e}"))?;
    let all_regular_and_sized = mgr.pinned_files().iter().all(|f| {
        let p = model_dir.join(f.path);
        fs::symlink_metadata(&p)
            .ok()
            .is_some_and(|m| m.file_type().is_file() && m.len() == f.bytes)
    });
    let snap = mgr.snapshot();
    Ok(NeuralPiiDiskSnapshot {
        is_installed_on_disk: snap.is_installed_on_disk && all_regular_and_sized,
        formatted_size: snap.formatted_size,
        model_version: snap.model_version,
    })
}

pub fn check_remote_mcp_store_safe(data_dir: &Path) -> Result<(), String> {
    for name in [REMOTE_MCP_PRIMARY_FILE, REMOTE_MCP_LEGACY_FILE] {
        let path = data_dir.join(name);
        reject_store_and_lock_symlink(&path, &format!("Remote MCP lease store ({name})"))?;
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_file() {
                return Err(format!(
                    "Remote MCP lease store ({name}) is not a regular file."
                ));
            }
            if meta.len() > DEFAULT_JOURNAL_MAX_BYTES {
                return Err(format!(
                    "Remote MCP lease store ({name}) exceeds the 4 MiB safety limit."
                ));
            }
            if let Err(err) = read_bounded_json::<Vec<Value>>(&path, DEFAULT_JOURNAL_MAX_BYTES) {
                return Err(format!(
                    "Remote MCP lease store ({name}) is unreadable or corrupted (left intact): \
                     {err}"
                ));
            }
        }
    }
    Ok(())
}

pub fn load_remote_leases_readonly(
    data_dir: &Path,
    profile: SecurityProfile,
    offline: bool,
) -> (
    Vec<RemoteLeaseUiRow>,
    BTreeMap<String, RemoteLeaseMeta>,
    Option<String>,
) {
    if let Err(err) = check_remote_mcp_store_safe(data_dir) {
        return (Vec::new(), BTreeMap::new(), Some(err));
    }
    let _ = (profile, offline);
    let status = remote_mcp_status(data_dir, SecurityProfile::PrivateCloud, false);
    let mut rows = Vec::with_capacity(status.active_leases.len());
    let mut meta = BTreeMap::new();
    for lease in status.active_leases {
        meta.insert(
            lease.id.clone(),
            RemoteLeaseMeta {
                expires_at: lease.expires_at,
                allowed_tools: lease.allowed_tools.clone(),
            },
        );
        rows.push(RemoteLeaseUiRow {
            id: lease.id,
            label: lease.label,
            token_prefix: lease.token_prefix,
            remaining_minutes: lease.remaining_minutes,
            allowed_tool_count: lease.allowed_tools.len(),
            call_count: lease.call_count,
            secrets_redacted: lease.secrets_redacted_count,
        });
    }
    let store_err = status.blocked_reason;
    (rows, meta, store_err)
}

pub fn load_permission_grants_readonly(
    data_dir: &Path,
) -> (Vec<PermissionGrantUiRow>, Option<String>) {
    let path = data_dir.join("permissions").join("grants.json");
    match read_bounded_json::<Vec<PermissionGrant>>(&path, DEFAULT_JOURNAL_MAX_BYTES) {
        Ok(Some(grants)) => {
            let now = Utc::now();
            let rows = grants
                .into_iter()
                .filter(|g| g.is_retained(now))
                .map(|g| {
                    let budget_label = match g.remaining_inference_budget_micro_usd() {
                        Some(0) => "Budget exhausted ($0.00 left)".into(),
                        Some(rem) => format!("{} remaining", format_usd_micros(rem)),
                        None => "No spend cap".into(),
                    };
                    PermissionGrantUiRow {
                        id: g.id.to_string(),
                        app_name: g.app_name,
                        scope: g.scope,
                        duration: g.duration,
                        remaining_uses: g.remaining_uses,
                        budget_label,
                    }
                })
                .collect();
            (rows, None)
        }
        Ok(None) => (Vec::new(), None),
        Err(err) => (
            Vec::new(),
            Some(format!(
                "Could not read permission grants safely (no files were modified): {err}"
            )),
        ),
    }
}

pub fn goose_config_path_for(home: &Path, shell: TargetShell) -> PathBuf {
    match shell {
        TargetShell::Unix | TargetShell::Fish => home.join(".config/goose/config.yaml"),
        TargetShell::Windows => home.join("AppData/Roaming/Block/goose/config/config.yaml"),
    }
}

fn env_profile_primary_path(tool_id: &str, home: &Path, shell: TargetShell) -> PathBuf {
    let ext = match shell {
        TargetShell::Unix => "env",
        TargetShell::Fish => "fish",
        TargetShell::Windows => "ps1",
    };
    home.join(format!(".cloak/agents/{tool_id}.{ext}"))
}

pub fn tool_target_paths(
    tool_id: &str,
    home: &Path,
    shell: TargetShell,
    hermes_profile: &str,
) -> (PathBuf, PathBuf) {
    let primary = match tool_id {
        "claude-code" => home.join(".claude/settings.json"),
        "opencode" => home.join(".config/opencode/opencode.json"),
        "goose" => goose_config_path_for(home, shell),
        "codex" => home.join(".codex/config.toml"),
        "pi" => home.join(".pi/agent/models.json"),
        "prime-agent" => home.join(".prime/agent/models.json"),
        "fx" => home.join(".fx/settings.json"),
        "hermes" => hermes_home_for_profile(home, Some(hermes_profile)).join("config.yaml"),
        _ => env_profile_primary_path(tool_id, home, shell),
    };
    let mcp = match tool_id {
        "claude-code" => home.join(".claude.json"),
        "antigravity" => home.join(".gemini/config/mcp_config.json"),
        "opencode" => home.join(".config/opencode/opencode.json"),
        "codex" => home.join(".codex/config.toml"),
        "hermes" => hermes_home_for_profile(home, Some(hermes_profile)).join("config.yaml"),
        "grok-build" => home.join(".cursor/mcp.json"),
        "cline" => home.join(".cline/mcp_settings.json"),
        "pi" => home.join(".pi/agent/mcp.json"),
        "prime-agent" => home.join(".prime/agent/mcp.json"),
        "zed" => home.join(".config/zed/settings.json"),
        "goose" => goose_config_path_for(home, shell),
        "continue" => home.join(".continue/config.yaml"),
        _ => home.join(format!(".cloak/agents/{tool_id}-mcp.json")),
    };
    (primary, mcp)
}

pub fn backup_file_name(tool_id: &str, hermes_profile: &str, mcp: bool) -> String {
    if tool_id == "hermes" {
        format!("hermes-{hermes_profile}.json")
    } else if mcp {
        format!("{tool_id}-mcp.json")
    } else {
        format!("{tool_id}.json")
    }
}

pub fn effective_backup_dir(
    data_dir: &Path,
    home: &Path,
    tool_id: &str,
    hermes_profile: &str,
    mcp: bool,
) -> PathBuf {
    let preferred = data_dir.join("agent-backups");
    let fname = backup_file_name(tool_id, hermes_profile, mcp);
    if fs::symlink_metadata(preferred.join(&fname)).is_ok() {
        return preferred;
    }
    let legacy = home.join(".cloak/agent-backups");
    if fs::symlink_metadata(legacy.join(&fname)).is_ok() {
        legacy
    } else {
        preferred
    }
}

pub fn reject_tool_write_symlinks(
    tool_id: &str,
    home: &Path,
    data_dir: &Path,
    backup_dir: &Path,
    shell: TargetShell,
    hermes_profile: &str,
) -> Result<(), String> {
    let (primary, mcp) = tool_target_paths(tool_id, home, shell, hermes_profile);
    reject_store_and_lock_symlink(&data_dir.join("connected-apps.json"), "connected-apps.json")?;
    let mut paths = vec![
        data_dir.join("agent-backups"),
        backup_dir.to_path_buf(),
        backup_dir.join(backup_file_name(tool_id, hermes_profile, false)),
        backup_dir.join(backup_file_name(tool_id, hermes_profile, true)),
        primary,
        mcp,
    ];
    for ext in AGENT_ENV_EXTS {
        paths.push(home.join(format!(".cloak/agents/{tool_id}.{ext}")));
    }
    if home.join(".config/fish").is_dir() {
        paths.push(AgentAutoWirer::fish_conf_path(home));
    }
    if tool_id == "hermes" {
        paths.push(home.join(".hermes/active_profile"));
        let pdir = hermes_home_for_profile(home, Some(hermes_profile));
        paths.push(pdir.join("plugins/model-providers/cloak"));
        paths.push(pdir.join("plugins/model-providers/cloak/plugin.yaml"));
        paths.push(pdir.join("plugins/model-providers/cloak/__init__.py"));
    }
    for p in paths {
        storage::reject_symlink_path(&p).map_err(|e| format!("Refused symlink path: {e}"))?;
    }
    Ok(())
}

fn display_tilde_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => path.display().to_string(),
    }
}

fn path_is_symlink_or_traverses(path: &Path) -> bool {
    storage::reject_symlink_path(path).is_err()
}

struct PreflightInput<'a> {
    tool_id: &'a str,
    primary_disp: &'a str,
    primary_exists: bool,
    primary_symlink: bool,
    mcp_disp: &'a str,
    mcp_exists: bool,
    mcp_symlink: bool,
    wired: bool,
    mcp_wired: bool,
    backup_exists: bool,
    door_port: u16,
}

fn describe_preflight(p: PreflightInput<'_>) -> String {
    let PreflightInput {
        tool_id,
        primary_disp,
        primary_exists,
        primary_symlink,
        mcp_disp,
        mcp_exists,
        mcp_symlink,
        wired,
        mcp_wired,
        backup_exists,
        door_port,
    } = p;
    if primary_symlink {
        return format!(
            "Target {primary_disp} is a symlink (or traverses one) — writes will be refused."
        );
    }
    if mcp_symlink {
        return format!(
            "MCP target {mcp_disp} is a symlink (or traverses one) — writes will be refused."
        );
    }
    let state = if primary_exists { "update" } else { "create" };
    let backup = if backup_exists {
        "backup present"
    } else {
        "backup saved first"
    };
    let wire_line = if wired {
        format!("Unwire restores {primary_disp} ({backup}) and removes the Cloak entry.")
    } else {
        let detail = match tool_id {
            "claude-code" => format!(
                "set env.ANTHROPIC_BASE_URL=http://127.0.0.1:{door_port}, \
                 ANTHROPIC_API_KEY (generated), CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1"
            ),
            "opencode" => {
                format!("add provider.cloak -> http://127.0.0.1:{door_port}/v1")
            }
            "pi" | "prime-agent" => {
                format!("add providers.cloak -> http://127.0.0.1:{door_port}/v1")
            }
            "fx" => format!("add providers.cloak -> http://127.0.0.1:{door_port}/v1 + env profile"),
            "goose" => {
                format!("add managed block OPENAI_HOST=http://127.0.0.1:{door_port}")
            }
            "codex" => format!(
                "add [model_providers.cloak] -> http://127.0.0.1:{door_port}/v1 + env profile"
            ),
            "hermes" => format!(
                "add managed providers.cloak -> http://127.0.0.1:{door_port}/v1 + provider plugin"
            ),
            _ => format!("write owner-only env profile targeting http://127.0.0.1:{door_port}/v1"),
        };
        format!("Wire will {state} {primary_disp}: {detail} ({backup}).")
    };
    let mcp_state = if mcp_exists { "update" } else { "create" };
    let mcp_line = if mcp_wired {
        format!("MCP Off removes cloak-context from {mcp_disp}.")
    } else {
        format!(
            "MCP On will {mcp_state} {mcp_disp} with cloak-context -> \
             http://127.0.0.1:{door_port}/v1/context/mcp."
        )
    };
    format!("{wire_line} {mcp_line}")
}

/// Strictly read-only scan of all 14 coding-agent binaries, app bundles, WSL2 shims,
/// Hermes installation/profiles, `connected-apps.json`, and pre-flight config targets.
pub fn scan_installed_tools_blocking(
    home: &Path,
    data_dir: &Path,
    door_port: u16,
    requested_hermes_profile: Option<&str>,
) -> ToolScanSnapshot {
    let base_url = format!("http://127.0.0.1:{door_port}");
    let openai_url = format!("{base_url}/v1");
    let mcp_url = format!("{base_url}/v1/context/mcp");
    let shell = TargetShell::current();

    let (apps, apps_error) = match read_bounded_json::<Vec<ConnectedAppRecord>>(
        &data_dir.join("connected-apps.json"),
        DEFAULT_JOURNAL_MAX_BYTES,
    ) {
        Ok(Some(list)) => (list, None),
        Ok(None) => (Vec::new(), None),
        Err(err) => (
            Vec::new(),
            Some(format!(
                "Could not read connected-apps.json safely (no files were modified): {err}"
            )),
        ),
    };

    let mut found = LocalToolDetector::detect_installed(home, &base_url, &openai_url, None, true);
    found.extend(LocalToolDetector::detect_wsl_tools());

    let hermes_info = detect_hermes_installation(home, &openai_url, &mcp_url, None, true);
    let mut hermes_profiles: Vec<String> = hermes_info
        .profiles
        .iter()
        .map(|p| p.name.clone())
        .collect();
    if hermes_profiles.is_empty() {
        hermes_profiles.push("default".into());
    }
    let chosen_profile = requested_hermes_profile
        .filter(|p| hermes_profiles.iter().any(|n| n == p))
        .unwrap_or(&hermes_info.active_profile)
        .to_owned();
    let chosen_hermes = hermes_info
        .profiles
        .iter()
        .find(|p| p.name == chosen_profile)
        .cloned();

    let mut detected_count = 0usize;
    let mut rows = Vec::with_capacity(LocalToolDetector::KNOWN_SPECS.len());
    for spec in LocalToolDetector::KNOWN_SPECS {
        let hit = found.iter().find(|d| d.id == spec.id);
        let (detected, path, wsl) = match hit {
            Some(d) => {
                detected_count += 1;
                (true, d.path.clone(), d.wsl)
            }
            None if spec.id == "hermes" && hermes_info.detected => {
                detected_count += 1;
                let hpath = hermes_info
                    .desktop_app_path
                    .clone()
                    .or_else(|| hermes_info.cli_path.clone())
                    .unwrap_or_else(|| {
                        display_tilde_path(
                            &hermes_home_for_profile(home, Some(&chosen_profile)),
                            home,
                        )
                    });
                (true, hpath, false)
            }
            None => (false, "Not detected on PATH".into(), false),
        };
        let (primary_path, mcp_path) = tool_target_paths(spec.id, home, shell, &chosen_profile);
        let primary_symlink_blocked = path_is_symlink_or_traverses(&primary_path);
        let mcp_symlink_blocked = path_is_symlink_or_traverses(&mcp_path);
        let wired = if wsl || primary_symlink_blocked {
            false
        } else if spec.id == "hermes" {
            chosen_hermes
                .as_ref()
                .map(|p| p.provider_wired)
                .unwrap_or_else(|| AgentAutoWirer::is_wired(spec.id, &base_url, &openai_url, home))
        } else {
            AgentAutoWirer::is_wired(spec.id, &base_url, &openai_url, home)
        };
        let context_mcp_wired = if wsl || mcp_symlink_blocked {
            false
        } else if spec.id == "hermes" {
            chosen_hermes
                .as_ref()
                .map(|p| p.context_mcp_wired)
                .unwrap_or_else(|| AgentAutoWirer::is_context_mcp_wired(spec.id, &mcp_url, home))
        } else {
            AgentAutoWirer::is_context_mcp_wired(spec.id, &mcp_url, home)
        };
        let primary_exists = fs::symlink_metadata(&primary_path).is_ok();
        let mcp_exists = fs::symlink_metadata(&mcp_path).is_ok();
        let bdir = effective_backup_dir(data_dir, home, spec.id, &chosen_profile, false);
        let backup_exists = bdir
            .join(backup_file_name(spec.id, &chosen_profile, false))
            .is_file();
        let primary_disp = display_tilde_path(&primary_path, home);
        let mcp_disp = display_tilde_path(&mcp_path, home);

        let mut wired_key = if wsl || primary_symlink_blocked {
            None
        } else if spec.id == "hermes" {
            wired_hermes_api_key_for_profile(Some(&chosen_profile), home)
                .or_else(|| AgentAutoWirer::wired_api_key(spec.id, home))
        } else {
            AgentAutoWirer::wired_api_key(spec.id, home)
        };
        let matched_app = wired_key
            .as_deref()
            .and_then(|k| apps.iter().find(|r| r.matches_key(k)))
            .or_else(|| apps.iter().find(|r| r.name == spec.name));
        let (per_app_local_only, per_app_paused, request_count, connected_app_registered) =
            match matched_app {
                Some(rec) => (
                    rec.policy.local_only,
                    rec.policy.is_paused,
                    rec.requests,
                    true,
                ),
                None => (false, false, 0, false),
            };
        if let Some(ref mut k) = wired_key {
            zeroize_string(k);
        }

        let preflight_summary = describe_preflight(PreflightInput {
            tool_id: spec.id,
            primary_disp: &primary_disp,
            primary_exists,
            primary_symlink: primary_symlink_blocked,
            mcp_disp: &mcp_disp,
            mcp_exists,
            mcp_symlink: mcp_symlink_blocked,
            wired,
            mcp_wired: context_mcp_wired,
            backup_exists,
            door_port,
        });
        rows.push(CodingToolUiRow {
            id: spec.id,
            name: spec.name,
            detected,
            path,
            wired,
            context_mcp_wired,
            wsl,
            per_app_local_only,
            per_app_paused,
            request_count,
            connected_app_registered,
            primary_config_path: primary_disp,
            primary_symlink_blocked,
            preflight_summary,
        });
    }

    let hermes_provider_wired = chosen_hermes
        .as_ref()
        .map(|p| p.provider_wired)
        .unwrap_or_else(|| rows.iter().any(|r| r.id == "hermes" && r.wired));
    let hermes_active_model_routed = chosen_hermes
        .as_ref()
        .map(|p| p.active_model_routed)
        .unwrap_or(false);
    let hermes_local_aux = chosen_hermes
        .as_ref()
        .map(|p| p.local_aux_enabled)
        .unwrap_or(false);
    let hermes_context_mcp = chosen_hermes
        .as_ref()
        .map(|p| p.context_mcp_wired)
        .unwrap_or(false);

    ToolScanSnapshot {
        tools: rows,
        detected_count,
        hermes_profile: chosen_profile,
        hermes_provider_wired,
        hermes_active_model_routed,
        hermes_local_aux,
        hermes_context_mcp,
        apps_error,
    }
}

pub fn format_relative_age(updated_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = now.signed_duration_since(updated_at).num_seconds();
    if secs < 0 {
        updated_at.format("%Y-%m-%d %H:%M UTC").to_string()
    } else if secs < 60 {
        "Just now".into()
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

pub fn summarize_pack_scopes(pack: &ProjectContextPack) -> String {
    let mut parts = vec![cloak_ui_kit::human_plural(
        pack.approved_folders.len(),
        "folder",
        "folders",
    )];
    if pack.output_folder.is_some() {
        parts.push("output scoped".into());
    }
    if !pack.allowed_providers.is_empty() {
        parts.push(cloak_ui_kit::human_plural(
            pack.allowed_providers.len(),
            "provider",
            "providers",
        ));
    }
    if let Some(cap) = pack.max_task_cost_micro_usd {
        parts.push(format!("cap {}", format_usd_micros(cap)));
    }
    parts.join(" · ")
}

/// Checks whether a job journal entry is actually recoverable by
/// `ProjectContextPackStore::recover_handoff_commit` (requires an `Approved` proposal and a
/// checkpoint in a supported non-running state).
pub fn is_recoverable_handoff_job(
    op_id: &str,
    state: JobState,
    proposal_approved: bool,
    has_checkpoint: bool,
) -> bool {
    op_id == "cloak_pack_save_handoff"
        && proposal_approved
        && has_checkpoint
        && matches!(
            state,
            JobState::Queued | JobState::Reconciling | JobState::PartialCompleted
        )
}

pub async fn recv_tokio_oneshot<T>(
    rx: std::sync::mpsc::Receiver<T>,
    bg: &BackgroundExecutor,
) -> Option<T> {
    loop {
        match rx.try_recv() {
            Ok(v) => return Some(v),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                bg.timer(std::time::Duration::from_millis(25)).await;
            }
        }
    }
}

pub fn proposal_status_label(status: PendingProposalStatus) -> &'static str {
    match status {
        PendingProposalStatus::Pending => "Pending review",
        PendingProposalStatus::Approved => "Approved",
        PendingProposalStatus::Denied => "Declined",
        PendingProposalStatus::Stale => "Stale",
    }
}
