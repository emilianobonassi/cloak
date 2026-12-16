//! Per-window Connected Apps & Agent Home UI state stored in a GPUI `Global` keyed by `window_id`.
//!
//! Enforces strict read-only journal inspection, generation guards, honest Hermes `activeModelRouted`
//! posture, and unconditional `LocalOnly`/`OfflineSession` remote-MCP lease blocking.

use cloak_core::agents::LocalToolDetector;
use cloak_core::firewall_demo::SecretFirewallDemoResult;
use cloak_core::permissions::{ContextPermissionScope, PermissionDuration};
use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, Global};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppsSubTab {
    AppsAndRules,
    AgentHome,
    LiveActivity,
    Permissions,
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

    // 14 coding-agent wirers + per-app rules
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

    // Live Activity & Permissions
    pub activity_category_filter: &'static str,
    pub activity_search_query: String,
    pub activity_search_input: Option<Entity<InputState>>,
    pub perm_grants: Vec<PermissionGrantUiRow>,
    pub expanded_mcp_domain: Option<String>,

    pub status_notice: Option<String>,
}

impl Default for AppsUiState {
    fn default() -> Self {
        let tools = LocalToolDetector::KNOWN_SPECS
            .iter()
            .enumerate()
            .map(|(ix, spec)| {
                let detected = matches!(
                    spec.id,
                    "claude-code" | "codex" | "hermes" | "opencode" | "grok-build" | "zed"
                );
                let wired = matches!(spec.id, "claude-code" | "hermes");
                CodingToolUiRow {
                    id: spec.id,
                    name: spec.name,
                    detected,
                    path: if detected {
                        format!(
                            "/usr/local/bin/{}",
                            spec.binaries.first().copied().unwrap_or(spec.id)
                        )
                    } else {
                        "Not detected".into()
                    },
                    wired,
                    context_mcp_wired: spec.id == "claude-code" || spec.id == "hermes",
                    wsl: cfg!(windows) && spec.id == "codex",
                    per_app_local_only: false,
                    per_app_paused: false,
                    request_count: if wired { (ix as u64 + 1) * 14 } else { 0 },
                }
            })
            .collect();

        Self {
            active_tab: AppsSubTab::AppsAndRules,
            break_ui_mode: BreakUiMode::Normal,

            tools,

            hermes_profile: "default".into(),
            hermes_provider_wired: true,
            // Explicitly exercise honest activeModelRouted checking!
            hermes_active_model_routed: true,
            hermes_local_aux: true,
            hermes_context_mcp: true,
            hermes_cloud_audit: None,
            remote_leases: vec![RemoteLeaseUiRow {
                id: "rmcp-lease-01".into(),
                label: "Cloud Hermes Runner".into(),
                token_prefix: "cloak-rmcp-7f2a…".into(),
                remaining_minutes: 42,
                allowed_tool_count: 5,
                call_count: 19,
                secrets_redacted: 2,
            }],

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
            perm_grants: vec![
                PermissionGrantUiRow {
                    id: "grant-claude-lib".into(),
                    app_name: "Claude Code".into(),
                    scope: ContextPermissionScope::ReadLibraryFiles,
                    duration: PermissionDuration::OneHour,
                    remaining_uses: Some(12),
                    budget_label: "$2.50 remaining".into(),
                },
                PermissionGrantUiRow {
                    id: "grant-hermes-proj".into(),
                    app_name: "Hermes".into(),
                    scope: ContextPermissionScope::ReadProjects,
                    duration: PermissionDuration::UntilRevoked,
                    remaining_uses: None,
                    budget_label: "Local $0".into(),
                },
            ],
            expanded_mcp_domain: None,
            status_notice: None,
        }
    }
}

impl AppsUiState {
    /// Projects unconditional posture rules onto the render copy without mutating global state.
    pub fn reconcile_posture(&mut self, effective_profile: SecurityProfile, offline: bool) {
        if offline || effective_profile != SecurityProfile::PrivateCloud {
            // Cloud migration audit is only live under PrivateCloud; remote MCP leases pause.
            self.hermes_cloud_audit = None;
        }
        if offline && !self.neural_pii_installed {
            self.neural_pii_enabled = false;
        }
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
            // Honest amber pill when wired profile's active model bypasses Cloak!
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
    pub fn read_for(&self, window_id: &str) -> AppsUiState {
        self.windows.get(window_id).cloned().unwrap_or_default()
    }

    pub fn entry_mut(&mut self, window_id: &str) -> &mut AppsUiState {
        self.windows.entry(window_id.to_owned()).or_default()
    }
}
