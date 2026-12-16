//! Per-window Connected Apps & Agent Home UI state stored in `AppsSphereGlobal` via shared
//! `WindowStateStore` (`cx.on_window_closed` eviction), read-only PATH scanning via
//! `LocalToolDetector`, persistent downgrade teardown, honest Hermes `activeModelRouted` posture,
//! and cursor-keyed SQLite audit caching.

use super::break_ui::LiveActivityRow;
use cloak_core::agents::LocalToolDetector;
use cloak_core::firewall_demo::SecretFirewallDemoResult;
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{
    BreakUiMode, NoticeTone, WindowStateStore, WindowStoreGlobal, ensure_global_window_eviction,
};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Global, Window};
use std::collections::BTreeSet;
use std::path::PathBuf;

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

#[derive(Debug, Clone)]
pub struct AppsUiState {
    pub active_tab: AppsSubTab,
    pub break_ui_mode: BreakUiMode,
    pub inbox_rail_collapsed: bool,
    pub tools_scanned: bool,
    pub tools: Vec<CodingToolUiRow>,
    pub hermes_profile: String,
    pub hermes_provider_wired: bool,
    pub hermes_active_model_routed: bool,
    pub hermes_local_aux: bool,
    pub hermes_context_mcp: bool,
    pub hermes_cloud_audit: Option<HermesAuditUiSummary>,
    pub remote_leases: Vec<RemoteLeaseUiRow>,
    pub block_secrets: bool,
    pub mask_entities: bool,
    pub neural_pii_enabled: bool,
    pub neural_pii_installed: bool,
    pub firewall_demo: Option<SecretFirewallDemoResult>,
    pub selected_domain_filter: Option<String>,
    pub approval_binding_drawer_open: bool,
    pub activity_category_filter: &'static str,
    pub activity_search_query: String,
    pub activity_search_input: Option<Entity<InputState>>,
    pub cached_audit_seq: Option<u64>,
    pub cached_audit_rows: Vec<LiveActivityRow>,
    pub perm_grants: Vec<PermissionGrantUiRow>,
    pub expanded_mcp_domain: Option<String>,
    pub dismissed_preview_ids: BTreeSet<String>,
    pub selected_item_id: Option<String>,
    pub last_consumed_deep_link: Option<String>,
    pub status_notice: Option<String>,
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
            tools_scanned: false,
            tools,
            hermes_profile: "default".into(),
            hermes_provider_wired: false,
            hermes_active_model_routed: false,
            hermes_local_aux: true,
            hermes_context_mcp: false,
            hermes_cloud_audit: None,
            remote_leases: Vec::new(),
            block_secrets: true,
            mask_entities: true,
            neural_pii_enabled: false,
            neural_pii_installed: false,
            firewall_demo: None,
            selected_domain_filter: None,
            approval_binding_drawer_open: false,
            activity_category_filter: "All",
            activity_search_query: String::new(),
            activity_search_input: None,
            cached_audit_seq: None,
            cached_audit_rows: Vec::new(),
            perm_grants: Vec::new(),
            expanded_mcp_domain: None,
            dismissed_preview_ids: BTreeSet::new(),
            selected_item_id: None,
            last_consumed_deep_link: None,
            status_notice: None,
        }
    }
}

impl AppsUiState {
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
        let audit_stale = self.hermes_cloud_audit.as_ref().is_some_and(|a| {
            stamp.offline
                || stamp.effective_profile != SecurityProfile::PrivateCloud
                || a.stamp != stamp
        });
        audit_stale || (stamp.offline && !self.neural_pii_installed && self.neural_pii_enabled)
    }

    pub fn reconcile_posture_persistent(&mut self, stamp: AppsPostureStamp) {
        if stamp.offline
            || stamp.effective_profile != SecurityProfile::PrivateCloud
            || self
                .hermes_cloud_audit
                .as_ref()
                .is_some_and(|a| a.stamp != stamp)
        {
            self.hermes_cloud_audit = None;
        }
        if stamp.offline && !self.neural_pii_installed {
            self.neural_pii_enabled = false;
        }
    }

    /// Strictly read-only on-device PATH + app-bundle + WSL2 scan via `LocalToolDetector`.
    pub fn scan_installed_tools_readonly(&mut self, door_port: u16) {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let base_url = format!("http://127.0.0.1:{door_port}");
        let openai_url = format!("{base_url}/v1");
        let mut found =
            LocalToolDetector::detect_installed(&home, &base_url, &openai_url, None, true);
        found.extend(LocalToolDetector::detect_wsl_tools());
        let mut detected_count = 0usize;
        for row in &mut self.tools {
            if let Some(hit) = found.iter().find(|d| d.id == row.id) {
                row.detected = true;
                row.path = hit.path.clone();
                row.wired = hit.wired;
                row.wsl = hit.wsl;
                detected_count += 1;
            } else {
                row.detected = false;
                row.path = "Not detected on PATH".into();
                row.wsl = false;
            }
        }
        if let Some(h) = self.tools.iter().find(|t| t.id == "hermes") {
            self.hermes_provider_wired = h.wired;
        }
        self.tools_scanned = true;
        self.status_notice = Some(format!(
            "Read-only tool scan complete: detected {detected_count} of {} supported coding tools.",
            self.tools.len()
        ));
    }

    pub fn hermes_status_pill(
        &self,
        door_paused: bool,
        offline: bool,
    ) -> (&'static str, NoticeTone) {
        if !self.hermes_provider_wired {
            return ("Ready to wire", NoticeTone::Neutral);
        }
        let hermes_paused = self
            .tools
            .iter()
            .find(|t| t.id == "hermes")
            .is_some_and(|t| t.per_app_paused);
        if door_paused || hermes_paused {
            ("Paused", NoticeTone::SecurityOrange)
        } else if !self.hermes_active_model_routed {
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
}
