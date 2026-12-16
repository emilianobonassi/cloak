//! `Work -> Darkbloom` panel: full `0.11.5` Apple Silicon macOS 4-tab console (`Serve`,
//! `Models`, `Activity`, `Hardware`), live `MemoryGovernor` lease & foreground preemption state,
//! off-thread loopback `cloak_darkbloom_*` MCP inspection, and Windows/Linux/Intel Mac non-host UX.

use super::schema::{WorkItemRow, WorkTabId};
use super::state::WorkWorkbenchView;
use crate::state::{AppSession, CloakSphere};
use cloak_core::app_platform::DomainMcpCallContext;
use cloak_core::darkbloom_mcp::dispatch_darkbloom_mcp_tool;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::ServiceSnapshot;
use cloak_platform::PlatformCapabilities;
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, WORST_CJK_RTL, WORST_NAME, act_btn, action_row, adaptive_row,
    btn, choice_strip, col, end_truncate, format_bytes, format_usd_micros, grouped_rows,
    human_plural, kv_sub, metrics_rows, middle_truncate, notice_banner, pick, progress_bar,
    quiet_value, section_header, status_pill, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const DARKBLOOM_DOCS_URL: &str = "https://darkbloom.dev";
const DARKBLOOM_CONSOLE_URL: &str = "https://console.darkbloom.dev/";
const DARKBLOOM_FUNDING_NOTE: &str = concat!(
    "No wallet funding or deposit is required to earn on Darkbloom. ",
    "Payout balance starts at $0.00 and grows automatically as verified jobs settle."
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DarkbloomSubTab {
    #[default]
    Serve,
    Models,
    Activity,
    Hardware,
}

impl DarkbloomSubTab {
    pub const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::Serve, "Serve"),
        (Self::Models, "Models"),
        (Self::Activity, "Activity"),
        (Self::Hardware, "Hardware"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DarkbloomModelFilter {
    #[default]
    Recommended,
    AllNetwork,
    OnThisMac,
}

impl DarkbloomModelFilter {
    pub const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::Recommended, "Recommended"),
        (Self::AllNetwork, "All Network"),
        (Self::OnThisMac, "On This Mac"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DarkbloomActivityFilter {
    #[default]
    All,
    Settled,
    Completed,
    Failed,
}

impl DarkbloomActivityFilter {
    pub const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::All, "All"),
        (Self::Settled, "Settled"),
        (Self::Completed, "Completed"),
        (Self::Failed, "Failed"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DarkbloomInsightsWindow {
    #[default]
    Days7,
    Days30,
}

impl DarkbloomInsightsWindow {
    pub const ITEMS: &'static [(Self, &'static str)] =
        &[(Self::Days7, "7d"), (Self::Days30, "30d")];

    pub const fn wire(self) -> &'static str {
        match self {
            Self::Days7 => "7d",
            Self::Days30 => "30d",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForegroundPreemption {
    pub source: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DarkbloomLeaseState {
    RunningServing {
        earning: bool,
        active_models: Vec<String>,
        active_ram_gb_tenths: Option<u32>,
        pin_budget_gb_tenths: Option<u32>,
    },
    PausedForLocalAi {
        reason: String,
        foreground_workload: String,
        daemon_connected: bool,
    },
    ConnectedIdle {
        downloaded_count: usize,
        pin_budget_gb_tenths: Option<u32>,
    },
    UnavailableNotRunning {
        installed: bool,
        code: String,
        detail: String,
    },
    StaleDisconnected {
        reason: String,
        had_previous_snapshot: bool,
    },
}

impl DarkbloomLeaseState {
    pub fn badge(&self) -> (String, NoticeTone) {
        match self {
            Self::RunningServing { earning, .. } => (
                if *earning {
                    "Running / Serving · Earning".into()
                } else {
                    "Running / Serving · Local".into()
                },
                NoticeTone::LiveGreen,
            ),
            Self::PausedForLocalAi { .. } => (
                "Paused for foreground Chat / Local AI".into(),
                NoticeTone::SecurityOrange,
            ),
            Self::ConnectedIdle { .. } => ("Connected · Idle".into(), NoticeTone::InfoBlue),
            Self::UnavailableNotRunning { .. } => {
                ("Unavailable / Not Running".into(), NoticeTone::Neutral)
            }
            Self::StaleDisconnected { .. } => ("Stale / Disconnected".into(), NoticeTone::ErrorRed),
        }
    }

    pub fn summary_detail(&self) -> String {
        match self {
            Self::RunningServing {
                earning,
                active_models,
                active_ram_gb_tenths,
                pin_budget_gb_tenths,
            } => {
                let mode = pick(*earning, "Network earning active", "Local serving active");
                let models = if active_models.is_empty() {
                    "on-demand weights".into()
                } else {
                    active_models.join(", ")
                };
                let ram = match (active_ram_gb_tenths, pin_budget_gb_tenths) {
                    (Some(a), Some(p)) => {
                        format!(" · {} / {} GB RAM", fmt_tenths(*a), fmt_tenths(*p))
                    }
                    (Some(a), None) => format!(" · {} GB RAM active", fmt_tenths(*a)),
                    (None, Some(p)) => format!(" · {} GB pin cap", fmt_tenths(*p)),
                    (None, None) => String::new(),
                };
                format!("{mode} ({models}){ram}. Yields immediately to foreground Local Chat.")
            }
            Self::PausedForLocalAi {
                reason,
                foreground_workload,
                daemon_connected,
            } => {
                let link = pick(
                    *daemon_connected,
                    "Darkbloom daemon connected",
                    "Darkbloom daemon offline",
                );
                format!(
                    "{reason} ({foreground_workload} · {link}). Resumes when foreground AI finishes."
                )
            }
            Self::ConnectedIdle {
                downloaded_count,
                pin_budget_gb_tenths,
            } => {
                let cap = pin_budget_gb_tenths
                    .map(|p| format!(" · {} GB pin cap", fmt_tenths(p)))
                    .unwrap_or_default();
                format!(
                    "Loopback service connected and stopped (0.0 GB leased · {}{cap}).",
                    human_plural(*downloaded_count, "downloaded model", "downloaded models")
                )
            }
            Self::UnavailableNotRunning {
                installed,
                code,
                detail,
            } => {
                let prefix = match code.as_str() {
                    "not_checked" => "Local Darkbloom service not checked yet",
                    "darkbloom_connection_unsafe" | "darkbloom_connection_invalid" => {
                        "Darkbloom connection file rejected"
                    }
                    _ if *installed => "Darkbloom installed, control service stopped",
                    _ => "Darkbloom runtime not installed or not running",
                };
                if detail.is_empty() {
                    prefix.into()
                } else {
                    format!("{prefix} · {detail}")
                }
            }
            Self::StaleDisconnected {
                reason,
                had_previous_snapshot,
            } => {
                let prior = pick(
                    *had_previous_snapshot,
                    "Last snapshot invalidated",
                    "Loopback status unavailable",
                );
                format!("{prior}: {reason}")
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomActionStep {
    pub action: String,
    pub ui_path: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomBlocker {
    pub code: String,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomAutopilot {
    pub enabled: bool,
    pub paused: bool,
    pub phase: Option<String>,
    pub selected_count: usize,
    pub pinned_count: usize,
    pub selected_ids: Vec<String>,
    pub pinned_ids: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomActivityMetrics {
    pub active_requests: Option<u64>,
    pub waiting_requests: Option<u64>,
    pub total_requests: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub session_earnings_micro_usd: Option<u64>,
    pub tokens_per_second: Option<f64>,
    pub uptime_seconds: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomStatusData {
    pub installed: bool,
    pub daemon_running: bool,
    pub network_serving_allowed: bool,
    pub pid: Option<u64>,
    pub instance: Option<String>,
    pub version: Option<String>,
    pub daemon_state: String,
    pub linked: bool,
    pub provider_status: Option<String>,
    pub provider_name: Option<String>,
    pub readiness: Option<String>,
    pub pair_summary: Option<String>,
    pub endpoint_base_url: Option<String>,
    pub total_ram_gb: Option<f64>,
    pub pin_budget_gb: Option<f64>,
    pub active_ram_gb: Option<f64>,
    pub autopilot: DarkbloomAutopilot,
    pub active_models: Vec<String>,
    pub has_serving_model: bool,
    pub activity: DarkbloomActivityMetrics,
    pub stage: String,
    pub funding_note: String,
    pub downloaded_count: usize,
    pub eligible_count: usize,
    pub blockers: Vec<DarkbloomBlocker>,
    pub next_steps: Vec<DarkbloomActionStep>,
    pub catalog_error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomModelEntry {
    pub id: String,
    pub display_name: String,
    pub size_gb: Option<f64>,
    pub memory_gb: Option<f64>,
    pub quantization: Option<String>,
    pub context_length: Option<u64>,
    pub downloaded: bool,
    pub serving: bool,
    pub loaded: bool,
    pub eligible: bool,
    pub network: bool,
    pub registration: Option<String>,
    pub in_autopilot_pool: bool,
    pub pinned: bool,
    pub chip_median_micro_usd_day: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomFan {
    pub name: String,
    pub rpm: f64,
    pub max_rpm: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomHardwareData {
    pub chip: String,
    pub model: String,
    pub gpu_cores: Option<u64>,
    pub gpu_max_mhz: Option<u64>,
    pub total_gb: Option<f64>,
    pub peak_bandwidth_gbps: Option<f64>,
    pub ane_present: bool,
    pub gpu_utilization: Option<f64>,
    pub gpu_provider_share: Option<f64>,
    pub gpu_memory_in_use_gb: Option<f64>,
    pub gpu_power_w: Option<f64>,
    pub gpu_frequency_mhz: Option<f64>,
    pub dram_bandwidth_gbps: Option<f64>,
    pub mem_used_gb: Option<f64>,
    pub mem_wired_gb: Option<f64>,
    pub mem_pressure: Option<String>,
    pub cpu_avg_load: Option<f64>,
    pub cpu_core_count: usize,
    pub ane_active: Option<f64>,
    pub ane_power_w: Option<f64>,
    pub thermal_state: Option<String>,
    pub provider_running: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomCoolingData {
    pub supported: bool,
    pub mode: String,
    pub enabled: Option<bool>,
    pub temperature_c: Option<f64>,
    pub fans: Vec<DarkbloomFan>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomFleetMachine {
    pub name: String,
    pub chip: Option<String>,
    pub status: Option<String>,
    pub model_count: usize,
    pub day_micro_usd: Option<u64>,
    pub lifetime_micro_usd: Option<u64>,
    pub requests_24h: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomInsightDay {
    pub date: String,
    pub total_micro_usd: u64,
    pub jobs: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomRequestRecord {
    pub model: String,
    pub outcome: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: Option<u64>,
    pub earnings_micro_usd: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomEarningsData {
    pub window: String,
    pub linked: bool,
    pub balance_micro_usd: Option<u64>,
    pub week_micro_usd: Option<u64>,
    pub lifetime_micro_usd: Option<u64>,
    pub local_day_micro_usd: Option<u64>,
    pub settled_records: Option<u64>,
    pub cloud_error: Option<String>,
    pub machines: Vec<DarkbloomFleetMachine>,
    pub insight_total_micro_usd: u64,
    pub insight_jobs: u64,
    pub insight_prompt_tokens: u64,
    pub insight_completion_tokens: u64,
    pub insight_days: Vec<DarkbloomInsightDay>,
    pub has_insights: bool,
    pub recent_requests: Vec<DarkbloomRequestRecord>,
    pub has_request_history: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct DarkbloomFetchOutcome {
    pub status: Option<DarkbloomStatusData>,
    pub models: Vec<DarkbloomModelEntry>,
    pub models_error: Option<String>,
    pub pin_budget_gb: Option<f64>,
    pub chip_name: Option<String>,
    pub hardware: Option<DarkbloomHardwareData>,
    pub hardware_error: Option<String>,
    pub cooling: Option<DarkbloomCoolingData>,
    pub earnings: Option<DarkbloomEarningsData>,
    pub earnings_error: Option<String>,
    pub connection_error: Option<(u16, String, String)>,
    pub updated_label: String,
}

pub(crate) struct DarkbloomState {
    pub active_sub_tab: DarkbloomSubTab,
    pub model_filter: DarkbloomModelFilter,
    pub activity_filter: DarkbloomActivityFilter,
    pub insights_window: DarkbloomInsightsWindow,
    pub fetch_gen: u64,
    pub busy: bool,
    pub dry_run_gen: u64,
    pub dry_run_busy: bool,
    pub needs_auto_refresh: bool,
    pub has_completed_probe: bool,
    pub had_previous_snapshot: bool,
    pub in_flight_cancel: Option<Arc<AtomicBool>>,
    pub in_flight_abort: Option<Box<dyn FnOnce() + Send>>,
    pub in_flight_task: Option<Task<()>>,
    pub dry_run_abort: Option<Box<dyn FnOnce() + Send>>,
    pub dry_run_task: Option<Task<()>>,
    pub status: Option<DarkbloomStatusData>,
    pub models: Vec<DarkbloomModelEntry>,
    pub models_error: Option<String>,
    pub pin_budget_gb: Option<f64>,
    pub chip_name: Option<String>,
    pub hardware: Option<DarkbloomHardwareData>,
    pub hardware_error: Option<String>,
    pub cooling: Option<DarkbloomCoolingData>,
    pub earnings: Option<DarkbloomEarningsData>,
    pub earnings_error: Option<String>,
    pub connection_error: Option<(u16, String, String)>,
    pub stale_reason: Option<String>,
    pub dry_run_note: Option<String>,
    pub active_local_benchmark: Option<String>,
    pub pending_external_url: Option<String>,
    pub last_updated_label: Option<String>,
}

impl Default for DarkbloomState {
    fn default() -> Self {
        Self {
            active_sub_tab: DarkbloomSubTab::Serve,
            model_filter: DarkbloomModelFilter::Recommended,
            activity_filter: DarkbloomActivityFilter::All,
            insights_window: DarkbloomInsightsWindow::Days7,
            fetch_gen: 1,
            busy: false,
            dry_run_gen: 1,
            dry_run_busy: false,
            needs_auto_refresh: true,
            has_completed_probe: false,
            had_previous_snapshot: false,
            in_flight_cancel: None,
            in_flight_abort: None,
            in_flight_task: None,
            dry_run_abort: None,
            dry_run_task: None,
            status: None,
            models: Vec::new(),
            models_error: None,
            pin_budget_gb: None,
            chip_name: None,
            hardware: None,
            hardware_error: None,
            cooling: None,
            earnings: None,
            earnings_error: None,
            connection_error: None,
            stale_reason: None,
            dry_run_note: None,
            active_local_benchmark: None,
            pending_external_url: None,
            last_updated_label: None,
        }
    }
}

impl DarkbloomState {
    pub fn cancel_dry_run(&mut self) -> u64 {
        if let Some(abort) = self.dry_run_abort.take() {
            abort();
        }
        self.dry_run_task = None;
        self.dry_run_busy = false;
        self.dry_run_gen = self.dry_run_gen.saturating_add(1);
        self.dry_run_gen
    }

    pub fn cancel_in_flight(&mut self) -> u64 {
        self.cancel_dry_run();
        if let Some(flag) = self.in_flight_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        if let Some(abort) = self.in_flight_abort.take() {
            abort();
        }
        self.in_flight_task = None;
        self.fetch_gen = self.fetch_gen.saturating_add(1);
        self.busy = false;
        self.fetch_gen
    }

    pub fn clear_cached_telemetry(&mut self) {
        self.status = None;
        self.models.clear();
        self.models_error = None;
        self.pin_budget_gb = None;
        self.chip_name = None;
        self.hardware = None;
        self.hardware_error = None;
        self.cooling = None;
        self.earnings = None;
        self.earnings_error = None;
    }

    pub fn is_live_connected(&self) -> bool {
        self.stale_reason.is_none()
            && self.connection_error.is_none()
            && self.status.as_ref().is_some_and(|s| s.daemon_running)
    }

    /// Unconditional teardown/invalidation on `LocalOnly` / `AnonCloud` / `OfflineSession` /
    /// `locked` or policy-epoch/service-generation drift.
    pub fn on_posture_change(&mut self, sess: &AppSession, downgraded: bool, drifted: bool) {
        self.cancel_in_flight();
        self.pending_external_url = None;
        let had_snap = self.had_previous_snapshot || self.status.is_some();
        if downgraded {
            self.clear_cached_telemetry();
            self.connection_error = None;
            self.dry_run_note = None;
            self.needs_auto_refresh = false;
            if had_snap {
                self.had_previous_snapshot = true;
                let reason = if sess.locked {
                    "Session locked — cached Darkbloom telemetry cleared."
                } else if sess.offline_session_enforced {
                    "Offline Session active — Darkbloom telemetry cleared and network paused."
                } else if sess.security_profile == SecurityProfile::LocalOnly {
                    "Local only active — Darkbloom telemetry cleared and network earning paused."
                } else {
                    "Anonymous only active — cached Darkbloom telemetry cleared; click Refresh to re-check local daemon."
                };
                self.stale_reason = Some(reason.into());
            } else {
                self.stale_reason = None;
            }
        } else if drifted {
            self.clear_cached_telemetry();
            self.connection_error = None;
            self.dry_run_note = None;
            self.needs_auto_refresh = true;
            if had_snap {
                self.had_previous_snapshot = true;
                self.stale_reason =
                    Some("Security posture or session changed — refreshing local service.".into());
            }
        }
    }

    pub fn apply_outcome(&mut self, outcome: DarkbloomFetchOutcome) {
        self.busy = false;
        self.needs_auto_refresh = false;
        self.has_completed_probe = true;
        self.in_flight_cancel = None;
        self.in_flight_abort = None;
        self.in_flight_task = None;
        self.last_updated_label = Some(outcome.updated_label);
        if let Some((code, err_kind, detail)) = outcome.connection_error {
            self.clear_cached_telemetry();
            self.connection_error = Some((code, err_kind.clone(), detail.clone()));
            if is_unavailable_error_code(&err_kind) {
                self.stale_reason = None;
            } else {
                self.stale_reason = Some(format!("Loopback refresh error ({err_kind}): {detail}"));
            }
            return;
        }
        self.connection_error = None;
        self.stale_reason = None;
        if let Some(st) = &outcome.status
            && st.daemon_running
        {
            self.had_previous_snapshot = true;
        }
        self.status = outcome.status;
        self.models = outcome.models;
        self.models_error = outcome.models_error;
        self.pin_budget_gb = outcome
            .pin_budget_gb
            .or_else(|| self.status.as_ref().and_then(|s| s.pin_budget_gb));
        self.chip_name = outcome.chip_name;
        self.hardware = outcome.hardware;
        self.hardware_error = outcome.hardware_error;
        self.cooling = outcome.cooling;
        self.earnings = outcome.earnings;
        self.earnings_error = outcome.earnings_error;
    }
}

pub(crate) fn is_apple_silicon_host(caps: PlatformCapabilities) -> bool {
    caps.os == "macos" && caps.arch == "aarch64"
}

pub(crate) fn platform_friendly_label(caps: PlatformCapabilities) -> String {
    match (caps.os, caps.arch) {
        ("windows", _) => "Windows".into(),
        ("linux", _) => "Linux".into(),
        ("macos", "aarch64") => "Apple Silicon Mac".into(),
        ("macos", "x86_64") => "Intel Mac (macOS x86_64)".into(),
        (os, arch) => format!("{os}/{arch}"),
    }
}

fn plist_bundle_identifier(xml: &str) -> Option<&str> {
    let key_tag = "<key>CFBundleIdentifier</key>";
    let rest = xml.split_once(key_tag)?.1;
    let after_open = rest.split_once("<string>")?.1;
    let value = after_open.split_once("</string>")?.0.trim();
    (!value.is_empty()).then_some(value)
}

fn detect_exe_dev_channel() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let Some(dir) = exe.parent() else {
            return false;
        };
        if dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().contains("cloak dev"))
        {
            return true;
        }
        if cfg!(target_os = "macos")
            && dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
            && let Some(contents) = dir.parent()
        {
            if contents
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Cloak Dev"))
            {
                return true;
            }
            if let Ok(xml) = std::fs::read_to_string(contents.join("Info.plist"))
                && let Some(id) = plist_bundle_identifier(&xml)
                && (id == "sh.regents.cloak.dev" || id.starts_with("sh.regents.cloak.dev."))
            {
                return true;
            }
        }
        false
    })
}

pub(crate) fn is_dev_channel(fixture_mode: bool) -> bool {
    if let Ok(ch) = std::env::var("CLOAK_CHANNEL") {
        let trimmed = ch.trim();
        if trimmed.eq_ignore_ascii_case("dev") {
            return true;
        }
        if trimmed.eq_ignore_ascii_case("prod") {
            return false;
        }
    }
    if fixture_mode || cfg!(debug_assertions) {
        return true;
    }
    detect_exe_dev_channel()
}

fn is_unavailable_error_code(code: &str) -> bool {
    matches!(
        code,
        "darkbloom_not_running" | "darkbloom_connection_unsafe" | "darkbloom_connection_invalid"
    )
}

/// Pure evaluator resolving the live `MemoryGovernor` & Darkbloom lease state without static stubs.
pub(crate) fn evaluate_darkbloom_lease(
    status: Option<&DarkbloomStatusData>,
    connection_error: Option<&(u16, String, String)>,
    stale_reason: Option<&str>,
    had_previous_snapshot: bool,
    preemption: Option<&ForegroundPreemption>,
) -> DarkbloomLeaseState {
    if let Some(reason) = stale_reason {
        return DarkbloomLeaseState::StaleDisconnected {
            reason: reason.to_owned(),
            had_previous_snapshot,
        };
    }
    if let Some((_, code, detail)) = connection_error {
        if is_unavailable_error_code(code) {
            return DarkbloomLeaseState::UnavailableNotRunning {
                installed: false,
                code: code.clone(),
                detail: detail.clone(),
            };
        }
        return DarkbloomLeaseState::StaleDisconnected {
            reason: format!("{code}: {detail}"),
            had_previous_snapshot,
        };
    }
    if let Some(st) = status {
        if !st.daemon_running {
            let detail = st
                .blockers
                .first()
                .map(|b| b.detail.clone())
                .unwrap_or_else(|| {
                    if st.installed {
                        "Darkbloom binary found, but local control service is not running.".into()
                    } else {
                        "Install Apple-signed Darkbloom or start the local control service.".into()
                    }
                });
            let code = if st.installed {
                "not_connected"
            } else {
                "not_installed"
            };
            return DarkbloomLeaseState::UnavailableNotRunning {
                installed: st.installed,
                code: code.into(),
                detail,
            };
        }
        if let Some(pre) = preemption {
            return DarkbloomLeaseState::PausedForLocalAi {
                reason: format!("Yielded by MemoryGovernor for {}", pre.source),
                foreground_workload: pre.detail.clone(),
                daemon_connected: true,
            };
        }
        let state_lower = st.daemon_state.trim().to_ascii_lowercase();
        if matches!(state_lower.as_str(), "paused" | "yielded" | "preempted") {
            let detail = st
                .readiness
                .clone()
                .unwrap_or_else(|| "Paused while local workload or QoS rule holds priority".into());
            return DarkbloomLeaseState::PausedForLocalAi {
                reason: "Paused by Darkbloom / MemoryGovernor".into(),
                foreground_workload: detail,
                daemon_connected: true,
            };
        }
        let pin_tenths = st.pin_budget_gb.and_then(gb_to_tenths);
        let active_tenths = st.active_ram_gb.and_then(gb_to_tenths);
        if matches!(state_lower.as_str(), "running" | "starting") || st.has_serving_model {
            let earning = st.network_serving_allowed
                && st.linked
                && st.provider_status.as_deref() != Some("untrusted")
                && (st.stage == "earning"
                    || (st.autopilot.enabled && !st.autopilot.paused)
                    || st.provider_status.as_deref() == Some("online"));
            return DarkbloomLeaseState::RunningServing {
                earning,
                active_models: st.active_models.clone(),
                active_ram_gb_tenths: active_tenths,
                pin_budget_gb_tenths: pin_tenths,
            };
        }
        return DarkbloomLeaseState::ConnectedIdle {
            downloaded_count: st.downloaded_count,
            pin_budget_gb_tenths: pin_tenths,
        };
    }
    DarkbloomLeaseState::UnavailableNotRunning {
        installed: false,
        code: "not_checked".into(),
        detail: "Click Refresh Local Service to inspect ~/.darkbloom/desktop/connection.json."
            .into(),
    }
}

/// Strictly off-UI-thread blocking loopback probe calling real `cloak_core::darkbloom_mcp` tools.
pub(crate) fn fetch_darkbloom_snapshot_blocking(
    data_dir: &Path,
    home_dir: &Path,
    ctx: &DomainMcpCallContext,
    window: DarkbloomInsightsWindow,
    cancel: &AtomicBool,
) -> DarkbloomFetchOutcome {
    let stamp = chrono::Local::now().format("%H:%M:%S").to_string();
    let empty = |err: Option<(u16, String, String)>| DarkbloomFetchOutcome {
        status: None,
        models: Vec::new(),
        models_error: None,
        pin_budget_gb: None,
        chip_name: None,
        hardware: None,
        hardware_error: None,
        cooling: None,
        earnings: None,
        earnings_error: None,
        connection_error: err,
        updated_label: stamp.clone(),
    };
    if cancel.load(Ordering::Acquire) {
        return empty(None);
    }
    let status_val = match dispatch_darkbloom_mcp_tool(
        data_dir,
        home_dir,
        "cloak_darkbloom_status",
        &serde_json::json!({}),
        ctx,
    ) {
        Ok(v) => v,
        Err((code, kind, msg)) => {
            return empty(Some((code, kind.to_owned(), redact_diagnostic_text(&msg))));
        }
    };
    let status = parse_status_value(&status_val);
    if !status.daemon_running || cancel.load(Ordering::Acquire) {
        return DarkbloomFetchOutcome {
            status: Some(status),
            ..empty(None)
        };
    }

    let net_allowed = status.network_serving_allowed
        && !ctx.offline_session_enforced
        && ctx.security_profile == Some(SecurityProfile::PrivateCloud);

    let (models, pin_budget_gb, chip_name, models_error) = match dispatch_darkbloom_mcp_tool(
        data_dir,
        home_dir,
        "cloak_darkbloom_models",
        &serde_json::json!({
            "onlyDownloaded": false,
            "includeNetworkEarnings": net_allowed,
        }),
        ctx,
    ) {
        Ok(v) => {
            let (ms, pb, ch) = parse_models_value(&v, &status.autopilot, net_allowed);
            (ms, pb, ch, None)
        }
        Err((_, _, msg)) => (
            Vec::new(),
            status.pin_budget_gb,
            None,
            Some(redact_diagnostic_text(&msg)),
        ),
    };
    if cancel.load(Ordering::Acquire) {
        return empty(None);
    }

    let (hardware, cooling, hardware_error) = match dispatch_darkbloom_mcp_tool(
        data_dir,
        home_dir,
        "cloak_darkbloom_hardware",
        &serde_json::json!({ "includeCooling": true }),
        ctx,
    ) {
        Ok(v) => {
            let (hw, cool) = parse_hardware_value(&v);
            (hw, cool, None)
        }
        Err((_, _, msg)) => (None, None, Some(redact_diagnostic_text(&msg))),
    };
    if cancel.load(Ordering::Acquire) {
        return empty(None);
    }

    let (earnings, earnings_error) = if net_allowed && status.linked {
        match dispatch_darkbloom_mcp_tool(
            data_dir,
            home_dir,
            "cloak_darkbloom_earnings",
            &serde_json::json!({ "window": window.wire(), "includeHistory": true }),
            ctx,
        ) {
            Ok(v) => (Some(parse_earnings_value(&v, window.wire())), None),
            Err((_, _, msg)) => (None, Some(redact_diagnostic_text(&msg))),
        }
    } else {
        (None, None)
    };

    DarkbloomFetchOutcome {
        status: Some(status),
        models,
        models_error,
        pin_budget_gb,
        chip_name,
        hardware,
        hardware_error,
        cooling,
        earnings,
        earnings_error,
        connection_error: None,
        updated_label: stamp,
    }
}

pub(crate) fn sanitize_loopback_endpoint(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 256
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b == b'\\')
    {
        return None;
    }
    let no_query = trimmed.split(['?', '#']).next().unwrap_or("");
    if no_query.len() < 7 || !no_query[..7].eq_ignore_ascii_case("http://") {
        return None;
    }
    let after_scheme = &no_query[7..];
    let (authority, path) = match after_scheme.find('/') {
        Some(ix) => (&after_scheme[..ix], &after_scheme[ix..]),
        None => (after_scheme, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let auth_lower = authority.to_ascii_lowercase();
    let port_part = auth_lower
        .strip_prefix("[::1]")
        .or_else(|| auth_lower.strip_prefix("127.0.0.1"))
        .or_else(|| auth_lower.strip_prefix("localhost"))?;
    if !port_part.is_empty() {
        let digits = port_part.strip_prefix(':')?;
        if digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || digits.parse::<u16>().ok().filter(|p| *p > 0).is_none()
        {
            return None;
        }
    }
    Some(format!("http://{authority}{path}"))
}

fn val_str(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn val_f64(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_f64))
        .filter(|f| f.is_finite() && *f >= 0.0)
}

fn val_u64(v: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| {
        let cell = v.get(*k)?;
        cell.as_u64()
            .or_else(|| cell.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
    })
}

fn val_bool(v: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_bool))
}

fn gb_to_tenths(gb: f64) -> Option<u32> {
    if !gb.is_finite() || gb < 0.0 {
        return None;
    }
    let scaled = (gb * 10.0).round();
    if !scaled.is_finite() || scaled < 0.0 {
        return None;
    }
    format!("{scaled:.0}").parse::<u32>().ok()
}

fn fmt_tenths(tenths: u32) -> String {
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn ratio_to_pct(ratio: f64) -> u64 {
    if !ratio.is_finite() || ratio <= 0.0 {
        return 0;
    }
    let clamped = ratio.clamp(0.0, 1.0) * 100.0;
    format!("{clamped:.0}").parse::<u64>().unwrap_or(0).min(100)
}

fn fmt_compact_tokens(count: u64) -> String {
    if count >= 1_000_000_000 {
        format!("{:.1}B", (count as f64) / 1_000_000_000.0)
    } else if count >= 1_000_000 {
        format!("{:.1}M", (count as f64) / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", (count as f64) / 1_000.0)
    } else {
        count.to_string()
    }
}

fn fmt_context_len(len: u64) -> Option<String> {
    if len >= 1_000_000 {
        if len.is_multiple_of(1_000_000) {
            Some(format!("{}M ctx", len / 1_000_000))
        } else {
            Some(format!("{:.1}M ctx", (len as f64) / 1_000_000.0))
        }
    } else if len >= 1_000 {
        Some(format!("{}K ctx", len / 1_000))
    } else {
        None
    }
}

fn parse_status_value(v: &Value) -> DarkbloomStatusData {
    let installed = val_bool(v, &["installed"]).unwrap_or(false);
    let daemon_running = val_bool(v, &["daemonRunning"]).unwrap_or(false);
    let network_serving_allowed = val_bool(v, &["networkServingAllowed"]).unwrap_or(false);
    let ag = v.get("actionGraph").unwrap_or(&Value::Null);
    let blockers: Vec<DarkbloomBlocker> = ag
        .get("blockers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|b| DarkbloomBlocker {
                    code: val_str(b, &["code"]).unwrap_or_default(),
                    title: val_str(b, &["title"]).unwrap_or_default(),
                    detail: val_str(b, &["detail"]).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let next_steps = ag
        .get("nextSteps")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|s| DarkbloomActionStep {
                    action: val_str(s, &["action"]).unwrap_or_default(),
                    ui_path: val_str(s, &["uiPath"]).unwrap_or_default(),
                    detail: val_str(s, &["detail"]).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let stage = val_str(ag, &["stage"]).unwrap_or_else(|| "unknown".into());
    let funding_note =
        val_str(ag, &["fundingNote"]).unwrap_or_else(|| DARKBLOOM_FUNDING_NOTE.to_owned());
    let downloaded_count = val_u64(ag, &["downloadedModelCount"]).unwrap_or(0) as usize;
    let eligible_count = val_u64(ag, &["eligibleModelCount"]).unwrap_or(0) as usize;

    let d = v.get("daemon").unwrap_or(&Value::Null);
    let autopilot = parse_autopilot(d.get("autopilot"));
    let pair_summary = d.get("pair").filter(|p| !p.is_null()).map(|p| {
        let model = val_str(p, &["model"]).unwrap_or_else(|| "Cluster model".into());
        let st = val_str(p, &["state"]).unwrap_or_else(|| "paired".into());
        let role = pick(
            val_bool(p, &["leads"]).unwrap_or(false),
            "Lead Mac",
            "Worker Mac",
        );
        format!("{model} · {st} ({role})")
    });
    let mem = d.get("memory").unwrap_or(&Value::Null);
    let machine = d.get("machine").unwrap_or(&Value::Null);
    let active_arr = d.get("activeModels").and_then(Value::as_array);
    let active_models = active_arr
        .map(|arr| {
            arr.iter()
                .filter_map(|m| val_str(m, &["displayName", "id"]))
                .collect()
        })
        .unwrap_or_default();
    let has_serving_model = active_arr.is_some_and(|arr| {
        arr.iter()
            .any(|m| val_bool(m, &["serving"]).unwrap_or(false))
    });
    let endpoint_base_url =
        val_str(d, &["endpointBaseUrl"]).and_then(|raw| sanitize_loopback_endpoint(&raw));
    let activity = parse_activity_metrics(d.get("activity"), d.get("metrics"));
    let catalog_error = blockers
        .iter()
        .find(|b| b.code == "catalog_unavailable")
        .map(|b| redact_diagnostic_text(&b.detail));

    DarkbloomStatusData {
        installed,
        daemon_running,
        network_serving_allowed,
        pid: val_u64(d, &["pid"]),
        instance: val_str(d, &["instance"]),
        version: val_str(d, &["version"]),
        daemon_state: val_str(d, &["state"]).unwrap_or_else(|| "stopped".into()),
        linked: val_bool(d, &["linked"]).unwrap_or(false),
        provider_status: val_str(d, &["providerStatus", "provider_status"]),
        provider_name: val_str(d, &["providerName", "provider_name"])
            .or_else(|| val_str(machine, &["name"])),
        readiness: val_str(d, &["readiness"]),
        pair_summary,
        endpoint_base_url,
        total_ram_gb: val_f64(mem, &["totalGb", "total_gb"])
            .or_else(|| val_f64(machine, &["memoryGb", "memory_gb"])),
        pin_budget_gb: val_f64(mem, &["pinBudgetGb", "pin_budget_gb"]),
        active_ram_gb: val_f64(mem, &["activeGb", "active_gb"]),
        autopilot,
        active_models,
        has_serving_model,
        activity,
        stage,
        funding_note,
        downloaded_count,
        eligible_count,
        blockers,
        next_steps,
        catalog_error,
    }
}

fn parse_autopilot(raw: Option<&Value>) -> DarkbloomAutopilot {
    let Some(ap) = raw.filter(|v| !v.is_null()) else {
        return DarkbloomAutopilot::default();
    };
    let str_vec = |key: &str| -> Vec<String> {
        ap.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let selected_ids = str_vec("selected");
    let pinned_ids = str_vec("pinned");
    DarkbloomAutopilot {
        enabled: val_bool(ap, &["enabled"]).unwrap_or(false),
        paused: val_bool(ap, &["paused"]).unwrap_or(false),
        phase: val_str(ap, &["phase"]),
        selected_count: selected_ids.len(),
        pinned_count: pinned_ids.len(),
        selected_ids,
        pinned_ids,
    }
}

fn parse_activity_metrics(act: Option<&Value>, met: Option<&Value>) -> DarkbloomActivityMetrics {
    let a = act.unwrap_or(&Value::Null);
    let m = met.unwrap_or(&Value::Null);
    let non_empty_models = a
        .get("models")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty());
    let active_from_models = non_empty_models.map(|arr| {
        arr.iter()
            .filter_map(|x| val_u64(x, &["running"]))
            .fold(0u64, u64::saturating_add)
    });
    let waiting_from_models = non_empty_models.map(|arr| {
        arr.iter()
            .filter_map(|x| val_u64(x, &["waiting"]))
            .fold(0u64, u64::saturating_add)
    });
    DarkbloomActivityMetrics {
        active_requests: active_from_models
            .or_else(|| val_u64(m, &["activeRequests", "active_requests", "inFlight"])),
        waiting_requests: waiting_from_models,
        total_requests: val_u64(m, &["requestsServed", "requests_served", "totalRequests"])
            .or_else(|| val_u64(a, &["requests", "countedRequests", "counted_requests"])),
        output_tokens: val_u64(
            a,
            &[
                "processedOutputTokens",
                "processed_output_tokens",
                "processedTokens",
                "tokens",
            ],
        ),
        cached_input_tokens: val_u64(a, &["cachedInputTokens", "cached_input_tokens"]),
        session_earnings_micro_usd: val_u64(a, &["earningsMicroUsd", "earnings_micro_usd"]),
        tokens_per_second: val_f64(m, &["tokensPerSecond", "tokens_per_second", "tps"]),
        uptime_seconds: val_f64(m, &["uptimeSeconds", "uptime_seconds"]),
    }
}

fn parse_models_value(
    v: &Value,
    autopilot: &DarkbloomAutopilot,
    net_allowed: bool,
) -> (Vec<DarkbloomModelEntry>, Option<f64>, Option<String>) {
    let pin_budget = val_f64(v, &["pinBudgetGb", "pin_budget_gb"]);
    let chip = val_str(v, &["chip"]);
    let chip_earn_map = if net_allowed {
        extract_chip_earnings(v.get("networkEarnings"), chip.as_deref())
    } else {
        Vec::new()
    };
    let models = v
        .get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = val_str(m, &["id"])?;
                    let display_name = val_str(m, &["displayName", "display_name", "name"])
                        .unwrap_or_else(|| id.clone());
                    let chip_med = chip_earn_map
                        .iter()
                        .find(|(mid, _)| mid.eq_ignore_ascii_case(&id))
                        .map(|(_, val)| *val);
                    Some(DarkbloomModelEntry {
                        in_autopilot_pool: autopilot.enabled
                            && autopilot.selected_ids.iter().any(|s| s == &id),
                        pinned: autopilot.enabled && autopilot.pinned_ids.iter().any(|s| s == &id),
                        id,
                        display_name,
                        size_gb: val_f64(m, &["sizeGb", "size_gb"]),
                        memory_gb: val_f64(m, &["memoryGb", "memory_gb"]),
                        quantization: val_str(m, &["quantization"]),
                        context_length: val_u64(m, &["contextLength", "context_length"]),
                        downloaded: val_bool(m, &["downloaded"]).unwrap_or(false),
                        serving: val_bool(m, &["serving"]).unwrap_or(false),
                        loaded: val_bool(m, &["loaded"]).unwrap_or(false),
                        eligible: val_bool(m, &["eligible"]).unwrap_or(true),
                        network: val_bool(m, &["network"]).unwrap_or(true),
                        registration: val_str(m, &["registration"]),
                        chip_median_micro_usd_day: chip_med,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (models, pin_budget, chip)
}

fn extract_chip_earnings(raw: Option<&Value>, host_chip: Option<&str>) -> Vec<(String, u64)> {
    let Some(hc) = host_chip.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Some(models_arr) = raw.and_then(|r| r.get("models")).and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in models_arr {
        let Some(id) = val_str(m, &["id"]) else {
            continue;
        };
        let by_chip = m
            .get("byChip")
            .or_else(|| m.get("by_chip"))
            .and_then(Value::as_array);
        let picked = by_chip.and_then(|chips| {
            chips
                .iter()
                .find(|c| val_str(c, &["chip"]).is_some_and(|n| n.eq_ignore_ascii_case(hc)))
                .and_then(|c| {
                    val_u64(
                        c,
                        &[
                            "medianMicroUsdPerMachineDay",
                            "median_micro_usd_per_machine_day",
                        ],
                    )
                })
        });
        if let Some(med) = picked {
            out.push((id, med));
        }
    }
    out
}

fn parse_hardware_value(
    v: &Value,
) -> (Option<DarkbloomHardwareData>, Option<DarkbloomCoolingData>) {
    let hw = v.get("hardware").filter(|x| !x.is_null()).map(|h| {
        let topo = h.get("topology").unwrap_or(&Value::Null);
        let samp = h.get("sample").unwrap_or(&Value::Null);
        let t_gpu = topo.get("gpu").unwrap_or(&Value::Null);
        let t_mem = topo.get("memory").unwrap_or(&Value::Null);
        let t_ane = topo.get("ane").unwrap_or(&Value::Null);
        let s_gpu = samp.get("gpu").unwrap_or(&Value::Null);
        let s_mem = samp.get("memory").unwrap_or(&Value::Null);
        let s_cpu = samp.get("cpu").unwrap_or(&Value::Null);
        let s_ane = samp.get("ane").unwrap_or(&Value::Null);
        let s_th = samp.get("thermal").unwrap_or(&Value::Null);
        let s_pr = samp.get("provider").unwrap_or(&Value::Null);
        let loads: Vec<f64> = s_cpu
            .get("load")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_f64)
                    .filter(|f| f.is_finite())
                    .map(|f| f.clamp(0.0, 1.0))
                    .collect()
            })
            .unwrap_or_default();
        let cpu_avg = (!loads.is_empty()).then(|| loads.iter().sum::<f64>() / loads.len() as f64);
        DarkbloomHardwareData {
            chip: val_str(topo, &["chip"]).unwrap_or_else(|| "Apple Silicon".into()),
            model: val_str(topo, &["model"]).unwrap_or_default(),
            gpu_cores: val_u64(t_gpu, &["cores"]),
            gpu_max_mhz: val_u64(t_gpu, &["maxMhz", "max_mhz"]),
            total_gb: val_f64(t_mem, &["totalGb", "total_gb"]),
            peak_bandwidth_gbps: val_f64(t_mem, &["peakBandwidthGbps", "peak_bandwidth_gbps"]),
            ane_present: val_bool(t_ane, &["present"]).unwrap_or(false),
            gpu_utilization: val_f64(s_gpu, &["utilization"]).map(|f| f.clamp(0.0, 1.0)),
            gpu_provider_share: val_f64(s_gpu, &["providerShare", "provider_share"])
                .map(|f| f.clamp(0.0, 1.0)),
            gpu_memory_in_use_gb: val_f64(s_gpu, &["memoryInUseGb", "memory_in_use_gb"]),
            gpu_power_w: val_f64(s_gpu, &["powerW", "power_w"]),
            gpu_frequency_mhz: val_f64(s_gpu, &["frequencyMhz", "frequency_mhz"]),
            dram_bandwidth_gbps: val_f64(s_mem, &["bandwidthGbps", "bandwidth_gbps"]),
            mem_used_gb: val_f64(s_mem, &["usedGb", "used_gb"]),
            mem_wired_gb: val_f64(s_mem, &["wiredGb", "wired_gb"]),
            mem_pressure: val_str(s_mem, &["pressure"]),
            cpu_avg_load: cpu_avg,
            cpu_core_count: loads.len(),
            ane_active: val_f64(s_ane, &["active"]).map(|f| f.clamp(0.0, 1.0)),
            ane_power_w: val_f64(s_ane, &["powerW", "power_w"]),
            thermal_state: val_str(s_th, &["state"]),
            provider_running: val_bool(s_pr, &["running"]).unwrap_or(false),
        }
    });
    let cooling = v.get("cooling").filter(|x| !x.is_null()).map(|c| {
        let fans = c
            .get("fans")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .take(8)
                    .map(|f| DarkbloomFan {
                        name: val_str(f, &["name"]).unwrap_or_else(|| "Fan".into()),
                        rpm: val_f64(f, &["rpm"]).unwrap_or(0.0).min(50_000.0),
                        max_rpm: val_f64(f, &["maxRpm", "max_rpm"])
                            .filter(|m| *m > 0.0)
                            .map(|m| m.min(50_000.0)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        DarkbloomCoolingData {
            supported: val_bool(c, &["supported"]).unwrap_or(false),
            mode: val_str(c, &["mode"]).unwrap_or_else(|| "auto".into()),
            enabled: val_bool(c, &["enabled"]),
            temperature_c: val_f64(c, &["temperature"]).filter(|t| *t > 0.0 && *t < 150.0),
            fans,
            error: val_str(c, &["error"]).map(|s| redact_diagnostic_text(&s)),
        }
    });
    (hw, cooling)
}

fn parse_earnings_value(v: &Value, default_window: &str) -> DarkbloomEarningsData {
    let cloud = v.get("cloud").unwrap_or(&Value::Null);
    let machines = cloud
        .get("machines")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(24)
                .map(|m| DarkbloomFleetMachine {
                    name: val_str(m, &["name"]).unwrap_or_else(|| "Unnamed Mac".into()),
                    chip: val_str(m, &["chip"]),
                    status: val_str(m, &["status"]),
                    model_count: m
                        .get("models")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len),
                    day_micro_usd: val_u64(m, &["dayMicroUsd", "day_micro_usd"]),
                    lifetime_micro_usd: val_u64(m, &["lifetimeMicroUsd", "lifetime_micro_usd"]),
                    requests_24h: val_u64(m, &["requests24h", "requests_24h"]),
                })
                .collect()
        })
        .unwrap_or_default();

    let ins_opt = v.get("insights").filter(|x| x.is_object());
    let has_insights = ins_opt.is_some();
    let ins = ins_opt.unwrap_or(&Value::Null);
    let days: Vec<DarkbloomInsightDay> = ins
        .get("days")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .rev()
                .take(31)
                .map(|d| {
                    let work = val_u64(d, &["workMicroUsd", "work_micro_usd"]).unwrap_or(0);
                    let base =
                        val_u64(d, &["baseRewardMicroUsd", "base_reward_micro_usd"]).unwrap_or(0);
                    let total = val_u64(d, &["totalMicroUsd", "total_micro_usd"])
                        .unwrap_or_else(|| work.saturating_add(base));
                    DarkbloomInsightDay {
                        date: val_str(d, &["id", "date"]).unwrap_or_else(|| "day".into()),
                        total_micro_usd: total,
                        jobs: val_u64(d, &["jobs"]).unwrap_or(0),
                        prompt_tokens: val_u64(d, &["promptTokens", "prompt_tokens"]).unwrap_or(0),
                        completion_tokens: val_u64(d, &["completionTokens", "completion_tokens"])
                            .unwrap_or(0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let totals = ins.get("totals").filter(|t| t.is_object());
    let ins_total = totals
        .map(|t| {
            val_u64(t, &["totalMicroUsd", "total_micro_usd"]).unwrap_or_else(|| {
                val_u64(t, &["workMicroUsd", "work_micro_usd"])
                    .unwrap_or(0)
                    .saturating_add(
                        val_u64(t, &["baseRewardMicroUsd", "base_reward_micro_usd"]).unwrap_or(0),
                    )
            })
        })
        .unwrap_or_else(|| {
            days.iter()
                .fold(0u64, |a, d| a.saturating_add(d.total_micro_usd))
        });
    let ins_jobs = totals
        .and_then(|t| val_u64(t, &["jobs"]))
        .unwrap_or_else(|| days.iter().fold(0u64, |a, d| a.saturating_add(d.jobs)));
    let ins_prompt = totals
        .and_then(|t| val_u64(t, &["promptTokens", "prompt_tokens"]))
        .unwrap_or_else(|| {
            days.iter()
                .fold(0u64, |a, d| a.saturating_add(d.prompt_tokens))
        });
    let ins_out = totals
        .and_then(|t| val_u64(t, &["completionTokens", "completion_tokens"]))
        .unwrap_or_else(|| {
            days.iter()
                .fold(0u64, |a, d| a.saturating_add(d.completion_tokens))
        });

    let hist_obj = v.get("requestHistory").filter(|h| h.is_object());
    let has_request_history = hist_obj.is_some();
    let hist = hist_obj
        .and_then(|h| h.get("records"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(40)
                .map(|r| DarkbloomRequestRecord {
                    model: val_str(r, &["model"]).unwrap_or_else(|| "Unknown model".into()),
                    outcome: val_str(r, &["outcome"]).unwrap_or_else(|| "unknown".into()),
                    input_tokens: val_u64(r, &["inputTokens", "input_tokens"]).unwrap_or(0),
                    output_tokens: val_u64(r, &["outputTokens", "output_tokens"]).unwrap_or(0),
                    duration_ms: val_u64(r, &["durationMs", "duration_ms"]),
                    earnings_micro_usd: val_u64(r, &["earningsMicroUsd", "earnings_micro_usd"]),
                })
                .collect()
        })
        .unwrap_or_default();

    DarkbloomEarningsData {
        window: val_str(v, &["window"]).unwrap_or_else(|| default_window.to_owned()),
        linked: val_bool(cloud, &["linked"]).unwrap_or(false),
        balance_micro_usd: val_u64(cloud, &["balanceMicroUsd", "balance_micro_usd"]),
        week_micro_usd: val_u64(cloud, &["weekMicroUsd", "week_micro_usd"]),
        lifetime_micro_usd: val_u64(cloud, &["lifetimeMicroUsd", "lifetime_micro_usd"]),
        local_day_micro_usd: val_u64(cloud, &["localDayMicroUsd", "local_day_micro_usd"]),
        settled_records: val_u64(cloud, &["settledRecords", "settled_records"]),
        cloud_error: val_str(cloud, &["error"]).map(|s| redact_diagnostic_text(&s)),
        machines,
        insight_total_micro_usd: ins_total,
        insight_jobs: ins_jobs,
        insight_prompt_tokens: ins_prompt,
        insight_completion_tokens: ins_out,
        insight_days: days,
        has_insights,
        recent_requests: hist,
        has_request_history,
    }
}

pub(crate) fn darkbloom_model_to_work_row(m: &DarkbloomModelEntry) -> WorkItemRow {
    let facet = if m.in_autopilot_pool || m.pinned {
        "Autopilot"
    } else if m.downloaded {
        "Downloaded"
    } else {
        "All"
    };
    let status_label = if m.serving {
        "Serving"
    } else if m.loaded {
        "Loaded"
    } else if m.downloaded {
        "Downloaded"
    } else if m.eligible {
        "Fits RAM"
    } else {
        "Exceeds cap"
    };
    let mut sub_parts = Vec::new();
    if let Some(sz) = m.size_gb {
        sub_parts.push(format!("{sz:.1} GB"));
    }
    if let Some(q) = &m.quantization {
        sub_parts.push(q.clone());
    }
    if let Some(ctx) = m.context_length.and_then(fmt_context_len) {
        sub_parts.push(ctx);
    }
    if let Some(med) = m.chip_median_micro_usd_day
        && med > 0
    {
        sub_parts.push(format!("~{}/day", format_usd_micros(med)));
    }
    let notes = vec![
        ("Model ID".into(), m.id.clone()),
        ("Status".into(), status_label.into()),
        (
            "Autopilot".into(),
            if m.pinned {
                "Pinned".into()
            } else if m.in_autopilot_pool {
                "In pool".into()
            } else {
                "Not enrolled".into()
            },
        ),
    ];
    WorkItemRow {
        id: m.id.clone(),
        tab: WorkTabId::Darkbloom,
        title: m.display_name.clone(),
        subtitle: sub_parts.join(" · "),
        identifier: m.id.clone(),
        facet: facet.into(),
        status_label: status_label.into(),
        amount_micro_usd: m.chip_median_micro_usd_day,
        amount_display: m
            .chip_median_micro_usd_day
            .filter(|v| *v > 0)
            .map(|v| format!("~{}/day", format_usd_micros(v))),
        chain_id: None,
        needs_reconcile: false,
        flagged_untrusted: false,
        supports_isolated_draft: false,
        proposal_operation_id: None,
        detail_notes: notes,
        public_brief: None,
    }
}

/// Dev-only `/break-ui` synthetic snapshot — strictly NEVER used in `BreakUiMode::Normal`.
fn build_break_ui_darkbloom_preview(
    mode: BreakUiMode,
    net_allowed: bool,
    window: DarkbloomInsightsWindow,
) -> (
    DarkbloomStatusData,
    Vec<DarkbloomModelEntry>,
    Option<DarkbloomHardwareData>,
    Option<DarkbloomCoolingData>,
    Option<DarkbloomEarningsData>,
) {
    if mode == BreakUiMode::Empty {
        return (
            DarkbloomStatusData {
                installed: true,
                daemon_running: false,
                network_serving_allowed: net_allowed,
                daemon_state: "stopped".into(),
                stage: "not_connected".into(),
                funding_note: DARKBLOOM_FUNDING_NOTE.into(),
                ..DarkbloomStatusData::default()
            },
            Vec::new(),
            None,
            None,
            None,
        );
    }
    let worst = mode == BreakUiMode::WorstCase;
    let status = DarkbloomStatusData {
        installed: true,
        daemon_running: true,
        network_serving_allowed: net_allowed,
        pid: Some(42_420),
        instance: Some("break-ui-preview".into()),
        version: Some("0.10.26".into()),
        daemon_state: "running".into(),
        linked: true,
        provider_status: Some("online".into()),
        provider_name: Some(if worst {
            format!("{WORST_NAME} <b>raw</b>")
        } else {
            "studio-mac-preview".into()
        }),
        readiness: None,
        pair_summary: None,
        endpoint_base_url: Some("http://127.0.0.1:41234/v1".into()),
        total_ram_gb: Some(128.0),
        pin_budget_gb: Some(96.0),
        active_ram_gb: Some(18.4),
        autopilot: DarkbloomAutopilot {
            enabled: true,
            paused: false,
            phase: Some("serving".into()),
            selected_count: 2,
            pinned_count: 1,
            selected_ids: vec!["qwen3-8b".into(), "qwen3-32b".into()],
            pinned_ids: vec!["qwen3-8b".into()],
        },
        active_models: vec!["Qwen3 8B MLX".into()],
        has_serving_model: true,
        activity: DarkbloomActivityMetrics {
            active_requests: Some(2),
            waiting_requests: Some(0),
            total_requests: Some(if worst { 9_999_999 } else { 142 }),
            output_tokens: Some(if worst { 8_500_000_000 } else { 420_000 }),
            cached_input_tokens: Some(88_000),
            session_earnings_micro_usd: Some(if worst { 999_999_990_000 } else { 4_250_000 }),
            tokens_per_second: Some(64.8),
            uptime_seconds: Some(7_200.0),
        },
        stage: if net_allowed {
            "earning".into()
        } else {
            "serving_local".into()
        },
        funding_note: DARKBLOOM_FUNDING_NOTE.into(),
        downloaded_count: 1,
        eligible_count: 2,
        blockers: Vec::new(),
        next_steps: Vec::new(),
        catalog_error: None,
    };
    let count = if mode == BreakUiMode::Huge { 30 } else { 2 };
    let models = (0..count)
        .map(|i| DarkbloomModelEntry {
            id: if worst && i == 0 {
                "mlx-community/UnbreakableSuperLongModelIdentifier-0123456789-4bit".into()
            } else {
                format!("qwen3-preview-{i}")
            },
            display_name: if worst && i == 0 {
                format!("{WORST_CJK_RTL} · Qwen3")
            } else {
                format!("Preview MLX Model #{}", i + 1)
            },
            size_gb: Some(8.2 + (i as f64)),
            memory_gb: Some(10.0 + (i as f64)),
            quantization: Some("4-bit MLX".into()),
            context_length: Some(131_072),
            downloaded: i == 0,
            serving: i == 0,
            loaded: i == 0,
            eligible: i < 20,
            network: true,
            registration: (i == 0).then(|| "routable".into()),
            in_autopilot_pool: i < 2,
            pinned: i == 0,
            chip_median_micro_usd_day: net_allowed.then_some(if worst {
                999_999_990_000
            } else {
                1_850_000
            }),
        })
        .collect();
    let hw = Some(DarkbloomHardwareData {
        chip: if worst {
            format!("Apple M4 Ultra · {WORST_NAME}")
        } else {
            "Apple M4 Max".into()
        },
        model: "Mac Studio".into(),
        gpu_cores: Some(40),
        gpu_max_mhz: Some(1_578),
        total_gb: Some(128.0),
        peak_bandwidth_gbps: Some(546.0),
        ane_present: true,
        gpu_utilization: Some(if worst { 1.0 } else { 0.42 }),
        gpu_provider_share: Some(0.38),
        gpu_memory_in_use_gb: Some(18.4),
        gpu_power_w: Some(26.5),
        gpu_frequency_mhz: Some(1_398.0),
        dram_bandwidth_gbps: Some(284.0),
        mem_used_gb: Some(41.2),
        mem_wired_gb: Some(22.0),
        mem_pressure: Some("normal".into()),
        cpu_avg_load: Some(0.18),
        cpu_core_count: 16,
        ane_active: Some(0.05),
        ane_power_w: Some(0.4),
        thermal_state: Some(if worst {
            "serious".into()
        } else {
            "nominal".into()
        }),
        provider_running: true,
    });
    let cooling = Some(DarkbloomCoolingData {
        supported: true,
        mode: "auto".into(),
        enabled: Some(false),
        temperature_c: Some(if worst { 94.5 } else { 54.0 }),
        fans: vec![DarkbloomFan {
            name: "Main Fan".into(),
            rpm: if worst { 5_400.0 } else { 1_350.0 },
            max_rpm: Some(5_600.0),
        }],
        error: None,
    });
    let earnings = net_allowed.then(|| DarkbloomEarningsData {
        window: window.wire().into(),
        linked: true,
        balance_micro_usd: Some(if worst { 999_999_990_000 } else { 12_450_000 }),
        week_micro_usd: Some(4_250_000),
        lifetime_micro_usd: Some(48_900_000),
        local_day_micro_usd: Some(1_150_000),
        settled_records: Some(if worst { 1_234_567 } else { 84 }),
        cloud_error: None,
        machines: vec![DarkbloomFleetMachine {
            name: if worst {
                WORST_NAME.into()
            } else {
                "Studio Mac".into()
            },
            chip: Some("Apple M4 Max".into()),
            status: Some("online".into()),
            model_count: 1,
            day_micro_usd: Some(1_150_000),
            lifetime_micro_usd: Some(48_900_000),
            requests_24h: Some(39),
        }],
        insight_total_micro_usd: 4_250_000,
        insight_jobs: 84,
        insight_prompt_tokens: 920_000,
        insight_completion_tokens: 420_000,
        insight_days: vec![DarkbloomInsightDay {
            date: "2026-12-16".into(),
            total_micro_usd: 1_150_000,
            jobs: 19,
            prompt_tokens: 210_000,
            completion_tokens: 95_000,
        }],
        has_insights: true,
        recent_requests: vec![DarkbloomRequestRecord {
            model: "qwen3-8b".into(),
            outcome: "settled".into(),
            input_tokens: 1_240,
            output_tokens: 480,
            duration_ms: Some(1_420),
            earnings_micro_usd: Some(4_200),
        }],
        has_request_history: true,
    });
    (status, models, hw, cooling, earnings)
}

async fn recv_sync_channel<T>(rx: Receiver<T>, cx: &mut AsyncApp) -> Option<T> {
    loop {
        match rx.try_recv() {
            Ok(out) => return Some(out),
            Err(TryRecvError::Disconnected) => return None,
            Err(TryRecvError::Empty) => {
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;
            }
        }
    }
}

impl WorkWorkbenchView {
    pub(crate) fn detect_foreground_local_ai_preemption(&self) -> Option<ForegroundPreemption> {
        let ws = self.service.workspace_agent_snapshot();
        let routes = self.service.workspace_route_catalog();
        if let Some(thread) = &ws.active_thread
            && thread.run_state.is_active()
        {
            let is_cloud = thread.locked_route.as_ref().is_some_and(|r| r.is_cloud)
                || routes
                    .iter()
                    .any(|r| r.route_id == thread.selected_route_id && r.is_cloud);
            if !is_cloud {
                return Some(ForegroundPreemption {
                    source: "Foreground Local Chat".into(),
                    detail: format!("{} ({})", thread.selected_model, thread.run_state.label()),
                });
            }
        }
        if let Some(running_model) = ws.local_models.iter().find(|m| m.running) {
            let mem_note = if running_model.total_bytes > 0 {
                format_bytes(running_model.total_bytes)
            } else {
                "active runtime".into()
            };
            return Some(ForegroundPreemption {
                source: "Local AI Runtime".into(),
                detail: format!(
                    "{} resident in unified memory ({mem_note})",
                    running_model.display_name
                ),
            });
        }
        if let Some(prover) = self.service.active_prover_lease() {
            let drain = if prover.stop_pending {
                ", draining"
            } else {
                ""
            };
            return Some(ForegroundPreemption {
                source: "MemoryGovernor Prover Lease".into(),
                detail: format!(
                    "Prover job {} (lease #{}{drain})",
                    prover.job_id, prover.lease_id
                ),
            });
        }
        if let Some(bench) = &self.darkbloom.active_local_benchmark {
            return Some(ForegroundPreemption {
                source: "Local → Models Benchmark".into(),
                detail: bench.clone(),
            });
        }
        None
    }

    pub(crate) fn live_darkbloom_lease_state(&self) -> DarkbloomLeaseState {
        let preemption = self.detect_foreground_local_ai_preemption();
        evaluate_darkbloom_lease(
            self.darkbloom.status.as_ref(),
            self.darkbloom.connection_error.as_ref(),
            self.darkbloom.stale_reason.as_deref(),
            self.darkbloom.had_previous_snapshot,
            preemption.as_ref(),
        )
    }

    pub(crate) fn maybe_auto_refresh_darkbloom(
        &mut self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) {
        if !self.is_visible
            || self.active_tab != WorkTabId::Darkbloom
            || self.break_ui_mode != BreakUiMode::Normal
            || !is_apple_silicon_host(self.service.platform_capabilities())
            || sess.locked
            || sess.offline_session_enforced
            || !self.darkbloom.needs_auto_refresh
            || self.darkbloom.busy
        {
            return;
        }
        if sess.security_profile == SecurityProfile::PrivateCloud {
            self.refresh_darkbloom_state(cx);
        }
    }

    pub(crate) fn maybe_auto_refresh_darkbloom_from_session(&mut self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        self.maybe_auto_refresh_darkbloom(&sess, cx);
    }

    fn darkbloom_dirs(&self) -> Option<(PathBuf, PathBuf)> {
        let data_dir = self.data_dir()?;
        let home_dir = self.user_home_dir(&data_dir);
        Some((data_dir, home_dir))
    }

    pub(crate) fn refresh_darkbloom_state(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible || self.break_ui_mode != BreakUiMode::Normal {
            return;
        }
        if !is_apple_silicon_host(self.service.platform_capabilities()) {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            self.darkbloom.cancel_in_flight();
            self.darkbloom.stale_reason =
                Some("Session locked — unlock Cloak before probing local Darkbloom.".into());
            self.fail(
                "Unlock Cloak before inspecting local Darkbloom service.",
                cx,
            );
            return;
        }
        let Some((data_dir, home_dir)) = self.darkbloom_dirs() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = AppSession::from_snapshot(&snap);
        let ctx = self.darkbloom_mcp_ctx(&sess);
        self.spawn_darkbloom_probe(snap, data_dir, home_dir, ctx, cx);
    }

    pub(crate) fn spawn_darkbloom_probe(
        &mut self,
        snap: ServiceSnapshot,
        data_dir: PathBuf,
        home_dir: PathBuf,
        ctx: DomainMcpCallContext,
        cx: &mut Context<Self>,
    ) {
        let req_gen = self.darkbloom.cancel_in_flight();
        self.darkbloom.busy = true;
        self.darkbloom.needs_auto_refresh = false;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let window = self.darkbloom.insights_window;
        let (captured_epoch, captured_gen, captured_profile, captured_offline) = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
            snap.offline_session_enforced,
        );
        let (tx, rx) = sync_channel::<DarkbloomFetchOutcome>(1);
        let join = self
            .service
            .runtime_bridge()
            .handle()
            .spawn_blocking(move || {
                let outcome = fetch_darkbloom_snapshot_blocking(
                    &data_dir,
                    &home_dir,
                    &ctx,
                    window,
                    &cancel_worker,
                );
                let _ = tx.send(outcome);
            });
        self.darkbloom.in_flight_cancel = Some(cancel);
        self.darkbloom.in_flight_abort = Some(Box::new(move || join.abort()));

        let poll_task = cx.spawn(async move |weak, cx| {
            let outcome = recv_sync_channel(rx, cx).await;
            let _ = weak.update(cx, |this, cx| {
                if this.darkbloom.fetch_gen != req_gen {
                    return;
                }
                this.darkbloom.busy = false;
                this.darkbloom.in_flight_cancel = None;
                this.darkbloom.in_flight_abort = None;
                this.darkbloom.in_flight_task = None;
                if !this.is_visible
                    || this.active_tab != WorkTabId::Darkbloom
                    || this.break_ui_mode != BreakUiMode::Normal
                {
                    cx.notify();
                    return;
                }
                let Some(outcome) = outcome else {
                    this.darkbloom.clear_cached_telemetry();
                    this.darkbloom.stale_reason =
                        Some("Loopback probe stopped before returning a result.".into());
                    this.sync_tab_rows(WorkTabId::Darkbloom);
                    cx.notify();
                    return;
                };
                let Ok(live) = this.service.snapshot() else {
                    cx.notify();
                    return;
                };
                if live.locked
                    || live.policy_epoch != captured_epoch
                    || live.service_generation != captured_gen
                    || live.security_profile != captured_profile
                    || live.offline_session_enforced != captured_offline
                {
                    cx.notify();
                    return;
                }
                this.darkbloom.apply_outcome(outcome);
                this.sync_tab_rows(WorkTabId::Darkbloom);
                cx.notify();
            });
        });
        self.darkbloom.in_flight_task = Some(poll_task);
        cx.notify();
    }

    pub(crate) fn run_darkbloom_dry_run_switch(
        &mut self,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        if !self.is_visible
            || self.active_tab != WorkTabId::Darkbloom
            || self.break_ui_mode != BreakUiMode::Normal
            || !is_apple_silicon_host(self.service.platform_capabilities())
        {
            return;
        }
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            return self.fail(
                "Unlock Cloak before validating a Darkbloom model switch.",
                cx,
            );
        }
        let Some((data_dir, home_dir)) = self.darkbloom_dirs() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let sess = AppSession::from_snapshot(&snap);
        let ctx = self.darkbloom_mcp_ctx(&sess);
        self.spawn_darkbloom_dry_run_switch(snap, data_dir, home_dir, ctx, model_id, cx);
    }

    pub(crate) fn spawn_darkbloom_dry_run_switch(
        &mut self,
        snap: ServiceSnapshot,
        data_dir: PathBuf,
        home_dir: PathBuf,
        ctx: DomainMcpCallContext,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        let dry_gen = self.darkbloom.cancel_dry_run();
        self.darkbloom.dry_run_busy = true;
        let (captured_epoch, captured_gen, captured_profile, captured_offline) = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
            snap.offline_session_enforced,
        );
        let (tx, rx) = sync_channel::<Result<String, String>>(1);
        let join = self
            .service
            .runtime_bridge()
            .handle()
            .spawn_blocking(move || {
                let res = dispatch_darkbloom_mcp_tool(
                    &data_dir,
                    &home_dir,
                    "cloak_darkbloom_switch_model",
                    &serde_json::json!({ "model": model_id, "dryRun": true }),
                    &ctx,
                )
                .map(|val| {
                    let dl = val
                        .get("downloaded")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    format!(
                        "Dry-run validated for {model_id}: {} (zero daemon mutation performed).",
                        pick(dl, "downloaded & ready to hot-swap", "not downloaded yet")
                    )
                })
                .map_err(|(_, _, msg)| redact_diagnostic_text(&msg));
                let _ = tx.send(res);
            });
        self.darkbloom.dry_run_abort = Some(Box::new(move || join.abort()));
        let dry_task = cx.spawn(async move |weak, cx| {
            let res = recv_sync_channel(rx, cx).await;
            let _ = weak.update(cx, |this, cx| {
                if this.darkbloom.dry_run_gen != dry_gen {
                    return;
                }
                this.darkbloom.dry_run_busy = false;
                this.darkbloom.dry_run_abort = None;
                this.darkbloom.dry_run_task = None;
                if !this.is_visible
                    || this.active_tab != WorkTabId::Darkbloom
                    || this.break_ui_mode != BreakUiMode::Normal
                {
                    cx.notify();
                    return;
                }
                let Some(res) = res else {
                    this.darkbloom.dry_run_note =
                        Some("Dry-run check stopped before returning a result.".into());
                    cx.notify();
                    return;
                };
                let Ok(live) = this.service.snapshot() else {
                    cx.notify();
                    return;
                };
                if live.locked
                    || live.policy_epoch != captured_epoch
                    || live.service_generation != captured_gen
                    || live.security_profile != captured_profile
                    || live.offline_session_enforced != captured_offline
                {
                    cx.notify();
                    return;
                }
                match res {
                    Ok(msg) => {
                        this.darkbloom.dry_run_note = Some(msg.clone());
                        this.status_notice = Some(msg);
                        this.error_notice = None;
                    }
                    Err(err) => {
                        this.darkbloom.dry_run_note = Some(format!("Dry-run check failed: {err}"));
                        this.error_notice = Some(err);
                    }
                }
                cx.notify();
            });
        });
        self.darkbloom.dry_run_task = Some(dry_task);
        cx.notify();
    }

    pub(crate) fn open_private_funds_sphere(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| {
                w.select_sphere(CloakSphere::PrivateFunds, window, cx)
            });
        }
    }

    pub(crate) fn open_local_models_from_darkbloom(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |w, cx| {
                w.open_local_models_with_return(
                    "Work → Darkbloom",
                    "cloak://work/darkbloom",
                    window,
                    cx,
                );
            });
        }
    }

    pub(crate) fn request_darkbloom_external_url(
        &mut self,
        url: &'static str,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) {
        if sess.locked {
            self.darkbloom.pending_external_url = None;
            return self.fail("Unlock Cloak before opening external links.", cx);
        }
        if sess.offline_session_enforced || sess.security_profile == SecurityProfile::LocalOnly {
            self.darkbloom.pending_external_url = None;
            return self.fail(
                format!(
                    "External browser links are blocked under {}. Copy {url} or switch to Cloud allowed in Settings.",
                    if sess.offline_session_enforced {
                        "Offline Session"
                    } else {
                        "Local only"
                    }
                ),
                cx,
            );
        }
        self.darkbloom.pending_external_url = Some(url.to_owned());
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn confirm_darkbloom_external_url(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.darkbloom.pending_external_url.take() else {
            return;
        };
        let Ok(live) = self.service.snapshot() else {
            return self.fail(
                "Could not verify live security posture before opening link.",
                cx,
            );
        };
        if live.locked
            || live.offline_session_enforced
            || live.security_profile == SecurityProfile::LocalOnly
        {
            return self.fail(
                "Blocked: privacy posture changed before opening external link.",
                cx,
            );
        }
        if !cfg!(test) && !self.service.is_fixture_mode() {
            cx.open_url(&url);
        }
        self.status_notice = Some(format!("Opened external link: {url}"));
        self.error_notice = None;
        cx.notify();
    }

    pub(crate) fn render_darkbloom_panel(
        &self,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_darkbloom_for_caps(sess, self.service.platform_capabilities(), cx)
    }

    pub(crate) fn render_darkbloom_for_caps(
        &self,
        sess: &AppSession,
        caps: PlatformCapabilities,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !is_apple_silicon_host(caps) {
            return self.render_darkbloom_non_host(sess, caps, cx);
        }
        self.render_darkbloom_macos_host(sess, cx)
    }

    fn render_darkbloom_non_host(
        &self,
        sess: &AppSession,
        caps: PlatformCapabilities,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let platform = platform_friendly_label(caps);
        let docs_allowed = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly;
        let docs_block_note = if sess.locked {
            "Unlock Cloak to open or copy external documentation links."
        } else if sess.offline_session_enforced {
            "Offline Session blocks external browser links. Turn off Offline Session in Settings to open darkbloom.dev."
        } else if sess.security_profile == SecurityProfile::LocalOnly {
            "Local only mode blocks external browser links. Switch to Cloud allowed in Settings to open darkbloom.dev."
        } else {
            "Opens https://darkbloom.dev in your default browser after confirmation."
        };
        let sess_link = sess.clone();
        let mut root = col()
            .child(section_header(
                "Darkbloom Idle Earn",
                Some("Apple Silicon Mac only".into()),
                cx,
            ))
            .child(notice_banner(
                NoticeTone::InfoBlue,
                format!("Running on {platform}"),
                Some(
                    "Darkbloom Earn host serving requires an Apple Silicon Mac inside Regents Cloak for macOS. \
                     Switch to Taskmarket for supervised local tasks on this computer."
                        .into(),
                ),
                cx,
            ))
            .when(!docs_allowed, |c| {
                c.child(self.render_privacy_pause_banner(sess, cx))
            })
            .child(grouped_rows(
                "darkbloom-nonhost-actions",
                [
                    adaptive_row(
                        "Available Work & Funds Actions",
                        Some(docs_block_note.into()),
                        wrap_bar()
                            .child(act_btn(
                                "darkbloom-nonhost-open-taskmarket",
                                "Open Taskmarket",
                                Btn::Primary,
                                cx.listener(|this, _, window, cx| {
                                    this.select_tab(WorkTabId::Taskmarket, window, cx)
                                }),
                            ))
                            .child(act_btn(
                                "darkbloom-nonhost-open-private-funds",
                                "Open Private Funds",
                                Btn::Ghost,
                                cx.listener(|this, _, window, cx| {
                                    this.open_private_funds_sphere(window, cx)
                                }),
                            ))
                            .child(btn(
                                "darkbloom-nonhost-docs-link",
                                "Learn about Darkbloom",
                                Btn::Ghost,
                                !docs_allowed,
                                cx.listener(move |this, _, _, cx| {
                                    this.request_darkbloom_external_url(
                                        DARKBLOOM_DOCS_URL,
                                        &sess_link,
                                        cx,
                                    );
                                }),
                            ))
                            .child(btn(
                                "darkbloom-nonhost-copy-docs",
                                "Copy Link",
                                Btn::Ghost,
                                sess.locked,
                                cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        DARKBLOOM_DOCS_URL.into(),
                                    ));
                                    this.status_notice =
                                        Some(format!("Copied {DARKBLOOM_DOCS_URL} to clipboard."));
                                    cx.notify();
                                }),
                            )),
                        cx,
                    )
                    .into_any_element(),
                    kv_sub(
                        "Host Platform",
                        "Local Darkbloom serving & Apple Silicon hardware telemetry are unavailable on this OS/architecture.",
                        format!("{}/{}", caps.os, caps.arch),
                        cx,
                    ),
                ],
                cx,
            ));
        if let Some(pending_url) = &self.darkbloom.pending_external_url {
            root = root.child(self.render_external_confirm_banner(pending_url, sess, cx));
        }
        root.child(self.render_networks_section(false, cx))
            .into_any_element()
    }

    fn render_darkbloom_macos_host(&self, sess: &AppSession, cx: &mut Context<Self>) -> AnyElement {
        let net_allowed = self.is_network_allowed(sess);
        let preview_bundle = (self.break_ui_mode != BreakUiMode::Normal).then(|| {
            build_break_ui_darkbloom_preview(
                self.break_ui_mode,
                net_allowed,
                self.darkbloom.insights_window,
            )
        });
        let live_ok = self.break_ui_mode != BreakUiMode::Normal
            || (self.darkbloom.stale_reason.is_none() && self.darkbloom.connection_error.is_none());
        let status_ref = preview_bundle
            .as_ref()
            .map(|b| &b.0)
            .or_else(|| live_ok.then_some(self.darkbloom.status.as_ref()).flatten());
        let models_slice: &[DarkbloomModelEntry] = preview_bundle.as_ref().map_or_else(
            || {
                if live_ok {
                    self.darkbloom.models.as_slice()
                } else {
                    &[]
                }
            },
            |b| b.1.as_slice(),
        );
        let hardware_ref = preview_bundle
            .as_ref()
            .and_then(|b| b.2.as_ref())
            .or_else(|| {
                live_ok
                    .then_some(self.darkbloom.hardware.as_ref())
                    .flatten()
            });
        let cooling_ref = preview_bundle
            .as_ref()
            .and_then(|b| b.3.as_ref())
            .or_else(|| live_ok.then_some(self.darkbloom.cooling.as_ref()).flatten());
        let earnings_ref = preview_bundle
            .as_ref()
            .and_then(|b| b.4.as_ref())
            .or_else(|| {
                live_ok
                    .then_some(self.darkbloom.earnings.as_ref())
                    .flatten()
            });
        let lease = if self.break_ui_mode != BreakUiMode::Normal {
            let preemption = self.detect_foreground_local_ai_preemption();
            evaluate_darkbloom_lease(status_ref, None, None, false, preemption.as_ref())
        } else {
            self.live_darkbloom_lease_state()
        };
        let (lease_label, lease_tone) = if self.break_ui_mode == BreakUiMode::Normal
            && self.darkbloom.busy
            && matches!(
                &lease,
                DarkbloomLeaseState::UnavailableNotRunning { code, .. } if code == "not_checked"
            ) {
            ("Checking local service…".into(), NoticeTone::InfoBlue)
        } else {
            lease.badge()
        };
        let weak_tab = cx.weak_entity();
        let updated_sub = match (self.darkbloom.busy, &self.darkbloom.last_updated_label) {
            (true, _) => "Checking local Darkbloom loopback control service…".into(),
            (false, Some(ts)) => {
                format!("Loopback 127.0.0.1 · Last checked {ts} · Read-only MCP inspection")
            }
            (false, None) => {
                "Loopback 127.0.0.1 control API via owner-only 0600 connection.json".into()
            }
        };

        let mut root = col();
        if is_dev_channel(self.service.is_fixture_mode()) {
            root = root.child(notice_banner(
                NoticeTone::SecurityOrange,
                "Cloak Dev shares your Mac's live Darkbloom service",
                Some(
                    "Starting, stopping, or switching models in a dev build changes your Mac's shared Darkbloom daemon."
                        .into(),
                ),
                cx,
            ));
        }
        if sess.locked || !net_allowed {
            root = root.child(self.render_privacy_pause_banner(sess, cx));
        }

        root = root
            .child(
                wrap_bar()
                    .justify_between()
                    .child(section_header(
                        "Darkbloom Earn · Apple Silicon",
                        Some(updated_sub.into()),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(status_pill(lease_label, lease_tone, cx))
                            .child(btn(
                                "darkbloom-refresh-btn",
                                pick(self.darkbloom.busy, "Checking…", "Refresh Local Service"),
                                Btn::Ghost,
                                sess.locked || self.darkbloom.busy,
                                cx.listener(|this, _, _, cx| this.refresh_darkbloom_state(cx)),
                            )),
                    ),
            )
            .child(choice_strip(
                "darkbloom-subtab",
                DarkbloomSubTab::ITEMS,
                self.darkbloom.active_sub_tab,
                move |tab, _, cx| {
                    let _ = weak_tab.update(cx, |this, cx| {
                        this.darkbloom.active_sub_tab = tab;
                        cx.notify();
                    });
                },
            ));

        if let Some(pending_url) = &self.darkbloom.pending_external_url {
            root = root.child(self.render_external_confirm_banner(pending_url, sess, cx));
        }

        let tab_body: AnyElement = match self.darkbloom.active_sub_tab {
            DarkbloomSubTab::Serve => {
                self.render_serve_tab(sess, status_ref, hardware_ref, &lease, net_allowed, cx)
            }
            DarkbloomSubTab::Models => {
                self.render_models_tab(sess, status_ref, models_slice, net_allowed, cx)
            }
            DarkbloomSubTab::Activity => {
                self.render_activity_tab(sess, status_ref, earnings_ref, net_allowed, cx)
            }
            DarkbloomSubTab::Hardware => {
                self.render_hardware_tab(sess, status_ref, hardware_ref, cooling_ref, &lease, cx)
            }
        };
        root.child(tab_body).into_any_element()
    }

    fn render_privacy_pause_banner(&self, sess: &AppSession, cx: &mut Context<Self>) -> Div {
        let (title, body) = if sess.locked {
            (
                "Session locked",
                "Unlock Cloak to inspect Darkbloom loopback status or cloud earnings.".to_owned(),
            )
        } else if sess.offline_session_enforced {
            (
                "Offline Session active",
                "Offline Session turns off Darkbloom Earn until turned off in Settings → General."
                    .to_owned(),
            )
        } else if sess.security_profile == SecurityProfile::LocalOnly {
            (
                "Local only pauses Darkbloom Earn",
                "Local only turns off Darkbloom Earn. Choose Cloud allowed in Settings → General to earn."
                    .to_owned(),
            )
        } else {
            (
                "Anonymous only pauses Darkbloom Earn",
                concat!(
                    "Anonymous only turns off Darkbloom Earn because Darkbloom uses a direct ",
                    "connection. Choose Cloud allowed in Settings → General to earn."
                )
                .to_owned(),
            )
        };
        v_flex().w_full().min_w_0().gap_1p5().child(
            wrap_bar()
                .px_3()
                .py_2()
                .justify_between()
                .rounded(px(10.))
                .bg(cx.theme().secondary)
                .border_1()
                .border_color(rgb(
                    NoticeTone::SecurityOrange.border_hex(cx.theme().is_dark())
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_xs().font_semibold().child(title))
                        .child(quiet_value(body, cx)),
                )
                .when(!sess.locked, |bar| {
                    bar.child(act_btn(
                        "darkbloom-pause-open-settings",
                        "Open Settings",
                        Btn::Primary,
                        cx.listener(|this, _, window, cx| this.open_global_settings(window, cx)),
                    ))
                }),
        )
    }

    fn render_external_confirm_banner(
        &self,
        url: &str,
        sess: &AppSession,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let url_copy = url.to_owned();
        let can_open = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly;
        wrap_bar()
            .id("darkbloom-external-confirm")
            .px_3()
            .py_2()
            .justify_between()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child("Confirm External Link"),
                    )
                    .child(quiet_value(end_truncate(url, 80), cx)),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(act_btn(
                        "darkbloom-ext-copy",
                        "Copy URL",
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                            this.darkbloom.pending_external_url = None;
                            this.status_notice = Some(format!("Copied {url_copy} to clipboard."));
                            cx.notify();
                        }),
                    ))
                    .child(btn(
                        "darkbloom-ext-open",
                        "Confirm Open",
                        Btn::Primary,
                        !can_open,
                        cx.listener(|this, _, _, cx| this.confirm_darkbloom_external_url(cx)),
                    ))
                    .child(act_btn(
                        "darkbloom-ext-cancel",
                        "Cancel",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.darkbloom.pending_external_url = None;
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_serve_tab(
        &self,
        sess: &AppSession,
        status: Option<&DarkbloomStatusData>,
        hardware: Option<&DarkbloomHardwareData>,
        lease: &DarkbloomLeaseState,
        net_allowed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let connected = status.is_some_and(|s| s.daemon_running);
        let mut out = col();
        out = out.child(self.render_action_guide(sess, status, lease, net_allowed, cx));
        if let Some(hw) = hardware {
            out = out.child(self.render_hardware_strip(hw, cx));
        }

        let daemon_summary = match status {
            Some(st) if st.daemon_running => {
                let ver = st.version.as_deref().unwrap_or("unknown");
                let pid = st
                    .pid
                    .map(|p| format!("PID {p}"))
                    .unwrap_or_else(|| "PID unknown".into());
                let inst = st
                    .instance
                    .as_deref()
                    .map(|i| format!(" · {}", end_truncate(i, 16)))
                    .unwrap_or_default();
                let acct = if st.linked {
                    st.provider_name
                        .as_deref()
                        .map(|n| format!("Linked ({})", end_truncate(n, 28)))
                        .unwrap_or_else(|| "Linked".into())
                } else {
                    "Not linked".into()
                };
                format!("{} · v{ver} · {pid}{inst} · {acct}", st.daemon_state)
            }
            Some(st) if st.installed => {
                "Installed locally, loopback control daemon is not running".into()
            }
            _ => "Not connected to local Darkbloom service".into(),
        };
        let autopilot_summary = match status {
            Some(st) if st.daemon_running => {
                if let Some(pair) = &st.pair_summary {
                    format!("Disabled in two-Mac cluster mode ({pair})")
                } else if st.autopilot.enabled {
                    let ph = if st.autopilot.paused {
                        "Paused"
                    } else {
                        st.autopilot.phase.as_deref().unwrap_or("Active")
                    };
                    format!(
                        "{ph} · {} in pool · {} pinned",
                        st.autopilot.selected_count, st.autopilot.pinned_count
                    )
                } else {
                    "Off (manual model selection)".into()
                }
            }
            _ => "Unavailable while daemon is offline".into(),
        };
        let mode_value = match lease {
            DarkbloomLeaseState::RunningServing { earning: true, .. } => "Earning",
            DarkbloomLeaseState::RunningServing { earning: false, .. } => "Local Only",
            DarkbloomLeaseState::PausedForLocalAi { .. } => "Paused (Local AI)",
            DarkbloomLeaseState::ConnectedIdle { .. } => "Stopped",
            DarkbloomLeaseState::UnavailableNotRunning { .. } => "Offline",
            DarkbloomLeaseState::StaleDisconnected { .. } => "Stale",
        };
        let mut rows = vec![
            kv_sub(
                "MemoryGovernor Lease",
                lease.summary_detail(),
                lease.badge().0,
                cx,
            ),
            kv_sub("Darkbloom Service", daemon_summary, mode_value, cx),
            kv_sub(
                "Serving Mode & Autopilot (Read-Only)",
                format!(
                    "{autopilot_summary}. Live serving starts and deposits are never triggered automatically."
                ),
                pick(connected, "Read-only", "Offline"),
                cx,
            ),
            adaptive_row(
                "Quick Navigation",
                Some(
                    "Inspect local weights, Apple Silicon telemetry, or adjust global privacy posture."
                        .into(),
                ),
                wrap_bar()
                    .child(act_btn(
                        "darkbloom-jump-models",
                        "Models",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.darkbloom.active_sub_tab = DarkbloomSubTab::Models;
                            cx.notify();
                        }),
                    ))
                    .child(act_btn(
                        "darkbloom-jump-hardware",
                        "Hardware",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.darkbloom.active_sub_tab = DarkbloomSubTab::Hardware;
                            cx.notify();
                        }),
                    ))
                    .child(act_btn(
                        "darkbloom-jump-local-models",
                        "Local → Models",
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| {
                            this.open_local_models_from_darkbloom(window, cx)
                        }),
                    ))
                    .child(act_btn(
                        "darkbloom-jump-settings",
                        "Settings",
                        Btn::Ghost,
                        cx.listener(|this, _, window, cx| this.open_global_settings(window, cx)),
                    )),
                cx,
            )
            .into_any_element(),
        ];
        if let Some(note) = &self.darkbloom.dry_run_note {
            rows.push(kv_sub("Last Dry-Run Check", note.clone(), "Dry run", cx));
        }
        out = out.child(grouped_rows("darkbloom-serve-group", rows, cx));
        if !connected {
            out = out.child(self.render_setup_remediation_section(sess, status, lease, cx));
        }
        out = out
            .child(self.render_limits_qos_section(status, lease, cx))
            .child(self.render_networks_section(true, cx));
        out.into_any_element()
    }

    fn render_action_guide(
        &self,
        sess: &AppSession,
        status: Option<&DarkbloomStatusData>,
        lease: &DarkbloomLeaseState,
        net_allowed: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (tone, title, detail, cta_label, cta_target) = if sess.locked {
            (
                NoticeTone::SecurityOrange,
                "Action guide · Unlock Cloak to inspect Darkbloom".to_owned(),
                "Cached Darkbloom telemetry is cleared while Cloak is locked.".to_owned(),
                None,
                "",
            )
        } else {
            match lease {
                DarkbloomLeaseState::StaleDisconnected { reason, .. } => (
                    NoticeTone::ErrorRed,
                    "Action guide · Re-check local Darkbloom service".to_owned(),
                    reason.clone(),
                    Some("Refresh Local Service"),
                    "refresh",
                ),
                DarkbloomLeaseState::PausedForLocalAi {
                    foreground_workload,
                    ..
                } => (
                    NoticeTone::SecurityOrange,
                    "Paused for foreground Chat / Local AI".to_owned(),
                    format!(
                        "{foreground_workload} holds MemoryGovernor priority. Darkbloom yields automatically while local AI runs."
                    ),
                    Some("Open Local → Models"),
                    "local_models",
                ),
                DarkbloomLeaseState::RunningServing { earning, .. } => (
                    NoticeTone::LiveGreen,
                    if *earning {
                        "Darkbloom is earning on this Mac".to_owned()
                    } else {
                        "Darkbloom is serving locally on this Mac".to_owned()
                    },
                    status
                        .map(|s| s.funding_note.clone())
                        .unwrap_or_else(|| DARKBLOOM_FUNDING_NOTE.into()),
                    Some("Open Activity"),
                    "activity",
                ),
                DarkbloomLeaseState::ConnectedIdle { .. } => {
                    if let Some(blocker) = status.and_then(|s| s.blockers.first()) {
                        let target = match blocker.code.as_str() {
                            "policy_blocked" => "settings",
                            "no_fitting_model" => "hardware",
                            "needs_model" => "models",
                            _ => "models",
                        };
                        (
                            NoticeTone::InfoBlue,
                            format!("Next step · {}", end_truncate(&blocker.title, 48)),
                            blocker.detail.clone(),
                            Some("Inspect"),
                            target,
                        )
                    } else if let Some(step) = status.and_then(|s| s.next_steps.first()) {
                        let target = match step.action.as_str() {
                            "open_security_settings" => "settings",
                            "open_hardware_limits" => "hardware",
                            "download_model" => "models",
                            _ => "models",
                        };
                        (
                            NoticeTone::InfoBlue,
                            format!("Next step · {}", step.ui_path),
                            step.detail.clone(),
                            Some("Inspect Models"),
                            target,
                        )
                    } else {
                        (
                            NoticeTone::InfoBlue,
                            "Darkbloom connected and ready".to_owned(),
                            DARKBLOOM_FUNDING_NOTE.into(),
                            Some("Open Models"),
                            "models",
                        )
                    }
                }
                DarkbloomLeaseState::UnavailableNotRunning {
                    installed,
                    code,
                    detail,
                } => match code.as_str() {
                    "not_checked" => (
                        NoticeTone::InfoBlue,
                        if self.darkbloom.busy {
                            "Checking local Darkbloom control service…".to_owned()
                        } else {
                            "Next step · Check local Darkbloom service".to_owned()
                        },
                        detail.clone(),
                        Some("Refresh Local Service"),
                        "refresh",
                    ),
                    "darkbloom_connection_unsafe" | "darkbloom_connection_invalid" => (
                        NoticeTone::SecurityOrange,
                        "Next step · Repair ~/.darkbloom/desktop/connection.json".to_owned(),
                        detail.clone(),
                        Some("Check Again"),
                        "refresh",
                    ),
                    _ => (
                        NoticeTone::Neutral,
                        if *installed {
                            "Next step · Start local Darkbloom control service".to_owned()
                        } else {
                            "Next step · Install verified Darkbloom runtime".to_owned()
                        },
                        if !net_allowed && !*installed {
                            "Install Apple-signed Darkbloom (team SLDQ2GJ6TL) or enable Cloud allowed in Settings.".into()
                        } else {
                            detail.clone()
                        },
                        Some("Check Again"),
                        "refresh",
                    ),
                },
            }
        };
        let cta_disabled = cta_target == "refresh" && (sess.locked || self.darkbloom.busy);
        wrap_bar()
            .id("darkbloom-action-guide")
            .px_3()
            .py_2()
            .justify_between()
            .rounded(px(10.))
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(rgb(tone.border_hex(cx.theme().is_dark())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(div().text_xs().font_semibold().child(title))
                    .child(quiet_value(detail, cx)),
            )
            .when_some(cta_label, |bar, label| {
                bar.child(btn(
                    "darkbloom-action-guide-cta",
                    label,
                    Btn::Primary,
                    cta_disabled,
                    cx.listener(move |this, _, window, cx| match cta_target {
                        "settings" => this.open_global_settings(window, cx),
                        "models" => {
                            this.darkbloom.active_sub_tab = DarkbloomSubTab::Models;
                            cx.notify();
                        }
                        "hardware" => {
                            this.darkbloom.active_sub_tab = DarkbloomSubTab::Hardware;
                            cx.notify();
                        }
                        "activity" => {
                            this.darkbloom.active_sub_tab = DarkbloomSubTab::Activity;
                            cx.notify();
                        }
                        "local_models" => this.open_local_models_from_darkbloom(window, cx),
                        _ => this.refresh_darkbloom_state(cx),
                    }),
                ))
            })
    }

    fn render_hardware_strip(&self, hw: &DarkbloomHardwareData, cx: &App) -> Stateful<Div> {
        let gpu_pct = hw
            .gpu_utilization
            .map(|u| format!("{}%", ratio_to_pct(u)))
            .unwrap_or_else(|| "—".into());
        let gpu_sub = match (hw.gpu_provider_share, hw.gpu_memory_in_use_gb) {
            (Some(s), Some(gb)) => format!("Darkbloom {}% · {gb:.1} GB", ratio_to_pct(s)),
            (Some(s), None) => format!("Darkbloom {}%", ratio_to_pct(s)),
            (None, Some(gb)) => format!("{gb:.1} GB GPU"),
            (None, None) => pick(hw.provider_running, "Active", "Idle").into(),
        };
        let power_val = hw
            .gpu_power_w
            .map(|w| format!("{w:.1} W"))
            .unwrap_or_else(|| "—".into());
        let clock_sub = match (hw.gpu_frequency_mhz, hw.gpu_max_mhz) {
            (Some(cur), Some(max)) => format!("{cur:.0} / {max} MHz"),
            (Some(cur), None) => format!("{cur:.0} MHz"),
            _ => "Clock pending".into(),
        };
        let bw_val = hw
            .dram_bandwidth_gbps
            .map(|b| format!("{b:.1} GB/s"))
            .unwrap_or_else(|| "—".into());
        let mem_sub = match (hw.mem_used_gb, hw.mem_wired_gb) {
            (Some(u), Some(w)) => format!("{u:.1} GB used · {w:.1} wired"),
            (Some(u), None) => format!("{u:.1} GB used"),
            _ => "Unified memory".into(),
        };
        let cpu_val = hw
            .cpu_avg_load
            .map(|c| format!("{}%", ratio_to_pct(c)))
            .unwrap_or_else(|| "—".into());
        let ane_sub = if let Some(w) = hw.ane_power_w {
            format!("{} cores · ANE {w:.1} W", hw.cpu_core_count)
        } else if let Some(a) = hw.ane_active {
            format!("{} cores · ANE {}%", hw.cpu_core_count, ratio_to_pct(a))
        } else {
            format!(
                "{} cores · {}",
                hw.cpu_core_count,
                pick(hw.ane_present, "ANE idle", "No ANE")
            )
        };
        let mut spec_parts = Vec::new();
        if !hw.model.is_empty() {
            spec_parts.push(end_truncate(&hw.model, 24));
        }
        if let Some(cores) = hw.gpu_cores.filter(|c| *c > 0) {
            spec_parts.push(format!("{cores}-core GPU"));
        }
        if let Some(gb) = hw.total_gb.filter(|g| *g > 0.0) {
            spec_parts.push(format!("{gb:.0} GB unified"));
        }
        if let Some(bw) = hw.peak_bandwidth_gbps.filter(|b| *b > 0.0) {
            spec_parts.push(format!("{bw:.0} GB/s peak"));
        }
        let spec_prefix = if spec_parts.is_empty() {
            String::new()
        } else {
            format!("{} · ", spec_parts.join(" · "))
        };
        v_flex()
            .id("darkbloom-hw-strip")
            .w_full()
            .min_w_0()
            .gap_1p5()
            .child(section_header(
                end_truncate(&hw.chip, 56),
                Some(
                    format!(
                        "{spec_prefix}Thermal: {} · RAM: {} · Loopback counters only",
                        hw.thermal_state.as_deref().unwrap_or("unknown"),
                        hw.mem_pressure.as_deref().unwrap_or("unknown")
                    )
                    .into(),
                ),
                cx,
            ))
            .child(metrics_rows(
                [
                    ("GPU", gpu_pct, gpu_sub),
                    ("Power & Clock", power_val, clock_sub),
                    ("DRAM Bandwidth", bw_val, mem_sub),
                    ("CPU & ANE", cpu_val, ane_sub),
                ],
                cx,
            ))
    }

    fn render_setup_remediation_section(
        &self,
        sess: &AppSession,
        status: Option<&DarkbloomStatusData>,
        lease: &DarkbloomLeaseState,
        cx: &mut Context<Self>,
    ) -> Div {
        let installed = status.is_some_and(|s| s.installed);
        let docs_allowed = !sess.locked
            && !sess.offline_session_enforced
            && sess.security_profile != SecurityProfile::LocalOnly;
        let sess_c = sess.clone();
        let state_badge = match lease {
            DarkbloomLeaseState::StaleDisconnected { .. } => "Stale / Disconnected",
            DarkbloomLeaseState::UnavailableNotRunning { code, .. }
                if code == "not_checked" && self.darkbloom.busy =>
            {
                "Checking…"
            }
            DarkbloomLeaseState::UnavailableNotRunning { code, .. } if code == "not_checked" => {
                "Not checked yet"
            }
            DarkbloomLeaseState::UnavailableNotRunning { code, .. }
                if matches!(
                    code.as_str(),
                    "darkbloom_connection_unsafe" | "darkbloom_connection_invalid"
                ) =>
            {
                "Connection rejected"
            }
            _ if installed => "Not connected",
            _ => "Not installed",
        };
        col()
            .child(section_header(
                "Setup & Remediation Guide",
                Some(
                    "Cloak verifies SHA-256 checksums, Apple Developer ID SLDQ2GJ6TL, and 0600 non-symlink connection.json."
                        .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "darkbloom-setup-group",
                [
                    kv_sub(
                        "Local Runtime Status",
                        lease.summary_detail(),
                        state_badge,
                        cx,
                    ),
                    kv_sub(
                        "Connect Locally",
                        "Launch Apple-signed Darkbloom.app or run `darkbloom desktop ensure` in Terminal, then click Check Again.",
                        "Zero remote scripts",
                        cx,
                    ),
                    adaptive_row(
                        "Signed Runtime Download & Check",
                        Some(
                            "Official Apple-signed bundle at https://darkbloom.dev (no live mutations run automatically)."
                                .into(),
                        ),
                        wrap_bar()
                            .child(btn(
                                "darkbloom-setup-check-again",
                                "Check Again",
                                Btn::Primary,
                                sess.locked || self.darkbloom.busy,
                                cx.listener(|this, _, _, cx| this.refresh_darkbloom_state(cx)),
                            ))
                            .child(btn(
                                "darkbloom-setup-docs",
                                "Open darkbloom.dev",
                                Btn::Ghost,
                                !docs_allowed,
                                cx.listener(move |this, _, _, cx| {
                                    this.request_darkbloom_external_url(
                                        DARKBLOOM_DOCS_URL,
                                        &sess_c,
                                        cx,
                                    );
                                }),
                            )),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
    }

    fn render_limits_qos_section(
        &self,
        status: Option<&DarkbloomStatusData>,
        lease: &DarkbloomLeaseState,
        cx: &App,
    ) -> Div {
        let ram_text = match (
            status.and_then(|s| s.active_ram_gb),
            status
                .and_then(|s| s.pin_budget_gb)
                .or(self.darkbloom.pin_budget_gb),
            status.and_then(|s| s.total_ram_gb),
        ) {
            (Some(a), Some(p), Some(t)) => {
                format!("{a:.1} GB active / {p:.0} GB cap ({t:.0} GB Mac)")
            }
            (None, Some(p), Some(t)) => format!("Up to {p:.0} GB cap ({t:.0} GB Mac)"),
            (None, Some(p), None) => format!("Up to {p:.0} GB Darkbloom pin budget"),
            _ => "Configured via Darkbloom idle RAM cap; foreground Local Chat takes priority."
                .into(),
        };
        col()
            .child(section_header(
                "Resource Limits & Auto-Pause QoS",
                Some(
                    "MemoryGovernor enforces Foreground Local Chat > Explicit Compute > Background Serving."
                        .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "darkbloom-limits-qos",
                [
                    kv_sub("Unified Memory Cap", ram_text, lease.badge().0, cx),
                    kv_sub(
                        "In-Use & Foreground Yield",
                        "By default, network serving pauses while you use your Mac or when Local Chat / Benchmarks run.",
                        "Auto-yield",
                        cx,
                    ),
                    kv_sub(
                        "Auto-Pause Guardrails",
                        "Pauses network serving on battery or Low Power Mode, under high thermal state, or during quiet hours.",
                        "Battery · Thermal · Quiet",
                        cx,
                    ),
                ],
                cx,
            ))
    }

    fn render_networks_section(&self, mac_host: bool, cx: &mut Context<Self>) -> Div {
        col()
            .child(section_header(
                "Serving Networks",
                Some("Read-only network catalog — no automatic deposits or serving starts.".into()),
                cx,
            ))
            .child(grouped_rows(
                "darkbloom-networks-group",
                [
                    kv_sub(
                        "Darkbloom · Account balance (console.darkbloom.dev)",
                        "Serves models from an Apple Silicon Mac while idle. Your own apps come first.",
                        pick(mac_host, "Active", "macOS Apple Silicon"),
                        cx,
                    ),
                    action_row(
                        "Antseed · USDC on Base · ANTS",
                        "Peer-to-peer market for AI inference available across macOS, Windows, and Linux.",
                        ("darkbloom-open-antseed", "Open Antseed", Btn::Ghost, false),
                        cx.listener(|this, _, window, cx| {
                            this.select_tab(WorkTabId::Antseed, window, cx)
                        }),
                        cx,
                    ),
                    kv_sub(
                        "Gonka · Network rewards (DePIN)",
                        "Shared AI compute network. Support for Macs is early.",
                        "Researching",
                        cx,
                    ),
                ],
                cx,
            ))
    }

    fn render_models_tab(
        &self,
        sess: &AppSession,
        status: Option<&DarkbloomStatusData>,
        models: &[DarkbloomModelEntry],
        net_allowed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let connected = status.is_some_and(|s| s.daemon_running);
        let weak_f = cx.weak_entity();
        let mut out = col();

        let ap_row = match status {
            Some(st) if st.daemon_running => {
                if let Some(pair) = &st.pair_summary {
                    kv_sub(
                        "Model Autopilot",
                        format!("Paused while two-Mac cluster mode is active ({pair})."),
                        "Cluster active",
                        cx,
                    )
                } else if st.autopilot.enabled {
                    kv_sub(
                        "Model Autopilot",
                        format!(
                            "{} in pool · {} pinned · Phase: {}",
                            human_plural(st.autopilot.selected_count, "model", "models"),
                            st.autopilot.pinned_count,
                            if st.autopilot.paused {
                                "Paused"
                            } else {
                                st.autopilot.phase.as_deref().unwrap_or("Active")
                            }
                        ),
                        pick(st.autopilot.paused, "Paused", "Active"),
                        cx,
                    )
                } else {
                    kv_sub(
                        "Model Autopilot",
                        "Off — rotates automatically across highest-demand models once enabled in Darkbloom.",
                        "Off",
                        cx,
                    )
                }
            }
            _ => kv_sub(
                "Model Autopilot",
                "Connect local Darkbloom service to inspect Autopilot enrollment.",
                "Offline",
                cx,
            ),
        };
        out = out.child(grouped_rows("darkbloom-models-autopilot", [ap_row], cx));

        let cap_note = self
            .darkbloom
            .pin_budget_gb
            .or_else(|| status.and_then(|s| s.pin_budget_gb))
            .map(|gb| format!("Pin budget: {gb:.0} GB"))
            .unwrap_or_else(|| "RAM fit reported by Darkbloom".into());
        let fit_note = status
            .filter(|s| s.daemon_running)
            .map(|s| {
                format!(
                    " · {} fitting / {} downloaded",
                    s.eligible_count, s.downloaded_count
                )
            })
            .unwrap_or_default();
        out = out.child(
            wrap_bar()
                .justify_between()
                .child(choice_strip(
                    "darkbloom-model-filter",
                    DarkbloomModelFilter::ITEMS,
                    self.darkbloom.model_filter,
                    move |f, _, cx| {
                        let _ = weak_f.update(cx, |this, cx| {
                            this.darkbloom.model_filter = f;
                            cx.notify();
                        });
                    },
                ))
                .child(quiet_value(
                    format!(
                        "{cap_note}{fit_note} · {}",
                        pick(
                            net_allowed,
                            "Per-chip earnings enabled",
                            "Local fit only (network paused)"
                        )
                    ),
                    cx,
                )),
        );

        if !connected {
            return out
                .child(grouped_rows(
                    "darkbloom-models-offline",
                    [action_row(
                        "Model Catalog Unavailable (Daemon Offline)",
                        concat!(
                            "No live models are fabricated when Darkbloom is not connected. ",
                            "Start Darkbloom or inspect downloaded Cloak models in Local → Models."
                        ),
                        (
                            "darkbloom-models-open-local",
                            "Open Local → Models",
                            Btn::Ghost,
                            false,
                        ),
                        cx.listener(|this, _, window, cx| {
                            this.open_local_models_from_darkbloom(window, cx)
                        }),
                        cx,
                    )],
                    cx,
                ))
                .into_any_element();
        }
        if self.break_ui_mode == BreakUiMode::Normal
            && let Some(err) = &self.darkbloom.models_error
        {
            return out
                .child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Could not load Darkbloom model catalog",
                    Some(err.clone().into()),
                    cx,
                ))
                .into_any_element();
        }

        let mut filtered: Vec<&DarkbloomModelEntry> = models
            .iter()
            .filter(|m| match self.darkbloom.model_filter {
                DarkbloomModelFilter::Recommended => m.eligible && m.network,
                DarkbloomModelFilter::AllNetwork => m.network,
                DarkbloomModelFilter::OnThisMac => m.downloaded,
            })
            .collect();
        filtered.sort_by(|a, b| {
            b.serving
                .cmp(&a.serving)
                .then_with(|| b.eligible.cmp(&a.eligible))
                .then_with(|| {
                    b.chip_median_micro_usd_day
                        .unwrap_or(0)
                        .cmp(&a.chip_median_micro_usd_day.unwrap_or(0))
                })
                .then_with(|| {
                    a.display_name
                        .to_ascii_lowercase()
                        .cmp(&b.display_name.to_ascii_lowercase())
                })
        });

        if filtered.is_empty() {
            let msg = if let Some(err) = status.and_then(|s| s.catalog_error.as_deref()) {
                format!("Darkbloom model catalog unavailable: {err}")
            } else {
                match self.darkbloom.model_filter {
                    DarkbloomModelFilter::OnThisMac => {
                        "No Darkbloom models are downloaded on this Mac yet.".into()
                    }
                    DarkbloomModelFilter::AllNetwork => {
                        "No network models reported by the local Darkbloom daemon.".into()
                    }
                    DarkbloomModelFilter::Recommended => {
                        "No Darkbloom model fits within the current RAM limit. Check Hardware → Limits."
                            .into()
                    }
                }
            };
            return out
                .child(grouped_rows(
                    "darkbloom-models-empty",
                    [action_row(
                        "No Models In Filter",
                        msg,
                        ("darkbloom-models-to-hw", "Open Hardware", Btn::Ghost, false),
                        cx.listener(|this, _, _, cx| {
                            this.darkbloom.active_sub_tab = DarkbloomSubTab::Hardware;
                            cx.notify();
                        }),
                        cx,
                    )],
                    cx,
                ))
                .into_any_element();
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, m) in filtered.iter().take(24).enumerate() {
            let mut tags = Vec::new();
            if m.serving {
                tags.push("Serving");
            } else if m.loaded {
                tags.push("Loaded");
            } else if m.downloaded {
                tags.push("Downloaded");
            }
            if m.pinned {
                tags.push("Pinned");
            } else if m.in_autopilot_pool {
                tags.push("In pool");
            }
            if m.registration.as_deref() == Some("routable") {
                tags.push("Routable");
            }
            if !m.eligible {
                tags.push("Exceeds cap");
            }
            let mut sub_parts = Vec::new();
            if let Some(sz) = m.size_gb {
                sub_parts.push(format!("{sz:.1} GB"));
            }
            if let Some(mem) = m.memory_gb {
                sub_parts.push(format!("{mem:.1} GB RAM"));
            }
            if let Some(q) = &m.quantization {
                sub_parts.push(q.clone());
            }
            if let Some(c) = m.context_length.and_then(fmt_context_len) {
                sub_parts.push(c);
            }
            if net_allowed
                && let Some(med) = m.chip_median_micro_usd_day
                && med > 0
            {
                sub_parts.push(format!("~{}/day", format_usd_micros(med)));
            }
            if !tags.is_empty() {
                sub_parts.push(tags.join(" · "));
            }
            let right: AnyElement =
                if m.downloaded && !m.serving && self.break_ui_mode == BreakUiMode::Normal {
                    let mid = m.id.clone();
                    btn(
                        format!("darkbloom-dryrun-switch-{ix}"),
                        pick(self.darkbloom.dry_run_busy, "Validating…", "Dry-Run Switch"),
                        Btn::Ghost,
                        sess.locked || self.darkbloom.dry_run_busy,
                        cx.listener(move |this, _, _, cx| {
                            this.run_darkbloom_dry_run_switch(mid.clone(), cx);
                        }),
                    )
                    .into_any_element()
                } else {
                    quiet_value(
                        if m.serving {
                            "Serving"
                        } else if m.downloaded {
                            "Downloaded"
                        } else if !m.eligible {
                            "Too large"
                        } else if !net_allowed {
                            "Offline"
                        } else {
                            "Available"
                        },
                        cx,
                    )
                    .into_any_element()
                };
            rows.push(
                adaptive_row(
                    end_truncate(&m.display_name, 52),
                    Some(end_truncate(&sub_parts.join(" · "), 88).into()),
                    right,
                    cx,
                )
                .into_any_element(),
            );
        }
        if filtered.len() > 24 {
            rows.push(kv_sub(
                "Additional Models",
                "Use the filter bar or main virtualized list to inspect all reported models.",
                format!("+{} more", filtered.len() - 24),
                cx,
            ));
        }
        if self.break_ui_mode == BreakUiMode::Normal
            && let Some(note) = &self.darkbloom.dry_run_note
        {
            out = out.child(notice_banner(
                NoticeTone::InfoBlue,
                "Dry-Run Switch Check",
                Some(note.clone().into()),
                cx,
            ));
        }
        out.child(grouped_rows("darkbloom-models-list", rows, cx))
            .into_any_element()
    }

    fn render_activity_tab(
        &self,
        sess: &AppSession,
        status: Option<&DarkbloomStatusData>,
        earnings: Option<&DarkbloomEarningsData>,
        net_allowed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut out = col();
        if sess.locked || !net_allowed {
            let reason = if sess.locked {
                "Unlock Cloak to inspect Darkbloom earnings and activity."
            } else if sess.offline_session_enforced {
                concat!(
                    "Earnings, payouts, and 7d/30d insights are blocked while Offline Session ",
                    "is active. Turn off Offline Session in Settings → General."
                )
            } else if sess.security_profile == SecurityProfile::LocalOnly {
                concat!(
                    "Earnings, payouts, and 7d/30d insights are blocked in Local only mode. ",
                    "Switch to Cloud allowed in Settings → General."
                )
            } else {
                concat!(
                    "Earnings, payouts, and 7d/30d insights are blocked in Anonymous only mode ",
                    "because Darkbloom's dashboard uses a direct connection. Switch to Cloud ",
                    "allowed in Settings → General."
                )
            };
            out = out.child(grouped_rows(
                "darkbloom-activity-blocked",
                [action_row(
                    "Cloud Earnings & Insights Paused",
                    reason,
                    (
                        "darkbloom-activity-open-settings",
                        "Open Settings",
                        Btn::Primary,
                        sess.locked,
                    ),
                    cx.listener(|this, _, window, cx| this.open_global_settings(window, cx)),
                    cx,
                )],
                cx,
            ));
            if let Some(st) = status.filter(|s| s.daemon_running) {
                out = out.child(self.render_live_monitor_section(st, cx));
            }
            return out.into_any_element();
        }

        let connected = status.is_some_and(|s| s.daemon_running);
        if !connected {
            return out
                .child(grouped_rows(
                    "darkbloom-activity-offline",
                    [action_row(
                        "Activity & Earnings Unavailable (Daemon Offline)",
                        concat!(
                            "Connect your local Darkbloom service to read live payout balance, ",
                            "7d/30d settled insights, and local request metadata."
                        ),
                        (
                            "darkbloom-activity-refresh",
                            "Check Again",
                            Btn::Ghost,
                            self.darkbloom.busy,
                        ),
                        cx.listener(|this, _, _, cx| this.refresh_darkbloom_state(cx)),
                        cx,
                    )],
                    cx,
                ))
                .into_any_element();
        }

        let st = status.expect("checked connected");
        let weak_win = cx.weak_entity();
        let sess_c = sess.clone();
        out = out.child(
            wrap_bar()
                .justify_between()
                .child(section_header(
                    "Settled Earnings & Insights",
                    Some("Live readout from cloak_darkbloom_earnings (0% platform cut).".into()),
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_1()
                        .flex_wrap()
                        .child(choice_strip(
                            "darkbloom-insights-win",
                            DarkbloomInsightsWindow::ITEMS,
                            self.darkbloom.insights_window,
                            move |w, _, cx| {
                                let _ = weak_win.update(cx, |this, cx| {
                                    if this.darkbloom.insights_window != w {
                                        this.darkbloom.insights_window = w;
                                        if this.break_ui_mode == BreakUiMode::Normal {
                                            this.refresh_darkbloom_state(cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }
                                });
                            },
                        ))
                        .child(act_btn(
                            "darkbloom-console-link",
                            "Dashboard & Payouts",
                            Btn::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.request_darkbloom_external_url(
                                    DARKBLOOM_CONSOLE_URL,
                                    &sess_c,
                                    cx,
                                );
                            }),
                        )),
                ),
        );

        if !st.linked {
            out = out.child(grouped_rows(
                "darkbloom-activity-unlinked",
                [kv_sub(
                    "Account Not Linked",
                    "Link a free Darkbloom account (no deposit required) to inspect 7d/30d settled earnings and multi-Mac fleet metrics.",
                    "Not linked",
                    cx,
                )],
                cx,
            ));
        } else if self.break_ui_mode == BreakUiMode::Normal
            && let Some(err) = &self.darkbloom.earnings_error
        {
            out = out.child(notice_banner(
                NoticeTone::SecurityOrange,
                "Could not load Darkbloom cloud earnings",
                Some(err.clone().into()),
                cx,
            ));
        } else if let Some(earn) = earnings {
            if !earn.linked {
                out = out.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Darkbloom dashboard session required",
                    Some(
                        earn.cloud_error
                            .clone()
                            .unwrap_or_else(|| {
                                "Sign in to your Darkbloom account to sync live payout balance and settled earnings."
                                    .into()
                            })
                            .into(),
                    ),
                    cx,
                ));
            } else {
                if let Some(cerr) = &earn.cloud_error {
                    out = out.child(notice_banner(
                        NoticeTone::SecurityOrange,
                        "Darkbloom dashboard session note",
                        Some(cerr.clone().into()),
                        cx,
                    ));
                }
                let day_sub = if earn.has_insights {
                    format!(
                        "{} out tok",
                        fmt_compact_tokens(earn.insight_completion_tokens)
                    )
                } else {
                    "Local 24h".into()
                };
                out = out.child(metrics_rows(
                    [
                        (
                            "Payout Balance",
                            earn.balance_micro_usd
                                .map(format_usd_micros)
                                .unwrap_or_else(|| "—".into()),
                            "Accrues automatically".into(),
                        ),
                        (
                            "Last 7 Days",
                            earn.week_micro_usd
                                .map(format_usd_micros)
                                .unwrap_or_else(|| "—".into()),
                            "Cloud 7d".into(),
                        ),
                        (
                            "Lifetime",
                            earn.lifetime_micro_usd
                                .map(format_usd_micros)
                                .unwrap_or_else(|| "—".into()),
                            earn.settled_records
                                .map(|n| human_plural(n as usize, "job", "jobs"))
                                .unwrap_or_else(|| "Settled".into()),
                        ),
                        (
                            "This Mac (24h)",
                            earn.local_day_micro_usd
                                .map(format_usd_micros)
                                .unwrap_or_else(|| "—".into()),
                            day_sub,
                        ),
                    ],
                    cx,
                ));

                if earn.has_insights {
                    let mut ins_rows = vec![kv_sub(
                        format!("{} Insights Totals", earn.window),
                        format!(
                            "{} · {} prompt · {} output tokens",
                            human_plural(earn.insight_jobs as usize, "job", "jobs"),
                            fmt_compact_tokens(earn.insight_prompt_tokens),
                            fmt_compact_tokens(earn.insight_completion_tokens)
                        ),
                        format_usd_micros(earn.insight_total_micro_usd),
                        cx,
                    )];
                    let max_days = if earn.window == "30d" { 14 } else { 7 };
                    for day in earn.insight_days.iter().take(max_days) {
                        ins_rows.push(kv_sub(
                            day.date.clone(),
                            format!(
                                "{} · {} out tok",
                                human_plural(day.jobs as usize, "job", "jobs"),
                                fmt_compact_tokens(day.completion_tokens)
                            ),
                            format_usd_micros(day.total_micro_usd),
                            cx,
                        ));
                    }
                    if earn.insight_days.len() > max_days {
                        ins_rows.push(kv_sub(
                            "Earlier Days Included in Totals",
                            format!(
                                "All {} days are included in the {} totals above.",
                                earn.insight_days.len(),
                                earn.window
                            ),
                            format!("+{} days", earn.insight_days.len() - max_days),
                            cx,
                        ));
                    }
                    out = out.child(grouped_rows("darkbloom-insights-rows", ins_rows, cx));
                } else {
                    out = out.child(grouped_rows(
                        "darkbloom-insights-unavailable",
                        [kv_sub(
                            format!("{} Insights Unavailable", earn.window),
                            "Darkbloom did not return an insights breakdown for this window.",
                            "Unavailable",
                            cx,
                        )],
                        cx,
                    ));
                }

                if !earn.machines.is_empty() {
                    let fleet_rows = earn.machines.iter().take(10).map(|mac| {
                        let sub = format!(
                            "{} · {} · {}",
                            mac.chip.as_deref().unwrap_or("Apple Silicon"),
                            human_plural(mac.model_count, "model", "models"),
                            mac.status.as_deref().unwrap_or("unknown")
                        );
                        let val = mac
                            .day_micro_usd
                            .map(|m| format!("{}/24h", format_usd_micros(m)))
                            .or_else(|| {
                                mac.lifetime_micro_usd
                                    .map(|m| format!("{} life", format_usd_micros(m)))
                            })
                            .unwrap_or_else(|| {
                                mac.requests_24h
                                    .map(|r| format!("{r} reqs"))
                                    .unwrap_or_else(|| "—".into())
                            });
                        kv_sub(end_truncate(&mac.name, 40), sub, val, cx)
                    });
                    out = out
                        .child(section_header(
                            format!("My Darkbloom Fleet ({})", earn.machines.len()),
                            None,
                            cx,
                        ))
                        .child(grouped_rows("darkbloom-fleet-rows", fleet_rows, cx));
                }

                if earn.has_request_history {
                    let weak_af = cx.weak_entity();
                    let reqs: Vec<&DarkbloomRequestRecord> = earn
                        .recent_requests
                        .iter()
                        .filter(|r| match self.darkbloom.activity_filter {
                            DarkbloomActivityFilter::All => true,
                            DarkbloomActivityFilter::Settled => {
                                r.outcome.eq_ignore_ascii_case("settled")
                            }
                            DarkbloomActivityFilter::Completed => {
                                r.outcome.eq_ignore_ascii_case("completed")
                            }
                            DarkbloomActivityFilter::Failed => {
                                r.outcome.eq_ignore_ascii_case("failed")
                                    || r.outcome.eq_ignore_ascii_case("cancelled")
                            }
                        })
                        .collect();
                    let mut req_rows: Vec<AnyElement> = vec![
                        adaptive_row(
                            "Recent Local Requests",
                            Some("Metadata only — prompts and responses are never stored.".into()),
                            choice_strip(
                                "darkbloom-req-filter",
                                DarkbloomActivityFilter::ITEMS,
                                self.darkbloom.activity_filter,
                                move |f, _, cx| {
                                    let _ = weak_af.update(cx, |this, cx| {
                                        this.darkbloom.activity_filter = f;
                                        cx.notify();
                                    });
                                },
                            ),
                            cx,
                        )
                        .into_any_element(),
                    ];
                    if reqs.is_empty() {
                        req_rows.push(kv_sub(
                            "No matching requests",
                            "No local Darkbloom requests match the selected outcome filter yet.",
                            "0",
                            cx,
                        ));
                    } else {
                        for r in reqs.iter().take(15) {
                            let dur = r
                                .duration_ms
                                .map(|ms| format!(" · {ms} ms"))
                                .unwrap_or_default();
                            let val = r
                                .earnings_micro_usd
                                .map(format_usd_micros)
                                .unwrap_or_else(|| r.outcome.clone());
                            req_rows.push(kv_sub(
                                end_truncate(&r.model, 42),
                                format!(
                                    "{} in · {} out{dur} · {}",
                                    r.input_tokens, r.output_tokens, r.outcome
                                ),
                                val,
                                cx,
                            ));
                        }
                    }
                    out = out.child(grouped_rows("darkbloom-req-history", req_rows, cx));
                } else {
                    out = out.child(grouped_rows(
                        "darkbloom-req-unavailable",
                        [kv_sub(
                            "Recent Local Requests",
                            "Local request history was not returned by Darkbloom.",
                            "Unavailable",
                            cx,
                        )],
                        cx,
                    ));
                }
            }
        } else {
            out = out.child(grouped_rows(
                "darkbloom-earnings-pending",
                [kv_sub(
                    "Earnings Data Not Loaded",
                    "Click Refresh Local Service to query live payout balance and settled insights.",
                    "Pending",
                    cx,
                )],
                cx,
            ));
        }

        out.child(self.render_live_monitor_section(st, cx))
            .into_any_element()
    }

    fn render_live_monitor_section(&self, st: &DarkbloomStatusData, cx: &App) -> Div {
        let act = &st.activity;
        let mut rows = vec![kv_sub(
            "Daemon Health",
            format!(
                "State: {} · Provider: {}",
                st.daemon_state,
                st.provider_status.as_deref().unwrap_or("local")
            ),
            pick(st.daemon_state == "running", "Healthy", &st.daemon_state),
            cx,
        )];
        if let Some(tps) = act.tokens_per_second {
            rows.push(kv_sub(
                "Throughput",
                "Observed local inference rate",
                format!("{tps:.1} tok/s"),
                cx,
            ));
        }
        if let Some(served) = act.total_requests {
            let live = format!(
                "{} active · {} waiting",
                act.active_requests.unwrap_or(0),
                act.waiting_requests.unwrap_or(0)
            );
            rows.push(kv_sub("Session Requests", live, served.to_string(), cx));
        }
        if let Some(tok) = act.output_tokens {
            rows.push(kv_sub(
                "Session Output Tokens",
                format!(
                    "Cached prompt tokens: {}",
                    fmt_compact_tokens(act.cached_input_tokens.unwrap_or(0))
                ),
                fmt_compact_tokens(tok),
                cx,
            ));
        }
        if let Some(earned) = act.session_earnings_micro_usd
            && earned > 0
        {
            rows.push(kv_sub(
                "Session Settled",
                "Settled during current Darkbloom session",
                format_usd_micros(earned),
                cx,
            ));
        }
        if let Some(uptime) = act
            .uptime_seconds
            .filter(|u| u.is_finite() && *u >= 1.0 && *u < 1e11)
        {
            let mins = format!("{:.0}", (uptime / 60.0).floor())
                .parse::<u64>()
                .unwrap_or(0);
            let txt = if mins >= 60 {
                format!("{}h {}m", mins / 60, mins % 60)
            } else {
                format!("{mins}m")
            };
            rows.push(kv_sub(
                "Session Uptime",
                "Active Darkbloom daemon uptime",
                txt,
                cx,
            ));
        }
        col()
            .child(section_header("Live Session Monitor", None, cx))
            .child(grouped_rows("darkbloom-live-monitor", rows, cx))
    }

    fn render_hardware_tab(
        &self,
        sess: &AppSession,
        status: Option<&DarkbloomStatusData>,
        hardware: Option<&DarkbloomHardwareData>,
        cooling: Option<&DarkbloomCoolingData>,
        lease: &DarkbloomLeaseState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut out = col();
        if let Some(hw) = hardware {
            out = out.child(self.render_hardware_strip(hw, cx));
            let mut fan_rows = Vec::new();
            if let Some(cool) = cooling {
                let temp_str = cool
                    .temperature_c
                    .map(|t| format!("{t:.1}°C"))
                    .unwrap_or_else(|| "—".into());
                let mode_str = if cool.enabled == Some(true) {
                    "Custom".into()
                } else {
                    cool.mode.clone()
                };
                fan_rows.push(kv_sub(
                    "Thermal & Fan Control",
                    format!(
                        "Supported: {} · Thermal state: {}",
                        pick(cool.supported, "Yes", "No"),
                        hw.thermal_state.as_deref().unwrap_or("unknown")
                    ),
                    format!("{temp_str} · {mode_str}"),
                    cx,
                ));
                for (ix, fan) in cool.fans.iter().enumerate() {
                    let ratio = fan
                        .max_rpm
                        .map(|max| (fan.rpm / max).clamp(0.0, 1.0))
                        .unwrap_or(0.0);
                    let pct = ratio_to_pct(ratio);
                    let rpm_txt = match fan.max_rpm {
                        Some(max) => format!("{:.0} / {:.0} RPM", fan.rpm, max),
                        None => format!("{:.0} RPM", fan.rpm),
                    };
                    fan_rows.push(
                        v_flex()
                            .id(format!("darkbloom-fan-{ix}"))
                            .w_full()
                            .px_3()
                            .py_2()
                            .gap_1()
                            .child(
                                wrap_bar()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .child(end_truncate(&fan.name, 32)),
                                    )
                                    .child(quiet_value(rpm_txt, cx)),
                            )
                            .child(progress_bar(pct, cx))
                            .into_any_element(),
                    );
                }
                if let Some(err) = &cool.error {
                    fan_rows.push(kv_sub("Cooling Telemetry Note", err.clone(), "Notice", cx));
                }
            } else {
                fan_rows.push(kv_sub(
                    "Cooling & Fans",
                    "Fan telemetry not reported by this daemon.",
                    "Unavailable",
                    cx,
                ));
            }
            out = out
                .child(section_header("Cooling & Thermal Telemetry", None, cx))
                .child(grouped_rows("darkbloom-cooling-group", fan_rows, cx));
        } else {
            let connected = status.is_some_and(|s| s.daemon_running);
            let (hw_title, hw_detail): (&str, String) = if connected {
                (
                    "Apple Silicon Telemetry Unavailable",
                    (self.break_ui_mode == BreakUiMode::Normal)
                        .then(|| self.darkbloom.hardware_error.clone())
                        .flatten()
                        .unwrap_or_else(|| {
                            "Connected Darkbloom daemon did not report hardware counters.".into()
                        }),
                )
            } else {
                (
                    "Apple Silicon Telemetry Unavailable (Daemon Offline)",
                    concat!(
                        "Live GPU, power, DRAM bandwidth, thermal, and fan counters come ",
                        "directly from Darkbloom's loopback API and are never fabricated."
                    )
                    .into(),
                )
            };
            out = out.child(grouped_rows(
                "darkbloom-hw-offline",
                [action_row(
                    hw_title,
                    hw_detail,
                    (
                        "darkbloom-hw-refresh",
                        "Refresh Local Service",
                        Btn::Ghost,
                        sess.locked || self.darkbloom.busy,
                    ),
                    cx.listener(|this, _, _, cx| this.refresh_darkbloom_state(cx)),
                    cx,
                )],
                cx,
            ));
        }

        out = out.child(self.render_limits_qos_section(status, lease, cx));

        let endpoint_row = match status.and_then(|s| s.endpoint_base_url.as_deref()) {
            Some(ep) => {
                let ep_copy = ep.to_owned();
                action_row(
                    "Local Loopback OpenAI Endpoint",
                    format!(
                        "{} · Verified loopback-only (127.0.0.1)",
                        middle_truncate(ep, 48)
                    ),
                    (
                        "darkbloom-copy-endpoint",
                        "Copy Address",
                        Btn::Ghost,
                        sess.locked,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(ep_copy.clone()));
                        this.status_notice = Some(format!("Copied loopback endpoint: {ep_copy}"));
                        cx.notify();
                    }),
                    cx,
                )
            }
            None => kv_sub(
                "Local Loopback OpenAI Endpoint",
                "Loopback address appears here once Darkbloom's desktop control service is connected.",
                "Not connected",
                cx,
            ),
        };
        out = out
            .child(section_header(
                "Local Loopback API & Token Boundary",
                Some("Raw bearer tokens are never read into UI state or displayed.".into()),
                cx,
            ))
            .child(grouped_rows(
                "darkbloom-local-api",
                [
                    endpoint_row,
                    kv_sub(
                        "Control Auth Token",
                        "Owner-only 0600 ~/.darkbloom/desktop/connection.json (O_NOFOLLOW + UID + live PID verified).",
                        "Redacted (never exposed)",
                        cx,
                    ),
                    kv_sub(
                        "Terminal Diagnostics",
                        "`darkbloom status` · `darkbloom doctor` · `darkbloom fan status` · `darkbloom autopilot status`",
                        "Local CLI",
                        cx,
                    ),
                ],
                cx,
            ));
        out.into_any_element()
    }
}
