//! `Work -> Darkbloom` state, `0600` local settings, loopback `cloak_darkbloom_*` MCP probing &
//! controls, `MemoryGovernor` lease evaluator, Monitor vs. Controls 4-tab Apple Silicon UI, honest
//! non-host UX, and dev `/break-ui` preview seeds.

use super::pick;
use super::schema::{WorkItemRow, WorkTabId};
use super::state::{Cx, WorkWorkbenchView};
use crate::state::{AppSession, CloakSphere};
use cloak_core::app_platform::{DomainMcpCallContext, read_bounded_json};
use cloak_core::darkbloom_mcp::dispatch_darkbloom_mcp_tool;
use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::storage::{
    open_regular_file_no_follow, reject_symlink_path, write_owner_only_atomically,
};
use cloak_desktop_service::ServiceSnapshot;
use cloak_platform::PlatformCapabilities;
use cloak_ui_kit::{
    BrandLogo, BreakUiMode, Btn as B, NoticeTone as T, action_group, banner, brand_logo, btn,
    choice_strip, col, end_truncate, format_bytes, format_usd_micros, grouped_rows, header_bar,
    human_plural, kv_group, kv_sub, metrics_rows, middle_truncate, progress_bar, quiet_value,
    row_sub, row_wrap, section_kv, section_sub, status_pill, switch_row, wrap_bar,
};
#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
use cloak_ui_kit::{WORST_CJK_RTL, WORST_NAME};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{TryRecvError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

const DOCS_URL: &str = "https://darkbloom.dev";
const CONSOLE_URL: &str = "https://console.darkbloom.dev/";
const SETTINGS_FILE: &str = "darkbloom_ui_settings.json";
const MAX_CONN_JSON_BYTES: u64 = 4096;
const MAX_LOOPBACK_HTTP_BYTES: usize = 2 * 1024 * 1024;
const LOOPBACK_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const LOOPBACK_IO_TIMEOUT: Duration = Duration::from_secs(5);
const UNSUPPORTED_APPLY_MSG: &str = concat!(
    "Saved to Cloak locally; your installed Darkbloom daemon ",
    "does not support remote settings apply"
);
const DAYS: &[&str] = &["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const SECS: &[&str] = &[
    concat!(
        "darkbloom-serve-controls|Controls · Serving Mode & Local Handoff|",
        "Draft edits stay pending until you click Save to Darkbloom (never auto-starts)."
    ),
    "darkbloom-serve-monitor|Live Monitor (Read-Only Telemetry)|Observed from MemoryGovernor and loopback 127.0.0.1.",
    "darkbloom-setup-group|Setup & Remediation Guide|",
    "darkbloom-networks-group|Serving Networks|Read-only catalog.",
    "darkbloom-models-autopilot|Controls · Model Autopilot|Pause/Disable use loopback; Resume/Sync/Enable require Cloud allowed.",
    "darkbloom-local-api|Local Loopback API & Token Boundary|Raw bearer tokens are never read into UI state.",
    "darkbloom-cooling-group|Live Monitor · Cooling & Thermal Telemetry|",
    concat!(
        "darkbloom-hw-schedule-group|Controls · Darkbloom Schedule & Settings|",
        "Revision-checked daemon sync (provider.toml) + local 0600 merge."
    ),
    "darkbloom-limits-qos|Controls · Resource Limits & Auto-Pause QoS|MemoryGovernor: Local Chat > Compute > Background.",
];
const BOOLS: &[&str] = &[
    "darkbloom-instant-handoff-switch|Instant Handoff|Route Connected Apps straight to Darkbloom loopback without double loading.",
    "darkbloom-hw-schedule-toggle|Native Serving Schedule|Restrict serving by weekday and hour window.",
    "darkbloom-hw-idle-unload-toggle|Idle Model Unload|",
    "darkbloom-hw-auto-update-toggle|Automatic Darkbloom Updates|Keep Apple-signed runtime updated when Cloud allowed.",
    "darkbloom-hw-startup-preload-toggle|Preload Model at Startup|Warm selected model into memory at startup.",
    "darkbloom-hw-in-use-toggle|Serve While In Use|",
    "darkbloom-hw-pause-battery|Auto-Pause on Battery|Pause serving on battery or Low Power Mode.",
    "darkbloom-hw-pause-thermal|Auto-Pause When Running Hot|Pause serving under elevated macOS thermal state.",
    "darkbloom-hw-quiet-hours|Auto-Pause Quiet Hours|",
];

fn split3(s: &'static str) -> (&'static str, &'static str, &'static str) {
    let mut p = s.split('|');
    (
        p.next().unwrap_or(""),
        p.next().unwrap_or(""),
        p.next().unwrap_or(""),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DarkbloomServingMode {
    #[default]
    Off,
    Local,
    Earn,
}
impl DarkbloomServingMode {
    const ALL: &'static [Self] = &[Self::Off, Self::Local, Self::Earn];
    const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Local => "Local",
            Self::Earn => "Earn",
        }
    }
    const fn sub(self, iu: bool) -> &'static str {
        match self {
            Self::Off => "Stopped. Choose Local for this Mac or Earn to get paid.",
            Self::Local => "Serving apps on this Mac only.",
            Self::Earn if iu => "Earning within your Hardware RAM & QoS caps.",
            Self::Earn => "Earning while idle. Foreground apps always win.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApOp {
    Pause,
    Resume,
    Sync,
    Disable,
    Enable,
    Pin(String),
    Unpin(String),
}
impl ApOp {
    fn wire(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Pause => ("pause", "Pause", "ap-pause-resume"),
            Self::Resume => ("resume", "Resume", "ap-pause-resume"),
            Self::Sync => ("sync", "Sync Pool", "ap-sync"),
            Self::Disable => ("disable", "Disable", "ap-disable"),
            Self::Enable => ("resume", "Enable", "ap-enable"),
            Self::Pin(_) => ("pin", "Pin", "ap-pin"),
            Self::Unpin(_) => ("unpin", "Unpin", "ap-unpin"),
        }
    }
    fn needs_net(&self, dl: bool) -> bool {
        let net = matches!(self, Self::Resume | Self::Sync | Self::Enable);
        net || (matches!(self, Self::Pin(_)) && !dl)
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DbBool {
    Handoff,
    Schedule,
    IdleUnload,
    AutoUpdate,
    Preload,
    InUse,
    PauseBattery,
    PauseThermal,
    QuietHours,
}
impl DbBool {
    fn slot(self, s: &mut DarkbloomUiSettings) -> &mut bool {
        match self {
            Self::Handoff => &mut s.darkbloom_local_handoff,
            Self::Schedule => &mut s.schedule_enabled,
            Self::IdleUnload => &mut s.idle_unload_enabled,
            Self::AutoUpdate => &mut s.auto_update,
            Self::Preload => &mut s.startup_preload,
            Self::InUse => &mut s.in_use_serve,
            Self::PauseBattery => &mut s.pause_on_battery,
            Self::PauseThermal => &mut s.pause_on_high_thermal,
            Self::QuietHours => &mut s.quiet_hours_enabled,
        }
    }
    fn get(self, s: &DarkbloomUiSettings) -> bool {
        match self {
            Self::Handoff => s.darkbloom_local_handoff,
            Self::Schedule => s.schedule_enabled,
            Self::IdleUnload => s.idle_unload_enabled,
            Self::AutoUpdate => s.auto_update,
            Self::Preload => s.startup_preload,
            Self::InUse => s.in_use_serve,
            Self::PauseBattery => s.pause_on_battery,
            Self::PauseThermal => s.pause_on_high_thermal,
            Self::QuietHours => s.quiet_hours_enabled,
        }
    }
    fn meta(self, s: &DarkbloomUiSettings) -> (&'static str, &'static str, String, bool) {
        let (id, t, raw) = split3(BOOLS[self as usize]);
        let on = self.get(s);
        let d = match self {
            Self::IdleUnload => format!("Auto-unload idle models ({}).", s.unload_label()),
            Self::InUse => {
                let a = "Serves within In-Use RAM cap.";
                pick(on, a, "Paused while you use this Mac.").into()
            }
            Self::QuietHours => {
                let (a, b) = (fmt_h(s.quiet_start_hour), fmt_h(s.quiet_end_hour));
                format!("Pause daily {a} to {b}.")
            }
            _ => raw.into(),
        };
        (id, t, d, on)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DarkbloomConfirm {
    EarnMode,
    SwitchModel { id: String, name: String },
    ExternalUrl(&'static str),
}

#[derive(Clone)]
enum C {
    Refresh(u8, bool),
    Tab(u8, u8),
    Settings(u8),
    LocalModels(u8),
    Funds,
    WorkTab(WorkTabId),
    Mode(DarkbloomServingMode),
    Confirm(u8),
    Cancel,
    Ap(ApOp),
    Pin(usize, String, bool),
    Validate(usize, String, bool),
    Switch(usize, String, String),
    Docs(bool),
    Console,
    Copy(u8, String),
    Day(&'static str),
    Hour(bool, bool, u8),
    Ram(bool, Option<i16>),
    Reset,
    DiscardDraft(u8),
    SaveToDaemon(u8, bool),
    SaveLocalOnly,
}
impl C {
    fn id_lbl(&self) -> (String, String) {
        match self {
            Self::Refresh(0, b) => {
                let l = pick(*b, "Checking…", "Refresh Local Service");
                ("refresh-btn".into(), l.into())
            }
            Self::Refresh(1, _) => ("setup-check-again".into(), "Check Again".into()),
            Self::Refresh(2, _) => ("activity-refresh".into(), "Check Again".into()),
            Self::Refresh(4, b) => (
                "action-guide-cta".into(),
                pick(*b, "Refresh Local Service", "Check Again").into(),
            ),
            Self::Refresh(5, _) => ("conflict-refresh".into(), "Refresh Local Service".into()),
            Self::Refresh(_, _) => ("hw-refresh".into(), "Refresh Local Service".into()),
            Self::Tab(0, t) => (
                format!("jump-tab-{t}"),
                pick(*t == 1, "Models", "Hardware").into(),
            ),
            Self::Tab(1, _) => ("serve-edit-hw".into(), "Edit in Hardware".into()),
            Self::Tab(4, t) => (
                "action-guide-cta".into(),
                match *t {
                    1 => "Open Models",
                    2 => "Open Activity",
                    _ => "Open Hardware",
                }
                .into(),
            ),
            Self::Tab(n, _) => (format!("open-hw-{n}"), "Open Hardware".into()),
            Self::Settings(n) => (format!("open-settings-{n}"), "Open Settings".into()),
            Self::LocalModels(n) => (format!("open-local-{n}"), "Open Local → Models".into()),
            Self::Funds => (
                "nonhost-open-private-funds".into(),
                "Open Private Funds".into(),
            ),
            Self::WorkTab(WorkTabId::Antseed) => ("open-antseed".into(), "Open Antseed".into()),
            Self::WorkTab(_) => ("nonhost-open-taskmarket".into(), "Open Taskmarket".into()),
            Self::Mode(m) => {
                let l = m.label();
                (format!("serving-mode-{}", l.to_ascii_lowercase()), l.into())
            }
            Self::Confirm(0) => ("serving-confirm-apply".into(), "Confirm Earn Mode".into()),
            Self::Confirm(1) => ("switch-confirm-apply".into(), "Confirm Switch".into()),
            Self::Confirm(_) => ("ext-open".into(), "Confirm Open".into()),
            Self::Cancel => ("confirm-cancel".into(), "Cancel".into()),
            Self::Ap(op) => {
                let (_, l, i) = op.wire();
                (i.into(), l.into())
            }
            Self::Pin(ix, _, p) => (format!("ap-pin-{ix}"), pick(*p, "Unpin", "Pin").into()),
            Self::Validate(ix, _, b) => {
                let l = pick(*b, "Validating…", "Validate (Dry-Run)");
                (format!("validate-model-{ix}"), l.into())
            }
            Self::Switch(ix, _, _) => (format!("switch-model-{ix}"), "Switch Model".into()),
            Self::Docs(true) => ("nonhost-docs-link".into(), "Learn about Darkbloom".into()),
            Self::Docs(false) => ("setup-docs".into(), "Open darkbloom.dev".into()),
            Self::Console => ("console-link".into(), "Dashboard & Payouts".into()),
            Self::Copy(0, _) => ("ext-copy".into(), "Copy URL".into()),
            Self::Copy(1, _) => ("nonhost-copy-docs".into(), "Copy Link".into()),
            Self::Copy(_, _) => ("copy-endpoint".into(), "Copy Address".into()),
            Self::Day(id) => {
                let mut ch = id.chars();
                let cap = ch.next().map_or(String::new(), |c| {
                    format!("{}{}", c.to_ascii_uppercase(), ch.as_str())
                });
                (format!("day-{id}"), cap)
            }
            Self::Hour(q, st, d) => {
                let p = pick(*q, "quiet", "sched");
                let e = pick(*st, "start", "end");
                let k = pick(*d == 1, "inc", "dec");
                (
                    format!("hw-{p}-{e}-{k}"),
                    pick(*d == 1, "+1h", "-1h").into(),
                )
            }
            Self::Ram(iu, d) => {
                let p = pick(*iu, "inuse", "idle");
                match d {
                    None => (format!("hw-{p}-ram-auto"), "Auto".into()),
                    Some(v) if *v < 0 => (format!("hw-{p}-ram-dec"), format!("{v} GB")),
                    Some(v) => (format!("hw-{p}-ram-inc"), format!("+{v} GB")),
                }
            }
            Self::Reset => ("hw-reset-defaults".into(), "Reset Defaults".into()),
            Self::DiscardDraft(0) => ("draft-discard".into(), "Discard".into()),
            Self::DiscardDraft(1) => ("hw-draft-discard".into(), "Discard".into()),
            Self::DiscardDraft(_) => ("conflict-discard".into(), "Reload Daemon Settings".into()),
            Self::SaveToDaemon(tag, busy) => {
                let id = pick(*tag == 0, "draft-save-daemon", "hw-save-daemon");
                let lbl = pick(*busy, "Saving…", "Save to Darkbloom");
                (id.into(), lbl.into())
            }
            Self::SaveLocalOnly => ("draft-save-local".into(), "Save Locally".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DarkbloomUiSettings {
    pub serving_mode: DarkbloomServingMode,
    pub darkbloom_local_handoff: bool,
    pub schedule_enabled: bool,
    pub schedule_days: Vec<String>,
    pub schedule_start_hour: u8,
    pub schedule_end_hour: u8,
    pub idle_unload_enabled: bool,
    pub idle_unload_minutes: u16,
    pub auto_update: bool,
    pub startup_preload: bool,
    pub idle_max_ram_gb: u16,
    pub in_use_serve: bool,
    pub in_use_max_ram_gb: u16,
    pub idle_after_minutes: u16,
    pub idle_compute_pct: u8,
    pub pause_on_battery: bool,
    pub pause_on_high_thermal: bool,
    pub quiet_hours_enabled: bool,
    pub quiet_start_hour: u8,
    pub quiet_end_hour: u8,
}
impl Default for DarkbloomUiSettings {
    fn default() -> Self {
        Self {
            serving_mode: DarkbloomServingMode::Off,
            darkbloom_local_handoff: false,
            schedule_enabled: false,
            schedule_days: DAYS[..5].iter().map(|&d| d.into()).collect(),
            schedule_start_hour: 22,
            schedule_end_hour: 7,
            idle_unload_enabled: true,
            idle_unload_minutes: 60,
            auto_update: true,
            startup_preload: true,
            idle_max_ram_gb: 0,
            in_use_serve: false,
            in_use_max_ram_gb: 8,
            idle_after_minutes: 2,
            idle_compute_pct: 100,
            pause_on_battery: true,
            pause_on_high_thermal: true,
            quiet_hours_enabled: false,
            quiet_start_hour: 22,
            quiet_end_hour: 7,
        }
    }
}
impl DarkbloomUiSettings {
    pub fn sanitized(mut self, max_cap_gb: u16) -> Self {
        let cap = max_cap_gb.clamp(4, 512);
        let ds: Vec<String> = DAYS
            .iter()
            .filter(|&&id| {
                self.schedule_days
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(id))
            })
            .map(|&id| id.into())
            .collect();
        self.schedule_days = if ds.is_empty() {
            Self::default().schedule_days
        } else {
            ds
        };
        self.schedule_start_hour %= 24;
        self.schedule_end_hour %= 24;
        self.quiet_start_hour %= 24;
        self.quiet_end_hour %= 24;
        self.idle_unload_minutes = match (self.idle_unload_enabled, self.idle_unload_minutes) {
            (false, _) => 0,
            (true, 0) => 60,
            (true, m) => m.clamp(15, 240),
        };
        if self.idle_max_ram_gb > 0 {
            self.idle_max_ram_gb = (self.idle_max_ram_gb.clamp(4, cap) / 2 * 2).max(4);
        }
        let eff = pick(self.idle_max_ram_gb > 0, self.idle_max_ram_gb, cap);
        self.in_use_max_ram_gb = (self.in_use_max_ram_gb.clamp(4, eff) / 2 * 2).max(4);
        self.idle_after_minutes = self.idle_after_minutes.clamp(2, 120);
        let c = self.idle_compute_pct.clamp(25, 100);
        self.idle_compute_pct = ((c + 12) / 25 * 25).clamp(25, 100);
        self
    }
    fn unload_label(&self) -> String {
        let m = self.idle_unload_minutes;
        if !self.idle_unload_enabled || m == 0 {
            "Always loaded".into()
        } else if m >= 60 && m.is_multiple_of(60) {
            format!("{} hr", m / 60)
        } else {
            format!("{m} min")
        }
    }
    fn toggle_day(&mut self, day: &str) {
        if let Some(p) = self.schedule_days.iter().position(|x| x == day) {
            if self.schedule_days.len() > 1 {
                self.schedule_days.remove(p);
            }
        } else {
            self.schedule_days.push(day.to_owned());
        }
    }
    fn step_hour(&mut self, q: bool, st: bool, d: u8) {
        let s = match (q, st) {
            (false, true) => &mut self.schedule_start_hour,
            (false, false) => &mut self.schedule_end_hour,
            (true, true) => &mut self.quiet_start_hour,
            (true, false) => &mut self.quiet_end_hour,
        };
        *s = (*s + d) % 24;
    }
    fn step_ram(&mut self, iu: bool, delta: Option<i16>, cap: u16) -> String {
        let cap = cap.clamp(4, 512);
        let d = i32::from(delta.unwrap_or(0));
        if iu {
            let lim = pick(
                self.idle_max_ram_gb == 0,
                cap,
                self.idle_max_ram_gb.min(cap),
            );
            let cur = self.in_use_max_ram_gb.min(lim);
            let n = (i32::from(cur) + d).clamp(4, i32::from(lim)) as u16;
            self.in_use_max_ram_gb = n;
            return format!("In-Use Max RAM cap set to {n} GB.");
        }
        self.idle_max_ram_gb = delta.map_or(0, |_| {
            let cur = match self.idle_max_ram_gb {
                0 if d > 0 => cap.saturating_sub(4).max(4),
                0 => cap,
                v => v.min(cap),
            };
            (i32::from(cur) + d).clamp(4, i32::from(cap)) as u16
        });
        let g = self.idle_max_ram_gb;
        pick(
            g == 0,
            "Idle Max RAM cap set to Auto.".into(),
            format!("Idle Max RAM cap set to {g} GB."),
        )
    }
    pub fn load_readonly(dir: &Path) -> Self {
        let p = dir.join(SETTINGS_FILE);
        read_bounded_json::<Self>(&p, 64 * 1024)
            .ok()
            .flatten()
            .unwrap_or_default()
            .sanitized(512)
    }
    pub fn save_field_scoped_merge(
        dir: &Path,
        base: &Self,
        draft: &Self,
        max_cap_gb: u16,
    ) -> Result<Self, String> {
        Self::save_field_scoped_merge_with_daemon(dir, base, draft, None, max_cap_gb)
    }
    fn save_field_scoped_merge_with_daemon(
        dir: &Path,
        base: &Self,
        draft: &Self,
        daemon_base: Option<&DarkbloomDaemonSettings>,
        max_cap_gb: u16,
    ) -> Result<Self, String> {
        let p = dir.join(SETTINGS_FILE);
        reject_symlink_path(&p).map_err(|e| format!("Unsafe settings path: {e}"))?;
        let raw_disk = read_bounded_json::<Value>(&p, 64 * 1024)
            .ok()
            .flatten()
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        let mut disk_settings = serde_json::from_value::<Self>(Value::Object(raw_disk.clone()))
            .unwrap_or_default()
            .sanitized(512);
        if let Some(ds) = daemon_base {
            ds.apply_to(&mut disk_settings, 512);
        }
        let base_map = serde_json::to_value(base)
            .ok()
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        let draft_map = serde_json::to_value(draft)
            .ok()
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        let mut merged_map: Map<String, Value> = serde_json::to_value(&disk_settings)
            .ok()
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        for (k, v) in draft_map {
            if base_map.get(&k) != Some(&v) {
                merged_map.insert(k, v);
            }
        }
        let merged = serde_json::from_value::<Self>(Value::Object(merged_map))
            .unwrap_or_else(|_| draft.clone())
            .sanitized(max_cap_gb);
        let mut out_map = raw_disk;
        if let Ok(Value::Object(san_map)) = serde_json::to_value(&merged) {
            for (k, v) in san_map {
                out_map.insert(k, v);
            }
        }
        let b = serde_json::to_vec_pretty(&Value::Object(out_map))
            .map_err(|e| format!("Serialize error: {e}"))?;
        write_owner_only_atomically(&p, &b).map_err(|e| format!("Save failed: {e}"))?;
        Ok(merged)
    }
    fn native_daemon_fields_eq(&self, other: &Self) -> bool {
        self.schedule_enabled == other.schedule_enabled
            && self.schedule_days == other.schedule_days
            && self.schedule_start_hour == other.schedule_start_hour
            && self.schedule_end_hour == other.schedule_end_hour
            && self.idle_unload_enabled == other.idle_unload_enabled
            && self.idle_unload_minutes == other.idle_unload_minutes
            && self.auto_update == other.auto_update
            && self.startup_preload == other.startup_preload
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DarkbloomDaemonSettings {
    pub revision: String,
    pub name: Option<String>,
    pub idle_minutes: Option<u16>,
    pub auto_update: Option<bool>,
    pub startup_preload: Option<bool>,
    pub schedule_enabled: Option<bool>,
    pub schedule_days: Option<Vec<String>>,
    pub schedule_start_hour: Option<u8>,
    pub schedule_end_hour: Option<u8>,
}
impl DarkbloomDaemonSettings {
    fn apply_to(&self, dst: &mut DarkbloomUiSettings, max_cap_gb: u16) {
        if let Some(m) = self.idle_minutes {
            if m == 0 {
                dst.idle_unload_enabled = false;
                dst.idle_unload_minutes = 0;
            } else {
                dst.idle_unload_enabled = true;
                dst.idle_unload_minutes = m.clamp(15, 240);
            }
        }
        if let Some(v) = self.auto_update {
            dst.auto_update = v;
        }
        if let Some(v) = self.startup_preload {
            dst.startup_preload = v;
        }
        if let Some(v) = self.schedule_enabled {
            dst.schedule_enabled = v;
        }
        if let Some(days) = &self.schedule_days
            && !days.is_empty()
        {
            dst.schedule_days = days.clone();
        }
        if let Some(h) = self.schedule_start_hour {
            dst.schedule_start_hour = h % 24;
        }
        if let Some(h) = self.schedule_end_hour {
            dst.schedule_end_hour = h % 24;
        }
        *dst = dst.clone().sanitized(max_cap_gb);
    }
}

#[derive(Debug, Clone, Deserialize)]
struct DbLoopbackConn {
    version: u32,
    port: u16,
    token: String,
    pid: u32,
}

pub(crate) struct DarkbloomProbeOutcome {
    pub telemetry: DarkbloomTelemetry,
    pub daemon_settings: Option<DarkbloomDaemonSettings>,
    pub err: Option<(u16, String, String)>,
    pub timestamp: String,
}

enum SettingsApplyOutcome {
    AppliedToDaemon {
        merged: DarkbloomUiSettings,
        new_daemon_settings: Option<DarkbloomDaemonSettings>,
        action_id: String,
        submitted_rev: String,
        pending_daemon_sync: bool,
    },
    SavedLocallyUnsupported {
        merged: DarkbloomUiSettings,
    },
    Conflict {
        detail: String,
        live_daemon_settings: Option<DarkbloomDaemonSettings>,
    },
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaseKind {
    Running(bool),
    Paused,
    Idle,
    /// `0` = not checked, `1` = connection file rejected, `2` = installed/stopped, `3` = not installed.
    Unavailable(u8),
    Stale,
}

#[derive(Debug, Clone)]
pub(crate) struct DarkbloomLease {
    pub kind: LeaseKind,
    pub badge: &'static str,
    pub tone: T,
    pub detail: String,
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
    pub in_autopilot_pool: bool,
    pub pinned: bool,
    pub chip_median_micro_usd_day: Option<u64>,
}
impl DarkbloomModelEntry {
    fn status(&self, row: bool) -> &'static str {
        if self.serving {
            "Serving"
        } else if self.loaded {
            "Loaded"
        } else if self.downloaded {
            "Downloaded"
        } else if !self.eligible {
            "Exceeds cap"
        } else {
            pick(row, "Fits RAM", "Not downloaded")
        }
    }
    fn earn(&self, ok: bool) -> Option<String> {
        let u = self.chip_median_micro_usd_day.filter(|v| ok && *v > 0)?;
        Some(format!("~{}/day", format_usd_micros(u)))
    }
    fn pool(&self) -> Option<&'static str> {
        self.pinned
            .then_some("Pinned")
            .or(self.in_autopilot_pool.then_some("In pool"))
    }
    fn sub(&self, ok: bool, full: bool) -> String {
        let mut p = Vec::new();
        if let Some(v) = self.size_gb {
            p.push(format!("{v:.1} GB"));
        }
        if full && let Some(v) = self.memory_gb {
            p.push(format!("{v:.1} GB RAM"));
        }
        if let Some(q) = &self.quantization {
            p.push(q.clone());
        }
        if let Some(c) = self.context_length.and_then(fmt_ctx) {
            p.push(c);
        }
        if let Some(e) = self.earn(ok) {
            p.push(e);
        }
        if full {
            p.push(self.status(false).into());
            if let Some(pl) = self.pool() {
                p.push(pl.into());
            }
        }
        p.join(" · ")
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DarkbloomTelemetry {
    pub status: Option<Value>,
    pub models: Vec<DarkbloomModelEntry>,
    pub models_error: Option<String>,
    pub pin_budget_gb: Option<f64>,
    pub hardware: Option<Value>,
    pub cooling: Option<Value>,
    pub hardware_error: Option<String>,
    pub earnings: Option<Value>,
    pub earnings_error: Option<String>,
}

#[derive(Default)]
pub(crate) struct PendingSlot {
    pub gen_id: u64,
    pub busy: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub abort: Option<Box<dyn FnOnce() + Send>>,
    pub task: Option<Task<()>>,
}
impl PendingSlot {
    pub fn cancel(&mut self) -> u64 {
        if let Some(f) = self.cancel.take() {
            f.store(true, Ordering::Release);
        }
        if let Some(a) = self.abort.take() {
            a();
        }
        self.finish();
        self.gen_id = self.gen_id.saturating_add(1);
        self.gen_id
    }
    pub fn finish(&mut self) {
        self.busy = false;
        self.cancel = None;
        self.abort = None;
        self.task = None;
    }
}

#[derive(Default)]
pub(crate) struct DarkbloomState {
    pub sub_tab: u8,
    pub model_filter: u8,
    pub activity_filter: u8,
    pub insights_30d: bool,
    pub settings: DarkbloomUiSettings,
    pub applied_settings: DarkbloomUiSettings,
    pub draft_revision: u64,
    pub daemon_settings: Option<DarkbloomDaemonSettings>,
    pub synced_settings_revision: Option<String>,
    pub pending_settings_sync_from_rev: Option<(String, Instant)>,
    pub settings_apply_conflict: Option<String>,
    pub pending_confirm: Option<DarkbloomConfirm>,
    pub probe: PendingSlot,
    pub control: PendingSlot,
    pub auto_refresh_done: bool,
    pub has_completed_probe: bool,
    pub had_previous_snapshot: bool,
    pub telemetry: DarkbloomTelemetry,
    pub connection_error: Option<(u16, String, String)>,
    pub stale_reason: Option<String>,
    pub last_control_note: Option<(bool, String, String)>,
    pub active_validate_id: Option<String>,
    pub active_local_benchmark: Option<String>,
    pub last_updated_label: Option<String>,
}
impl DarkbloomState {
    pub fn from_loaded_settings(
        settings: DarkbloomUiSettings,
        active_local_benchmark: Option<String>,
    ) -> Self {
        Self {
            applied_settings: settings.clone(),
            settings,
            active_local_benchmark,
            ..Default::default()
        }
    }
    pub fn reset_draft_from_disk(&mut self, mut loaded: DarkbloomUiSettings) {
        if self.is_live_connected()
            && let Some(ds) = self.daemon_settings.clone()
        {
            let cap = self.detected_ram_cap_gb().unwrap_or(512);
            ds.apply_to(&mut loaded, cap);
            self.synced_settings_revision = Some(ds.revision);
        }
        self.settings = loaded.clone();
        self.applied_settings = loaded;
        self.pending_settings_sync_from_rev = None;
        self.settings_apply_conflict = None;
        self.draft_revision = self.draft_revision.saturating_add(1);
    }
    pub fn has_unsaved_changes(&self) -> bool {
        self.settings != self.applied_settings
    }
    pub fn dirty_field_labels(&self) -> Vec<&'static str> {
        let (a, b) = (&self.applied_settings, &self.settings);
        let mut out = Vec::new();
        if a.serving_mode != b.serving_mode {
            out.push("Serving Mode");
        }
        if a.darkbloom_local_handoff != b.darkbloom_local_handoff {
            out.push("Instant Handoff");
        }
        if a.schedule_enabled != b.schedule_enabled
            || a.schedule_days != b.schedule_days
            || a.schedule_start_hour != b.schedule_start_hour
            || a.schedule_end_hour != b.schedule_end_hour
        {
            out.push("Schedule");
        }
        if a.idle_unload_enabled != b.idle_unload_enabled
            || a.idle_unload_minutes != b.idle_unload_minutes
        {
            out.push("Idle Unload");
        }
        if a.auto_update != b.auto_update {
            out.push("Auto-Updates");
        }
        if a.startup_preload != b.startup_preload {
            out.push("Startup Preload");
        }
        if a.idle_max_ram_gb != b.idle_max_ram_gb
            || a.in_use_serve != b.in_use_serve
            || a.in_use_max_ram_gb != b.in_use_max_ram_gb
        {
            out.push("RAM Caps");
        }
        if a.idle_after_minutes != b.idle_after_minutes
            || a.idle_compute_pct != b.idle_compute_pct
            || a.pause_on_battery != b.pause_on_battery
            || a.pause_on_high_thermal != b.pause_on_high_thermal
            || a.quiet_hours_enabled != b.quiet_hours_enabled
            || a.quiet_start_hour != b.quiet_start_hour
            || a.quiet_end_hour != b.quiet_end_hour
        {
            out.push("QoS");
        }
        out
    }
    fn slot(&mut self, ctrl: bool) -> &mut PendingSlot {
        if ctrl {
            &mut self.control
        } else {
            &mut self.probe
        }
    }
    pub fn cancel_in_flight(&mut self) -> u64 {
        self.active_validate_id = None;
        self.control.cancel();
        self.probe.cancel()
    }
    pub fn clear_pending_confirmations(&mut self) {
        self.pending_confirm = None;
    }
    pub fn clear_cached_telemetry(&mut self) {
        self.telemetry = DarkbloomTelemetry::default();
        self.daemon_settings = None;
        self.synced_settings_revision = None;
        self.pending_settings_sync_from_rev = None;
        self.settings_apply_conflict = None;
    }
    pub fn is_live_connected(&self) -> bool {
        let ok = self.stale_reason.is_none() && self.connection_error.is_none();
        ok && self.telemetry.status.as_ref().is_some_and(st_run)
    }
    pub fn detected_ram_cap_gb(&self) -> Option<u16> {
        let st = self.telemetry.status.as_ref();
        let even = |v: f64| ((v.floor().min(512.0) as u16) / 2 * 2).max(4);
        let pin = self.telemetry.pin_budget_gb.or_else(|| st.and_then(st_pin));
        let pin = pin.filter(|v| v.is_finite() && *v >= 4.0).map(even);
        let sr = st.and_then(|s| {
            let d = obj(s, "daemon");
            jf(obj(d, "memory"), "totalGb").or_else(|| jf(obj(d, "machine"), "memoryGb"))
        });
        let hr = self
            .telemetry
            .hardware
            .as_ref()
            .and_then(|h| jf(obj(obj(h, "topology"), "memory"), "totalGb"));
        let tot = sr
            .or(hr)
            .filter(|v| v.is_finite() && *v >= 8.0)
            .map(|v| even(v * 0.75));
        pin.or(tot).map(|v| v.clamp(4, 512))
    }
    pub fn max_ram_cap_gb(&self) -> u16 {
        self.detected_ram_cap_gb()
            .unwrap_or_else(|| 64u16.max(self.settings.idle_max_ram_gb).min(512))
    }
    fn effective_mode(&self, ok: bool, lk: bool) -> DarkbloomServingMode {
        let blk = lk || (self.settings.serving_mode == DarkbloomServingMode::Earn && !ok);
        pick(blk, DarkbloomServingMode::Off, self.settings.serving_mode)
    }
    pub fn on_posture_change(&mut self, s: &AppSession, down: bool, drift: bool) {
        self.cancel_in_flight();
        self.pending_confirm = None;
        let had = self.had_previous_snapshot || self.telemetry.status.is_some();
        if !down && !drift {
            return;
        }
        self.clear_cached_telemetry();
        self.connection_error = None;
        self.last_control_note = None;
        self.auto_refresh_done = down;
        self.stale_reason = had.then(|| {
            self.had_previous_snapshot = true;
            if !down {
                "Security posture changed — refreshing local service."
            } else if s.locked {
                "Session locked — cached telemetry cleared."
            } else if s.offline_session_enforced {
                "Offline Session active — telemetry cleared, network paused."
            } else if s.security_profile == SecurityProfile::LocalOnly {
                "Local only active — telemetry cleared, Earn paused."
            } else {
                "Anonymous only active — cached telemetry cleared; click Refresh."
            }
            .into()
        });
    }
    fn apply_outcome(&mut self, res: DarkbloomProbeOutcome) {
        let DarkbloomProbeOutcome {
            telemetry: mut tel,
            daemon_settings,
            err,
            timestamp: ts,
        } = res;
        self.probe.finish();
        self.auto_refresh_done = true;
        self.has_completed_probe = true;
        self.last_updated_label = Some(ts);
        if let Some((code, kind, det)) = err {
            self.clear_cached_telemetry();
            let sr = (!is_unavail(&kind)).then(|| format!("Loopback error ({kind}): {det}"));
            self.stale_reason = sr;
            self.connection_error = Some((code, kind, det));
            return;
        }
        self.connection_error = None;
        self.stale_reason = None;
        if tel.status.as_ref().is_some_and(st_run) {
            self.had_previous_snapshot = true;
        }
        tel.pin_budget_gb = tel
            .pin_budget_gb
            .or_else(|| tel.status.as_ref().and_then(st_pin));
        self.telemetry = tel;
        let cap = self.detected_ram_cap_gb().unwrap_or(512);
        match daemon_settings {
            Some(ds) => {
                if let Some((pending_rev, since)) = self.pending_settings_sync_from_rev.clone() {
                    if ds.revision == pending_rev {
                        if since.elapsed() < Duration::from_secs(15) {
                            self.daemon_settings = Some(ds);
                            return;
                        }
                        self.pending_settings_sync_from_rev = None;
                    } else {
                        self.pending_settings_sync_from_rev = None;
                        let mut landed = self.applied_settings.clone();
                        ds.apply_to(&mut landed, cap);
                        if landed.native_daemon_fields_eq(&self.applied_settings) {
                            self.synced_settings_revision = Some(ds.revision.clone());
                            self.daemon_settings = Some(ds);
                            self.settings_apply_conflict = None;
                            return;
                        }
                    }
                }
                if !self.has_unsaved_changes() {
                    ds.apply_to(&mut self.applied_settings, cap);
                    ds.apply_to(&mut self.settings, cap);
                    self.synced_settings_revision = Some(ds.revision.clone());
                    self.daemon_settings = Some(ds);
                    self.settings_apply_conflict = None;
                } else {
                    match self.synced_settings_revision.as_deref() {
                        Some(prev) if prev != ds.revision => {
                            let msg = format!(
                                "Darkbloom settings changed outside Cloak (synced {}, live {}). \
                                 Reload daemon settings before saving.",
                                end_truncate(prev, 20),
                                end_truncate(&ds.revision, 20),
                            );
                            self.daemon_settings = Some(ds);
                            self.settings_apply_conflict = Some(msg);
                        }
                        Some(_) => {
                            self.daemon_settings = Some(ds);
                            self.settings_apply_conflict = None;
                        }
                        None => {
                            let mut from_daemon = self.applied_settings.clone();
                            ds.apply_to(&mut from_daemon, cap);
                            if from_daemon.native_daemon_fields_eq(&self.applied_settings) {
                                self.synced_settings_revision = Some(ds.revision.clone());
                                self.daemon_settings = Some(ds);
                                self.settings_apply_conflict = None;
                            } else {
                                let msg = format!(
                                    "Live Darkbloom daemon settings (rev {}) differ from your \
                                     local draft baseline. Reload daemon settings before saving.",
                                    end_truncate(&ds.revision, 20),
                                );
                                self.daemon_settings = Some(ds);
                                self.settings_apply_conflict = Some(msg);
                            }
                        }
                    }
                }
            }
            None => {
                self.daemon_settings = None;
                self.synced_settings_revision = None;
                self.pending_settings_sync_from_rev = None;
                self.settings_apply_conflict = None;
            }
        }
    }
    pub fn empty_copy(
        &self,
        caps: PlatformCapabilities,
        l: &DarkbloomLease,
    ) -> (&'static str, String) {
        if !is_apple_silicon_host(caps) {
            return (
                "Apple Silicon Mac required",
                "Darkbloom serving runs on Apple Silicon Macs.".into(),
            );
        }
        if self.probe.busy {
            return (
                "Checking local Darkbloom service",
                "Probing loopback 127.0.0.1.".into(),
            );
        }
        if !self.is_live_connected() {
            return (l.badge, l.detail.clone());
        }
        if let Some(e) = &self.telemetry.models_error {
            return ("Could not load Darkbloom models", e.clone());
        }
        let d = "Connected with 0 serving models for current RAM cap.".into();
        ("No serving models reported", d)
    }
}

fn jget<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.get(k).or_else(|| {
        let mut s = String::with_capacity(k.len() + 4);
        for c in k.chars() {
            if c.is_ascii_uppercase() {
                s.push('_');
                s.push(c.to_ascii_lowercase());
            } else {
                s.push(c);
            }
        }
        (s != k).then(|| v.get(&s)).flatten()
    })
}
pub(crate) fn vs(v: &Value, ks: &[&str]) -> Option<String> {
    ks.iter()
        .find_map(|k| jget(v, k)?.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
pub(crate) fn vu(v: &Value, ks: &[&str]) -> Option<u64> {
    ks.iter().find_map(|k| {
        jget(v, k).and_then(|c| c.as_u64().or_else(|| c.as_str()?.trim().parse().ok()))
    })
}
pub(crate) fn vb(v: &Value, ks: &[&str]) -> Option<bool> {
    ks.iter().find_map(|k| jget(v, k)?.as_bool())
}
fn js(v: &Value, k: &str) -> Option<String> {
    vs(v, &[k])
}
fn jf(v: &Value, k: &str) -> Option<f64> {
    jget(v, k)?.as_f64().filter(|f| f.is_finite() && *f >= 0.0)
}
fn ju(v: &Value, k: &str) -> Option<u64> {
    vu(v, &[k])
}
fn jb(v: &Value, k: &str) -> bool {
    jget(v, k).and_then(Value::as_bool).unwrap_or(false)
}
fn obj<'a>(v: &'a Value, k: &str) -> &'a Value {
    jget(v, k).unwrap_or(&Value::Null)
}
fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    jget(v, k)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}
fn st_run(v: &Value) -> bool {
    jb(v, "daemonRunning")
}
fn st_pin(v: &Value) -> Option<f64> {
    jf(obj(obj(v, "daemon"), "memory"), "pinBudgetGb")
}
fn st_pair(v: &Value) -> Option<String> {
    let p = obj(v, "daemon").get("pair").filter(|x| !x.is_null())?;
    let m = js(p, "model").unwrap_or_else(|| "Cluster model".into());
    let s = js(p, "state").unwrap_or_else(|| "paired".into());
    let role = pick(jb(p, "leads"), "Lead Mac", "Worker Mac");
    Some(format!("{m} · {s} ({role})"))
}
fn st_strs(v: &Value, k: &str) -> Vec<String> {
    arr(v, k)
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
pub(crate) fn is_apple_silicon_host(c: PlatformCapabilities) -> bool {
    c.os == "macos" && c.arch == "aarch64"
}
fn is_dev_channel(fixture: bool) -> bool {
    if let Ok(ch) = std::env::var("CLOAK_CHANNEL") {
        let t = ch.trim();
        if t.eq_ignore_ascii_case("dev") {
            return true;
        }
        if t.eq_ignore_ascii_case("prod") {
            return false;
        }
    }
    if fixture || cfg!(debug_assertions) {
        return true;
    }
    static EXE_DEV: OnceLock<bool> = OnceLock::new();
    *EXE_DEV.get_or_init(|| {
        let exe = std::env::current_exe().ok();
        let Some(dir) = exe.as_deref().and_then(Path::parent) else {
            return false;
        };
        let has = |p: &Path| {
            let n = p.file_name().and_then(|n| n.to_str());
            n.is_some_and(|n| n.to_ascii_lowercase().contains("cloak dev"))
        };
        if has(dir) {
            return true;
        }
        if cfg!(target_os = "macos")
            && dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
            && let Some(c) = dir.parent()
        {
            if c.parent().is_some_and(has) {
                return true;
            }
            if let Ok(xml) = std::fs::read_to_string(c.join("Info.plist"))
                && let Some(id) = xml
                    .split_once("<key>CFBundleIdentifier</key>")
                    .and_then(|(_, r)| r.split_once("<string>"))
                    .and_then(|(_, r)| r.split_once("</string>"))
                    .map(|(v, _)| v.trim())
            {
                return id == "sh.regents.cloak.dev" || id.starts_with("sh.regents.cloak.dev.");
            }
        }
        false
    })
}
fn is_unavail(c: &str) -> bool {
    matches!(
        c,
        "darkbloom_not_running" | "darkbloom_connection_unsafe" | "darkbloom_connection_invalid"
    )
}
fn fmt_h(h: u8) -> String {
    format!("{:02}:00", h % 24)
}
fn pct(r: f64) -> u64 {
    if !r.is_finite() || r <= 0.0 {
        return 0;
    }
    let s = format!("{:.0}", r.clamp(0.0, 1.0) * 100.0);
    s.parse().unwrap_or(0).min(100)
}
fn fmt_tok(n: u64) -> String {
    match n {
        1_000_000_000.. => format!("{:.1}B", (n as f64) / 1e9),
        1_000_000.. => format!("{:.1}M", (n as f64) / 1e6),
        1_000.. => format!("{:.1}K", (n as f64) / 1e3),
        _ => n.to_string(),
    }
}
fn fmt_ctx(n: u64) -> Option<String> {
    if n >= 1_000_000 && n.is_multiple_of(1_000_000) {
        Some(format!("{}M ctx", n / 1_000_000))
    } else if n >= 1_000_000 {
        Some(format!("{:.1}M ctx", (n as f64) / 1e6))
    } else if n >= 1_000 {
        Some(format!("{}K ctx", n / 1_000))
    } else {
        None
    }
}
fn ins_micros(o: &Value) -> u64 {
    let f = || {
        ju(o, "workMicroUsd")
            .unwrap_or(0)
            .saturating_add(ju(o, "baseRewardMicroUsd").unwrap_or(0))
    };
    ju(o, "totalMicroUsd").unwrap_or_else(f)
}
fn summarize_insights(ins: &Value) -> (u64, u64, u64, u64, Vec<&Value>) {
    let days: Vec<&Value> = arr(ins, "days").iter().rev().take(31).collect();
    let tot = ins.get("totals").filter(|t| t.is_object());
    let sk = |k: &str| {
        days.iter()
            .fold(0u64, |a, d| a.saturating_add(ju(d, k).unwrap_or(0)))
    };
    let sum_u = || {
        days.iter()
            .fold(0u64, |a, d| a.saturating_add(ins_micros(d)))
    };
    let tu = tot.map(ins_micros).unwrap_or_else(sum_u);
    let j = tot
        .and_then(|t| ju(t, "jobs"))
        .unwrap_or_else(|| sk("jobs"));
    let p = tot
        .and_then(|t| ju(t, "promptTokens"))
        .unwrap_or_else(|| sk("promptTokens"));
    let c = tot
        .and_then(|t| ju(t, "completionTokens"))
        .unwrap_or_else(|| sk("completionTokens"));
    (tu, j, p, c, days)
}

pub(crate) fn sanitize_loopback_endpoint(raw: &str) -> Option<String> {
    let t = raw.trim();
    let bad = |b: u8| b.is_ascii_control() || b.is_ascii_whitespace() || b == b'\\';
    if t.is_empty() || t.len() > 256 || t.bytes().any(bad) {
        return None;
    }
    let no_q = t.split(['?', '#']).next().unwrap_or("");
    if !no_q
        .as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
    {
        return None;
    }
    let rest = &no_q[7..];
    let (auth, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
    if auth.is_empty() || auth.contains('@') {
        return None;
    }
    let low = auth.to_ascii_lowercase();
    let port = low
        .strip_prefix("[::1]")
        .or_else(|| low.strip_prefix("127.0.0.1"))
        .or_else(|| low.strip_prefix("localhost"))?;
    if !port.is_empty() {
        let d = port.strip_prefix(':')?;
        let ok = !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
        if !ok || d.parse::<u16>().ok().is_none_or(|p| p == 0) {
            return None;
        }
    }
    Some(format!("http://{auth}{path}"))
}

pub(crate) fn evaluate_darkbloom_lease(
    status: Option<&Value>,
    conn_err: Option<&(u16, String, String)>,
    stale: Option<&str>,
    had_prev: bool,
    preemption: Option<&(&'static str, String)>,
) -> DarkbloomLease {
    let mk = |kind, badge, tone, detail| DarkbloomLease {
        kind,
        badge,
        tone,
        detail,
    };
    let sp = pick(
        had_prev,
        "Last snapshot invalidated",
        "Loopback status unavailable",
    );
    let sb = "Stale / Disconnected";
    let ub = "Unavailable / Not Running";
    let pb = "Paused for foreground Chat / Local AI";
    if let Some(r) = stale {
        return mk(LeaseKind::Stale, sb, T::ErrorRed, format!("{sp}: {r}"));
    }
    if let Some((_, code, det)) = conn_err {
        if is_unavail(code) {
            let not_run = code == "darkbloom_not_running";
            let h = pick(not_run, "Darkbloom not running", "Connection rejected");
            let d = format!("{h} · {det}");
            return mk(
                LeaseKind::Unavailable(pick(not_run, 2, 1)),
                ub,
                T::Neutral,
                d,
            );
        }
        let d = format!("{sp}: {code}: {det}");
        return mk(LeaseKind::Stale, sb, T::ErrorRed, d);
    }
    let Some(st) = status else {
        let d = "Local Darkbloom not checked yet · Click Refresh Local Service.".into();
        return mk(LeaseKind::Unavailable(0), ub, T::Neutral, d);
    };
    let (ag, d) = (obj(st, "actionGraph"), obj(st, "daemon"));
    if !st_run(st) {
        let inst = jb(st, "installed");
        let a = "Installed, control service stopped.";
        let fb = pick(inst, a, "Install Apple-signed Darkbloom.");
        let det = arr(ag, "blockers")
            .first()
            .and_then(|b| js(b, "detail"))
            .unwrap_or_else(|| fb.into());
        return mk(
            LeaseKind::Unavailable(pick(inst, 2, 3)),
            ub,
            T::Neutral,
            det,
        );
    }
    if let Some((src, fg)) = preemption {
        let msg = format!("Yielded by MemoryGovernor for {src} ({fg}).");
        return mk(LeaseKind::Paused, pb, T::SecurityOrange, msg);
    }
    let state = js(d, "state")
        .unwrap_or_else(|| "stopped".into())
        .to_ascii_lowercase();
    if matches!(state.as_str(), "paused" | "yielded" | "preempted") {
        let fg = js(d, "readiness").unwrap_or_else(|| "Paused by local AI or QoS".into());
        let msg = format!("Paused by Darkbloom / MemoryGovernor ({fg}).");
        return mk(LeaseKind::Paused, pb, T::SecurityOrange, msg);
    }
    let (am, pin) = (arr(d, "activeModels"), st_pin(st));
    if matches!(state.as_str(), "running" | "starting") || am.iter().any(|m| jb(m, "serving")) {
        let (ap, ps) = (obj(d, "autopilot"), js(d, "providerStatus"));
        let ap_live = jb(ap, "enabled") && !jb(ap, "paused");
        let e_src = js(ag, "stage").as_deref() == Some("earning")
            || ap_live
            || ps.as_deref() == Some("online");
        let earn = jb(st, "networkServingAllowed")
            && jb(d, "linked")
            && ps.as_deref() != Some("untrusted")
            && e_src;
        let ns: Vec<String> = am
            .iter()
            .filter_map(|m| vs(m, &["displayName", "id"]))
            .collect();
        let mt = if ns.is_empty() {
            "on-demand weights".into()
        } else {
            ns.join(", ")
        };
        let ram = match (jf(obj(d, "memory"), "activeGb"), pin) {
            (Some(a), Some(p)) => format!(" · {a:.1} / {p:.1} GB RAM"),
            (Some(a), None) => format!(" · {a:.1} GB RAM active"),
            (None, Some(p)) => format!(" · {p:.1} GB pin cap"),
            (None, None) => String::new(),
        };
        let mode = pick(earn, "Network earning active", "Local serving active");
        let b = pick(
            earn,
            "Running / Serving · Earning",
            "Running / Serving · Local",
        );
        let det = format!("{mode} ({mt}){ram}. Yields to Local Chat.");
        return mk(LeaseKind::Running(earn), b, T::LiveGreen, det);
    }
    let cnt = ju(ag, "downloadedModelCount").unwrap_or(0) as usize;
    let dl = human_plural(cnt, "downloaded model", "downloaded models");
    let cap = pin.map_or(String::new(), |p| format!(" · {p:.1} GB pin cap"));
    let det = format!("Loopback connected and stopped (0.0 GB leased · {dl}{cap}).");
    mk(LeaseKind::Idle, "Connected · Idle", T::InfoBlue, det)
}

fn parse_models(v: &Value, ap: &Value, net_ok: bool) -> (Vec<DarkbloomModelEntry>, Option<f64>) {
    let (ap_on, sel, pins) = (
        jb(ap, "enabled"),
        st_strs(ap, "selected"),
        st_strs(ap, "pinned"),
    );
    let hc = js(v, "chip");
    let cmap: Vec<(String, u64)> = if net_ok && let Some(host) = hc.as_deref() {
        arr(obj(v, "networkEarnings"), "models")
            .iter()
            .filter_map(|m| {
                let id = js(m, "id")?;
                let hit = arr(m, "byChip")
                    .iter()
                    .find(|c| js(c, "chip").is_some_and(|n| n.eq_ignore_ascii_case(host)))?;
                Some((id, ju(hit, "medianMicroUsdPerMachineDay")?))
            })
            .collect()
    } else {
        Vec::new()
    };
    let ms = arr(v, "models")
        .iter()
        .filter_map(|r| {
            let id = js(r, "id")?;
            let med = cmap
                .iter()
                .find(|(mid, _)| mid.eq_ignore_ascii_case(&id))
                .map(|(_, u)| *u);
            let b_def = |k| jget(r, k).and_then(Value::as_bool).unwrap_or(true);
            Some(DarkbloomModelEntry {
                display_name: vs(r, &["displayName", "name"]).unwrap_or_else(|| id.clone()),
                size_gb: jf(r, "sizeGb"),
                memory_gb: jf(r, "memoryGb"),
                quantization: js(r, "quantization"),
                context_length: ju(r, "contextLength"),
                downloaded: jb(r, "downloaded"),
                serving: jb(r, "serving"),
                loaded: jb(r, "loaded"),
                eligible: b_def("eligible"),
                network: b_def("network"),
                in_autopilot_pool: ap_on && sel.iter().any(|s| s == &id),
                pinned: ap_on && pins.iter().any(|s| s == &id),
                chip_median_micro_usd_day: med,
                id,
            })
        })
        .collect();
    (ms, jf(v, "pinBudgetGb"))
}

pub(crate) fn darkbloom_model_to_work_row(m: &DarkbloomModelEntry) -> WorkItemRow {
    let st = m.status(true);
    let facet = if m.in_autopilot_pool || m.pinned {
        "Autopilot"
    } else {
        pick(m.downloaded, "Downloaded", "All")
    };
    let pl = m.pool().unwrap_or("Not enrolled").into();
    WorkItemRow {
        id: m.id.clone(),
        tab: WorkTabId::Darkbloom,
        title: m.display_name.clone(),
        subtitle: m.sub(true, false),
        identifier: m.id.clone(),
        facet: facet.into(),
        status_label: st.into(),
        amount_micro_usd: m.chip_median_micro_usd_day,
        amount_display: m.earn(true),
        chain_id: None,
        needs_reconcile: false,
        flagged_untrusted: false,
        supports_isolated_draft: false,
        proposal_operation_id: None,
        public_brief: None,
        detail_notes: vec![
            ("Model ID".into(), m.id.clone()),
            ("Status".into(), st.into()),
            ("Autopilot".into(), pl),
        ],
    }
}

fn parse_hour_hhmm(raw: &str) -> Option<u8> {
    let head = raw.trim().split(':').next()?.trim();
    if head.is_empty() || head.len() > 2 || !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    head.parse::<u8>().ok().filter(|&h| h < 24)
}

fn parse_daemon_settings(state: &Value) -> Option<DarkbloomDaemonSettings> {
    let s = state.get("settings").filter(|v| v.is_object())?;
    let revision = js(s, "revision").or_else(|| ju(s, "revision").map(|n| n.to_string()))?;
    let name = js(s, "name");
    let idle_minutes = ju(s, "idleMinutes").and_then(|m| u16::try_from(m.min(240)).ok());
    let auto_update = vb(s, &["autoUpdate"]);
    let startup_preload = vb(s, &["startupPreload"]);
    let raw_sched = s.get("schedule");
    let sched = raw_sched.filter(|v| v.is_object());
    let schedule_enabled = if raw_sched.is_some_and(Value::is_null) {
        Some(false)
    } else {
        sched.and_then(|sc| vb(sc, &["enabled"]))
    };
    let first_win = sched.and_then(|sc| arr(sc, "windows").first());
    let schedule_days = first_win.and_then(|w| {
        let raw_days = st_strs(w, "days");
        let valid: Vec<String> = DAYS
            .iter()
            .filter(|&&id| raw_days.iter().any(|d| d.eq_ignore_ascii_case(id)))
            .map(|&id| id.to_owned())
            .collect();
        (!valid.is_empty()).then_some(valid)
    });
    let schedule_start_hour = first_win
        .and_then(|w| js(w, "start"))
        .and_then(|s| parse_hour_hhmm(&s));
    let schedule_end_hour = first_win
        .and_then(|w| js(w, "end"))
        .and_then(|s| parse_hour_hhmm(&s));
    Some(DarkbloomDaemonSettings {
        revision,
        name,
        idle_minutes,
        auto_update,
        startup_preload,
        schedule_enabled,
        schedule_days,
        schedule_start_hour,
        schedule_end_hour,
    })
}

fn load_verified_loopback_conn(
    home: &Path,
    expected_pid: u32,
) -> Result<DbLoopbackConn, (u16, &'static str, String)> {
    if expected_pid == 0 {
        return Err((
            502,
            "darkbloom_connection_invalid",
            "Missing verified Darkbloom daemon PID.".into(),
        ));
    }
    let path = home
        .join(".darkbloom")
        .join("desktop")
        .join("connection.json");
    let Some((file, meta)) = open_regular_file_no_follow(&path, "Darkbloom connection file")
        .map_err(|e| {
            (
                403,
                "darkbloom_connection_unsafe",
                format!("Refusing Darkbloom connection file: {e}"),
            )
        })?
    else {
        return Err((
            503,
            "darkbloom_not_running",
            "Darkbloom desktop control service is not running on this Mac.".into(),
        ));
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let read_lmeta = || {
            std::fs::symlink_metadata(&path).map_err(|e| {
                (
                    403,
                    "darkbloom_connection_unsafe",
                    format!("Could not verify Darkbloom connection file: {e}"),
                )
            })
        };
        let same_inode = |m: &std::fs::Metadata| {
            !m.file_type().is_symlink()
                && m.dev() == meta.dev()
                && m.ino() == meta.ino()
                && m.uid() == meta.uid()
        };
        let before = read_lmeta()?;
        let owned = cloak_core::storage::unix_socket_owned_by_self(&path);
        let after = read_lmeta()?;
        if !owned || !same_inode(&before) || !same_inode(&after) {
            return Err((
                403,
                "darkbloom_connection_unsafe",
                "Darkbloom connection file is not owned by the current user.".into(),
            ));
        }
        if (meta.mode() & 0o077) != 0 {
            return Err((
                403,
                "darkbloom_connection_unsafe",
                "Darkbloom connection file permissions must be 0600.".into(),
            ));
        }
    }
    if meta.len() > MAX_CONN_JSON_BYTES {
        return Err((
            403,
            "darkbloom_connection_unsafe",
            "Darkbloom connection file exceeds 4 KiB cap.".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_CONN_JSON_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| {
            (
                500,
                "darkbloom_connection_read_failed",
                format!("Could not read Darkbloom connection file: {e}"),
            )
        })?;
    if bytes.len() as u64 > MAX_CONN_JSON_BYTES {
        return Err((
            403,
            "darkbloom_connection_unsafe",
            "Darkbloom connection file exceeded size limit.".into(),
        ));
    }
    let conn: DbLoopbackConn = serde_json::from_slice(&bytes).map_err(|_| {
        (
            502,
            "darkbloom_connection_invalid",
            "Darkbloom connection metadata is malformed.".into(),
        )
    })?;
    let bad_tok =
        conn.token.len() < 32 || conn.token.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0));
    if conn.version != 1 || conn.port == 0 || conn.pid == 0 || bad_tok {
        return Err((
            502,
            "darkbloom_connection_invalid",
            "Invalid Darkbloom control connection metadata.".into(),
        ));
    }
    if conn.pid != expected_pid {
        return Err((
            409,
            "darkbloom_connection_changed",
            "Darkbloom daemon restarted during check. Click Refresh before applying.".into(),
        ));
    }
    Ok(conn)
}

fn decode_chunked_http(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut saw_end = false;
    while i < raw.len() {
        let Some(rel) = raw[i..].windows(2).position(|w| w == b"\r\n") else {
            return Err("Truncated chunk header".into());
        };
        let line = std::str::from_utf8(&raw[i..i + rel]).map_err(|_| "Invalid chunk header")?;
        let hex = line.split(';').next().unwrap_or("").trim();
        let sz = usize::from_str_radix(hex, 16).map_err(|_| "Invalid chunk size")?;
        i += rel + 2;
        if sz == 0 {
            saw_end = true;
            break;
        }
        if i.saturating_add(sz) > raw.len()
            || out.len().saturating_add(sz) > MAX_LOOPBACK_HTTP_BYTES
        {
            return Err("Chunk exceeds response bounds".into());
        }
        out.extend_from_slice(&raw[i..i + sz]);
        i += sz;
        if i + 2 > raw.len() || &raw[i..i + 2] != b"\r\n" {
            return Err("Missing chunk CRLF terminator".into());
        }
        i += 2;
    }
    if !saw_end {
        return Err("Missing zero-length terminating chunk".into());
    }
    Ok(out)
}

fn scrub_conn_text(raw: &str, token: &str) -> String {
    let trimmed = raw.trim();
    if token.is_empty() {
        redact_diagnostic_text(trimmed)
    } else {
        redact_diagnostic_text(&trimmed.replace(token, "[redacted]"))
    }
}

fn loopback_control_json(
    conn: &DbLoopbackConn,
    method: &str,
    path: &str,
    body: Option<&Value>,
    cancel: Option<&AtomicBool>,
) -> Result<Value, (u16, &'static str, String)> {
    let bad_path = !path.starts_with("/control/v1/")
        || path.bytes().any(|b| matches!(b, b'\r' | b'\n' | b' ' | 0));
    if bad_path {
        return Err((
            400,
            "invalid_control_path",
            "Invalid Darkbloom control API path.".into(),
        ));
    }
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err((499, "darkbloom_cancelled", "Request cancelled.".into()));
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], conn.port));
    let mut stream = TcpStream::connect_timeout(&addr, LOOPBACK_CONNECT_TIMEOUT).map_err(|_| {
        (
            503,
            "darkbloom_unreachable",
            "Could not connect to Darkbloom local control API on 127.0.0.1.".into(),
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = stream.set_write_timeout(Some(LOOPBACK_IO_TIMEOUT));
    let payload = match body {
        Some(v) => serde_json::to_vec(v).map_err(|e| (400, "invalid_request", e.to_string()))?,
        None => Vec::new(),
    };
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\n\
         Accept: application/json\r\nConnection: close\r\n",
        conn.port, conn.token
    );
    if !payload.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .and_then(|_| {
            if payload.is_empty() {
                Ok(())
            } else {
                stream.write_all(&payload)
            }
        })
        .map_err(|_| {
            (
                503,
                "darkbloom_io_error",
                "Failed writing request to local Darkbloom control API.".into(),
            )
        })?;
    let max_total = MAX_LOOPBACK_HTTP_BYTES + 65_536;
    let deadline = Instant::now() + LOOPBACK_IO_TIMEOUT;
    let mut raw = Vec::new();
    let mut hdr_info: Option<(usize, u16, bool, Option<usize>)> = None;
    let mut buf = [0u8; 8192];
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err((499, "darkbloom_cancelled", "Request cancelled.".into()));
        }
        if Instant::now() >= deadline {
            return Err((
                504,
                "darkbloom_timeout",
                "Timed out waiting for local Darkbloom control API.".into(),
            ));
        }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if raw.len().saturating_add(n) > max_total {
                    return Err((
                        502,
                        "darkbloom_response_too_large",
                        "Darkbloom response exceeded 2 MiB limit.".into(),
                    ));
                }
                raw.extend_from_slice(&buf[..n]);
                if hdr_info.is_none()
                    && let Some(he) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let hdr_txt = String::from_utf8_lossy(&raw[..he]);
                    let mut lines = hdr_txt.lines();
                    let status: u16 = lines
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .and_then(|s| s.parse::<u16>().ok())
                        .unwrap_or(502);
                    let (mut chunked, mut cl) = (false, None);
                    for l in lines {
                        if let Some((k, v)) = l.split_once(':') {
                            if k.eq_ignore_ascii_case("transfer-encoding")
                                && v.to_ascii_lowercase().contains("chunked")
                            {
                                chunked = true;
                            } else if k.eq_ignore_ascii_case("content-length") {
                                let parsed = v.trim().parse::<usize>().map_err(|_| {
                                    (
                                        502,
                                        "darkbloom_bad_response",
                                        "Invalid Content-Length header from Darkbloom.".into(),
                                    )
                                })?;
                                if parsed > MAX_LOOPBACK_HTTP_BYTES {
                                    return Err((
                                        502,
                                        "darkbloom_response_too_large",
                                        "Darkbloom response exceeded 2 MiB limit.".into(),
                                    ));
                                }
                                cl = Some(parsed);
                            }
                        }
                    }
                    hdr_info = Some((he, status, chunked, cl));
                }
                if let Some((he, _, chunked, cl)) = hdr_info {
                    let body_len = raw.len().saturating_sub(he + 4);
                    if !chunked && cl.is_some_and(|need| body_len >= need) {
                        break;
                    }
                    if chunked
                        && raw.ends_with(b"\r\n\r\n")
                        && decode_chunked_http(&raw[he + 4..]).is_ok()
                    {
                        break;
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => {
                return Err((
                    503,
                    "darkbloom_io_error",
                    "Failed reading response from local Darkbloom control API.".into(),
                ));
            }
        }
    }
    let Some((hdr_end, status, chunked, content_len)) = hdr_info else {
        return Err((
            502,
            "darkbloom_bad_response",
            "Malformed HTTP response from local Darkbloom control API.".into(),
        ));
    };
    let slice = &raw[hdr_end + 4..];
    let body_bytes = if chunked {
        decode_chunked_http(slice).map_err(|e| {
            (
                502,
                "darkbloom_bad_response",
                format!("Invalid chunked response: {e}"),
            )
        })?
    } else if let Some(need) = content_len {
        if slice.len() < need {
            return Err((
                502,
                "darkbloom_bad_response",
                "Truncated HTTP response from local Darkbloom control API.".into(),
            ));
        }
        slice[..need].to_vec()
    } else if slice.len() > MAX_LOOPBACK_HTTP_BYTES {
        return Err((
            502,
            "darkbloom_response_too_large",
            "Darkbloom response exceeded 2 MiB limit.".into(),
        ));
    } else {
        slice.to_vec()
    };
    if !(200..300).contains(&status) {
        let parsed = serde_json::from_slice::<Value>(&body_bytes).ok();
        let detail = parsed
            .as_ref()
            .and_then(|p| p.get("error").or_else(|| p.get("message")))
            .and_then(Value::as_str)
            .or_else(|| std::str::from_utf8(&body_bytes).ok())
            .map(|s| scrub_conn_text(s, &conn.token))
            .filter(|s| !s.is_empty())
            .map(|s| end_truncate(&s, 240))
            .unwrap_or_else(|| format!("Darkbloom control API returned HTTP {status}."));
        return Err((status, "darkbloom_api_error", detail));
    }
    if body_bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice::<Value>(&body_bytes).map_err(|_| {
        (
            502,
            "darkbloom_bad_response",
            "Darkbloom control API returned malformed JSON.".into(),
        )
    })
}

fn is_revision_conflict_error(status: u16, detail: &str) -> bool {
    if matches!(status, 409 | 412) {
        return true;
    }
    if !matches!(status, 0 | 200 | 400 | 422) {
        return false;
    }
    let low = detail.to_ascii_lowercase();
    ["revision", "conflict", "stale"]
        .iter()
        .any(|pat| low.contains(pat))
}

fn is_unsupported_settings_error(status: u16, detail: &str) -> bool {
    if matches!(status, 404 | 405 | 501) {
        return true;
    }
    if matches!(status, 0 | 200 | 400 | 422) && !is_revision_conflict_error(status, detail) {
        let low = detail.to_ascii_lowercase();
        return [
            "unknown action",
            "unsupported action",
            "unrecognized action",
            "unimplemented",
            "not implemented",
            "not supported",
        ]
        .iter()
        .any(|pat| low.contains(pat))
            || low == "invalid action";
    }
    false
}

struct SettingsApplyRequest<'a> {
    dir: &'a Path,
    home: &'a Path,
    ctx: &'a DomainMcpCallContext,
    base: &'a DarkbloomUiSettings,
    draft: &'a DarkbloomUiSettings,
    expected_rev: Option<&'a str>,
    known_name: Option<&'a str>,
    max_cap_gb: u16,
    cancel: &'a AtomicBool,
}

fn apply_darkbloom_settings_blocking(req: &SettingsApplyRequest<'_>) -> SettingsApplyOutcome {
    let (dir, home, ctx, base, draft, max_cap_gb) = (
        req.dir,
        req.home,
        req.ctx,
        req.base,
        req.draft,
        req.max_cap_gb,
    );
    if req.cancel.load(Ordering::Acquire) {
        return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
    }
    let status =
        match dispatch_darkbloom_mcp_tool(dir, home, "cloak_darkbloom_status", &json!({}), ctx) {
            Ok(v) => v,
            Err((_, _, m)) => return SettingsApplyOutcome::Failed(redact_diagnostic_text(&m)),
        };
    if !st_run(&status) {
        return SettingsApplyOutcome::Failed(
            "Darkbloom local daemon is not running on 127.0.0.1. Start Darkbloom and refresh."
                .into(),
        );
    }
    let Some(verified_pid) = ju(obj(&status, "daemon"), "pid").and_then(|p| u32::try_from(p).ok())
    else {
        return SettingsApplyOutcome::Failed("Darkbloom status missing live daemon PID.".into());
    };
    let conn = match load_verified_loopback_conn(home, verified_pid) {
        Ok(c) => c,
        Err((_, _, m)) => return SettingsApplyOutcome::Failed(redact_diagnostic_text(&m)),
    };
    if req.cancel.load(Ordering::Acquire) {
        return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
    }
    let live_state =
        match loopback_control_json(&conn, "GET", "/control/v1/state", None, Some(req.cancel)) {
            Ok(v) => v,
            Err((_, _, m)) => return SettingsApplyOutcome::Failed(redact_diagnostic_text(&m)),
        };
    let live_ds = parse_daemon_settings(&live_state);
    let Some(live_ds) = live_ds else {
        if req.cancel.load(Ordering::Acquire) {
            return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
        }
        return match DarkbloomUiSettings::save_field_scoped_merge(dir, base, draft, max_cap_gb) {
            Ok(merged) => SettingsApplyOutcome::SavedLocallyUnsupported { merged },
            Err(e) => SettingsApplyOutcome::Failed(e),
        };
    };
    match req.expected_rev {
        Some(exp) if exp != live_ds.revision => {
            let detail = format!(
                "Darkbloom settings changed outside Cloak (expected revision {}, \
                 live daemon is {}). Click Refresh or Reload Daemon Settings before saving.",
                end_truncate(exp, 20),
                end_truncate(&live_ds.revision, 20),
            );
            return SettingsApplyOutcome::Conflict {
                detail,
                live_daemon_settings: Some(live_ds),
            };
        }
        None => {
            let detail = format!(
                "Live Darkbloom daemon is at revision {}, but Cloak had not synced daemon \
                 settings yet. Click Refresh before saving to avoid overwriting daemon settings.",
                end_truncate(&live_ds.revision, 20),
            );
            return SettingsApplyOutcome::Conflict {
                detail,
                live_daemon_settings: Some(live_ds),
            };
        }
        Some(_) => {}
    }
    if req.cancel.load(Ordering::Acquire) {
        return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
    }
    let resolved_name = live_ds
        .name
        .as_deref()
        .or(req.known_name)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("this-mac");
    let final_name: String = resolved_name.chars().take(80).collect();
    let days_ordered: Vec<&str> = DAYS
        .iter()
        .copied()
        .filter(|id| {
            draft
                .schedule_days
                .iter()
                .any(|d| d.eq_ignore_ascii_case(id))
        })
        .collect();
    let windows = if draft.schedule_enabled && !days_ordered.is_empty() {
        vec![json!({
            "days": days_ordered,
            "start": fmt_h(draft.schedule_start_hour),
            "end": fmt_h(draft.schedule_end_hour),
        })]
    } else {
        Vec::new()
    };
    let idle_minutes = if draft.idle_unload_enabled {
        draft.idle_unload_minutes
    } else {
        0
    };
    let action_id = Uuid::new_v4().to_string();
    let payload = json!({
        "id": action_id,
        "action": "settings",
        "revision": live_ds.revision,
        "name": final_name,
        "idle_minutes": idle_minutes,
        "auto_update": draft.auto_update,
        "startup_preload": draft.startup_preload,
        "schedule": {
            "enabled": draft.schedule_enabled,
            "windows": windows,
        },
    });
    let save_unsupported = || {
        if req.cancel.load(Ordering::Acquire) {
            return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
        }
        match DarkbloomUiSettings::save_field_scoped_merge(dir, base, draft, max_cap_gb) {
            Ok(merged) => SettingsApplyOutcome::SavedLocallyUnsupported { merged },
            Err(e) => SettingsApplyOutcome::Failed(e),
        }
    };
    let classify_rejection =
        |status: u16, msg: String, live_fallback: Option<DarkbloomDaemonSettings>| {
            if is_unsupported_settings_error(status, &msg) {
                return save_unsupported();
            }
            if is_revision_conflict_error(status, &msg) {
                let latest = if req.cancel.load(Ordering::Acquire) {
                    None
                } else {
                    loopback_control_json(&conn, "GET", "/control/v1/state", None, Some(req.cancel))
                        .ok()
                        .and_then(|v| parse_daemon_settings(&v))
                }
                .or(live_fallback);
                return SettingsApplyOutcome::Conflict {
                    detail: format!(
                        "Darkbloom settings revision conflict ({msg}). Click Refresh before saving."
                    ),
                    live_daemon_settings: latest,
                };
            }
            SettingsApplyOutcome::Failed(msg)
        };
    let mut live_baseline = base.clone();
    live_ds.apply_to(&mut live_baseline, max_cap_gb);
    let native_changed = !live_baseline.native_daemon_fields_eq(draft);
    let submitted_rev = live_ds.revision.clone();
    match loopback_control_json(
        &conn,
        "POST",
        "/control/v1/actions",
        Some(&payload),
        Some(req.cancel),
    ) {
        Ok(ack) => {
            let ack_state = js(&ack, "state").unwrap_or_default().to_ascii_lowercase();
            let op_id = js(&ack, "id").unwrap_or(action_id);
            if matches!(ack_state.as_str(), "failed" | "rejected" | "error") {
                let msg = js(&ack, "message")
                    .or_else(|| js(&ack, "error"))
                    .map(|m| end_truncate(&scrub_conn_text(&m, &conn.token), 240))
                    .unwrap_or_else(|| "Darkbloom rejected settings update.".into());
                return classify_rejection(0, msg, Some(live_ds));
            }
            let is_async_ack = matches!(ack_state.as_str(), "running" | "queued" | "pending");
            let delays: &[u64] = if is_async_ack {
                &[0, 100, 150, 150, 200]
            } else {
                &[0]
            };
            let mut new_ds: Option<DarkbloomDaemonSettings> = None;
            let mut last_op_state: Option<String> = None;
            for &delay_ms in delays {
                if delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
                if req.cancel.load(Ordering::Acquire) {
                    return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
                }
                let Ok(st) = loopback_control_json(
                    &conn,
                    "GET",
                    "/control/v1/state",
                    None,
                    Some(req.cancel),
                ) else {
                    break;
                };
                if let Some(op) = arr(&st, "operations")
                    .iter()
                    .find(|o| js(o, "id").as_deref() == Some(op_id.as_str()))
                {
                    let os = js(op, "state").unwrap_or_default().to_ascii_lowercase();
                    if matches!(os.as_str(), "failed" | "rejected" | "error") {
                        let msg = js(op, "message")
                            .or_else(|| js(op, "error"))
                            .map(|m| end_truncate(&scrub_conn_text(&m, &conn.token), 240))
                            .unwrap_or_else(|| "Darkbloom rejected settings update.".into());
                        let latest = parse_daemon_settings(&st).or(Some(live_ds));
                        return classify_rejection(0, msg, latest);
                    }
                    last_op_state = Some(os);
                }
                if let Some(ds) = parse_daemon_settings(&st) {
                    let rev_changed = ds.revision != submitted_rev;
                    new_ds = Some(ds);
                    if rev_changed {
                        break;
                    }
                }
                if last_op_state
                    .as_deref()
                    .is_some_and(|s| matches!(s, "succeeded" | "completed" | "done"))
                {
                    break;
                }
            }
            if req.cancel.load(Ordering::Acquire) {
                return SettingsApplyOutcome::Failed("Settings apply cancelled.".into());
            }
            let merged = match DarkbloomUiSettings::save_field_scoped_merge_with_daemon(
                dir,
                base,
                draft,
                Some(&live_ds),
                max_cap_gb,
            ) {
                Ok(m) => m,
                Err(e) => {
                    return SettingsApplyOutcome::Failed(format!(
                        "Submitted settings to Darkbloom (action {}), but saving local Cloak \
                         settings failed: {e}. Click Refresh to sync.",
                        end_truncate(&op_id, 18),
                    ));
                }
            };
            let rev_advanced = new_ds.as_ref().is_some_and(|d| d.revision != submitted_rev);
            let op_done = last_op_state
                .as_deref()
                .is_some_and(|s| matches!(s, "succeeded" | "completed" | "done"));
            let pending_daemon_sync = is_async_ack && !rev_advanced && !op_done && native_changed;
            SettingsApplyOutcome::AppliedToDaemon {
                merged,
                new_daemon_settings: new_ds,
                action_id: op_id,
                submitted_rev,
                pending_daemon_sync,
            }
        }
        Err((status, _, detail)) => classify_rejection(status, detail, Some(live_ds)),
    }
}

pub(crate) fn fetch_darkbloom_snapshot_blocking(
    dir: &Path,
    home: &Path,
    ctx: &DomainMcpCallContext,
    win_30d: bool,
    cancel: &AtomicBool,
) -> DarkbloomProbeOutcome {
    let ts = chrono::Local::now().format("%H:%M:%S").to_string();
    let mk = |telemetry, daemon_settings, err, timestamp| DarkbloomProbeOutcome {
        telemetry,
        daemon_settings,
        err,
        timestamp,
    };
    let call = |t, a: Value| dispatch_darkbloom_mcp_tool(dir, home, t, &a, ctx);
    let stopped = || cancel.load(Ordering::Acquire);
    if stopped() {
        return mk(DarkbloomTelemetry::default(), None, None, ts);
    }
    let st = match call("cloak_darkbloom_status", json!({})) {
        Ok(v) => v,
        Err((c, k, m)) => {
            let e = Some((c, k.into(), redact_diagnostic_text(&m)));
            return mk(DarkbloomTelemetry::default(), None, e, ts);
        }
    };
    let mut tel = DarkbloomTelemetry {
        pin_budget_gb: st_pin(&st),
        ..Default::default()
    };
    let net_ok = jb(&st, "networkServingAllowed")
        && !ctx.offline_session_enforced
        && ctx.security_profile == Some(SecurityProfile::PrivateCloud);
    let d = obj(&st, "daemon");
    let (run, lnk, ap_v) = (st_run(&st), jb(d, "linked"), obj(d, "autopilot").clone());
    let verified_pid = ju(d, "pid").and_then(|p| u32::try_from(p).ok());
    tel.status = Some(st);
    if !run || stopped() {
        return mk(tel, None, None, ts);
    }
    let daemon_settings = verified_pid
        .and_then(|pid| load_verified_loopback_conn(home, pid).ok())
        .and_then(|c| {
            loopback_control_json(&c, "GET", "/control/v1/state", None, Some(cancel)).ok()
        })
        .and_then(|v| parse_daemon_settings(&v));
    if stopped() {
        return mk(DarkbloomTelemetry::default(), None, None, ts);
    }
    let ma = json!({ "onlyDownloaded": false, "includeNetworkEarnings": net_ok });
    match call("cloak_darkbloom_models", ma) {
        Ok(v) => {
            let (ms, pb) = parse_models(&v, &ap_v, net_ok);
            tel.models = ms;
            tel.pin_budget_gb = pb.or(tel.pin_budget_gb);
        }
        Err((_, _, m)) => tel.models_error = Some(redact_diagnostic_text(&m)),
    }
    if stopped() {
        return mk(DarkbloomTelemetry::default(), None, None, ts);
    }
    match call(
        "cloak_darkbloom_hardware",
        json!({ "includeCooling": true }),
    ) {
        Ok(v) => {
            tel.hardware = v.get("hardware").filter(|x| x.is_object()).cloned();
            tel.cooling = v.get("cooling").filter(|x| x.is_object()).cloned();
        }
        Err((_, _, m)) => tel.hardware_error = Some(redact_diagnostic_text(&m)),
    }
    if stopped() {
        return mk(DarkbloomTelemetry::default(), None, None, ts);
    }
    if net_ok && lnk {
        let ea = json!({ "window": pick(win_30d, "30d", "7d"), "includeHistory": true });
        match call("cloak_darkbloom_earnings", ea) {
            Ok(v) => tel.earnings = Some(v),
            Err((_, _, m)) => tel.earnings_error = Some(redact_diagnostic_text(&m)),
        }
    }
    mk(tel, daemon_settings, None, ts)
}

#[cfg(not(any(debug_assertions, feature = "fixture-pilot")))]
fn build_break_ui_preview(_: BreakUiMode, _: bool, _: bool) -> DarkbloomTelemetry {
    DarkbloomTelemetry::default()
}

#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
const PREVIEW_SEED: &str = concat!(
    r#"{"st":{"installed":true,"daemonRunning":true,"networkServingAllowed":true,"#,
    r#""daemon":{"pid":42420,"version":"0.11.5","state":"running","linked":true,"#,
    r#""providerStatus":"online","providerName":"studio-mac","#,
    r#""endpointBaseUrl":"http://127.0.0.1:41234/v1","#,
    r#""memory":{"totalGb":128,"pinBudgetGb":96,"activeGb":18.4},"#,
    r#""autopilot":{"enabled":true,"paused":false,"phase":"serving","#,
    r#""selected":["qwen3-0","qwen3-1"],"pinned":["qwen3-0"]},"#,
    r#""activeModels":[{"displayName":"Preview MLX #1","serving":true}],"#,
    r#""activity":{"requests":142,"processedOutputTokens":420000,"cachedInputTokens":88000,"#,
    r#""earningsMicroUsd":4250000,"models":[{"running":2,"waiting":0}]},"#,
    r#""metrics":{"tokensPerSecond":64.8,"uptimeSeconds":7200}},"#,
    r#""actionGraph":{"stage":"earning","downloadedModelCount":2,"eligibleModelCount":2}},"#,
    r#""hw":{"topology":{"chip":"Apple M4 Max","gpu":{"cores":40,"maxMhz":1578},"#,
    r#""memory":{"totalGb":128},"ane":{"present":true}},"#,
    r#""sample":{"gpu":{"utilization":0.42,"providerShare":0.38,"memoryInUseGb":18.4,"#,
    r#""powerW":26.5,"frequencyMhz":1398},"memory":{"bandwidthGbps":284,"usedGb":41.2,"#,
    r#""wiredGb":22,"pressure":"normal"},"cpu":{"load":[0.18,0.18]},"#,
    r#""ane":{"active":0.05,"powerW":0.4},"thermal":{"state":"nominal"},"provider":{"running":true}}},"#,
    r#""cool":{"supported":true,"mode":"auto","enabled":false,"temperature":54,"#,
    r#""fans":[{"name":"Main Fan","rpm":1350,"maxRpm":5600}]},"#,
    r#""earn":{"window":"7d","cloud":{"linked":true,"balanceMicroUsd":12450000,"#,
    r#""weekMicroUsd":4250000,"lifetimeMicroUsd":48900000,"localDayMicroUsd":1150000,"#,
    r#""settledRecords":84,"machines":[{"name":"Studio Mac","chip":"Apple M4 Max","#,
    r#""status":"online","models":["qwen3"],"dayMicroUsd":1150000,"requests24h":39}]},"#,
    r#""insights":{"totals":{"totalMicroUsd":4250000,"jobs":84,"promptTokens":920000,"#,
    r#""completionTokens":420000},"days":[{"date":"2026-12-16","totalMicroUsd":1150000,"#,
    r#""jobs":19,"promptTokens":210000,"completionTokens":95000}]},"#,
    r#""requestHistory":{"records":[{"model":"qwen3-8b","outcome":"settled","#,
    r#""inputTokens":1240,"outputTokens":480,"durationMs":1420,"earningsMicroUsd":4200}]}}}"#
);

#[cfg(any(debug_assertions, feature = "fixture-pilot"))]
fn build_break_ui_preview(mode: BreakUiMode, net_ok: bool, win_30d: bool) -> DarkbloomTelemetry {
    if mode == BreakUiMode::Empty {
        let st =
            json!({ "installed": true, "daemonRunning": false, "networkServingAllowed": net_ok });
        return DarkbloomTelemetry {
            status: Some(st),
            ..Default::default()
        };
    }
    let mut r: Value = serde_json::from_str(PREVIEW_SEED).unwrap_or(Value::Null);
    let w = mode == BreakUiMode::WorstCase;
    let n = match mode {
        BreakUiMode::Huge => 30,
        BreakUiMode::One => 1,
        _ => 2,
    };
    let big = pick(w, 999_999_990_000u64, 4_250_000);
    r["st"]["networkServingAllowed"] = json!(net_ok);
    r["st"]["actionGraph"]["stage"] = json!(pick(net_ok, "earning", "serving_local"));
    r["st"]["actionGraph"]["downloadedModelCount"] = json!(2.min(n));
    r["st"]["actionGraph"]["eligibleModelCount"] = json!(n.min(20));
    r["earn"]["window"] = json!(pick(win_30d, "30d", "7d"));
    if w {
        r["st"]["daemon"]["providerName"] = json!(format!("{WORST_NAME} <b>raw</b>"));
        r["st"]["daemon"]["activity"]["requests"] = json!(9_999_999u64);
        r["st"]["daemon"]["activity"]["earningsMicroUsd"] = json!(big);
        r["hw"]["topology"]["chip"] = json!(format!("Apple M4 Ultra · {WORST_NAME}"));
        r["hw"]["sample"]["gpu"]["utilization"] = json!(1.0);
        r["cool"]["temperature"] = json!(94.5);
        r["cool"]["fans"][0]["rpm"] = json!(5400.0);
        r["earn"]["cloud"]["balanceMicroUsd"] = json!(big);
        r["earn"]["cloud"]["machines"][0]["name"] = json!(WORST_NAME);
    }
    let med = pick(w, big, 1_850_000);
    let (mut ms, mut em) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for i in 0..n {
        let long_id = "mlx-community/UnbreakableSuperLongModelId-0123456789-4bit";
        let id = pick(w && i == 0, long_id.into(), format!("qwen3-{i}"));
        let nm = pick(
            w && i == 0,
            format!("{WORST_CJK_RTL} · Qwen3"),
            format!("Preview MLX #{}", i + 1),
        );
        ms.push(json!({
            "id": id, "displayName": nm, "sizeGb": 8.2 + i as f64, "memoryGb": 10.0 + i as f64,
            "quantization": "4-bit", "contextLength": 131072, "downloaded": i < 2,
            "serving": i == 0, "loaded": i == 0, "eligible": i < 20, "network": true
        }));
        em.push(json!({ "id": id, "byChip": [{ "chip": "Apple M4 Max", "medianMicroUsdPerMachineDay": med }] }));
    }
    let cat = json!({ "pinBudgetGb": 96.0, "chip": "Apple M4 Max", "models": ms, "networkEarnings": { "models": em } });
    let ap = obj(obj(&r["st"], "daemon"), "autopilot");
    let (models, pin_budget_gb) = parse_models(&cat, ap, net_ok);
    DarkbloomTelemetry {
        status: Some(r["st"].take()),
        models,
        pin_budget_gb,
        hardware: Some(r["hw"].take()),
        cooling: Some(r["cool"].take()),
        earnings: net_ok.then(|| r["earn"].take()),
        ..Default::default()
    }
}

fn cloud_on(s: &ServiceSnapshot) -> bool {
    !s.offline_session_enforced && s.security_profile == SecurityProfile::PrivateCloud
}
pub(crate) fn posture_eq(l: &ServiceSnapshot, c: (u64, u64, SecurityProfile, bool)) -> bool {
    let g = !l.locked && l.policy_epoch == c.0 && l.service_generation == c.1;
    g && l.security_profile == c.2 && l.offline_session_enforced == c.3
}
pub(crate) fn probe_darkbloom_running_blocking(
    dir: &Path,
    home: &Path,
    ctx: &DomainMcpCallContext,
) -> bool {
    let conn_path = home
        .join(".darkbloom")
        .join("desktop")
        .join("connection.json");
    if std::fs::symlink_metadata(&conn_path).is_err() {
        return false;
    }
    dispatch_darkbloom_mcp_tool(dir, home, "cloak_darkbloom_status", &json!({}), ctx).is_ok_and(
        |st| {
            matches!(
                evaluate_darkbloom_lease(Some(&st), None, None, false, None).kind,
                LeaseKind::Running(_)
            )
        },
    )
}
fn links_ok(s: &AppSession) -> bool {
    !s.locked && !s.offline_session_enforced && s.security_profile != SecurityProfile::LocalOnly
}
fn pause_copy(s: &AppSession) -> (&'static str, &'static str) {
    if s.locked {
        (
            "Session locked",
            "Unlock Cloak to inspect Darkbloom or change controls.",
        )
    } else if s.offline_session_enforced {
        (
            "Offline Session active",
            "Pauses Darkbloom Earn until turned off in Settings.",
        )
    } else if s.security_profile == SecurityProfile::LocalOnly {
        (
            "Local only pauses Earn",
            "Switch to Cloud allowed in Settings to earn.",
        )
    } else {
        (
            "Anonymous only pauses Earn",
            "Darkbloom Earn needs Cloud allowed in Settings.",
        )
    }
}
fn sec(ix: usize, rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let (id, t, s) = split3(SECS[ix]);
    action_group(id, t, (!s.is_empty()).then(|| s.into()), rows, cx)
}
fn act_banner(
    id: &'static str,
    tone: T,
    t: impl Into<SharedString>,
    d: impl Into<SharedString>,
    act: Option<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let head = div().text_xs().font_semibold().child(t.into());
    let body = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(head)
        .child(quiet_value(d, cx));
    let bc = rgb(tone.border_hex(cx.theme().is_dark()));
    wrap_bar()
        .id(id)
        .px_3()
        .py_2()
        .justify_between()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(bc)
        .child(body)
        .when_some(act, |b, a| b.child(a))
}
fn card1(
    id: &'static str,
    t: &str,
    d: impl Into<SharedString>,
    act: AnyElement,
    cx: &App,
) -> Stateful<Div> {
    grouped_rows(id, [row_sub(t, d, act, cx)], cx)
}
fn db_btn(cmd: C, st: B, dis: bool, cx: &mut Cx) -> AnyElement {
    let (id, lbl) = cmd.id_lbl();
    let on = cx.listener(move |this, _, w, cx| this.exec_db_cmd(cmd.clone(), w, cx));
    btn(format!("darkbloom-{id}"), lbl, st, dis, on).into_any_element()
}
fn db_g(c: C, cx: &mut Cx) -> AnyElement {
    db_btn(c, B::Ghost, false, cx)
}
fn db_b(c: C, dis: bool, cx: &mut Cx) -> AnyElement {
    db_btn(c, B::Ghost, dis, cx)
}
fn db_p(c: C, dis: bool, cx: &mut Cx) -> AnyElement {
    db_btn(c, B::Primary, dis, cx)
}
fn db_s(c: C, on: bool, dis: bool, cx: &mut Cx) -> AnyElement {
    db_btn(c, pick(on, B::Primary, B::Ghost), dis, cx)
}

impl WorkWorkbenchView {
    fn exec_db_cmd(&mut self, cmd: C, w: &mut Window, cx: &mut Cx) {
        match cmd {
            C::Refresh(_, _) => self.refresh_darkbloom_state(cx),
            C::Tab(_, t) => {
                self.darkbloom.sub_tab = t;
                cx.notify();
            }
            C::Settings(_) => self.open_global_settings(w, cx),
            C::LocalModels(_) => {
                if let Some(ws) = self.workspace.upgrade() {
                    let (t, r) = ("Work → Darkbloom", "cloak://work/darkbloom");
                    ws.update(cx, |ws, cx| ws.open_local_models_with_return(t, r, w, cx));
                }
            }
            C::Funds => {
                if let Some(ws) = self.workspace.upgrade() {
                    let sp = CloakSphere::PrivateFunds;
                    ws.update(cx, |ws, cx| ws.select_sphere(sp, w, cx));
                }
            }
            C::WorkTab(tab) => self.select_tab(tab, w, cx),
            C::Mode(m) => self.select_darkbloom_serving_mode(m, cx),
            C::Confirm(_) => self.confirm_darkbloom_action(cx),
            C::Cancel => {
                self.darkbloom.pending_confirm = None;
                cx.notify();
            }
            C::Ap(op) => self.run_darkbloom_autopilot(op, cx),
            C::Pin(_, id, p) => {
                let op = if p { ApOp::Unpin(id) } else { ApOp::Pin(id) };
                self.run_darkbloom_autopilot(op, cx);
            }
            C::Validate(_, id, _) => self.run_darkbloom_switch_model(id, true, cx),
            C::Switch(_, id, nm) => self.request_darkbloom_switch_model(id, nm, cx),
            C::Docs(_) => self.request_darkbloom_external_url(DOCS_URL, cx),
            C::Console => self.request_darkbloom_external_url(CONSOLE_URL, cx),
            C::Copy(tag, val) => {
                let a = format!("Copied loopback endpoint: {val}");
                let b = format!("Copied {val} to clipboard.");
                cx.write_to_clipboard(ClipboardItem::new_string(val));
                self.darkbloom.pending_confirm = None;
                self.succeed(pick(tag == 2, a, b), cx);
            }
            C::Day(d) => self.mutate_db("Updated Serving Schedule days.", |s| s.toggle_day(d), cx),
            C::Hour(q, st, d) => {
                let m = pick(q, "Updated Quiet Hours.", "Updated Serving Window.");
                self.mutate_db(m, |s| s.step_hour(q, st, d), cx);
            }
            C::Ram(iu, d) => {
                let cap = self.darkbloom.max_ram_cap_gb();
                self.mutate_db_fn(move |s| s.step_ram(iu, d, cap), cx);
            }
            C::Reset => {
                self.darkbloom.pending_confirm = None;
                let m = "Reset Darkbloom draft controls & limits to defaults.";
                self.mutate_db(m, |s| *s = Default::default(), cx);
            }
            C::DiscardDraft(_) => self.discard_darkbloom_draft(cx),
            C::SaveToDaemon(_, _) => self.save_darkbloom_settings_to_daemon(cx),
            C::SaveLocalOnly => self.save_darkbloom_settings_locally(cx),
        }
    }

    pub(crate) fn detect_fg_preemption(&self) -> Option<(&'static str, String)> {
        let ws = self.service.workspace_agent_snapshot();
        let routes = self.service.workspace_route_catalog();
        if let Some(t) = &ws.active_thread
            && t.run_state.is_active()
            && !t.locked_route.as_ref().is_some_and(|r| r.is_cloud)
            && !routes
                .iter()
                .any(|r| r.route_id == t.selected_route_id && r.is_cloud)
        {
            let d = format!("{} ({})", t.selected_model, t.run_state.label());
            return Some(("Foreground Local Chat", d));
        }
        if let Some(m) = ws.local_models.iter().find(|m| m.running) {
            let mem = pick(
                m.total_bytes > 0,
                format_bytes(m.total_bytes),
                "active".into(),
            );
            return Some((
                "Local AI Runtime",
                format!("{} resident ({mem})", m.display_name),
            ));
        }
        if let Some(p) = self.service.active_prover_lease() {
            let dr = pick(p.stop_pending, ", draining", "");
            let d = format!("Prover {} (#{}{dr})", p.job_id, p.lease_id);
            return Some(("MemoryGovernor Prover Lease", d));
        }
        let b = self.darkbloom.active_local_benchmark.as_ref()?;
        Some(("Local → Models Benchmark", b.clone()))
    }

    pub(crate) fn live_darkbloom_lease_state(&self) -> DarkbloomLease {
        let (pre, db) = (self.detect_fg_preemption(), &self.darkbloom);
        let st = db.telemetry.status.as_ref();
        let ce = db.connection_error.as_ref();
        let sr = db.stale_reason.as_deref();
        evaluate_darkbloom_lease(st, ce, sr, db.had_previous_snapshot, pre.as_ref())
    }

    pub(crate) fn maybe_auto_refresh_darkbloom(&mut self, s: &AppSession, cx: &mut Cx) {
        let host = is_apple_silicon_host(self.service.platform_capabilities());
        let ok = self.is_visible
            && self.active_tab == WorkTabId::Darkbloom
            && self.break_ui_mode(cx) == BreakUiMode::Normal
            && host
            && !s.locked
            && self.is_network_allowed(s)
            && !self.darkbloom.auto_refresh_done
            && !self.darkbloom.probe.busy;
        if ok {
            self.refresh_darkbloom_state(cx);
        }
    }
    pub(crate) fn maybe_auto_refresh_darkbloom_from_session(&mut self, cx: &mut Cx) {
        let s = self.session.read(cx).clone();
        self.maybe_auto_refresh_darkbloom(&s, cx);
    }

    fn has_dl(&self, id: &str) -> bool {
        self.darkbloom
            .telemetry
            .models
            .iter()
            .any(|m| m.id == id && m.downloaded)
    }
    fn can_switch(&self, id: &str) -> Result<(), String> {
        let Some(m) = self.darkbloom.telemetry.models.iter().find(|m| m.id == id) else {
            return Err(format!("Model '{id}' is not downloaded on this Mac."));
        };
        if !m.downloaded {
            Err(format!("Model '{id}' is not downloaded on this Mac."))
        } else if m.serving {
            Err(format!("Model '{id}' is already serving."))
        } else if !m.eligible {
            Err(format!("Model '{id}' exceeds the current RAM limit."))
        } else {
            Ok(())
        }
    }
    fn snap_unlocked(&mut self, msg: &str, cx: &mut Cx) -> Option<ServiceSnapshot> {
        let s = self.snapshot_or_fail(cx)?;
        if s.locked {
            self.fail(msg, cx);
            return None;
        }
        Some(s)
    }
    fn arm_confirm(&mut self, c: DarkbloomConfirm, cx: &mut Cx) {
        self.darkbloom.pending_confirm = Some(c);
        self.error_notice = None;
        cx.notify();
    }
    fn db_ready(
        &mut self,
        msg: &str,
        cx: &mut Cx,
    ) -> Option<(ServiceSnapshot, PathBuf, PathBuf, DomainMcpCallContext)> {
        let host = is_apple_silicon_host(self.service.platform_capabilities());
        if !self.is_visible || self.active_tab != WorkTabId::Darkbloom || !host {
            return None;
        }
        let snap = self.snap_unlocked(msg, cx)?;
        let Some(data) = self.data_dir() else {
            self.fail("Profile data directory is unavailable.", cx);
            return None;
        };
        let home = self.user_home_dir(&data);
        let ctx = self.darkbloom_mcp_ctx(&AppSession::from_snapshot(&snap));
        Some((snap, data, home, ctx))
    }

    fn spawn_db_slot<R: Send + 'static>(
        &mut self,
        ctrl: bool,
        snap: &ServiceSnapshot,
        cancel: Option<Arc<AtomicBool>>,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut Self, Option<R>, &mut Cx) + 'static,
        cx: &mut Cx,
    ) {
        let g = if ctrl {
            self.darkbloom.active_validate_id = None;
            self.darkbloom.control.cancel()
        } else {
            self.darkbloom.cancel_in_flight()
        };
        let cap = (
            snap.policy_epoch,
            snap.service_generation,
            snap.security_profile,
            snap.offline_session_enforced,
        );
        let (tx, rx) = sync_channel(1);
        let join = self
            .service
            .runtime_bridge()
            .handle()
            .spawn_blocking(move || _ = tx.send(work()));
        let task = cx.spawn(async move |weak, cx| {
            let out = loop {
                match rx.try_recv() {
                    Ok(v) => break Some(v),
                    Err(TryRecvError::Disconnected) => break None,
                    Err(TryRecvError::Empty) => {
                        let t = Duration::from_millis(12);
                        cx.background_executor().timer(t).await;
                    }
                }
            };
            let _ = weak.update(cx, |this, cx| {
                let slot = this.darkbloom.slot(ctrl);
                if slot.gen_id != g {
                    return;
                }
                slot.finish();
                if ctrl {
                    this.darkbloom.active_validate_id = None;
                }
                let live = this
                    .service
                    .snapshot()
                    .ok()
                    .is_some_and(|l| posture_eq(&l, cap));
                let ok = this.is_visible
                    && this.active_tab == WorkTabId::Darkbloom
                    && this.break_ui_mode(cx) == BreakUiMode::Normal
                    && live;
                if !ok {
                    return cx.notify();
                }
                done(this, out, cx);
            });
        });
        let slot = self.darkbloom.slot(ctrl);
        slot.busy = true;
        slot.cancel = cancel;
        slot.abort = Some(Box::new(move || join.abort()));
        slot.task = Some(task);
        cx.notify();
    }

    pub(crate) fn refresh_darkbloom_state(&mut self, cx: &mut Cx) {
        let host = is_apple_silicon_host(self.service.platform_capabilities());
        if !self.is_visible
            || self.active_tab != WorkTabId::Darkbloom
            || self.break_ui_mode(cx) != BreakUiMode::Normal
            || !host
        {
            return;
        }
        self.darkbloom.pending_confirm = None;
        let msg = "Unlock Cloak before inspecting local Darkbloom service.";
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        if snap.locked {
            self.live_dots.clear();
            self.darkbloom.cancel_in_flight();
            self.darkbloom.clear_cached_telemetry();
            self.darkbloom.stale_reason = Some("Session locked — unlock Cloak first.".into());
            self.sync_tab_rows(WorkTabId::Darkbloom, cx);
            return self.fail(msg, cx);
        }
        let Some(data) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let home = self.user_home_dir(&data);
        let ctx = self.darkbloom_mcp_ctx(&AppSession::from_snapshot(&snap));
        self.darkbloom.auto_refresh_done = true;
        let cancel = Arc::new(AtomicBool::new(false));
        let (cw, win) = (Arc::clone(&cancel), self.darkbloom.insights_30d);
        let work = move || fetch_darkbloom_snapshot_blocking(&data, &home, &ctx, win, &cw);
        let done = |this: &mut Self, out, cx: &mut Cx| {
            match out {
                Some(o) => this.darkbloom.apply_outcome(o),
                None => {
                    this.darkbloom.clear_cached_telemetry();
                    this.darkbloom.stale_reason = Some("Loopback probe stopped.".into());
                }
            }
            this.live_dots.darkbloom_running = matches!(
                this.live_darkbloom_lease_state().kind,
                LeaseKind::Running(_)
            );
            this.sync_tab_rows(WorkTabId::Darkbloom, cx);
            cx.notify();
        };
        self.spawn_db_slot(false, &snap, Some(cancel), work, done, cx);
    }

    fn dispatch_db_mcp(
        &mut self,
        snap: &ServiceSnapshot,
        (head, tool, refresh): (&'static str, &'static str, bool),
        (data, home, ctx, args): (PathBuf, PathBuf, DomainMcpCallContext, Value),
        fmt_ok: impl FnOnce(Value) -> String + Send + 'static,
        cx: &mut Cx,
    ) {
        let work = move || {
            dispatch_darkbloom_mcp_tool(&data, &home, tool, &args, &ctx)
                .map(fmt_ok)
                .map_err(|(_, _, m)| redact_diagnostic_text(&m))
        };
        let done =
            move |this: &mut Self, res: Option<Result<String, String>>, cx: &mut Cx| match res {
                Some(Ok(m)) => {
                    this.darkbloom.last_control_note = Some((true, head.into(), m.clone()));
                    this.succeed(m, cx);
                    if refresh {
                        this.refresh_darkbloom_state(cx);
                    }
                }
                Some(Err(e)) => {
                    this.darkbloom.last_control_note =
                        Some((false, format!("{head} Failed"), e.clone()));
                    this.fail(e, cx);
                }
                None => {
                    this.darkbloom.last_control_note =
                        Some((false, head.into(), "Stopped.".into()));
                    cx.notify();
                }
            };
        self.spawn_db_slot(true, snap, None, work, done, cx);
    }

    fn mutate_db(
        &mut self,
        msg: impl Into<String>,
        f: impl FnOnce(&mut DarkbloomUiSettings),
        cx: &mut Cx,
    ) {
        let m = msg.into();
        self.mutate_db_fn(
            move |s| {
                f(s);
                m
            },
            cx,
        );
    }

    fn mutate_db_fn(&mut self, f: impl FnOnce(&mut DarkbloomUiSettings) -> String, cx: &mut Cx) {
        let lk = "Unlock Cloak before changing Darkbloom controls.";
        if self.snap_unlocked(lk, cx).is_none() {
            return;
        }
        let mut next = self.darkbloom.settings.clone();
        let msg = f(&mut next);
        let cap = self.darkbloom.detected_ram_cap_gb().unwrap_or(512);
        self.darkbloom.settings = next.sanitized(cap);
        self.darkbloom.draft_revision = self.darkbloom.draft_revision.saturating_add(1);
        let note = if self.break_ui_mode(cx) != BreakUiMode::Normal {
            format!("{msg} BreakUI preview draft (not saved).")
        } else if self.darkbloom.has_unsaved_changes() {
            format!("{msg} Unsaved draft — click Save to Darkbloom to apply.")
        } else {
            format!("{msg} Draft matches applied settings.")
        };
        self.succeed(note, cx);
    }

    fn discard_darkbloom_draft(&mut self, cx: &mut Cx) {
        let lk = "Unlock Cloak before discarding Darkbloom draft changes.";
        if self.snap_unlocked(lk, cx).is_none() {
            return;
        }
        self.darkbloom.pending_confirm = None;
        let cap = self.darkbloom.detected_ram_cap_gb().unwrap_or(512);
        if let Some(ds) = self.darkbloom.daemon_settings.clone() {
            ds.apply_to(&mut self.darkbloom.applied_settings, cap);
            self.darkbloom.synced_settings_revision = Some(ds.revision);
        }
        self.darkbloom.settings = self.darkbloom.applied_settings.clone();
        self.darkbloom.pending_settings_sync_from_rev = None;
        self.darkbloom.settings_apply_conflict = None;
        self.darkbloom.draft_revision = self.darkbloom.draft_revision.saturating_add(1);
        self.succeed(
            "Discarded unsaved Darkbloom edits and synced with current settings.",
            cx,
        );
    }

    fn save_darkbloom_settings_locally(&mut self, cx: &mut Cx) {
        self.darkbloom.pending_confirm = None;
        let host = is_apple_silicon_host(self.service.platform_capabilities());
        if !self.is_visible
            || self.active_tab != WorkTabId::Darkbloom
            || !host
            || self.break_ui_mode(cx) != BreakUiMode::Normal
        {
            return;
        }
        let Some(snap) = self.snap_unlocked("Unlock Cloak before saving Darkbloom settings.", cx)
        else {
            return;
        };
        let (base, draft) = (&self.darkbloom.applied_settings, &self.darkbloom.settings);
        if draft.serving_mode == DarkbloomServingMode::Earn
            && base.serving_mode != DarkbloomServingMode::Earn
            && !cloud_on(&snap)
        {
            return self.fail(
                "Earn mode requires Cloud allowed with Offline Session off.",
                cx,
            );
        }
        let Some(dir) = self.data_dir() else {
            return self.fail("Profile data directory is unavailable.", cx);
        };
        let cap = self.darkbloom.detected_ram_cap_gb().unwrap_or(512);
        match DarkbloomUiSettings::save_field_scoped_merge(&dir, base, draft, cap) {
            Ok(merged) => {
                self.darkbloom.applied_settings = merged.clone();
                self.darkbloom.settings = merged;
                self.darkbloom.settings_apply_conflict = None;
                self.darkbloom.pending_settings_sync_from_rev = None;
                self.darkbloom.draft_revision = self.darkbloom.draft_revision.saturating_add(1);
                let msg = "Saved locally to Cloak (darkbloom_ui_settings.json); connect Darkbloom to apply daemon settings.";
                self.darkbloom.last_control_note =
                    Some((true, "Settings Saved Locally".into(), msg.into()));
                self.succeed(msg, cx);
            }
            Err(e) => self.fail(e, cx),
        }
    }

    fn save_darkbloom_settings_to_daemon(&mut self, cx: &mut Cx) {
        self.darkbloom.pending_confirm = None;
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            return;
        }
        let lk = "Unlock Cloak before saving Darkbloom settings.";
        let Some((snap, data, home, ctx)) = self.db_ready(lk, cx) else {
            return;
        };
        if !self.darkbloom.is_live_connected() {
            return self.fail(
                "Connect to your local Darkbloom daemon on 127.0.0.1 before applying settings.",
                cx,
            );
        }
        if let Some(conflict) = &self.darkbloom.settings_apply_conflict {
            return self.fail(conflict.clone(), cx);
        }
        let base = self.darkbloom.applied_settings.clone();
        let draft = self.darkbloom.settings.clone();
        if draft.serving_mode == DarkbloomServingMode::Earn
            && base.serving_mode != DarkbloomServingMode::Earn
            && !cloud_on(&snap)
        {
            return self.fail(
                "Earn mode requires Cloud allowed with Offline Session off.",
                cx,
            );
        }
        let expected_rev = self.darkbloom.synced_settings_revision.clone();
        let known_name = self
            .darkbloom
            .daemon_settings
            .as_ref()
            .and_then(|d| d.name.clone());
        let max_cap = self.darkbloom.detected_ram_cap_gb().unwrap_or(512);
        let submitted_draft_rev = self.darkbloom.draft_revision;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let work = move || {
            apply_darkbloom_settings_blocking(&SettingsApplyRequest {
                dir: &data,
                home: &home,
                ctx: &ctx,
                base: &base,
                draft: &draft,
                expected_rev: expected_rev.as_deref(),
                known_name: known_name.as_deref(),
                max_cap_gb: max_cap,
                cancel: &cancel_bg,
            })
        };
        let done = move |this: &mut Self, res: Option<SettingsApplyOutcome>, cx: &mut Cx| match res
        {
            Some(SettingsApplyOutcome::AppliedToDaemon {
                merged,
                new_daemon_settings,
                action_id,
                submitted_rev,
                pending_daemon_sync,
            }) => {
                this.darkbloom.settings_apply_conflict = None;
                this.darkbloom.pending_settings_sync_from_rev =
                    pending_daemon_sync.then(|| (submitted_rev, Instant::now()));
                this.darkbloom.applied_settings = merged.clone();
                if this.darkbloom.draft_revision == submitted_draft_rev {
                    this.darkbloom.settings = merged;
                }
                if let Some(ds) = new_daemon_settings {
                    this.darkbloom.synced_settings_revision = Some(ds.revision.clone());
                    this.darkbloom.daemon_settings = Some(ds);
                }
                let (title, msg) = if pending_daemon_sync {
                    (
                        "Submitted to Darkbloom",
                        format!(
                            "Submitted settings to Darkbloom (action {}); waiting for daemon \
                             revision update. Click Refresh to confirm.",
                            end_truncate(&action_id, 18),
                        ),
                    )
                } else {
                    (
                        "Saved to Darkbloom",
                        format!(
                            "Saved to Darkbloom over verified 127.0.0.1 control API (action {}).",
                            end_truncate(&action_id, 18),
                        ),
                    )
                };
                this.darkbloom.last_control_note = Some((true, title.into(), msg.clone()));
                this.succeed(msg, cx);
                this.refresh_darkbloom_state(cx);
            }
            Some(SettingsApplyOutcome::SavedLocallyUnsupported { merged }) => {
                this.darkbloom.settings_apply_conflict = None;
                this.darkbloom.applied_settings = merged.clone();
                if this.darkbloom.draft_revision == submitted_draft_rev {
                    this.darkbloom.settings = merged;
                }
                this.darkbloom.pending_settings_sync_from_rev = None;
                let msg = UNSUPPORTED_APPLY_MSG.to_owned();
                this.darkbloom.last_control_note =
                    Some((true, "Settings Saved Locally".into(), msg.clone()));
                this.succeed(msg, cx);
            }
            Some(SettingsApplyOutcome::Conflict {
                detail,
                live_daemon_settings,
            }) => {
                if let Some(ds) = live_daemon_settings {
                    this.darkbloom.daemon_settings = Some(ds);
                }
                this.darkbloom.settings_apply_conflict = Some(detail.clone());
                this.darkbloom.last_control_note =
                    Some((false, "Settings Revision Conflict".into(), detail.clone()));
                this.fail(detail, cx);
            }
            Some(SettingsApplyOutcome::Failed(err)) => {
                this.darkbloom.last_control_note =
                    Some((false, "Save to Darkbloom Failed".into(), err.clone()));
                this.fail(err, cx);
            }
            None => {
                this.darkbloom.last_control_note =
                    Some((false, "Save to Darkbloom".into(), "Stopped.".into()));
                cx.notify();
            }
        };
        self.spawn_db_slot(true, &snap, Some(cancel), work, done, cx);
    }

    fn select_darkbloom_serving_mode(&mut self, target: DarkbloomServingMode, cx: &mut Cx) {
        self.darkbloom.pending_confirm = None;
        let lk = "Unlock Cloak before changing Serving Mode.";
        let Some(snap) = self.snap_unlocked(lk, cx) else {
            return;
        };
        if target == DarkbloomServingMode::Earn && !cloud_on(&snap) {
            let e = "Earn mode requires Cloud allowed with Offline Session off.";
            return self.fail(e, cx);
        }
        if self.darkbloom.settings.serving_mode == target {
            return cx.notify();
        }
        if target == DarkbloomServingMode::Earn {
            return self.arm_confirm(DarkbloomConfirm::EarnMode, cx);
        }
        let l = target.label();
        let msg = format!("Serving Mode set to {l} in local draft.");
        self.mutate_db(msg, |s| s.serving_mode = target, cx);
    }

    fn request_darkbloom_switch_model(&mut self, id: String, name: String, cx: &mut Cx) {
        self.darkbloom.pending_confirm = None;
        if self
            .snap_unlocked("Unlock Cloak before switching models.", cx)
            .is_none()
        {
            return;
        }
        if self.break_ui_mode(cx) == BreakUiMode::Normal
            && let Err(e) = self.can_switch(&id)
        {
            return self.fail(e, cx);
        }
        self.arm_confirm(DarkbloomConfirm::SwitchModel { id, name }, cx);
    }

    fn request_darkbloom_external_url(&mut self, url: &'static str, cx: &mut Cx) {
        let s = self.session.read(cx).clone();
        self.darkbloom.pending_confirm = None;
        if s.locked {
            return self.fail("Unlock Cloak before opening external links.", cx);
        }
        if !links_ok(&s) {
            let why = pick(s.offline_session_enforced, "Offline Session", "Local only");
            return self.fail(
                format!("External links blocked under {why}. Copy {url}."),
                cx,
            );
        }
        self.arm_confirm(DarkbloomConfirm::ExternalUrl(url), cx);
    }

    fn confirm_darkbloom_action(&mut self, cx: &mut Cx) {
        let Some(pending) = self.darkbloom.pending_confirm.take() else {
            return;
        };
        let Some(snap) = self.snapshot_or_fail(cx) else {
            return;
        };
        match pending {
            DarkbloomConfirm::EarnMode => {
                if snap.locked || !cloud_on(&snap) {
                    return self.fail("Blocked: privacy posture or lock state changed.", cx);
                }
                let m = "Confirmed Serving Mode: Earn (staged in local draft).";
                self.mutate_db(m, |s| s.serving_mode = DarkbloomServingMode::Earn, cx);
            }
            DarkbloomConfirm::SwitchModel { id, .. } => {
                if snap.locked {
                    return self.fail("Unlock Cloak before switching models.", cx);
                }
                if self.break_ui_mode(cx) != BreakUiMode::Normal {
                    let m = format!("BreakUI preview: Switch Model confirmed for {id}.");
                    return self.succeed(m, cx);
                }
                self.run_darkbloom_switch_model(id, false, cx);
            }
            DarkbloomConfirm::ExternalUrl(url) => {
                let blk = snap.locked
                    || snap.offline_session_enforced
                    || snap.security_profile == SecurityProfile::LocalOnly;
                if blk {
                    return self.fail("Blocked: privacy posture changed before opening link.", cx);
                }
                if !cfg!(test) && !self.service.is_fixture_mode() {
                    cx.open_url(url);
                }
                self.succeed(format!("Opened external link: {url}"), cx);
            }
        }
    }

    fn run_darkbloom_switch_model(&mut self, id: String, dry: bool, cx: &mut Cx) {
        self.darkbloom.pending_confirm = None;
        let lk = "Unlock Cloak before switching or validating models.";
        let Some((snap, data, home, ctx)) = self.db_ready(lk, cx) else {
            return;
        };
        if self.break_ui_mode(cx) != BreakUiMode::Normal {
            let kind = pick(dry, "dry-run", "live switch");
            return self.succeed(format!("BreakUI preview: {kind} simulated for {id}."), cx);
        }
        if !dry && let Err(e) = self.can_switch(&id) {
            return self.fail(e, cx);
        }
        let h = pick(dry, "Validate (Dry-Run)", "Live Model Switch");
        let meta = (h, "cloak_darkbloom_switch_model", !dry);
        let args = json!({ "model": id, "dryRun": dry });
        let val_id = dry.then(|| id.clone());
        let fmt = move |v: Value| {
            if dry {
                let s = pick(jb(&v, "downloaded"), "downloaded & ready", "not downloaded");
                format!("Dry-run validated for {id}: {s} (zero daemon mutation).")
            } else {
                let aid = js(&v, "actionId").unwrap_or_else(|| "accepted".into());
                format!("Switched active Darkbloom model to {id} (action {aid}).")
            }
        };
        self.dispatch_db_mcp(&snap, meta, (data, home, ctx, args), fmt, cx);
        self.darkbloom.active_validate_id = val_id;
    }

    fn run_darkbloom_autopilot(&mut self, op: ApOp, cx: &mut Cx) {
        self.darkbloom.pending_confirm = None;
        let lk = "Unlock Cloak before controlling Model Autopilot.";
        let Some((snap, data, home, ctx)) = self.db_ready(lk, cx) else {
            return;
        };
        let (wire, lbl, _) = op.wire();
        let break_mode = self.break_ui_mode(cx);
        let dl = match &op {
            ApOp::Pin(id) | ApOp::Unpin(id) => {
                if break_mode == BreakUiMode::Normal {
                    self.has_dl(id)
                } else {
                    build_break_ui_preview(break_mode, cloud_on(&snap), self.darkbloom.insights_30d)
                        .models
                        .iter()
                        .any(|m| m.id == *id && m.downloaded)
                }
            }
            _ => true,
        };
        if op.needs_net(dl) && !cloud_on(&snap) {
            let e = format!("Autopilot '{lbl}' requires Cloud allowed with Offline Session off.");
            return self.fail(e, cx);
        }
        if break_mode != BreakUiMode::Normal {
            return self.succeed(format!("BreakUI preview: Autopilot '{lbl}' gated."), cx);
        }
        let st = self.darkbloom.telemetry.status.as_ref();
        if st.is_some_and(|s| st_pair(s).is_some()) {
            return self.fail("Autopilot paused while two-Mac cluster mode is active.", cx);
        }
        if matches!(op, ApOp::Enable) {
            let elig = st
                .and_then(|s| ju(obj(s, "actionGraph"), "eligibleModelCount"))
                .unwrap_or(0);
            let any_fit = elig > 0
                || self
                    .darkbloom
                    .telemetry
                    .models
                    .iter()
                    .any(|m| m.eligible && m.network);
            let err = match st {
                None => Some("Connect to local Darkbloom before enabling Autopilot."),
                Some(s) if !st_run(s) => {
                    Some("Connect to local Darkbloom before enabling Autopilot.")
                }
                Some(s) if !jb(obj(s, "daemon"), "linked") => {
                    Some("Link a Darkbloom account before enabling Autopilot.")
                }
                Some(_) if !any_fit => Some("No models fit the current Idle RAM cap."),
                _ => None,
            };
            if let Some(e) = err {
                return self.fail(e, cx);
            }
        }
        let args = match &op {
            ApOp::Pin(id) | ApOp::Unpin(id) => json!({ "action": wire, "models": [id] }),
            _ => json!({ "action": wire }),
        };
        let fmt = move |v: Value| {
            let aid = js(&v, "actionId").unwrap_or_else(|| "accepted".into());
            format!("Autopilot '{lbl}' dispatched over loopback (action {aid}).")
        };
        let meta = ("Model Autopilot", "cloak_darkbloom_autopilot", true);
        self.dispatch_db_mcp(&snap, meta, (data, home, ctx, args), fmt, cx);
    }

    // ── Renderer: Live Monitor (Read-Only) vs Controls & Local Settings ───────────

    pub(crate) fn render_darkbloom_panel(&self, s: &AppSession, cx: &mut Cx) -> AnyElement {
        let caps = self.service.platform_capabilities();
        if !is_apple_silicon_host(caps) {
            return self.render_non_host(s, caps, cx);
        }
        self.render_macos(s, cx)
    }

    fn db_bool(&self, k: DbBool, lk: bool, cx: &mut Cx) -> AnyElement {
        let (id, t, sub, on) = k.meta(&self.darkbloom.settings);
        let cb = cx.listener(move |this, v: &bool, _, cx| {
            let m = format!("{t} {}.", pick(*v, "enabled", "disabled"));
            let apply = |s: &mut DarkbloomUiSettings| {
                *k.slot(s) = *v;
                if k == DbBool::IdleUnload && *v && s.idle_unload_minutes == 0 {
                    s.idle_unload_minutes = 60;
                }
            };
            this.mutate_db(m, apply, cx);
        });
        switch_row(t, sub, (id, on, lk), cb, cx)
    }
    fn db_strip<V: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        items: &[(V, &'static str)],
        cur: V,
        set: fn(&mut DarkbloomState, V),
        cx: &mut Cx,
    ) -> AnyElement {
        let w = cx.weak_entity();
        let cb = move |v, _: &mut Window, cx: &mut App| {
            let _ = w.update(cx, |this, cx| {
                set(&mut this.darkbloom, v);
                cx.notify();
            });
        };
        choice_strip(id, items, cur, cb).into_any_element()
    }
    fn db_choice<V: Copy + PartialEq + 'static>(
        &self,
        (pfx, t, sub): (&'static str, &'static str, &'static str),
        items: &[(V, &'static str)],
        (cur, lk): (V, bool),
        f: fn(&mut DarkbloomUiSettings, V),
        cx: &mut Cx,
    ) -> AnyElement {
        let bs = row_wrap().children(items.iter().enumerate().map(|(i, &(v, l))| {
            let st = pick(cur == v, B::Primary, B::Ghost);
            let cb = cx.listener(move |this, _, _, cx| {
                let m = format!("{t} set to {l}.");
                this.mutate_db(m, move |s| f(s, v), cx);
            });
            btn(format!("{pfx}-{i}"), l, st, lk, cb)
        }));
        row_sub(t, sub, bs, cx)
    }
    fn db_hours(
        &self,
        q: bool,
        t: &'static str,
        sub: String,
        (st, en): (u8, u8),
        lk: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let c = row_wrap()
            .child(db_b(C::Hour(q, true, 23), lk, cx))
            .child(quiet_value(fmt_h(st), cx))
            .child(db_b(C::Hour(q, true, 1), lk, cx))
            .child(quiet_value("to", cx))
            .child(db_b(C::Hour(q, false, 23), lk, cx))
            .child(quiet_value(fmt_h(en), cx))
            .child(db_b(C::Hour(q, false, 1), lk, cx));
        row_sub(t, sub, c, cx)
    }
    fn db_ram(
        &self,
        iu: bool,
        step: i16,
        (cur, cap, lk): (u16, u16, bool),
        lbl: String,
        cx: &mut Cx,
    ) -> Div {
        let dec = lk || (iu && cur <= 4) || (!iu && cur > 0 && cur <= 4);
        let inc = lk || (iu && cur >= cap) || (!iu && cur > 0 && cur >= cap);
        let mut r = row_wrap()
            .child(db_b(C::Ram(iu, Some(-step)), dec, cx))
            .child(quiet_value(lbl, cx))
            .child(db_b(C::Ram(iu, Some(step)), inc, cx));
        if !iu {
            r = r.child(db_s(C::Ram(false, None), cur == 0, lk, cx));
        }
        r
    }
    fn render_pause(&self, s: &AppSession, cx: &mut Cx) -> Stateful<Div> {
        let (t, b) = pause_copy(s);
        let cta = (!s.locked).then(|| db_p(C::Settings(0), false, cx));
        act_banner("darkbloom-privacy-pause", T::SecurityOrange, t, b, cta, cx)
    }
    fn render_confirm(&self, s: &AppSession, net_ok: bool, cx: &mut Cx) -> Option<Stateful<Div>> {
        let can = db_g(C::Cancel, cx);
        let (id, tone, t, d, acts) = match self.darkbloom.pending_confirm.as_ref()? {
            DarkbloomConfirm::EarnMode => {
                let d = "Local apps always win. Earns within your Hardware RAM & Auto-Pause caps.";
                let ok = db_p(C::Confirm(0), s.locked || !net_ok, cx);
                (
                    "darkbloom-serving-confirm",
                    T::SecurityOrange,
                    "Confirm Switch to Earn Mode".into(),
                    d.into(),
                    row_wrap().child(ok).child(can),
                )
            }
            DarkbloomConfirm::SwitchModel { id, name } => {
                let t = format!("Confirm Live Model Switch · {}", end_truncate(name, 48));
                let d = format!("Hot-swaps Darkbloom over 127.0.0.1 to {id} (dryRun: false).");
                let ok = db_p(C::Confirm(1), s.locked || self.darkbloom.control.busy, cx);
                (
                    "darkbloom-switch-confirm",
                    T::SecurityOrange,
                    t,
                    d,
                    row_wrap().child(ok).child(can),
                )
            }
            DarkbloomConfirm::ExternalUrl(u) => {
                let cp = db_g(C::Copy(0, (*u).into()), cx);
                let ok = db_p(C::Confirm(2), !links_ok(s), cx);
                let a = row_wrap().child(cp).child(ok).child(can);
                (
                    "darkbloom-external-confirm",
                    T::InfoBlue,
                    "Confirm External Link".into(),
                    end_truncate(u, 80),
                    a,
                )
            }
        };
        let a = Some(acts.into_any_element());
        Some(act_banner(id, tone, t, d, a, cx))
    }

    fn render_non_host(
        &self,
        s: &AppSession,
        caps: PlatformCapabilities,
        cx: &mut Cx,
    ) -> AnyElement {
        let ok = links_ok(s);
        let note = if s.locked {
            "Unlock Cloak to open or copy links."
        } else {
            let a = "Opens https://darkbloom.dev in your browser after confirmation.";
            pick(ok, a, "Current privacy mode blocks external links.")
        };
        let plat = match (caps.os, caps.arch) {
            ("windows", _) => "Windows".into(),
            ("linux", _) => "Linux".into(),
            ("macos", "x86_64") => "Intel Mac (macOS x86_64)".into(),
            (o, a) => format!("{o}/{a}"),
        };
        let acts = row_wrap()
            .child(db_p(C::WorkTab(WorkTabId::Taskmarket), false, cx))
            .child(db_g(C::Funds, cx))
            .child(db_b(C::Docs(true), !ok, cx))
            .child(db_b(C::Copy(1, DOCS_URL.into()), s.locked, cx));
        let hd = "Apple Silicon serving unavailable on this OS/arch.";
        let pv = format!("{}/{}", caps.os, caps.arch);
        let rows = [
            row_sub("Available Work & Funds Actions", note, acts, cx),
            kv_sub("Host Platform", hd, pv, cx),
        ];
        let body =
            "Darkbloom host serving requires an Apple Silicon Mac. Use Taskmarket for local tasks.";
        let title = format!("Running on {plat}");
        let is_dark = cx.theme().is_dark();
        let nh_hdr = h_flex()
            .items_center()
            .gap_2()
            .child(brand_logo(BrandLogo::Darkbloom, 18.0, is_dark))
            .child(section_sub(
                "Darkbloom Idle Earn",
                "Apple Silicon Mac only",
                cx,
            ));
        col()
            .child(nh_hdr)
            .child(banner(T::InfoBlue, title, body, cx))
            .when(!ok, |c| c.child(self.render_pause(s, cx)))
            .child(grouped_rows("darkbloom-nonhost-actions", rows, cx))
            .when_some(self.render_confirm(s, false, cx), |c, b| c.child(b))
            .child(self.render_networks(false, cx))
            .into_any_element()
    }

    fn render_macos(&self, s: &AppSession, cx: &mut Cx) -> AnyElement {
        let net_ok = self.is_network_allowed(s);
        let break_mode = self.break_ui_mode(cx);
        let norm = break_mode == BreakUiMode::Normal;
        let prev = (!norm)
            .then(|| build_break_ui_preview(break_mode, net_ok, self.darkbloom.insights_30d));
        let empty = DarkbloomTelemetry::default();
        let live_ok = !norm
            || (self.darkbloom.stale_reason.is_none() && self.darkbloom.connection_error.is_none());
        let tel = prev
            .as_ref()
            .unwrap_or(pick(live_ok, &self.darkbloom.telemetry, &empty));
        let lease = if !norm {
            let fg = self.detect_fg_preemption();
            evaluate_darkbloom_lease(tel.status.as_ref(), None, None, false, fg.as_ref())
        } else {
            self.live_darkbloom_lease_state()
        };
        let busy = self.darkbloom.probe.busy;
        let chk = norm && busy && lease.kind == LeaseKind::Unavailable(0);
        let (lbl, tone) = pick(
            chk,
            ("Checking local service…", T::InfoBlue),
            (lease.badge, lease.tone),
        );
        let sub = match (busy, &self.darkbloom.last_updated_label) {
            (true, _) => "Checking local Darkbloom loopback control service…".into(),
            (false, Some(ts)) => format!("Loopback 127.0.0.1 · Checked {ts} · Monitor + Controls"),
            (false, None) => "Loopback 127.0.0.1 control API via 0600 connection.json".into(),
        };
        let body = match self.darkbloom.sub_tab {
            1 => self.render_models_tab(s, tel, net_ok, cx),
            2 => self.render_activity_tab(s, tel, net_ok, cx),
            3 => self.render_hardware_tab(s, tel, &lease, cx),
            _ => self.render_serve_tab(s, tel, &lease, net_ok, cx),
        };
        let rb = db_b(C::Refresh(0, busy), s.locked || busy || !norm, cx);
        let hdr_r = row_wrap()
            .child(status_pill(lbl, tone, cx))
            .child(rb)
            .into_any_element();
        let stabs = &[
            (0, "Serve"),
            (1, "Models"),
            (2, "Activity"),
            (3, "Hardware"),
        ];
        let tabs = self.db_strip(
            "darkbloom-subtab",
            stabs,
            self.darkbloom.sub_tab,
            |db, t| db.sub_tab = t,
            cx,
        );
        let dev = is_dev_channel(self.service.is_fixture_mode());
        let dev_t = "Cloak Dev shares your Mac's live Darkbloom service";
        let dev_n = "Controls in a dev build affect your Mac's shared Darkbloom daemon.";
        let is_dark = cx.theme().is_dark();
        let hdr_left = h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(brand_logo(BrandLogo::Darkbloom, 18.0, is_dark))
            .child(section_sub("Apple Silicon Host", sub, cx));
        let hdr_row = wrap_bar().justify_between().child(hdr_left).child(hdr_r);
        let dirty_bar = self.render_draft_banner(s, norm, cx);
        col()
            .when(dev, |c| {
                c.child(banner(T::SecurityOrange, dev_t, dev_n, cx))
            })
            .when(s.locked || !net_ok, |c| c.child(self.render_pause(s, cx)))
            .child(hdr_row)
            .child(tabs)
            .when_some(dirty_bar, |c, b| c.child(b))
            .when_some(self.render_confirm(s, net_ok, cx), |c, b| c.child(b))
            .child(body)
            .into_any_element()
    }

    fn render_draft_banner(
        &self,
        s: &AppSession,
        norm: bool,
        cx: &mut Cx,
    ) -> Option<Stateful<Div>> {
        let ctrl_busy = self.darkbloom.control.busy;
        let probe_busy = self.darkbloom.probe.busy;
        if norm && let Some(conflict) = &self.darkbloom.settings_apply_conflict {
            let acts = row_wrap()
                .child(db_b(C::Refresh(5, false), s.locked || probe_busy, cx))
                .child(db_p(C::DiscardDraft(2), s.locked || ctrl_busy, cx))
                .into_any_element();
            return Some(act_banner(
                "darkbloom-settings-conflict",
                T::SecurityOrange,
                "Settings Revision Conflict",
                conflict.clone(),
                Some(acts),
                cx,
            ));
        }
        if !self.darkbloom.has_unsaved_changes() {
            return None;
        }
        let fields = self.darkbloom.dirty_field_labels().join(", ");
        let connected = norm && self.darkbloom.is_live_connected();
        let can_save_daemon = norm && !s.locked && !ctrl_busy && !probe_busy && connected;
        let detail = if !norm {
            format!("Pending preview edits ({fields}) — saving disabled in BreakUI preview.")
        } else if s.locked {
            format!("Pending edits ({fields}) — unlock Cloak to save or discard.")
        } else if connected {
            match &self.darkbloom.synced_settings_revision {
                Some(rev) => format!(
                    "Pending edits: {fields} · Synced daemon rev {}.",
                    end_truncate(rev, 20)
                ),
                None => format!(
                    "Pending edits: {fields} · Loopback connected (daemon reports no settings revision)."
                ),
            }
        } else {
            format!(
                "Pending edits: {fields} · Connect Darkbloom to apply to daemon, or save locally."
            )
        };
        let mut acts = row_wrap().child(db_b(C::DiscardDraft(0), s.locked || ctrl_busy, cx));
        if norm && !connected {
            acts = acts.child(db_b(C::SaveLocalOnly, s.locked || ctrl_busy, cx));
        }
        acts = acts.child(db_p(C::SaveToDaemon(0, ctrl_busy), !can_save_daemon, cx));
        Some(act_banner(
            "darkbloom-unsaved-changes",
            T::InfoBlue,
            "Unsaved changes",
            detail,
            Some(acts.into_any_element()),
            cx,
        ))
    }

    fn render_serve_tab(
        &self,
        s: &AppSession,
        tel: &DarkbloomTelemetry,
        lease: &DarkbloomLease,
        net_ok: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let (st, cfg) = (tel.status.as_ref(), &self.darkbloom.settings);
        let eff = self.darkbloom.effective_mode(net_ok, s.locked);
        let dis = s.locked || self.darkbloom.control.busy;
        let m_btns = row_wrap().children(DarkbloomServingMode::ALL.iter().map(|&m| {
            let blk = m == DarkbloomServingMode::Earn && !net_ok;
            db_s(C::Mode(m), eff == m && !blk, dis || blk, cx)
        }));
        let m_sub = if !net_ok && cfg.serving_mode == DarkbloomServingMode::Earn {
            let tag = pick(
                self.darkbloom.applied_settings.serving_mode == DarkbloomServingMode::Earn,
                "saved",
                "draft",
            );
            format!("Earn paused by posture ({tag}: Earn). {}", pause_copy(s).1)
        } else if !net_ok {
            let e = eff.sub(cfg.in_use_serve);
            format!("{e} Earn disabled under current posture.")
        } else {
            eff.sub(cfg.in_use_serve).into()
        };
        let mut ctrl = vec![
            row_sub("Serving Mode", m_sub, m_btns, cx),
            self.db_bool(DbBool::Handoff, s.locked, cx),
        ];
        if self.break_ui_mode(cx) == BreakUiMode::Normal
            && let Some((ok, h, d)) = &self.darkbloom.last_control_note
        {
            ctrl.push(kv_sub(
                h.clone(),
                d.clone(),
                pick(*ok, "Last action", "Error"),
                cx,
            ));
        }
        let d_sum = match st {
            Some(v) if st_run(v) => {
                let d = obj(v, "daemon");
                let ds = js(d, "state").unwrap_or_else(|| "stopped".into());
                let ver = js(d, "version").unwrap_or_else(|| "unknown".into());
                let pid = ju(d, "pid").map_or("PID ?".into(), |p| format!("PID {p}"));
                let pn = js(d, "providerName").or_else(|| js(obj(d, "machine"), "name"));
                let ac = if jb(d, "linked") {
                    pn.map_or("Linked".into(), |n| {
                        format!("Linked ({})", end_truncate(&n, 28))
                    })
                } else {
                    "Not linked".into()
                };
                format!("{ds} · v{ver} · {pid} · {ac}")
            }
            Some(v) if jb(v, "installed") => "Installed locally, control daemon stopped".into(),
            _ => "Not connected to local Darkbloom service".into(),
        };
        let mv = match lease.kind {
            LeaseKind::Running(e) => pick(e, "Earning", "Local Only"),
            LeaseKind::Paused => "Paused (Local AI)",
            LeaseKind::Idle => "Stopped",
            LeaseKind::Unavailable(_) => "Offline",
            LeaseKind::Stale => "Stale",
        };
        let (ap_sub, ap_val) = match st.filter(|v| st_run(v)) {
            Some(v) => {
                let d = obj(v, "daemon");
                let am: Vec<String> = arr(d, "activeModels")
                    .iter()
                    .filter_map(|m| vs(m, &["displayName", "id"]))
                    .collect();
                let ms = pick(am.is_empty(), "No active model".into(), am.join(", "));
                let (asub, aval) = if let Some(pair) = st_pair(v) {
                    (format!("Cluster ({pair})"), "Cluster")
                } else {
                    let ap = obj(d, "autopilot");
                    if jb(ap, "enabled") {
                        let p = jb(ap, "paused");
                        let n = st_strs(ap, "selected").len();
                        let pn = st_strs(ap, "pinned").len();
                        (
                            format!("{n} in pool · {pn} pinned"),
                            pick(p, "Paused", "Autopilot"),
                        )
                    } else {
                        ("Manual selection".into(), "Off")
                    }
                };
                (format!("{} · {asub}", end_truncate(&ms, 44)), aval)
            }
            None => ("Unavailable while daemon is offline.".into(), "Offline"),
        };
        let cap_gb = self.darkbloom.max_ram_cap_gb();
        let shown_i = cfg.idle_max_ram_gb.min(cap_gb);
        let cap = pick(
            cfg.idle_max_ram_gb == 0,
            format!("Auto ({cap_gb} GB max)"),
            format!("{shown_i} GB idle cap"),
        );
        let sc = pick(cfg.schedule_enabled, "On", "Off");
        let hw_s = format!("{cap} · Unload: {} · Schedule: {sc}", cfg.unload_label());
        let cmds = [
            C::Tab(0, 1),
            C::Tab(0, 3),
            C::LocalModels(0),
            C::Settings(1),
        ];
        let nav = row_wrap().children(cmds.map(|c| db_g(c, cx)));
        let nav_d = "Jump to Models, Hardware, Local → Models, or Settings.";
        let mon = [
            kv_sub(
                "MemoryGovernor Lease",
                lease.detail.clone(),
                lease.badge,
                cx,
            ),
            kv_sub("Darkbloom Service", d_sum, mv, cx),
            kv_sub("Active Model & Autopilot", ap_sub, ap_val, cx),
            row_sub(
                "Hardware Limits & Schedule",
                hw_s,
                db_g(C::Tab(1, 3), cx),
                cx,
            ),
            row_sub("Quick Navigation", nav_d, nav, cx),
        ];
        let busy_r =
            s.locked || self.darkbloom.probe.busy || self.break_ui_mode(cx) != BreakUiMode::Normal;
        let (gt_tone, gt, gd, cta): (T, String, String, Option<AnyElement>) = if s.locked {
            (
                T::SecurityOrange,
                "Unlock Cloak to inspect Darkbloom".into(),
                "Telemetry cleared while locked.".into(),
                None,
            )
        } else {
            match lease.kind {
                LeaseKind::Stale => (
                    T::ErrorRed,
                    "Action guide · Re-check local Darkbloom service".into(),
                    lease.detail.clone(),
                    Some(db_p(C::Refresh(4, true), busy_r, cx)),
                ),
                LeaseKind::Paused => (
                    T::SecurityOrange,
                    "Paused for foreground Chat / Local AI".into(),
                    lease.detail.clone(),
                    Some(db_p(C::LocalModels(2), false, cx)),
                ),
                LeaseKind::Running(e) => {
                    let fb = "No deposit required. Payout balance grows automatically as verified jobs settle.";
                    let n = st
                        .and_then(|v| js(obj(v, "actionGraph"), "fundingNote"))
                        .unwrap_or_else(|| fb.into());
                    let t = pick(
                        e,
                        "Darkbloom is earning on this Mac",
                        "Darkbloom is serving locally",
                    );
                    (
                        T::LiveGreen,
                        t.into(),
                        n,
                        Some(db_p(C::Tab(4, 2), false, cx)),
                    )
                }
                LeaseKind::Idle => {
                    let ag = st.map(|v| obj(v, "actionGraph"));
                    if let Some(b) = ag.and_then(|a| arr(a, "blockers").first()) {
                        let code = js(b, "code").unwrap_or_default();
                        let bt = js(b, "title").unwrap_or_else(|| "Next step".into());
                        let bd = js(b, "detail").unwrap_or_else(|| lease.detail.clone());
                        let act = match code.as_str() {
                            "policy_blocked" => db_p(C::Settings(4), false, cx),
                            "no_fitting_model" => db_p(C::Tab(4, 3), false, cx),
                            _ => db_p(C::Tab(4, 1), false, cx),
                        };
                        (
                            T::InfoBlue,
                            format!("Next step · {}", end_truncate(&bt, 48)),
                            bd,
                            Some(act),
                        )
                    } else {
                        (
                            T::InfoBlue,
                            "Darkbloom connected and ready".into(),
                            lease.detail.clone(),
                            Some(db_p(C::Tab(4, 1), false, cx)),
                        )
                    }
                }
                LeaseKind::Unavailable(0) => (
                    T::InfoBlue,
                    pick(
                        self.darkbloom.probe.busy,
                        "Checking local Darkbloom control service…",
                        "Next step · Check local Darkbloom service",
                    )
                    .into(),
                    lease.detail.clone(),
                    Some(db_p(C::Refresh(4, true), busy_r, cx)),
                ),
                LeaseKind::Unavailable(1) => (
                    T::SecurityOrange,
                    "Next step · Repair ~/.darkbloom/desktop/connection.json".into(),
                    lease.detail.clone(),
                    Some(db_p(C::Refresh(4, false), busy_r, cx)),
                ),
                LeaseKind::Unavailable(k) => {
                    let inst = k == 2;
                    let t = pick(
                        inst,
                        "Next step · Start local Darkbloom control service",
                        "Next step · Install verified Darkbloom runtime",
                    );
                    let d = if !net_ok && !inst {
                        "Install Apple-signed Darkbloom (SLDQ2GJ6TL) or enable Cloud allowed in Settings.".into()
                    } else {
                        lease.detail.clone()
                    };
                    (
                        T::Neutral,
                        t.into(),
                        d,
                        Some(db_p(C::Refresh(4, false), busy_r, cx)),
                    )
                }
            }
        };
        let guide = act_banner("darkbloom-action-guide", gt_tone, gt, gd, cta, cx);
        let run = st.is_some_and(st_run);
        col()
            .child(guide)
            .child(sec(0, ctrl, cx))
            .when_some(tel.hardware.as_ref(), |c, hw| {
                c.child(self.render_hw_strip(hw, cx))
            })
            .child(sec(1, mon, cx))
            .when(!run, |c| c.child(self.render_setup(s, lease, cx)))
            .child(self.render_networks(true, cx))
            .into_any_element()
    }

    fn render_hw_strip(&self, hw: &Value, cx: &App) -> Stateful<Div> {
        let (topo, samp) = (obj(hw, "topology"), obj(hw, "sample"));
        let (sg, sm, sc, sa) = (
            obj(samp, "gpu"),
            obj(samp, "memory"),
            obj(samp, "cpu"),
            obj(samp, "ane"),
        );
        let loads: Vec<f64> = arr(sc, "load")
            .iter()
            .filter_map(Value::as_f64)
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(0.0, 1.0))
            .collect();
        let cpu = (!loads.is_empty()).then(|| loads.iter().sum::<f64>() / loads.len() as f64);
        let gs = match (jf(sg, "providerShare"), jf(sg, "memoryInUseGb")) {
            (Some(s), Some(g)) => format!("Darkbloom {}% · {g:.1} GB", pct(s)),
            (Some(s), None) => format!("Darkbloom {}%", pct(s)),
            (None, Some(g)) => format!("{g:.1} GB GPU"),
            (None, None) => pick(jb(obj(samp, "provider"), "running"), "Active", "Idle").into(),
        };
        let cs = match (jf(sg, "frequencyMhz"), ju(obj(topo, "gpu"), "maxMhz")) {
            (Some(c), Some(m)) => format!("{c:.0} / {m} MHz"),
            (Some(c), None) => format!("{c:.0} MHz"),
            _ => "Clock pending".into(),
        };
        let ms = match (jf(sm, "usedGb"), jf(sm, "wiredGb")) {
            (Some(u), Some(w)) => format!("{u:.1} GB used · {w:.1} wired"),
            (Some(u), None) => format!("{u:.1} GB used"),
            _ => "Unified memory".into(),
        };
        let ane_fb = || pick(jb(obj(topo, "ane"), "present"), "ANE idle", "No ANE").into();
        let ane = jf(sa, "powerW")
            .map(|w| format!("ANE {w:.1} W"))
            .or_else(|| jf(sa, "active").map(|a| format!("ANE {}%", pct(a))))
            .unwrap_or_else(ane_fb);
        let raw_c = js(topo, "chip").unwrap_or_else(|| "Apple Silicon".into());
        let chip = end_truncate(&raw_c, 56);
        let th = js(obj(samp, "thermal"), "state").unwrap_or_else(|| "unknown".into());
        let pr = js(sm, "pressure").unwrap_or_else(|| "unknown".into());
        let gv = jf(sg, "utilization").map_or("—".into(), |u| format!("{}%", pct(u)));
        let pv = jf(sg, "powerW").map_or("—".into(), |w| format!("{w:.1} W"));
        let bv = jf(sm, "bandwidthGbps").map_or("—".into(), |x| format!("{x:.1} GB/s"));
        let cv = cpu.map_or("—".into(), |c| format!("{}%", pct(c)));
        let m = [
            ("GPU", gv, gs),
            ("Power & Clock", pv, cs),
            ("DRAM Bandwidth", bv, ms),
            ("CPU & ANE", cv, format!("{} cores · {ane}", loads.len())),
        ];
        let mut sp = Vec::new();
        if let Some(md) = js(topo, "model") {
            sp.push(end_truncate(&md, 24));
        }
        if let Some(c) = ju(obj(topo, "gpu"), "cores").filter(|c| *c > 0) {
            sp.push(format!("{c}-core GPU"));
        }
        if let Some(g) = jf(obj(topo, "memory"), "totalGb").filter(|g| *g > 0.0) {
            sp.push(format!("{g:.0} GB unified"));
        }
        if let Some(b) = jf(obj(topo, "memory"), "peakBandwidthGbps").filter(|b| *b > 0.0) {
            sp.push(format!("{b:.0} GB/s peak"));
        }
        let pfx = pick(
            sp.is_empty(),
            String::new(),
            format!("{} · ", sp.join(" · ")),
        );
        let sub = format!("{pfx}Thermal: {th} · RAM: {pr} · Read-only Apple Silicon counters");
        col()
            .id("darkbloom-hw-strip")
            .child(section_sub(chip, sub, cx))
            .child(metrics_rows(m, cx))
    }

    fn render_setup(&self, s: &AppSession, lease: &DarkbloomLease, cx: &mut Cx) -> Div {
        let norm = self.break_ui_mode(cx) == BreakUiMode::Normal;
        let chk = db_p(
            C::Refresh(1, false),
            s.locked || self.darkbloom.probe.busy || !norm,
            cx,
        );
        let docs = db_b(C::Docs(false), !links_ok(s), cx);
        let cli = "Launch Darkbloom.app or run `darkbloom desktop ensure` (Team SLDQ2GJ6TL).";
        let sb = match lease.kind {
            LeaseKind::Stale => "Stale / Disconnected",
            LeaseKind::Unavailable(0) if self.darkbloom.probe.busy => "Checking…",
            LeaseKind::Unavailable(0) => "Not checked yet",
            LeaseKind::Unavailable(1) => "Connection rejected",
            LeaseKind::Unavailable(2) => "Not connected",
            _ => "Not installed",
        };
        let r0 = kv_sub("Local Runtime Status", lease.detail.clone(), sb, cx);
        let r1 = row_sub(
            "Signed Runtime & Check",
            cli,
            row_wrap().child(chk).child(docs),
            cx,
        );
        sec(2, [r0, r1], cx)
    }

    fn render_networks(&self, mac: bool, cx: &mut Cx) -> Div {
        let dk = pick(mac, "Active", "macOS Apple Silicon");
        let ant = db_g(C::WorkTab(WorkTabId::Antseed), cx);
        let r0 = kv_sub(
            "Darkbloom · console.darkbloom.dev",
            "Apple Silicon idle serving.",
            dk,
            cx,
        );
        let r1 = row_sub(
            "Antseed · USDC on Base · ANTS",
            "P2P inference across macOS, Windows, Linux.",
            ant,
            cx,
        );
        let r2 = kv_sub(
            "Gonka · Network rewards (DePIN)",
            "Shared AI compute network (early).",
            "Researching",
            cx,
        );
        sec(3, [r0, r1, r2], cx)
    }

    fn render_autopilot_row(
        &self,
        s: &AppSession,
        st: Option<&Value>,
        net_ok: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let (dis, t) = (
            s.locked || self.darkbloom.control.busy,
            "Model Autopilot Controls",
        );
        let Some(st) = st.filter(|v| st_run(v)) else {
            return kv_sub(t, "Connect Darkbloom to manage Autopilot.", "Offline", cx);
        };
        if let Some(pair) = st_pair(st) {
            return kv_sub(
                t,
                format!("Paused in cluster mode ({pair})."),
                "Cluster active",
                cx,
            );
        }
        let d = obj(st, "daemon");
        let ap = obj(d, "autopilot");
        if jb(ap, "enabled") {
            let p = jb(ap, "paused");
            let ph = if p {
                "Paused".into()
            } else {
                js(ap, "phase").unwrap_or_else(|| "Active".into())
            };
            let n = human_plural(st_strs(ap, "selected").len(), "model", "models");
            let pn = st_strs(ap, "pinned").len();
            let blk = pick(net_ok, "", " · Resume/Sync blocked");
            let sub = format!("{n} in pool · {pn} pinned · {ph}{blk}");
            let op = if p { ApOp::Resume } else { ApOp::Pause };
            let b0 = db_s(C::Ap(op), p, dis || (p && !net_ok), cx);
            let b1 = db_b(C::Ap(ApOp::Sync), dis || !net_ok, cx);
            let b2 = db_btn(C::Ap(ApOp::Disable), B::Danger, dis, cx);
            return row_sub(t, sub, row_wrap().child(b0).child(b1).child(b2), cx);
        }
        let elig = ju(obj(st, "actionGraph"), "eligibleModelCount").unwrap_or(0);
        let (sub, b): (&str, AnyElement) = if !net_ok {
            let acts = row_wrap()
                .child(db_p(C::Ap(ApOp::Enable), true, cx))
                .child(db_b(C::Settings(2), s.locked, cx))
                .into_any_element();
            ("Requires Cloud allowed with Offline Session off.", acts)
        } else if !jb(d, "linked") {
            (
                "Link a free Darkbloom account first.",
                db_p(C::Ap(ApOp::Enable), true, cx),
            )
        } else if elig == 0 {
            (
                "Raise Idle Max RAM in Hardware to fit models.",
                db_g(C::Tab(2, 3), cx),
            )
        } else {
            (
                "Rotates top-demand models within your RAM cap.",
                db_p(C::Ap(ApOp::Enable), dis, cx),
            )
        };
        row_sub(t, sub, b, cx)
    }

    fn render_models_tab(
        &self,
        s: &AppSession,
        tel: &DarkbloomTelemetry,
        net_ok: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let st = tel.status.as_ref();
        let pb = tel.pin_budget_gb.or_else(|| st.and_then(st_pin));
        let cap = pb.map_or("RAM fit reported by Darkbloom".into(), |g| {
            format!("Pin budget: {g:.0} GB")
        });
        let mf = &[(0, "Recommended"), (1, "All Network"), (2, "On This Mac")];
        let strip = self.db_strip(
            "darkbloom-model-filter",
            mf,
            self.darkbloom.model_filter,
            |db, f| db.model_filter = f,
            cx,
        );
        let note = format!(
            "{cap} · {}",
            pick(net_ok, "Per-chip earnings on", "Local fit only")
        );
        let bar = wrap_bar()
            .justify_between()
            .child(strip)
            .child(quiet_value(note, cx));
        let ap_r = self.render_autopilot_row(s, st, net_ok, cx);
        let is_normal = self.break_ui_mode(cx) == BreakUiMode::Normal;
        let note_el = self
            .darkbloom
            .last_control_note
            .as_ref()
            .filter(|_| is_normal);
        let out = col()
            .child(sec(4, [ap_r], cx))
            .when_some(note_el, |c, (ok, h, d)| {
                c.child(banner(
                    pick(*ok, T::InfoBlue, T::ErrorRed),
                    h.clone(),
                    d.clone(),
                    cx,
                ))
            })
            .child(bar);
        if !st.is_some_and(st_run) {
            let (t, d) = (
                "Model Catalog Unavailable (Offline)",
                "Start Darkbloom or open Local → Models.",
            );
            return out
                .child(card1(
                    "darkbloom-models-offline",
                    t,
                    d,
                    db_g(C::LocalModels(1), cx),
                    cx,
                ))
                .into_any_element();
        }
        if is_normal && let Some(err) = &tel.models_error {
            return out
                .child(banner(
                    T::SecurityOrange,
                    "Model catalog error",
                    err.clone(),
                    cx,
                ))
                .into_any_element();
        }
        let mut flt: Vec<&DarkbloomModelEntry> = tel
            .models
            .iter()
            .filter(|m| match self.darkbloom.model_filter {
                1 => m.network,
                2 => m.downloaded,
                _ => m.eligible && m.network,
            })
            .collect();
        flt.sort_by(|a, b| {
            let ea = a.chip_median_micro_usd_day.unwrap_or(0);
            let eb = b.chip_median_micro_usd_day.unwrap_or(0);
            b.serving
                .cmp(&a.serving)
                .then(b.eligible.cmp(&a.eligible))
                .then(eb.cmp(&ea))
                .then_with(|| {
                    a.display_name
                        .to_ascii_lowercase()
                        .cmp(&b.display_name.to_ascii_lowercase())
                })
        });
        if flt.is_empty() {
            let cat_err = st.and_then(|v| {
                arr(obj(v, "actionGraph"), "blockers")
                    .iter()
                    .find(|b| js(b, "code").as_deref() == Some("catalog_unavailable"))
                    .and_then(|b| js(b, "detail"))
                    .map(|d| format!("Model catalog unavailable: {}", redact_diagnostic_text(&d)))
            });
            let msg = cat_err.unwrap_or_else(|| {
                match self.darkbloom.model_filter {
                    2 => "No Darkbloom models downloaded yet.",
                    1 => "No network models reported by daemon.",
                    _ => "No model fits current Idle RAM cap.",
                }
                .into()
            });
            let b = db_g(C::Tab(3, 3), cx);
            return out
                .child(card1(
                    "darkbloom-models-empty",
                    "No Models In Filter",
                    msg,
                    b,
                    cx,
                ))
                .into_any_element();
        }
        let ap_on = st.is_some_and(|v| {
            jb(obj(obj(v, "daemon"), "autopilot"), "enabled") && st_pair(v).is_none()
        });
        let dis = s.locked || self.darkbloom.control.busy;
        let val_id = self.darkbloom.active_validate_id.as_deref();
        let mut rows: Vec<AnyElement> = flt
            .iter()
            .take(24)
            .enumerate()
            .map(|(ix, m)| {
                let mut acts = row_wrap();
                if ap_on && (m.pinned || m.downloaded || (net_ok && m.in_autopilot_pool)) {
                    let pd = dis || (!m.pinned && !m.downloaded && !net_ok);
                    acts = acts.child(db_b(C::Pin(ix, m.id.clone(), m.pinned), pd, cx));
                }
                if m.serving {
                    acts = acts.child(status_pill("Serving", T::LiveGreen, cx));
                } else {
                    if m.downloaded {
                        let v_busy = self.darkbloom.control.busy && val_id == Some(m.id.as_str());
                        acts = acts.child(db_b(C::Validate(ix, m.id.clone(), v_busy), dis, cx));
                    } else {
                        let txt = if !m.eligible {
                            "Too large"
                        } else {
                            pick(net_ok, "Not downloaded", "Offline")
                        };
                        acts = acts.child(quiet_value(txt, cx));
                    }
                    let can = m.downloaded && m.eligible;
                    let sw = C::Switch(ix, m.id.clone(), m.display_name.clone());
                    acts = acts.child(db_s(sw, can, dis || !can, cx));
                }
                let t = end_truncate(&m.display_name, 52);
                let d = end_truncate(&m.sub(net_ok, true), 92);
                row_sub(t, d, acts, cx)
            })
            .collect();
        if flt.len() > 24 {
            let more = format!("+{} more", flt.len() - 24);
            let d = "Use filters or list above to inspect all.";
            rows.push(kv_sub("Additional Models", d, more, cx));
        }
        out.child(grouped_rows("darkbloom-models-list", rows, cx))
            .into_any_element()
    }

    fn render_activity_tab(
        &self,
        s: &AppSession,
        tel: &DarkbloomTelemetry,
        net_ok: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let st = tel.status.as_ref();
        if s.locked || !net_ok {
            let (t, d) = ("Cloud Earnings & Insights Paused", pause_copy(s).1);
            let c = card1(
                "darkbloom-activity-blocked",
                t,
                d,
                db_p(C::Settings(3), s.locked, cx),
                cx,
            );
            let run = st.filter(|v| st_run(v));
            return col()
                .child(c)
                .when_some(run, |c, v| c.child(self.render_live_monitor(v, cx)))
                .into_any_element();
        }
        let Some(st) = st.filter(|v| st_run(v)) else {
            let (t, d) = (
                "Activity Unavailable (Offline)",
                "Connect local Darkbloom to inspect earnings.",
            );
            let b = db_b(
                C::Refresh(2, false),
                self.darkbloom.probe.busy || self.break_ui_mode(cx) != BreakUiMode::Normal,
                cx,
            );
            return col()
                .child(card1("darkbloom-activity-offline", t, d, b, cx))
                .into_any_element();
        };
        let ww = cx.weak_entity();
        let on_w = move |w, _: &mut Window, cx: &mut App| {
            let _ = ww.update(cx, |this, cx| {
                if this.darkbloom.insights_30d != w {
                    this.darkbloom.insights_30d = w;
                    if this.break_ui_mode(cx) == BreakUiMode::Normal {
                        this.refresh_darkbloom_state(cx);
                    } else {
                        cx.notify();
                    }
                }
            });
        };
        let ws = choice_strip(
            "darkbloom-insights-win",
            &[(false, "7d"), (true, "30d")],
            self.darkbloom.insights_30d,
            on_w,
        );
        let hdr_r = row_wrap()
            .child(ws)
            .child(db_g(C::Console, cx))
            .into_any_element();
        let ht = "Live Monitor · Settled Earnings & Insights";
        let hs = Some("Read-only cloak_darkbloom_earnings (0% cut).".into());
        let mut out = col().child(header_bar(ht, hs, Some(hdr_r), cx));
        if !jb(obj(st, "daemon"), "linked") {
            let d = "Link a free Darkbloom account to view 7d/30d earnings.";
            out = out.child(kv_group(
                "darkbloom-activity-unlinked",
                [("Account Not Linked", d, "Not linked")],
                cx,
            ));
        } else if self.break_ui_mode(cx) == BreakUiMode::Normal
            && let Some(err) = &tel.earnings_error
        {
            out = out.child(banner(
                T::SecurityOrange,
                "Cloud earnings unavailable",
                err.clone(),
                cx,
            ));
        } else if let Some(earn) = tel.earnings.as_ref() {
            out = self.append_earnings(out, earn, cx);
        } else {
            let d = "Click Refresh Local Service to load insights.";
            out = out.child(kv_group(
                "darkbloom-earnings-pending",
                [("Earnings Not Loaded", d, "Pending")],
                cx,
            ));
        }
        out.child(self.render_live_monitor(st, cx))
            .into_any_element()
    }

    fn append_earnings(&self, mut out: Div, earn: &Value, cx: &mut Cx) -> Div {
        let cloud = obj(earn, "cloud");
        let cerr = js(cloud, "error").map(|s| redact_diagnostic_text(&s));
        if !jb(cloud, "linked") {
            let d = cerr.unwrap_or_else(|| "Sign in to Darkbloom to sync settled earnings.".into());
            return out.child(banner(
                T::SecurityOrange,
                "Darkbloom session required",
                d,
                cx,
            ));
        }
        if let Some(c) = cerr {
            out = out.child(banner(T::SecurityOrange, "Darkbloom session note", c, cx));
        }
        let win = js(earn, "window")
            .unwrap_or_else(|| pick(self.darkbloom.insights_30d, "30d", "7d").into());
        let ins = earn.get("insights").filter(|x| x.is_object());
        let (tot, jobs, pr, cp, days) = ins.map(summarize_insights).unwrap_or_default();
        let usd = |k: &str| ju(cloud, k).map_or("—".into(), format_usd_micros);
        let st_n = ju(cloud, "settledRecords").map_or("Settled".into(), |n| {
            human_plural(n as usize, "job", "jobs")
        });
        let mac_s = pick(
            ins.is_some(),
            format!("{} out tok", fmt_tok(cp)),
            "Local 24h".into(),
        );
        let ms = [
            (
                "Payout Balance",
                usd("balanceMicroUsd"),
                "Auto-accrued".into(),
            ),
            ("Last 7 Days", usd("weekMicroUsd"), "Cloud 7d".into()),
            ("Lifetime", usd("lifetimeMicroUsd"), st_n),
            ("This Mac (24h)", usd("localDayMicroUsd"), mac_s),
        ];
        out = out.child(metrics_rows(ms, cx));
        if ins.is_some() {
            let max_d = pick(win == "30d", 14, 7);
            let jl = human_plural(jobs as usize, "job", "jobs");
            let tot_s = format!("{jl} · {} in · {} out", fmt_tok(pr), fmt_tok(cp));
            let mut kvs = vec![(
                format!("{win} Insights Totals"),
                tot_s,
                format_usd_micros(tot),
            )];
            for d in days.iter().take(max_d) {
                let dt = vs(d, &["id", "date"]).unwrap_or_else(|| "day".into());
                let dj = human_plural(ju(d, "jobs").unwrap_or(0) as usize, "job", "jobs");
                let dc = fmt_tok(ju(d, "completionTokens").unwrap_or(0));
                kvs.push((
                    dt,
                    format!("{dj} · {dc} out"),
                    format_usd_micros(ins_micros(d)),
                ));
            }
            if days.len() > max_d {
                let ed = format!(
                    "All {} included in {win} totals.",
                    cloak_ui_kit::human_plural(days.len(), "day", "days")
                );
                kvs.push((
                    "Earlier Days".into(),
                    ed,
                    format!("+{}d", days.len() - max_d),
                ));
            }
            out = out.child(kv_group("darkbloom-insights-rows", kvs, cx));
        } else {
            let r = [(
                format!("{win} Insights"),
                "Not returned by daemon.",
                "Unavailable",
            )];
            out = out.child(kv_group("darkbloom-insights-unavailable", r, cx));
        }
        let mach = arr(cloud, "machines");
        if !mach.is_empty() {
            let fleet = mach.iter().take(10).map(|m| {
                let life =
                    || ju(m, "lifetimeMicroUsd").map(|v| format!("{} life", format_usd_micros(v)));
                let reqs = || {
                    vu(m, &["requests24h", "requests_24h"])
                        .map_or("—".into(), |r| format!("{r} reqs"))
                };
                let val = ju(m, "dayMicroUsd")
                    .map(|v| format!("{}/24h", format_usd_micros(v)))
                    .or_else(life)
                    .unwrap_or_else(reqs);
                let chip = js(m, "chip").unwrap_or_else(|| "Apple Silicon".into());
                let mn = human_plural(arr(m, "models").len(), "model", "models");
                let st = js(m, "status").unwrap_or_else(|| "unknown".into());
                let nm = end_truncate(&js(m, "name").unwrap_or_else(|| "Unnamed Mac".into()), 40);
                (nm, format!("{chip} · {mn} · {st}"), val)
            });
            let ft = format!("My Darkbloom Fleet ({})", mach.len());
            out = out.child(section_kv("darkbloom-fleet-rows", ft, None, fleet, cx));
        }
        if let Some(hist) = earn.get("requestHistory").filter(|h| h.is_object()) {
            let reqs: Vec<&Value> = arr(hist, "records")
                .iter()
                .take(40)
                .filter(|r| {
                    let o = js(r, "outcome").unwrap_or_else(|| "unknown".into());
                    match self.darkbloom.activity_filter {
                        1 => o.eq_ignore_ascii_case("settled"),
                        2 => o.eq_ignore_ascii_case("completed"),
                        3 => {
                            o.eq_ignore_ascii_case("failed") || o.eq_ignore_ascii_case("cancelled")
                        }
                        _ => true,
                    }
                })
                .collect();
            let flts = &[(0, "All"), (1, "Settled"), (2, "Completed"), (3, "Failed")];
            let strip = self.db_strip(
                "darkbloom-req-filter",
                flts,
                self.darkbloom.activity_filter,
                |db, f| db.activity_filter = f,
                cx,
            );
            let rd = "Metadata only — prompts never stored.";
            let mut rows = vec![row_sub("Recent Local Requests", rd, strip, cx)];
            if reqs.is_empty() {
                let d = "No local requests match this filter.";
                rows.push(kv_sub("No matching requests", d, "0", cx));
            }
            for r in reqs.iter().take(15) {
                let o = js(r, "outcome").unwrap_or_else(|| "unknown".into());
                let dur = ju(r, "durationMs").map_or(String::new(), |ms| format!(" · {ms} ms"));
                let (ti, to) = (
                    ju(r, "inputTokens").unwrap_or(0),
                    ju(r, "outputTokens").unwrap_or(0),
                );
                let val = ju(r, "earningsMicroUsd").map_or(o.clone(), format_usd_micros);
                let nm = end_truncate(&js(r, "model").unwrap_or_else(|| "Unknown".into()), 42);
                rows.push(kv_sub(
                    nm,
                    format!("{ti} in · {to} out{dur} · {o}"),
                    val,
                    cx,
                ));
            }
            out = out.child(grouped_rows("darkbloom-req-history", rows, cx));
        } else {
            let r = [(
                "Recent Local Requests",
                "Local request history was not returned by Darkbloom.",
                "Unavailable",
            )];
            out = out.child(kv_group("darkbloom-req-unavailable", r, cx));
        }
        out
    }

    fn render_live_monitor(&self, st: &Value, cx: &App) -> Div {
        let d = obj(st, "daemon");
        let (act, met) = (obj(d, "activity"), obj(d, "metrics"));
        let am = arr(act, "models");
        let sm = |k: &str| {
            (!am.is_empty()).then(|| {
                am.iter()
                    .filter_map(|x| ju(x, k))
                    .fold(0u64, u64::saturating_add)
            })
        };
        let ds = js(d, "state").unwrap_or_else(|| "stopped".into());
        let ps = js(d, "providerStatus").unwrap_or_else(|| "local".into());
        let dh = pick(ds == "running", "Healthy", &ds).into();
        let mut rows = vec![("Daemon Health", format!("State: {ds} · Provider: {ps}"), dh)];
        if let Some(t) = jf(met, "tokensPerSecond").or_else(|| jf(met, "tps")) {
            rows.push((
                "Throughput",
                "Observed inference rate".into(),
                format!("{t:.1} tok/s"),
            ));
        }
        let reqs = vu(met, &["requestsServed", "totalRequests"])
            .or_else(|| vu(act, &["requests", "countedRequests"]));
        if let Some(sv) = reqs {
            let ac = sm("running")
                .or_else(|| vu(met, &["activeRequests", "inFlight"]))
                .unwrap_or(0);
            let wt = sm("waiting").unwrap_or(0);
            rows.push((
                "Session Requests",
                format!("{ac} active · {wt} waiting"),
                sv.to_string(),
            ));
        }
        if let Some(tok) = vu(act, &["processedOutputTokens", "processedTokens", "tokens"]) {
            let ci = fmt_tok(ju(act, "cachedInputTokens").unwrap_or(0));
            rows.push((
                "Session Output Tokens",
                format!("Cached: {ci}"),
                fmt_tok(tok),
            ));
        }
        if let Some(e) = ju(act, "earningsMicroUsd").filter(|v| *v > 0) {
            rows.push((
                "Session Settled",
                "Settled this session".into(),
                format_usd_micros(e),
            ));
        }
        if let Some(u) = jf(met, "uptimeSeconds").filter(|u| *u >= 1.0 && *u < 1e11) {
            let m: u64 = format!("{:.0}", (u / 60.0).floor()).parse().unwrap_or(0);
            let up = pick(m >= 60, format!("{}h {}m", m / 60, m % 60), format!("{m}m"));
            rows.push(("Session Uptime", "Active daemon uptime".into(), up));
        }
        section_kv(
            "darkbloom-live-monitor",
            "Live Session Monitor",
            None,
            rows,
            cx,
        )
    }

    fn render_hardware_tab(
        &self,
        s: &AppSession,
        tel: &DarkbloomTelemetry,
        lease: &DarkbloomLease,
        cx: &mut Cx,
    ) -> AnyElement {
        let st = tel.status.as_ref();
        let mut out = col();
        if let Some(hw) = tel.hardware.as_ref() {
            let cool = self.render_cooling(hw, tel.cooling.as_ref(), cx);
            out = out.child(self.render_hw_strip(hw, cx)).child(cool);
        } else {
            let is_normal = self.break_ui_mode(cx) == BreakUiMode::Normal;
            let d = if st.is_some_and(st_run) {
                let e = is_normal.then(|| tel.hardware_error.clone()).flatten();
                e.unwrap_or_else(|| "No hardware counters returned.".into())
            } else {
                "GPU, power, DRAM, and fan counters come from loopback API.".into()
            };
            let b = db_b(
                C::Refresh(3, false),
                s.locked || self.darkbloom.probe.busy || !is_normal,
                cx,
            );
            let t = "Apple Silicon Telemetry Unavailable";
            out = out.child(card1("darkbloom-hw-offline", t, d, b, cx));
        }
        let ep = st
            .and_then(|v| js(obj(v, "daemon"), "endpointBaseUrl"))
            .and_then(|r| sanitize_loopback_endpoint(&r));
        let ep_t = "Local Loopback OpenAI Endpoint";
        let ep_row = match ep {
            Some(u) => {
                let d = format!("{} · Loopback-only (127.0.0.1)", middle_truncate(&u, 48));
                row_sub(ep_t, d, db_b(C::Copy(2, u), s.locked, cx), cx)
            }
            None => kv_sub(
                ep_t,
                "Appears once local daemon connects.",
                "Not connected",
                cx,
            ),
        };
        let r1 = kv_sub(
            "Control Auth Token",
            "Owner-only 0600 connection.json (O_NOFOLLOW + UID + PID).",
            "Redacted",
            cx,
        );
        let r2 = kv_sub(
            "Terminal Diagnostics",
            "`darkbloom status` · `darkbloom doctor` · `darkbloom fan status`",
            "Local CLI",
            cx,
        );
        out.child(self.render_hw_controls(s, st, lease, cx))
            .child(sec(5, [ep_row, r1, r2], cx))
            .into_any_element()
    }

    fn render_cooling(&self, hw: &Value, cool: Option<&Value>, cx: &App) -> Div {
        let mut rows = Vec::new();
        if let Some(c) = cool {
            let tv = jf(c, "temperature")
                .or_else(|| jf(c, "tempC"))
                .filter(|t| *t > 0.0 && *t < 150.0);
            let temp = tv.map_or("—".into(), |t| format!("{t:.1}°C"));
            let mode = if jb(c, "enabled") {
                "Custom".into()
            } else {
                js(c, "mode").unwrap_or_else(|| "auto".into())
            };
            let th =
                js(obj(obj(hw, "sample"), "thermal"), "state").unwrap_or_else(|| "unknown".into());
            let sup = pick(jb(c, "supported"), "Yes", "No");
            let sub = format!("Supported: {sup} · Thermal: {th}");
            rows.push(kv_sub(
                "Thermal & Fan Telemetry",
                sub,
                format!("{temp} · {mode}"),
                cx,
            ));
            for (ix, fan) in arr(c, "fans").iter().take(8).enumerate() {
                let rv = jf(fan, "rpm").unwrap_or(0.0).clamp(0.0, 50_000.0);
                let mv = jf(fan, "maxRpm")
                    .filter(|m| *m > 0.0)
                    .map(|m| m.min(50_000.0));
                let p = mv.map_or(0, |m| pct((rv / m).clamp(0.0, 1.0)));
                let rpm = mv.map_or_else(
                    || format!("{rv:.0} RPM"),
                    |m| format!("{rv:.0} / {m:.0} RPM"),
                );
                let fnm = end_truncate(&js(fan, "name").unwrap_or_else(|| "Fan".into()), 32);
                let lbl = div().text_xs().font_medium().child(fnm);
                let hdr = wrap_bar()
                    .justify_between()
                    .child(lbl)
                    .child(quiet_value(rpm, cx));
                let row = v_flex()
                    .id(format!("darkbloom-fan-{ix}"))
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(hdr)
                    .child(progress_bar(p, cx));
                rows.push(row.into_any_element());
            }
            if let Some(err) = js(c, "error") {
                rows.push(kv_sub(
                    "Cooling Note",
                    redact_diagnostic_text(&err),
                    "Notice",
                    cx,
                ));
            }
        } else {
            rows.push(kv_sub(
                "Cooling & Fans",
                "Fan telemetry not reported.",
                "Unavailable",
                cx,
            ));
        }
        sec(6, rows, cx)
    }

    fn render_hw_controls(
        &self,
        s: &AppSession,
        st: Option<&Value>,
        lease: &DarkbloomLease,
        cx: &mut Cx,
    ) -> Div {
        let (cfg, lk, cap) = (
            &self.darkbloom.settings,
            s.locked,
            self.darkbloom.max_ram_cap_gb(),
        );
        let shown_i = cfg.idle_max_ram_gb.min(cap);
        let eff_i = pick(cfg.idle_max_ram_gb == 0, cap, shown_i);
        let i_lbl = pick(
            cfg.idle_max_ram_gb == 0,
            format!("Auto ({cap} GB)"),
            format!("{shown_i} / {cap} GB"),
        );
        let act = st.and_then(|v| jf(obj(obj(v, "daemon"), "memory"), "activeGb"));
        let act_r = act.map_or("0.0 GB".into(), |a| format!("{a:.1} GB"));
        let mut sr = vec![self.db_bool(DbBool::Schedule, lk, cx)];
        if cfg.schedule_enabled {
            let days = row_wrap().children(DAYS.iter().map(|&id| {
                let on = cfg.schedule_days.iter().any(|d| d == id);
                let last = on && cfg.schedule_days.len() <= 1;
                db_s(C::Day(id), on, lk || last, cx)
            }));
            let (sh, eh) = (cfg.schedule_start_hour, cfg.schedule_end_hour);
            let ws = format!(
                "{} to {} ({})",
                fmt_h(sh),
                fmt_h(eh),
                cfg.schedule_days.join(", ")
            );
            sr.push(row_sub(
                "Schedule Days",
                "At least one weekday stays active.",
                days,
                cx,
            ));
            sr.push(self.db_hours(false, "Serving Window", ws, (sh, eh), lk, cx));
        }
        sr.push(self.db_bool(DbBool::IdleUnload, lk, cx));
        if cfg.idle_unload_enabled {
            let uo = &[
                (15, "15 min"),
                (30, "30 min"),
                (60, "60 min"),
                (120, "2 hr"),
            ];
            let set = |c: &mut DarkbloomUiSettings, v| {
                c.idle_unload_enabled = true;
                c.idle_unload_minutes = v;
            };
            let m = (
                "darkbloom-hw-unload",
                "Idle Unload Timeout",
                "Inactivity before unloading.",
            );
            sr.push(self.db_choice(m, uo, (cfg.idle_unload_minutes, lk), set, cx));
        }
        sr.push(self.db_bool(DbBool::AutoUpdate, lk, cx));
        sr.push(self.db_bool(DbBool::Preload, lk, cx));
        let norm = self.break_ui_mode(cx) == BreakUiMode::Normal;
        let connected = norm && self.darkbloom.is_live_connected();
        let dirty = self.darkbloom.has_unsaved_changes();
        let ctrl_busy = self.darkbloom.control.busy;
        let probe_busy = self.darkbloom.probe.busy;
        let has_conflict = norm && self.darkbloom.settings_apply_conflict.is_some();
        let pending_sync = norm && self.darkbloom.pending_settings_sync_from_rev.is_some();
        let can_save_daemon =
            norm && !lk && !ctrl_busy && !probe_busy && connected && !has_conflict && dirty;
        let sync_sub = if has_conflict {
            "Daemon settings changed outside Cloak — reload daemon settings before saving.".into()
        } else if !norm {
            "BreakUI preview mode — saving disabled.".into()
        } else if !connected {
            "Connect to your local Darkbloom daemon on 127.0.0.1 to sync provider.toml.".into()
        } else if dirty {
            let fs = self.darkbloom.dirty_field_labels().join(", ");
            match &self.darkbloom.synced_settings_revision {
                Some(rev) => format!(
                    "Unsaved edits ({fs}) · Daemon rev {}.",
                    end_truncate(rev, 20)
                ),
                None => format!("Unsaved edits ({fs}) · Daemon reports no settings revision."),
            }
        } else if pending_sync {
            "Submitted to Darkbloom; click Refresh Local Service to confirm daemon revision.".into()
        } else {
            match &self.darkbloom.synced_settings_revision {
                Some(rev) => format!(
                    "Synced with Darkbloom daemon (rev {}).",
                    end_truncate(rev, 24)
                ),
                None => "Connected to loopback daemon; local Cloak settings are up to date.".into(),
            }
        };
        let mut sync_acts = row_wrap();
        if has_conflict {
            sync_acts = sync_acts.child(status_pill("Conflict", T::SecurityOrange, cx));
        } else if dirty {
            sync_acts = sync_acts
                .child(status_pill("Unsaved changes", T::SecurityOrange, cx))
                .child(db_b(C::DiscardDraft(1), lk || ctrl_busy, cx));
        } else if connected && pending_sync {
            sync_acts = sync_acts.child(status_pill("Pending daemon apply", T::InfoBlue, cx));
        } else if connected && self.darkbloom.synced_settings_revision.is_some() {
            sync_acts = sync_acts.child(status_pill("Synced", T::LiveGreen, cx));
        }
        sync_acts = sync_acts.child(db_p(C::SaveToDaemon(1, ctrl_busy), !can_save_daemon, cx));
        sr.push(row_sub(
            "Apply Settings to Darkbloom",
            sync_sub,
            sync_acts,
            cx,
        ));
        let ic = self.db_ram(false, 4, (shown_i, cap, lk), i_lbl, cx);
        let co = &[(25, "25%"), (50, "50%"), (75, "75%"), (100, "100%")];
        let io = &[(2, "2m"), (5, "5m"), (10, "10m"), (15, "15m"), (30, "30m")];
        let id_sub = format!("Active: {act_r} · {} · Local Chat wins.", lease.badge);
        let r_co = self.db_choice(
            (
                "darkbloom-hw-idle-compute",
                "Idle Compute Cap",
                "Max GPU compute while idle.",
            ),
            co,
            (cfg.idle_compute_pct, lk),
            |c, p| c.idle_compute_pct = p,
            cx,
        );
        let r_io = self.db_choice(
            (
                "darkbloom-hw-idle-after",
                "Idle After",
                "Minutes before idle serving.",
            ),
            io,
            (cfg.idle_after_minutes, lk),
            |c, m| c.idle_after_minutes = m,
            cx,
        );
        let mut qr = vec![
            row_sub("Idle Max RAM Cap", id_sub, ic, cx),
            r_co,
            r_io,
            self.db_bool(DbBool::InUse, lk, cx),
        ];
        if cfg.in_use_serve {
            let shown_u = cfg.in_use_max_ram_gb.min(eff_i);
            let ul = format!("{shown_u} / {eff_i} GB");
            let uc = self.db_ram(true, 2, (shown_u, eff_i, lk), ul, cx);
            let d = format!("Clamped to {eff_i} GB idle cap.");
            qr.push(row_sub("In-Use Max RAM Cap", d, uc, cx));
        }
        qr.push(self.db_bool(DbBool::PauseBattery, lk, cx));
        qr.push(self.db_bool(DbBool::PauseThermal, lk, cx));
        qr.push(self.db_bool(DbBool::QuietHours, lk, cx));
        if cfg.quiet_hours_enabled {
            let sub = "Network serving pauses during this window.".into();
            let qh = (cfg.quiet_start_hour, cfg.quiet_end_hour);
            qr.push(self.db_hours(true, "Quiet Hours Window", sub, qh, lk, cx));
        }
        if *cfg != DarkbloomUiSettings::default() {
            let (t, d) = (
                "Reset Darkbloom Controls & Limits",
                "Restores default mode, RAM caps, and schedule.",
            );
            qr.push(row_sub(t, d, db_b(C::Reset, lk, cx), cx));
        }
        col().child(sec(7, sr, cx)).child(sec(8, qr, cx))
    }
}
