//! Declarative 10-tab Settings schema, DB-scoped shared preferences + per-window UI state,
//! search index, atomic field persistence, and `/break-ui` worst-case data boundary fixtures.

use cloak_core::diagnostics::redact_diagnostic_text;
use cloak_core::scrub_engine::ScrubEngine;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::spend_guard::parse_usd_to_micro;
use cloak_core::trust_bundle::{
    BuildPosture, RECEIPT_SCHEMA_VERSION, ReceiptBundle, ReceiptBundleCheck, ReceiptEntry,
    ReceiptId, ReceiptTime, formal_verification_catalog, verify_receipt_bundle_bytes,
};
use cloak_platform::chrome::{
    ExternalBrowserConfirmState, PopOutChatState, QuickBarModel, TransientWindowManager,
    TripwireHudController,
};
use cloak_platform::linux::LinuxOo7SecretVault;
use cloak_platform::macos::MacOsKeychainVault;
use cloak_platform::migration::{
    LegacyMigrator, LegacySourcePlatform, MigrationExecutionConfig, MigrationRunReport,
};
use cloak_platform::windows::WindowsDpapiVault;
use cloak_platform::{GlobalHotkeySpec, InMemorySecretVault, SecretVault};
use cloak_ui_kit::{AgentDetailsSpec, BreakUiMode, ElementTier};
use gpui_kit::{BorrowAppContext as _, Context, FocusHandle, Global, KeyDownEvent};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

macro_rules! labeled_pref_enum {
    ($name:ident { $($var:ident => $lbl:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { $($var,)+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$var,)+];
            pub const fn label(self) -> &'static str {
                match self { $(Self::$var => $lbl,)+ }
            }
        }
    };
}

labeled_pref_enum!(RemoteHostProtocol { Https => "HTTPS", Http => "HTTP", Ssh => "SSH" });
labeled_pref_enum!(ColorSchemePref { Auto => "Auto", Light => "Light", Dark => "Dark" });
labeled_pref_enum!(InterfaceStylePref { Classic => "Classic", Glass => "Glass" });
labeled_pref_enum!(PaneDensityPref { Comfortable => "Comfortable", Compact => "Compact" });

/// The 10 Apple System Settings tabs grouped in canonical sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsTab {
    General,
    RemoteHosts,
    Interface,
    Themes,
    Shortcuts,
    Notifications,
    StatusAndProofs,
    Advanced,
    Developer,
    Feedback,
}

#[derive(Debug, Clone)]
pub struct TabMeta {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub agent: AgentDetailsSpec,
}

const fn tab_meta(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    element_id: &'static str,
    boundary: &'static str,
    mcp_tools: &'static [&'static str],
) -> TabMeta {
    TabMeta {
        id,
        title,
        subtitle,
        agent: AgentDetailsSpec {
            element_id,
            tier: ElementTier::Surface,
            boundary,
            mcp_tools,
        },
    }
}

const TAB_SPECS: [TabMeta; 10] = [
    tab_meta(
        "settings-tab-general",
        "General",
        "Global privacy profile, updates, display locale, launch, and wallet boundaries.",
        "settings.general",
        "Single global SecurityProfile + Offline Session authority",
        &["cloak_status"],
    ),
    tab_meta(
        "settings-tab-remote-hosts",
        "Remote Hosts",
        "Connect HTTP, HTTPS, or SSH-tunneled inference hosts across your devices.",
        "settings.remote_hosts",
        "Loopback always allowed; non-loopback requires PrivateCloud & online",
        &[],
    ),
    tab_meta(
        "settings-tab-interface",
        "Interface",
        "Appearance, surface material, sidebar layout, and workspace pane density.",
        "settings.interface",
        "Local presentation preferences only",
        &[],
    ),
    tab_meta(
        "settings-tab-themes",
        "Themes",
        "Curated Light and Dark reading palettes with verified high-contrast surfaces.",
        "settings.themes",
        "Light/Dark palette tokens (WCAG >= 4.5:1 contrast)",
        &[],
    ),
    tab_meta(
        "settings-tab-shortcuts",
        "Shortcuts",
        "Record global hotkeys for Quick Bar, Command Wheel, and pop-out windows.",
        "settings.shortcuts",
        "Global hotkey bindings validated against reserved OS chords",
        &[],
    ),
    tab_meta(
        "settings-tab-notifications",
        "Notifications",
        "Redacted OS notification categories, sound, and alert delivery tests.",
        "settings.notifications",
        "Strictly redacted OS notifications (zero secrets or prompt text)",
        &[],
    ),
    tab_meta(
        "settings-tab-status-proofs",
        "Status & Proofs",
        "Live posture, canonical Trust & Proofs verification, and formal verification catalog.",
        "settings.status_proofs",
        "Dynamic FormalVerificationCatalog + canonical ReceiptBundle SHA-256",
        &[],
    ),
    tab_meta(
        "settings-tab-advanced",
        "Advanced",
        "CloakDoor port, spend caps, Agent Tooltips, runtime packs, and diagnostics.",
        "settings.advanced",
        "CloakDoor port, exact micro-USD SpendGuard, categorized runtime packs",
        &[],
    ),
    tab_meta(
        "settings-tab-developer",
        "Developer",
        "BreakUI stress fixtures, lossless migration inspector, and shell chrome controls.",
        "settings.developer",
        "Dev-only BreakUiMode toggle, read-only migrator, cached Chrome handles",
        &[],
    ),
    tab_meta(
        "settings-tab-feedback",
        "Feedback",
        "Secret-scrubbed bug reports, redacted diagnostics, and external support links.",
        "settings.feedback",
        "ScrubEngine secret stripping + ExternalBrowserConfirm gating",
        &[],
    ),
];

impl SettingsTab {
    pub const SIDEBAR_GROUPS: &'static [&'static [Self]] = &[
        &[Self::General, Self::RemoteHosts],
        &[Self::Interface, Self::Themes],
        &[Self::Shortcuts, Self::Notifications],
        &[
            Self::StatusAndProofs,
            Self::Advanced,
            Self::Developer,
            Self::Feedback,
        ],
    ];

    pub const fn meta(self) -> &'static TabMeta {
        &TAB_SPECS[self as usize]
    }
}

/// Declarative search index across all 10 Settings tabs: `(id, title, subtitle, tab, keywords)`.
pub type SearchHit = (
    &'static str,
    &'static str,
    &'static str,
    SettingsTab,
    &'static str,
);

pub const SETTINGS_SEARCH_INDEX: &[SearchHit] = &[
    (
        "search.profile",
        "Global Security Profile & Offline Session",
        "Switch Local only, Anonymous cloud, or Private cloud and enforce Offline Session",
        SettingsTab::General,
        "security profile local tor anon offline cloud",
    ),
    (
        "search.updates",
        "Signed Software Updates",
        "Paused automatically under Local only, Anonymous cloud, and Offline Session",
        SettingsTab::General,
        "update sparkle channel version pq",
    ),
    (
        "search.locale",
        "Display Locale & Number Formatting",
        "Presentation-only decimal separators for en-US, de-DE, and fr-FR",
        SettingsTab::General,
        "locale decimal language number",
    ),
    (
        "search.history",
        "Launch at Login & Save Chat History",
        "Start in tray/menu bar and control whether chats persist encrypted on disk",
        SettingsTab::General,
        "login startup history ephemeral save",
    ),
    (
        "search.remote",
        "Remote Hosts & SSH Tunnels",
        "Add LAN, Tailscale, or SSH-forwarded OpenAI/Ollama servers",
        SettingsTab::RemoteHosts,
        "remote host ssh ollama tailscale server",
    ),
    (
        "search.interface",
        "Appearance, Surface Style & Density",
        "Switch Auto/Light/Dark, Classic/Glass style, sidebar, and Compact panes",
        SettingsTab::Interface,
        "dark light appearance glass compact sidebar 320",
    ),
    (
        "search.themes",
        "Light & Dark Surface Themes",
        "Independent Light and Dark reading palettes with accent tinting",
        SettingsTab::Themes,
        "theme palette oled paper slate contrast",
    ),
    (
        "search.shortcuts",
        "Global Hotkeys & Shortcut Recorder",
        "Configure Quick Bar, 6-Sector Command Wheel, and Pop-Out Chat",
        SettingsTab::Shortcuts,
        "shortcut hotkey recorder quick bar wheel popout",
    ),
    (
        "search.notifications",
        "Notification Categories & Sound",
        "Control redacted security, download, chat reply, and Work banners",
        SettingsTab::Notifications,
        "notification alerts sound banner bell",
    ),
    (
        "search.proofs",
        "Trust & Proofs Bundle & Formal Catalog",
        "Verify canonical SHA-256 receipt bundles and inspect formal verification specs",
        SettingsTab::StatusAndProofs,
        "proof trust receipt tla z3 lean formal status",
    ),
    (
        "search.port",
        "CloakDoor Localhost Port",
        "Configure the loopback port used by Connected Apps (default 8742)",
        SettingsTab::Advanced,
        "port 8742 localhost door incognito",
    ),
    (
        "search.spend",
        "Spend Guard Daily & Per-Call Caps",
        "Exact integer micro-USD daily, monthly, and per-call limits",
        SettingsTab::Advanced,
        "spend cap budget usd limit",
    ),
    (
        "search.tooltips",
        "Show Agent Tooltips",
        "Opt-in copyable Element IDs and MCP tool metadata bars for coding agents",
        SettingsTab::Advanced,
        "agent tooltip mcp element copy",
    ),
    (
        "search.packs",
        "Categorized Optional Runtime Packs",
        "Local AI, Private Cloud & Sealed Sandbox, and Private Money packs",
        SettingsTab::Advanced,
        "runtime pack vm tor zcash aztec mlx",
    ),
    (
        "search.breakui",
        "BreakUI Worst-Case Stress Toggle",
        "Switch Live, Worst case, Empty, One, and 1,000-row virtualized datasets",
        SettingsTab::Developer,
        "breakui worst stress developer 1000 narrow",
    ),
    (
        "search.migration",
        "Lossless Legacy Migration Dry-Run Inspector",
        "Inspect macOS Keychain/.conversation or Win/Linux SQLite without mutating data",
        SettingsTab::Developer,
        "migration keychain sqlite rollback legacy upgrade",
    ),
    (
        "search.chrome",
        "Shell Chrome & 6-Sector Command Wheel",
        "Inspect cached transient window reuse, Tray hero, and Offline wheel gating",
        SettingsTab::Developer,
        "tray wheel chrome hud tripwire metal",
    ),
    (
        "search.feedback",
        "Feedback, Secret Scrubbing & Support",
        "Scrub secrets locally before copying feedback or redacted diagnostics",
        SettingsTab::Feedback,
        "feedback bug scrub patchbay github diagnostics",
    ),
];

pub fn search_settings(query: &str) -> Vec<&'static SearchHit> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    SETTINGS_SEARCH_INDEX
        .iter()
        .filter(|(_, title, sub, tab, kw)| {
            title.to_ascii_lowercase().contains(&q)
                || sub.to_ascii_lowercase().contains(&q)
                || tab.meta().title.to_ascii_lowercase().contains(&q)
                || kw.contains(&q)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHostEntry {
    pub id: String,
    pub name: String,
    pub protocol: RemoteHostProtocol,
    pub address: String,
    pub detected_models: Option<usize>,
    pub first_model_id: Option<String>,
    pub status_note: Option<String>,
}

impl RemoteHostEntry {
    pub fn is_loopback(&self) -> bool {
        let lower = self.address.trim().to_ascii_lowercase();
        let after_scheme = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"))
            .or_else(|| lower.strip_prefix("ssh://"))
            .unwrap_or(&lower);
        let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
        let host_port = if self.protocol == RemoteHostProtocol::Ssh {
            authority.rsplit_once('@').map_or(authority, |(_, h)| h)
        } else if authority.contains('@') {
            return false;
        } else {
            authority
        };
        let host = if let Some(rest) = host_port.strip_prefix('[') {
            rest.split(']').next().unwrap_or("")
        } else {
            host_port.split(':').next().unwrap_or("")
        };
        host == "localhost"
            || host == "::1"
            || host
                .parse::<std::net::Ipv4Addr>()
                .is_ok_and(|ip| ip.is_loopback())
    }

    pub fn validate(
        name: &str,
        protocol: RemoteHostProtocol,
        address: &str,
        existing: &[Self],
    ) -> Result<Self, String> {
        let addr = address.trim();
        if addr.is_empty() {
            return Err("Enter a host URL or SSH target.".into());
        }
        if addr.len() > 512 {
            return Err("Address exceeds 512-character limit.".into());
        }
        if addr.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("Address cannot contain spaces or control characters.".into());
        }
        let lower = addr.to_ascii_lowercase();
        let normalized = match protocol {
            RemoteHostProtocol::Https => {
                if lower.starts_with("http://") || lower.starts_with("ssh://") {
                    return Err("Address scheme must match HTTPS.".into());
                }
                let rest = if lower.starts_with("https://") {
                    &addr[8..]
                } else {
                    addr
                };
                let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
                if auth.is_empty() || auth.contains('@') {
                    return Err("Enter a valid HTTPS host without embedded credentials.".into());
                }
                format!("https://{rest}")
            }
            RemoteHostProtocol::Http => {
                if lower.starts_with("https://") || lower.starts_with("ssh://") {
                    return Err("Address scheme must match HTTP.".into());
                }
                let rest = if lower.starts_with("http://") {
                    &addr[7..]
                } else {
                    addr
                };
                let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
                if auth.is_empty() || auth.contains('@') {
                    return Err("Enter a valid HTTP host without embedded credentials.".into());
                }
                format!("http://{rest}")
            }
            RemoteHostProtocol::Ssh => {
                if lower.starts_with("http://") || lower.starts_with("https://") {
                    return Err("Address scheme must match SSH.".into());
                }
                let target = if lower.starts_with("ssh://") {
                    &addr[6..]
                } else {
                    addr
                };
                if target.is_empty() || target.starts_with('-') {
                    return Err("SSH target cannot be empty or start with '-'.".into());
                }
                target.to_owned()
            }
        };
        let key = normalized.trim_end_matches('/').to_ascii_lowercase();
        if existing
            .iter()
            .any(|h| h.address.trim_end_matches('/').to_ascii_lowercase() == key)
        {
            return Err("This host address is already added.".into());
        }
        let clean = name.trim();
        let final_name: String = if clean.is_empty() { &normalized } else { clean }
            .chars()
            .take(120)
            .collect();
        Ok(Self {
            id: format!("host-{}", Uuid::new_v4().simple()),
            name: final_name,
            protocol,
            address: normalized,
            detected_models: None,
            first_model_id: None,
            status_note: None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurfaceTheme {
    Neutral,
    WarmPaper,
    CoastalLinen,
    HighContrast,
    AbyssalSlate,
    WarmCharcoal,
    OledMidnight,
}

impl SurfaceTheme {
    pub const LIGHT_OPTIONS: [Self; 4] = [
        Self::Neutral,
        Self::WarmPaper,
        Self::CoastalLinen,
        Self::HighContrast,
    ];
    pub const DARK_OPTIONS: [Self; 4] = [
        Self::Neutral,
        Self::AbyssalSlate,
        Self::WarmCharcoal,
        Self::OledMidnight,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Neutral => "Neutral",
            Self::WarmPaper => "Warm Paper",
            Self::CoastalLinen => "Coastal Linen",
            Self::HighContrast => "High Contrast",
            Self::AbyssalSlate => "Abyssal Slate",
            Self::WarmCharcoal => "Warm Charcoal",
            Self::OledMidnight => "OLED Midnight",
        }
    }

    pub const fn preview_hex(self, dark: bool) -> u32 {
        match (self, dark) {
            (Self::Neutral, false) => 0xF5F5F7,
            (Self::WarmPaper, false) => 0xFAF6EE,
            (Self::CoastalLinen, false) => 0xF1F6F8,
            (Self::HighContrast, false) => 0xFFFFFF,
            (Self::Neutral, true) => 0x1C1C1E,
            (Self::AbyssalSlate, true) => 0x131922,
            (Self::WarmCharcoal, true) => 0x201D1A,
            (Self::OledMidnight, true) => 0x0A0A0C,
            (_, false) => 0xF5F5F7,
            (_, true) => 0x1C1C1E,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimePackGroup {
    LocalAi,
    PrivateCloudSandbox,
    PrivateMoney,
}

impl RuntimePackGroup {
    pub const ALL: [Self; 3] = [Self::LocalAi, Self::PrivateCloudSandbox, Self::PrivateMoney];
    pub const fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::LocalAi => (
                "Local AI (Optional)",
                "Optional on-device engines — skip if you use GGUF or Cloud only.",
            ),
            Self::PrivateCloudSandbox => (
                "Private Cloud & Sealed Sandbox (Optional)",
                "Optional isolation runtimes for Sealed Agent Box, zkAPI, or Orbio.",
            ),
            Self::PrivateMoney => (
                "Private Money (Opt-in · Over Tor)",
                "Downloads strictly over Tor so your opt-in is not linked to your home IP.",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RuntimePackSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub group: RuntimePackGroup,
    pub size_bytes: u64,
    pub requires_tor: bool,
    pub note: &'static str,
}

const fn pack(
    id: &'static str,
    title: &'static str,
    group: RuntimePackGroup,
    mb: u64,
    requires_tor: bool,
    note: &'static str,
) -> RuntimePackSpec {
    RuntimePackSpec {
        id,
        title,
        group,
        size_bytes: mb * 1024 * 1024,
        requires_tor,
        note,
    }
}

pub const RUNTIME_PACK_CATALOG: &[RuntimePackSpec] = &[
    pack(
        "vmlx",
        "Apple Silicon MLX Engine",
        RuntimePackGroup::LocalAi,
        184,
        false,
        "High-throughput local Metal inference on Apple Silicon.",
    ),
    pack(
        "linux_vm",
        "Execution-Only Linux Guest Pack",
        RuntimePackGroup::PrivateCloudSandbox,
        312,
        false,
        "Networkless kernel + initramfs for isolated project checks.",
    ),
    pack(
        "orbio_incognito",
        "Orbio Incognito Runtime",
        RuntimePackGroup::PrivateCloudSandbox,
        92,
        false,
        "Attested Orbio private enclave transport helper.",
    ),
    pack(
        "anon_funds_ppv2",
        "Privacy Pools v2 Prover",
        RuntimePackGroup::PrivateMoney,
        145,
        true,
        "On-demand Groth16 association-set prover downloaded over Tor.",
    ),
    pack(
        "anon_funds_zcash",
        "Zcash Orchard + Sapling Pack",
        RuntimePackGroup::PrivateMoney,
        210,
        true,
        "Isolated shielded ZEC wallet prover downloaded over Tor.",
    ),
    pack(
        "anon_funds_aztec",
        "Aztec Barretenberg Prover",
        RuntimePackGroup::PrivateMoney,
        268,
        true,
        "Opt-in zk.money preview prover downloaded over Tor.",
    ),
];

/// Canonical persisted settings shared across all windows backed by the same DB directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSettings {
    pub schema_version: u32,
    pub device_label: String,
    pub launch_at_login: bool,
    pub save_chat_history: bool,
    pub auto_check_updates: bool,
    pub color_scheme: ColorSchemePref,
    pub interface_style: InterfaceStylePref,
    pub tint_with_theme: bool,
    pub light_theme: SurfaceTheme,
    pub dark_theme: SurfaceTheme,
    pub pane_density: PaneDensityPref,
    pub hidden_spheres: BTreeSet<String>,
    pub allow_notifications: bool,
    pub play_notification_sound: bool,
    pub notify_security: bool,
    pub notify_downloads: bool,
    pub notify_chat_replies: bool,
    pub notify_work: bool,
    pub door_port: u16,
    pub spend_guard_enabled: bool,
    pub daily_cap_micro_usd: u64,
    pub monthly_cap_micro_usd: u64,
    pub per_call_cap_micro_usd: u64,
    pub show_agent_tooltips: bool,
    pub cover_traffic: bool,
    pub persist_kv_cache: bool,
    pub free_memory_minutes: u16,
    pub remote_hosts: Vec<RemoteHostEntry>,
    pub shortcuts: Vec<GlobalHotkeySpec>,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            device_label: "Cloak Desktop".into(),
            launch_at_login: false,
            save_chat_history: false,
            auto_check_updates: false,
            color_scheme: ColorSchemePref::Auto,
            interface_style: InterfaceStylePref::Classic,
            tint_with_theme: false,
            light_theme: SurfaceTheme::Neutral,
            dark_theme: SurfaceTheme::Neutral,
            pane_density: PaneDensityPref::Comfortable,
            hidden_spheres: BTreeSet::new(),
            allow_notifications: true,
            play_notification_sound: true,
            notify_security: true,
            notify_downloads: true,
            notify_chat_replies: true,
            notify_work: true,
            door_port: 8742,
            spend_guard_enabled: true,
            daily_cap_micro_usd: 10_000_000,
            monthly_cap_micro_usd: 100_000_000,
            per_call_cap_micro_usd: 2_000_000,
            show_agent_tooltips: false,
            cover_traffic: true,
            persist_kv_cache: false,
            free_memory_minutes: 2,
            remote_hosts: Vec::new(),
            shortcuts: vec![
                GlobalHotkeySpec::default_quick_bar(),
                GlobalHotkeySpec::default_command_wheel(),
                GlobalHotkeySpec::default_pop_out_chat(),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsInputField {
    Search,
    DeviceLabel,
    RemoteHostName,
    RemoteHostAddr,
    DoorPort,
    DailySpendUsd,
    FeedbackBody,
}

#[derive(Debug, Clone)]
pub struct VerifiedBundleSummary {
    pub bundle_sha256: String,
    pub entry_count: usize,
    pub check: ReceiptBundleCheck,
    pub pretty_preview: String,
}

/// Defaultable transient per-window state (no duplicated persisted preferences).
#[derive(Default)]
pub struct SettingsTransient {
    pub back_stack: Vec<SettingsTab>,
    pub forward_stack: Vec<SettingsTab>,
    pub search_query: String,
    pub active_input: Option<SettingsInputField>,
    pub narrow_preview_320: bool,
    pub device_label_draft: String,
    pub host_name_draft: String,
    pub host_addr_draft: String,
    pub host_form_error: Option<String>,
    pub recording_shortcut_id: Option<String>,
    pub shortcut_error: Option<String>,
    pub last_notification_test: Option<String>,
    pub verified_bundle: Option<VerifiedBundleSummary>,
    pub door_port_draft: String,
    pub door_port_error: Option<String>,
    pub daily_spend_draft: String,
    pub spend_error: Option<String>,
    pub restore_confirm_open: bool,
    pub diagnostics_snapshot: Option<String>,
    pub pack_notice: Option<String>,
    pub migration_sim_locked: bool,
    pub migration_report_is_simulated: bool,
    pub migration_report: Option<MigrationRunReport>,
    pub chrome_manager: TransientWindowManager,
    pub quick_bar: QuickBarModel,
    pub tripwire_hud: TripwireHudController,
    pub popout_chat: PopOutChatState,
    pub chrome_preview_notice: Option<String>,
    pub feedback_draft: String,
    pub feedback_scrubbed: Option<(String, usize)>,
    pub pending_external_browser: Option<ExternalBrowserConfirmState>,
    pub status_banner: Option<String>,
}

pub struct SettingsUiState {
    pub focus_handle: FocusHandle,
    pub active_tab: SettingsTab,
    pub host_proto_draft: RemoteHostProtocol,
    pub break_ui_mode: BreakUiMode,
    pub migration_platform: LegacySourcePlatform,
    pub migration_dev_namespace: bool,
    pub d: SettingsTransient,
}

impl SettingsUiState {
    pub fn new(focus_handle: FocusHandle, prefs: &PersistedSettings) -> Self {
        let d = SettingsTransient {
            device_label_draft: prefs.device_label.clone(),
            door_port_draft: prefs.door_port.to_string(),
            daily_spend_draft: format_micros_input(prefs.daily_cap_micro_usd),
            ..Default::default()
        };
        Self {
            focus_handle,
            active_tab: SettingsTab::General,
            host_proto_draft: RemoteHostProtocol::Https,
            break_ui_mode: BreakUiMode::Normal,
            migration_platform: LegacySourcePlatform::current(),
            migration_dev_namespace: true,
            d,
        }
    }

    pub fn select_tab(&mut self, next: SettingsTab) {
        self.d.search_query.clear();
        self.d.recording_shortcut_id = None;
        if self.active_tab != next {
            self.d.back_stack.push(self.active_tab);
            if self.d.back_stack.len() > 24 {
                self.d.back_stack.remove(0);
            }
            self.d.forward_stack.clear();
            self.active_tab = next;
        }
    }

    pub fn go_back(&mut self) {
        if let Some(prev) = self.d.back_stack.pop() {
            self.d.forward_stack.push(self.active_tab);
            self.active_tab = prev;
            self.d.recording_shortcut_id = None;
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(next) = self.d.forward_stack.pop() {
            self.d.back_stack.push(self.active_tab);
            self.active_tab = next;
            self.d.recording_shortcut_id = None;
        }
    }

    pub fn set_break_ui_mode(&mut self, mode: BreakUiMode) {
        if self.break_ui_mode != mode {
            self.break_ui_mode = mode;
            self.d.feedback_scrubbed = None;
        }
    }

    pub fn focus_field(&mut self, field: SettingsInputField, prefs: &PersistedSettings) {
        if self.d.active_input != Some(field) {
            match field {
                SettingsInputField::DeviceLabel => {
                    self.d.device_label_draft = prefs.device_label.clone()
                }
                SettingsInputField::DoorPort => {
                    self.d.door_port_draft = prefs.door_port.to_string()
                }
                SettingsInputField::DailySpendUsd => {
                    self.d.daily_spend_draft = format_micros_input(prefs.daily_cap_micro_usd);
                }
                _ => {}
            }
        }
        self.d.active_input = Some(field);
        self.d.recording_shortcut_id = None;
    }

    /// Handles typing for focused inputs or active shortcut recording.
    /// Returns `(handled, prefs_dirty)`.
    pub fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        prefs: &mut PersistedSettings,
    ) -> (bool, bool) {
        if let Some(action_id) = self.d.recording_shortcut_id.clone() {
            return self.handle_shortcut_record(action_id, ev, prefs);
        }
        let Some(field) = self.d.active_input else {
            return (false, false);
        };
        if ev.keystroke.key == "escape" {
            self.d.active_input = None;
            return (true, false);
        }
        if ev.keystroke.key == "backspace" {
            self.field_mut(field).pop();
            self.after_field_edit(field);
            return (true, false);
        }
        if ev.keystroke.key == "enter" {
            let dirty = match field {
                SettingsInputField::DoorPort => self.save_door_port(prefs),
                SettingsInputField::DailySpendUsd => self.save_daily_spend_cap(prefs),
                SettingsInputField::RemoteHostAddr => self.submit_remote_host(prefs),
                SettingsInputField::DeviceLabel => self.save_device_label(prefs),
                _ => false,
            };
            return (true, dirty);
        }
        let typed = ev
            .keystroke
            .key_char
            .as_deref()
            .or_else(|| (ev.keystroke.key == "space").then_some(" "));
        if !ev.keystroke.modifiers.platform
            && !ev.keystroke.modifiers.control
            && let Some(ch) = typed
            && !ch.is_empty()
            && !ch.chars().any(|c| c.is_control())
        {
            let max_len = match field {
                SettingsInputField::DoorPort => 5,
                SettingsInputField::DailySpendUsd => 12,
                SettingsInputField::RemoteHostAddr => 512,
                SettingsInputField::FeedbackBody => 4000,
                _ => 120,
            };
            let buf = self.field_mut(field);
            if buf.chars().count() < max_len {
                buf.push_str(ch);
                self.after_field_edit(field);
            }
            return (true, false);
        }
        (false, false)
    }

    fn handle_shortcut_record(
        &mut self,
        action_id: String,
        ev: &KeyDownEvent,
        prefs: &mut PersistedSettings,
    ) -> (bool, bool) {
        let key = ev.keystroke.key.as_str();
        if key == "escape" {
            self.d.recording_shortcut_id = None;
            self.d.shortcut_error = None;
            return (true, false);
        }
        if matches!(
            key.to_ascii_lowercase().as_str(),
            "shift" | "control" | "ctrl" | "alt" | "option" | "cmd" | "super" | "meta" | "platform"
        ) {
            return (true, false);
        }
        let mods: Vec<String> = [
            (ev.keystroke.modifiers.platform, "cmd"),
            (ev.keystroke.modifiers.control, "ctrl"),
            (ev.keystroke.modifiers.alt, "alt"),
            (ev.keystroke.modifiers.shift, "shift"),
        ]
        .into_iter()
        .filter(|&(on, _)| on)
        .map(|(_, name)| name.to_owned())
        .collect();
        let mut spec = GlobalHotkeySpec {
            action_id: action_id.clone(),
            display_keys: format_shortcut_display(&mods, key),
            modifiers: mods,
            key: key.trim().to_owned(),
            hold_flick_supported: action_id == "command_wheel",
        };
        spec.modifiers = spec.normalized_modifiers();
        let mut dirty = false;
        match spec.validate() {
            Ok(()) => {
                let chord = spec.canonical_chord();
                if let Some(existing) = prefs
                    .shortcuts
                    .iter()
                    .find(|s| s.action_id != action_id && s.canonical_chord() == chord)
                {
                    self.d.shortcut_error = Some(format!(
                        "Shortcut '{}' is already used by '{}'.",
                        spec.display_keys, existing.action_id
                    ));
                } else {
                    if let Some(slot) = prefs
                        .shortcuts
                        .iter_mut()
                        .find(|s| s.action_id == action_id)
                    {
                        *slot = spec;
                    } else {
                        prefs.shortcuts.push(spec);
                    }
                    self.d.recording_shortcut_id = None;
                    self.d.shortcut_error = None;
                    dirty = true;
                }
            }
            Err(err) => self.d.shortcut_error = Some(err.to_string()),
        }
        (true, dirty)
    }

    fn field_mut(&mut self, field: SettingsInputField) -> &mut String {
        match field {
            SettingsInputField::Search => &mut self.d.search_query,
            SettingsInputField::DeviceLabel => &mut self.d.device_label_draft,
            SettingsInputField::RemoteHostName => &mut self.d.host_name_draft,
            SettingsInputField::RemoteHostAddr => &mut self.d.host_addr_draft,
            SettingsInputField::DoorPort => &mut self.d.door_port_draft,
            SettingsInputField::DailySpendUsd => &mut self.d.daily_spend_draft,
            SettingsInputField::FeedbackBody => &mut self.d.feedback_draft,
        }
    }

    fn after_field_edit(&mut self, field: SettingsInputField) {
        match field {
            SettingsInputField::DoorPort => self.d.door_port_error = None,
            SettingsInputField::DailySpendUsd => self.d.spend_error = None,
            SettingsInputField::RemoteHostName | SettingsInputField::RemoteHostAddr => {
                self.d.host_form_error = None;
            }
            SettingsInputField::FeedbackBody => {
                let raw = self.d.feedback_draft.clone();
                self.scrub_feedback_text(&raw);
            }
            _ => {}
        }
    }

    pub fn save_device_label(&mut self, prefs: &mut PersistedSettings) -> bool {
        let t = self.d.device_label_draft.trim();
        let next: String = if t.is_empty() { "Cloak Desktop" } else { t }
            .chars()
            .take(120)
            .collect();
        prefs.device_label = next.clone();
        self.d.device_label_draft = next;
        self.d.active_input = None;
        true
    }

    pub fn save_door_port(&mut self, prefs: &mut PersistedSettings) -> bool {
        match self.d.door_port_draft.trim().parse::<u16>() {
            Ok(port) if port >= 1024 => {
                prefs.door_port = port;
                self.d.door_port_draft = port.to_string();
                self.d.door_port_error = None;
                self.d.active_input = None;
                self.d.status_banner = Some(format!(
                    "Saved CloakDoor port localhost:{port}. Restart listener to apply."
                ));
                true
            }
            _ => {
                self.d.door_port_error =
                    Some("Enter a port between 1024 and 65535 (loopback only).".into());
                false
            }
        }
    }

    pub fn save_daily_spend_cap(&mut self, prefs: &mut PersistedSettings) -> bool {
        match parse_usd_to_micro(self.d.daily_spend_draft.trim()) {
            Some(micros) => {
                prefs.daily_cap_micro_usd = micros;
                self.d.daily_spend_draft = format_micros_input(micros);
                self.d.spend_error = None;
                self.d.active_input = None;
                self.d.status_banner = Some(format!(
                    "Saved daily spend cap ({}).",
                    cloak_ui_kit::format_usd_micros(micros)
                ));
                true
            }
            None => {
                self.d.spend_error =
                    Some("Enter a valid non-negative USD amount (e.g. 10.00).".into());
                false
            }
        }
    }

    pub fn submit_remote_host(&mut self, prefs: &mut PersistedSettings) -> bool {
        match RemoteHostEntry::validate(
            &self.d.host_name_draft,
            self.host_proto_draft,
            &self.d.host_addr_draft,
            &prefs.remote_hosts,
        ) {
            Ok(host) => {
                prefs.remote_hosts.push(host);
                self.d.host_name_draft.clear();
                self.d.host_addr_draft.clear();
                self.d.host_form_error = None;
                true
            }
            Err(err) => {
                self.d.host_form_error = Some(err);
                false
            }
        }
    }

    pub fn scrub_feedback_text(&mut self, raw: &str) {
        let res = ScrubEngine::scrub_text(raw, true, &[]);
        let redacted = redact_diagnostic_text(&res.scrubbed);
        self.d.feedback_scrubbed = Some((redacted, res.secret_count + res.entity_count));
    }

    pub fn generate_and_verify_trust_bundle(&mut self, profile: SecurityProfile) {
        let now = chrono::Utc::now();
        let entry = ReceiptEntry {
            degraded_notice: None,
            destination: "local".into(),
            model_name: "On-device verified posture".into(),
            near_signature: None,
            observation_bounds: None,
            outgoing_text_sha256: "0".repeat(64),
            phala: None,
            prior_turn_count: 0,
            provider_evidence_note: Some("Local-only verification snapshot".into()),
            provider_name: "Local".into(),
            receipt_id: ReceiptId::new(Uuid::new_v4()),
            replaced_kinds: Vec::new(),
            replacement_count: 0,
            restored_placeholder_count: 0,
            rewritten_locally: false,
            sent_at: ReceiptTime::new(now),
            spending_detail: "$0.00".into(),
            spending_method: "none".into(),
            transport: "loopback".into(),
            usage: None,
        };
        let build = BuildPosture {
            apple_cd_hash: None,
            apple_team_id: None,
            binary_sha256: None,
            pq_key_fingerprint: None,
            release: "gpui-1.0.0".into(),
            security_profile: profile_wire_str(profile).into(),
        };
        if let Ok(bundle) = ReceiptBundle::build(vec![entry], build, None, now)
            && let Ok(bytes) = bundle.to_mac_pretty_json()
        {
            self.d.verified_bundle = Some(VerifiedBundleSummary {
                bundle_sha256: bundle.bundle_sha256,
                entry_count: bundle.entries.len(),
                check: verify_receipt_bundle_bytes(&bytes),
                pretty_preview: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
    }

    /// Simulated migration preview backed by an isolated synthetic `InMemorySecretVault`.
    /// Never reads OS Keychain/DPAPI/Secret Service and never writes to any host directory.
    pub fn run_simulated_migration_preview(&mut self, base_dir: &Path) {
        let vault = InMemorySecretVault::default();
        if self.d.migration_sim_locked {
            vault.set_locked(true);
        } else {
            for (svc, acct, val) in [
                ("sh.regents.cloak.conversations", "conversations", "32b"),
                ("sh.regents.cloak.near", "near", "present"),
                ("sh.regents.cloak.venice", "venice", "present"),
                (
                    "sh.regents.cloak.wallet",
                    "0x0000000000000000000000000000000000000001",
                    "se",
                ),
            ] {
                let _ = vault.set_secret(svc, acct, val);
            }
        }
        let cfg = MigrationExecutionConfig {
            source_dir: base_dir.to_path_buf(),
            target_dir: base_dir.with_file_name("cloak-migration-preview-disjoint"),
            platform: self.migration_platform,
            dev_namespace: self.migration_dev_namespace,
            allow_resume: true,
            dry_run_only: true,
        };
        if let Ok(mut report) = LegacyMigrator::execute_transactional(&cfg, &vault) {
            report.summary =
                "Simulated migration preview (synthetic vault — no host files touched).".into();
            self.d.migration_report_is_simulated = true;
            self.d.migration_report = Some(report);
        }
    }

    /// Read-only dry-run against the real OS secret vault (read-only handle, zero writes).
    pub fn run_real_host_dry_run(&mut self, base_dir: &Path) {
        let cfg = MigrationExecutionConfig {
            source_dir: base_dir.to_path_buf(),
            target_dir: base_dir.with_file_name("cloak-migration-host-disjoint"),
            platform: self.migration_platform,
            dev_namespace: self.migration_dev_namespace,
            allow_resume: true,
            dry_run_only: true,
        };
        let report = match self.migration_platform {
            LegacySourcePlatform::MacOs => {
                let vault = MacOsKeychainVault {
                    is_dev: self.migration_dev_namespace,
                    dev_label: None,
                    use_data_protection: !self.migration_dev_namespace,
                    read_only: true,
                };
                LegacyMigrator::execute_transactional(&cfg, &vault)
            }
            LegacySourcePlatform::Windows => {
                let vault = WindowsDpapiVault {
                    base_dir: base_dir.to_path_buf(),
                    read_only: true,
                };
                LegacyMigrator::execute_transactional(&cfg, &vault)
            }
            LegacySourcePlatform::Linux => {
                let vault = LinuxOo7SecretVault {
                    collection_label: "default".into(),
                    read_only: true,
                };
                LegacyMigrator::execute_transactional(&cfg, &vault)
            }
        };
        if let Ok(rep) = report {
            self.d.migration_report_is_simulated = false;
            self.d.migration_report = Some(rep);
        }
    }

    pub fn open_external_link(&mut self, url: &str, offline_session_enforced: bool) {
        match ExternalBrowserConfirmState::prepare(url, offline_session_enforced) {
            Ok(state) => self.d.pending_external_browser = Some(state),
            Err(err) => self.d.status_banner = Some(err),
        }
    }

    pub fn restore_defaults(&mut self, prefs: &mut PersistedSettings) -> bool {
        *prefs = PersistedSettings::default();
        self.d.device_label_draft = prefs.device_label.clone();
        self.d.door_port_draft = prefs.door_port.to_string();
        self.d.daily_spend_draft = format_micros_input(prefs.daily_cap_micro_usd);
        self.d.door_port_error = None;
        self.d.spend_error = None;
        self.d.restore_confirm_open = false;
        self.d.status_banner = Some(
            "Settings restored to defaults. Wallets, keys, chats, and local models stay untouched."
                .into(),
        );
        true
    }
}

/// Canonical DB-scoped preference store + per-window transient UI registry.
#[derive(Default)]
pub struct SettingsGlobal {
    prefs_by_path: BTreeMap<PathBuf, PersistedSettings>,
    windows: BTreeMap<String, SettingsUiState>,
}

impl Global for SettingsGlobal {}

impl SettingsGlobal {
    fn prefs_key(db_path: &Path) -> PathBuf {
        db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("settings-prefs.json")
    }

    pub fn ensure<'a, V: 'static>(
        window_id: &str,
        db_path: &Path,
        cx: &'a mut Context<V>,
    ) -> (&'a SettingsUiState, &'a PersistedSettings) {
        let pkey = Self::prefs_key(db_path);
        let needs_init = !cx.has_global::<Self>()
            || !cx.global::<Self>().prefs_by_path.contains_key(&pkey)
            || !cx.global::<Self>().windows.contains_key(window_id);
        if needs_init {
            let fh = cx.focus_handle();
            if !cx.has_global::<Self>() {
                cx.set_global(Self::default());
            }
            cx.update_global::<Self, _>(|g, _| {
                let prefs = g
                    .prefs_by_path
                    .entry(pkey.clone())
                    .or_insert_with(|| load_persisted_settings(&pkey).unwrap_or_default())
                    .clone();
                g.windows
                    .entry(window_id.to_owned())
                    .or_insert_with(|| SettingsUiState::new(fh, &prefs));
            });
        }
        let g = cx.global::<Self>();
        (
            g.windows.get(window_id).expect("settings ui initialized"),
            g.prefs_by_path
                .get(&pkey)
                .expect("settings prefs initialized"),
        )
    }

    pub fn mutate_ui<V: 'static, R>(
        window_id: &str,
        db_path: &Path,
        cx: &mut Context<V>,
        f: impl FnOnce(&mut SettingsUiState) -> R,
    ) -> R {
        let _ = Self::ensure(window_id, db_path, cx);
        cx.update_global::<Self, R>(|g, _| f(g.windows.get_mut(window_id).expect("ui")))
    }

    pub fn mutate_prefs<V: 'static>(
        window_id: &str,
        db_path: &Path,
        cx: &mut Context<V>,
        f: impl FnOnce(&mut PersistedSettings),
    ) {
        let pkey = Self::prefs_key(db_path);
        let _ = Self::ensure(window_id, db_path, cx);
        cx.update_global::<Self, _>(|g, _| {
            let prefs = g.prefs_by_path.get_mut(&pkey).expect("prefs");
            f(prefs);
            let _ = save_persisted_settings(&pkey, prefs);
        });
    }

    pub fn mutate_both<V: 'static, R>(
        window_id: &str,
        db_path: &Path,
        cx: &mut Context<V>,
        f: impl FnOnce(&mut SettingsUiState, &mut PersistedSettings) -> (R, bool),
    ) -> R {
        let pkey = Self::prefs_key(db_path);
        let _ = Self::ensure(window_id, db_path, cx);
        cx.update_global::<Self, R>(|g, _| {
            let ui = g.windows.get_mut(window_id).expect("ui");
            let prefs = g.prefs_by_path.get_mut(&pkey).expect("prefs");
            let (out, dirty) = f(ui, prefs);
            if dirty {
                let _ = save_persisted_settings(&pkey, prefs);
            }
            out
        })
    }

    pub fn on_posture_change<V: 'static>(profile_wire: &str, offline: bool, cx: &mut Context<V>) {
        if !cx.has_global::<Self>() {
            return;
        }
        cx.update_global::<Self, _>(|g, _| {
            for ui in g.windows.values_mut() {
                ui.d.quick_bar.clamp_route(profile_wire, offline);
                if offline || profile_wire == "localOnly" {
                    ui.d.pack_notice = None;
                }
                if offline && let Some(ext) = ui.d.pending_external_browser.as_mut() {
                    ext.clamp_for_offline(true);
                }
            }
        });
    }

    pub fn on_hard_lock<V: 'static>(cx: &mut Context<V>) {
        if !cx.has_global::<Self>() {
            return;
        }
        cx.update_global::<Self, _>(|g, _| {
            for ui in g.windows.values_mut() {
                ui.d.chrome_manager.hide_all_for_lock();
                ui.d.quick_bar.dismiss_and_purge(&mut ui.d.chrome_manager);
                ui.d.tripwire_hud
                    .block_all_on_lock(&mut ui.d.chrome_manager);
                ui.d.popout_chat.close_on_lock(&mut ui.d.chrome_manager);
                ui.d.pending_external_browser = None;
                ui.d.recording_shortcut_id = None;
                ui.d.active_input = None;
                ui.d.restore_confirm_open = false;
            }
        });
    }
}

pub fn effective_remote_hosts(mode: BreakUiMode, live: &[RemoteHostEntry]) -> Vec<RemoteHostEntry> {
    let mk = |id: String, name: String, protocol, addr: String, models, note: Option<&str>| {
        RemoteHostEntry {
            id,
            name,
            protocol,
            address: addr,
            detected_models: models,
            first_model_id: None,
            status_note: note.map(str::to_owned),
        }
    };
    match mode {
        BreakUiMode::Normal => live.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![mk(
            "break-one-host".into(),
            "Mac Studio".into(),
            RemoteHostProtocol::Https,
            "https://studio.tailnet.ts.net:11434".into(),
            Some(1),
            None,
        )],
        BreakUiMode::WorstCase => vec![
            mk(
                "break-worst-1".into(),
                "Aleksandra Wiśniewska-Kowalczyk — EU Research GPU Cluster (Primary)".into(),
                RemoteHostProtocol::Https,
                "https://bartholomew.fitzgerald-node-01.northwind-industries-holdings.example.com:11434/v1/chat/completions".into(),
                Some(1284),
                Some("Verified over HTTPS · 中文 / Tiếng Việt / العربية check"),
            ),
            mk(
                "break-worst-2".into(),
                "Jo".into(),
                RemoteHostProtocol::Ssh,
                "ops@gpu-bastion-02.internal-cluster.northwind-holdings.example.com".into(),
                Some(1),
                Some("SSH tunnel target — forward localhost:11434"),
            ),
            mk(
                "break-worst-3".into(),
                "Local Loopback Fallback".into(),
                RemoteHostProtocol::Http,
                "http://127.0.0.1:11434".into(),
                Some(0),
                None,
            ),
        ],
        BreakUiMode::Huge => (0..1050usize)
            .map(|i| {
                mk(
                    format!("break-huge-{i}"),
                    format!("Inference Node #{:04}", i + 1),
                    if i % 3 == 0 { RemoteHostProtocol::Ssh } else { RemoteHostProtocol::Https },
                    format!("https://node-{:04}.cluster.internal.example.com:11434", i + 1),
                    Some((i % 7) + 1),
                    None,
                )
            })
            .collect(),
    }
}

#[derive(Debug, Clone)]
pub struct EffectiveFormalSpecRow {
    pub title: String,
    pub engine: String,
    pub scope: String,
    pub summary: String,
}

pub fn effective_formal_spec_rows(mode: BreakUiMode) -> (String, Vec<EffectiveFormalSpecRow>) {
    let cat = formal_verification_catalog();
    let headline = format!(
        "{} TLA+ models ({} configs) · {} Z3 checks · {} Lean 4 theorems · {} trace checks",
        cat.tla_model_count,
        cat.tla_config_count,
        cat.z3_evaluated_count,
        cat.lean4_theorem_count,
        cat.trace_conformance_check_count
    );
    let mut rows: Vec<EffectiveFormalSpecRow> = cat
        .state_machines
        .into_iter()
        .chain(cat.containment_policies)
        .chain(cat.lean4_models)
        .map(|item| EffectiveFormalSpecRow {
            title: item.title,
            engine: item.engine,
            scope: item.scope,
            summary: item.summary,
        })
        .collect();
    match mode {
        BreakUiMode::Normal => (headline, rows),
        BreakUiMode::Empty => ("0 specs loaded (BreakUI Empty)".into(), Vec::new()),
        BreakUiMode::One => {
            rows.truncate(1);
            ("1 spec loaded (BreakUI One)".into(), rows)
        }
        BreakUiMode::WorstCase => {
            if let Some(first) = rows.first_mut() {
                first.title =
                    "Aleksandra Wiśniewska-Kowalczyk · Multi-Rail Cross-Domain Policy Verification"
                        .into();
                first.summary = concat!(
                    "Verifies sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 ",
                    "under 320px narrow panes without overflow."
                )
                .into();
            }
            (headline, rows)
        }
        BreakUiMode::Huge => {
            let base = if rows.is_empty() {
                vec![EffectiveFormalSpecRow {
                    title: "Fallback Verification Model".into(),
                    engine: "TLA+".into(),
                    scope: "Design-time".into(),
                    summary: "Synthetic stress row when catalog is empty.".into(),
                }]
            } else {
                rows.clone()
            };
            while rows.len() < 1050 {
                let idx = rows.len();
                let t = &base[idx % base.len()];
                rows.push(EffectiveFormalSpecRow {
                    title: format!("{} · Trace #{:04}", t.title, idx + 1),
                    engine: t.engine.clone(),
                    scope: t.scope.clone(),
                    summary: t.summary.clone(),
                });
            }
            (format!("{headline} · BreakUI 1,050 virtualized rows"), rows)
        }
    }
}

/// Exact integer micro-USD decimal formatter for editable inputs (never converts via `f64`).
pub fn format_micros_input(micros: u64) -> String {
    let whole = micros / 1_000_000;
    let frac = micros % 1_000_000;
    if frac.is_multiple_of(10_000) {
        format!("{whole}.{:02}", frac / 10_000)
    } else {
        let mut s = format!("{frac:06}");
        while s.len() > 2 && s.ends_with('0') {
            s.pop();
        }
        format!("{whole}.{s}")
    }
}

pub fn profile_wire_str(profile: SecurityProfile) -> &'static str {
    match profile {
        SecurityProfile::LocalOnly => "localOnly",
        SecurityProfile::AnonCloud => "anonCloud",
        SecurityProfile::PrivateCloud => "privateCloud",
    }
}

fn format_shortcut_display(mods: &[String], key: &str) -> String {
    let parts: Vec<&str> = mods
        .iter()
        .map(|m| match m.as_str() {
            "cmd" => "⌘",
            "ctrl" => "Ctrl+",
            "alt" => {
                if cfg!(target_os = "macos") {
                    "⌥"
                } else {
                    "Alt+"
                }
            }
            "shift" => {
                if cfg!(target_os = "macos") {
                    "⇧"
                } else {
                    "Shift+"
                }
            }
            other => other,
        })
        .collect();
    let k = if key.eq_ignore_ascii_case("space") {
        "Space".into()
    } else {
        key.to_ascii_uppercase()
    };
    format!("{}{}", parts.join(""), k)
}

fn load_persisted_settings(path: &Path) -> Option<PersistedSettings> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn save_persisted_settings(path: &Path, prefs: &PersistedSettings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(prefs)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.part");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)?;
    file.write_all(&bytes)?;
    let _ = file.sync_all();
    drop(file);
    fs::rename(&tmp, path)
}

pub fn receipt_schema_version_label() -> String {
    format!("v{RECEIPT_SCHEMA_VERSION}")
}
