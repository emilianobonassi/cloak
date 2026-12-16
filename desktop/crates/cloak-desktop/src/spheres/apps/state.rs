//! Per-window Connected Apps & Agent Home UI state stored in a GPUI `Global` keyed by `window_id`.
//!
//! Enforces zero fabricated live state in `BreakUiMode::Normal`, real read-only PATH scanning via
//! `LocalToolDetector`, persistent downgrade teardown, honest Hermes `activeModelRouted` posture,
//! and cached SQLite audit reads keyed by `cursor_seq`.

use super::break_ui::LiveActivityRow;
use cloak_core::agents::LocalToolDetector;
use cloak_core::firewall_demo::SecretFirewallDemoResult;
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, Global};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppsSubTab {
    AppsAndRules,
    AgentHome,
    LiveActivity,
    Permissions,
}

/// Posture stamp binding cloud-only Connected Apps data (e.g., Hermes cloud migration audit)
/// so downgrading to `LocalOnly`/`OfflineSession` unconditionally clears it with zero resurrection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppsPostureStamp {
    pub policy_epoch: u64,
    pub service_generation: u64,
    pub effective_profile: SecurityProfile,
    pub offline: bool,
}

#[derive(Debug, Clone)]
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

    // All 14 coding-agent wirers (`LocalToolDetector::KNOWN_SPECS`) + read-only PATH scan state
    pub tools_scanned: bool,
    pub tools: Vec<CodingToolUiRow>,

    // Hermes 10x
    pub hermes_profile: String,
    pub hermes_provider_wired: bool,
    pub hermes_active_model_routed: bool,
    pub hermes_local_aux: bool,
    pub hermes_context_mcp: bool,
    pub hermes_cloud_audit: Option<HermesAuditUiSummary>,
    pub remote_leases: Vec<RemoteLeaseUiRow>,

    // Secret Firewall & Neural PII
    pub block_secrets: bool,
    pub mask_entities: bool,
    pub neural_pii_enabled: bool,
    pub neural_pii_installed: bool,
    pub firewall_demo: Option<SecretFirewallDemoResult>,

    // Agent Home
    pub selected_domain_filter: Option<String>,
    pub approval_binding_drawer_open: bool,

    // Live Activity & Permissions (with cursor_seq-keyed audit cache to avoid per-frame SQLite locks)
    pub activity_category_filter: &'static str,
    pub activity_search_query: String,
    pub activity_search_input: Option<Entity<InputState>>,
    pub cached_audit_seq: Option<u64>,
    pub cached_audit_rows: Vec<LiveActivityRow>,
    pub perm_grants: Vec<PermissionGrantUiRow>,
    pub expanded_mcp_domain: Option<String>,

    /// Dev-preview item IDs revoked/dismissed by the user during `/break-ui` testing.
    pub dismissed_preview_ids: BTreeSet<String>,
    pub status_notice: Option<String>,
}

impl Default for AppsUiState {
    fn default() -> Self {
        // Honest initial state: ZERO fabricated paths, fake request counts, fake leases, or fake grants!
        let tools = LocalToolDetector::KNOWN_SPECS
            .iter()
            .map(|spec| CodingToolUiRow {
                id: spec.id,
                name: spec.name,
                detected: false,
                path: "Not scanned yet".into(),
                wired: false,
                context_mcp_wired: false,
                wsl: false,
                per_app_local_only: false,
                per_app_paused: false,
                request_count: 0,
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
            status_notice: None,
        }
    }
}

impl AppsUiState {
    /// Side-effect-free predicate indicating whether `reconcile_posture_persistent` would mutate state.
    pub fn needs_reconcile(&self, stamp: AppsPostureStamp) -> bool {
        let audit_stale = self.hermes_cloud_audit.is_some()
            && (stamp.offline
                || stamp.effective_profile != SecurityProfile::PrivateCloud
                || self
                    .hermes_cloud_audit
                    .as_ref()
                    .is_some_and(|a| a.stamp != stamp));
        let neural_stale = stamp.offline && !self.neural_pii_installed && self.neural_pii_enabled;
        audit_stale || neural_stale
    }

    /// Persistently enforces downgrade posture directly on `AppsSphereGlobal` so returning from
    /// `LocalOnly`/`OfflineSession` never resurrects stale cloud audits or invalid neural toggles.
    pub fn reconcile_posture_persistent(&mut self, stamp: AppsPostureStamp) {
        let audit_stale = stamp.offline
            || stamp.effective_profile != SecurityProfile::PrivateCloud
            || self
                .hermes_cloud_audit
                .as_ref()
                .is_some_and(|a| a.stamp != stamp);
        if audit_stale {
            self.hermes_cloud_audit = None;
        }
        if stamp.offline && !self.neural_pii_installed {
            self.neural_pii_enabled = false;
        }
    }

    /// Runs a strictly read-only on-device PATH + app-bundle scan via `LocalToolDetector`
    /// (+ WSL2 probe on Windows). Never writes to user config files.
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

    /// Honest Hermes posture pill matching `origin/feat/stable-audit-privacy-mcp-wirers`.
    pub fn hermes_status_pill(
        &self,
        door_paused: bool,
        offline: bool,
    ) -> (&'static str, cloak_ui_kit::NoticeTone) {
        if !self.hermes_provider_wired {
            return ("Ready to wire", cloak_ui_kit::NoticeTone::Neutral);
        }
        let hermes_app_paused = self
            .tools
            .iter()
            .find(|t| t.id == "hermes")
            .is_some_and(|t| t.per_app_paused);
        if door_paused || hermes_app_paused {
            return ("Paused", cloak_ui_kit::NoticeTone::SecurityOrange);
        }
        if !self.hermes_active_model_routed {
            return ("Model not routed", cloak_ui_kit::NoticeTone::SecurityOrange);
        }
        if !self.block_secrets && !self.mask_entities {
            return ("Mask off", cloak_ui_kit::NoticeTone::SecurityOrange);
        }
        if offline {
            return (
                "Protected (Local only)",
                cloak_ui_kit::NoticeTone::LiveGreen,
            );
        }
        ("Protected", cloak_ui_kit::NoticeTone::LiveGreen)
    }
}

#[derive(Default)]
pub struct AppsSphereGlobal {
    pub windows: BTreeMap<String, AppsUiState>,
}

impl Global for AppsSphereGlobal {}

impl AppsSphereGlobal {
    pub fn entry_mut(&mut self, window_id: &str) -> &mut AppsUiState {
        self.windows.entry(window_id.to_owned()).or_default()
    }
}
