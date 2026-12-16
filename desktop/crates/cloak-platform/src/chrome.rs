//! Shell Chrome models, cached-handle transient window lifecycle manager, 6-sector Apps
//! Radial Command Wheel, HUD controllers, and typed `CloakDestination` routing contract.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Typed cross-sphere destination covering every sphere and nested sub-view so `router.rs`
/// never drops nested deep-link routes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "sphere", rename_all = "camelCase")]
pub enum CloakDestination {
    Chat { thread_id: Option<String> },
    Local { sub: LocalSubRoute },
    Cloud { sub: CloudSubRoute },
    Apps { sub: AppsSubRoute },
    PrivateFunds { sub: PrivateFundsSubRoute },
    Work { sub: WorkSubRoute },
    Regents { sub: RegentsSubRoute },
    Settings { sub: SettingsSubRoute },
    Help { page_key: Option<String> },
    OAuthCallbackRedacted { provider: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalSubRoute {
    Overview,
    Models,
    Swarm,
    Files,
    Websites,
    Notebooks,
    Voice,
    Inbox,
    AiProfile,
    MemoryProjects,
    SecretsBroker,
    OfflinePacks,
    Archive,
    LocalAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloudSubRoute {
    Overview,
    ZkApi,
    Near,
    Phala,
    Boundless,
    Venice,
    Surplus,
    Pearl,
    Prime,
    OpenRouter,
    Engy,
    DeepInfra,
    AkashMl,
    Malibu,
    Chutes,
    Orbio,
    OpenGradient,
    Blackthorn,
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppsSubRoute {
    AppsAndRules,
    AgentHome,
    LiveActivity,
    Permissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrivateFundsSubRoute {
    Overview,
    PrivacyPools,
    Railgun,
    Zcash,
    PqaiEthereum,
    Aztec,
    Tacit,
    Seal,
    Zama,
    Monerium,
    GnosisVpn,
    HardwareCustody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkSubRoute {
    Overview,
    Darkbloom,
    Antseed,
    Malibu,
    Taskmarket,
    Poidh,
    Arkhai,
    Yukon,
    Bio,
    Pearl,
    Imd,
    Visa,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RegentsSubRoute {
    Gallery,
    Today,
    Keyfleet,
    Patchbay,
    Siwa,
    Autolaunch,
    Techtree,
    Chainagent,
    Defend,
    Protocol,
    Companion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsSubRoute {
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

impl CloakDestination {
    /// Parses a `cloak://` or `cloak-dev://` URL into a lossless typed destination without
    /// echoing query secrets.
    pub fn parse_cloak_url(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > crate::MAX_DEEP_LINK_BYTES
            || trimmed.chars().any(|c| c.is_control())
            || trimmed.contains("..")
        {
            return Err("Invalid or oversized deep link URL.".into());
        }
        let rest = trimmed
            .strip_prefix("cloak://")
            .or_else(|| trimmed.strip_prefix("cloak-dev://"))
            .ok_or_else(|| "Only cloak:// and cloak-dev:// schemes are accepted.".to_owned())?;
        let route = rest
            .split('#')
            .next()
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("")
            .trim_matches('/');
        let raw_parts: Vec<&str> = route.split('/').filter(|s| !s.is_empty()).collect();
        let host = raw_parts
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let sub = raw_parts.get(1).map(|s| s.to_ascii_lowercase());
        let third = raw_parts.get(2).map(|s| s.to_ascii_lowercase());

        match host.as_str() {
            "" | "chat" => Ok(Self::Chat {
                thread_id: raw_parts.get(1).map(|s| (*s).to_owned()),
            }),
            "help" | "guide" => {
                let page_key = (raw_parts.len() > 1).then(|| {
                    raw_parts[1..]
                        .iter()
                        .map(|s| s.to_ascii_lowercase())
                        .collect::<Vec<_>>()
                        .join("/")
                });
                Ok(Self::Help { page_key })
            }
            "local" | "local-models" | "library" | "profile" | "offline" | "projects"
            | "memory" | "secrets-broker" | "voice" | "websites" | "inbox" => {
                let slug = if host == "local" {
                    sub.as_deref().unwrap_or("models")
                } else {
                    &host
                };
                let parsed = match slug {
                    "local-models" | "models" => LocalSubRoute::Models,
                    "swarm" => LocalSubRoute::Swarm,
                    "library" | "files" => LocalSubRoute::Files,
                    "websites" => LocalSubRoute::Websites,
                    "notebooks" | "marimo" => LocalSubRoute::Notebooks,
                    "voice" => LocalSubRoute::Voice,
                    "inbox" => LocalSubRoute::Inbox,
                    "profile" | "aiprofile" | "ai-profile" => LocalSubRoute::AiProfile,
                    "projects" | "memory" | "memory-projects" => LocalSubRoute::MemoryProjects,
                    "secrets-broker" | "secrets" => LocalSubRoute::SecretsBroker,
                    "offline" | "datasets" | "packs" => LocalSubRoute::OfflinePacks,
                    "archive" => LocalSubRoute::Archive,
                    "local-access" => LocalSubRoute::LocalAccess,
                    _ => LocalSubRoute::Overview,
                };
                Ok(Self::Local { sub: parsed })
            }
            "cloud" | "credits" | "zkapi" | "malibu" => {
                let slug = if matches!(host.as_str(), "cloud" | "credits") {
                    sub.as_deref().unwrap_or("overview")
                } else {
                    &host
                };
                let parsed = match slug {
                    "zkapi" => CloudSubRoute::ZkApi,
                    "near" => CloudSubRoute::Near,
                    "phala" => CloudSubRoute::Phala,
                    "boundless" | "tempo" => CloudSubRoute::Boundless,
                    "venice" => CloudSubRoute::Venice,
                    "surplus" => CloudSubRoute::Surplus,
                    "pearl" => CloudSubRoute::Pearl,
                    "prime" | "prime_inference" => CloudSubRoute::Prime,
                    "openrouter" => CloudSubRoute::OpenRouter,
                    "engy" => CloudSubRoute::Engy,
                    "deepinfra" => CloudSubRoute::DeepInfra,
                    "akashml" => CloudSubRoute::AkashMl,
                    "malibu" => CloudSubRoute::Malibu,
                    "chutes" => CloudSubRoute::Chutes,
                    "orbio" => CloudSubRoute::Orbio,
                    "opengradient" => CloudSubRoute::OpenGradient,
                    "blackthorn" => CloudSubRoute::Blackthorn,
                    "activity" => CloudSubRoute::Activity,
                    _ => CloudSubRoute::Overview,
                };
                Ok(Self::Cloud { sub: parsed })
            }
            "apps" | "agent-home" | "proposals" | "activity" | "permissions" => {
                let slug = if host == "apps" {
                    sub.as_deref().unwrap_or("apps")
                } else {
                    &host
                };
                let parsed = match slug {
                    "agent-home" | "agenthome" | "proposals" => AppsSubRoute::AgentHome,
                    "activity" => AppsSubRoute::LiveActivity,
                    "permissions" => AppsSubRoute::Permissions,
                    _ => AppsSubRoute::AppsAndRules,
                };
                Ok(Self::Apps { sub: parsed })
            }
            "private-funds" | "privatefunds" | "shieldedwallet" | "private" => {
                let parsed = match sub.as_deref().unwrap_or("overview") {
                    "privacypools" | "privacy-pools" | "ppv2" => PrivateFundsSubRoute::PrivacyPools,
                    "railgun" => PrivateFundsSubRoute::Railgun,
                    "zcash" => PrivateFundsSubRoute::Zcash,
                    "pqai" | "pqai-ethereum" => PrivateFundsSubRoute::PqaiEthereum,
                    "aztec" => PrivateFundsSubRoute::Aztec,
                    "tacit" => PrivateFundsSubRoute::Tacit,
                    "seal" => PrivateFundsSubRoute::Seal,
                    "zama" => PrivateFundsSubRoute::Zama,
                    "monerium" => PrivateFundsSubRoute::Monerium,
                    "gnosis-vpn" | "gnosisvpn" => PrivateFundsSubRoute::GnosisVpn,
                    "hardware" => PrivateFundsSubRoute::HardwareCustody,
                    _ => PrivateFundsSubRoute::Overview,
                };
                Ok(Self::PrivateFunds { sub: parsed })
            }
            "work" | "local-work" | "taskmarket" | "arkhai" | "antseed" | "darkbloom" | "yukon"
            | "pearl" | "poidh" | "imd" | "bio" | "visa" => {
                let slug = if matches!(host.as_str(), "work" | "local-work") {
                    sub.as_deref().unwrap_or("overview")
                } else {
                    &host
                };
                let parsed = match slug {
                    "darkbloom" => WorkSubRoute::Darkbloom,
                    "antseed" => WorkSubRoute::Antseed,
                    "malibu" => WorkSubRoute::Malibu,
                    "taskmarket" => WorkSubRoute::Taskmarket,
                    "poidh" => WorkSubRoute::Poidh,
                    "arkhai" => WorkSubRoute::Arkhai,
                    "yukon" => WorkSubRoute::Yukon,
                    "bio" => WorkSubRoute::Bio,
                    "pearl" => WorkSubRoute::Pearl,
                    "imd" => WorkSubRoute::Imd,
                    "visa" => WorkSubRoute::Visa,
                    _ => WorkSubRoute::Overview,
                };
                Ok(Self::Work { sub: parsed })
            }
            "regents" => {
                let parsed = match sub.as_deref().unwrap_or("gallery") {
                    "today" => RegentsSubRoute::Today,
                    "keyfleet" => RegentsSubRoute::Keyfleet,
                    "patchbay" => RegentsSubRoute::Patchbay,
                    "siwa" => RegentsSubRoute::Siwa,
                    "autolaunch" => RegentsSubRoute::Autolaunch,
                    "techtree" => RegentsSubRoute::Techtree,
                    "chainagent" => RegentsSubRoute::Chainagent,
                    "defend" => RegentsSubRoute::Defend,
                    "protocol" => RegentsSubRoute::Protocol,
                    "companion" | "mobile" => RegentsSubRoute::Companion,
                    _ => RegentsSubRoute::Gallery,
                };
                Ok(Self::Regents { sub: parsed })
            }
            "settings" | "updates" | "status" | "trust-proofs" | "advanced" | "feedback" => {
                let slug = if host == "settings" {
                    sub.as_deref().unwrap_or("general")
                } else {
                    &host
                };
                let parsed = match slug {
                    "remote-hosts" | "remotehosts" => SettingsSubRoute::RemoteHosts,
                    "interface" => SettingsSubRoute::Interface,
                    "themes" => SettingsSubRoute::Themes,
                    "shortcuts" => SettingsSubRoute::Shortcuts,
                    "notifications" => SettingsSubRoute::Notifications,
                    "status" | "status-proofs" | "status-and-proofs" | "trust-proofs"
                    | "proofs" => SettingsSubRoute::StatusAndProofs,
                    "advanced" => SettingsSubRoute::Advanced,
                    "developer" => SettingsSubRoute::Developer,
                    "feedback" => SettingsSubRoute::Feedback,
                    _ => SettingsSubRoute::General,
                };
                Ok(Self::Settings { sub: parsed })
            }
            "oauth"
                if raw_parts.len() == 3
                    && matches!(sub.as_deref(), Some("orbio" | "monerium" | "openrouter"))
                    && third.as_deref() == Some("callback") =>
            {
                Ok(Self::OAuthCallbackRedacted {
                    provider: sub.unwrap_or_default(),
                })
            }
            _ => Err("Unsupported deep link route.".into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransientSurfaceKind {
    TrayPanel,
    QuickBar,
    CommandWheel,
    TripwireHud,
    PermissionHud,
    ExternalBrowserConfirm,
    PopOutChat,
}

impl TransientSurfaceKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::TrayPanel => "Tray Panel",
            Self::QuickBar => "Quick Bar",
            Self::CommandWheel => "Command Wheel",
            Self::TripwireHud => "Tripwire HUD",
            Self::PermissionHud => "Permission HUD",
            Self::ExternalBrowserConfirm => "External Browser Confirm",
            Self::PopOutChat => "Pop-Out Chat",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedWindowSlot {
    pub kind: TransientSurfaceKind,
    pub handle_allocated: bool,
    pub visible: bool,
    pub alloc_count: u64,
    pub reuse_count: u64,
    pub hide_purge_count: u64,
    pub visibility_generation: u64,
    pub has_sensitive_state: bool,
}

/// Caches transient GPUI window handles to prevent bare-window Metal cycle leaks while
/// unconditionally purging sensitive state and advancing `visibility_generation` on hide/lock.
#[derive(Debug, Default, Clone)]
pub struct TransientWindowManager {
    slots: BTreeMap<TransientSurfaceKind, CachedWindowSlot>,
}

impl TransientWindowManager {
    pub fn show(&mut self, kind: TransientSurfaceKind, has_sensitive_state: bool) -> u64 {
        let slot = self.slots.entry(kind).or_insert_with(|| CachedWindowSlot {
            kind,
            handle_allocated: false,
            visible: false,
            alloc_count: 0,
            reuse_count: 0,
            hide_purge_count: 0,
            visibility_generation: 0,
            has_sensitive_state: false,
        });
        if !slot.handle_allocated {
            slot.handle_allocated = true;
            slot.alloc_count = slot.alloc_count.saturating_add(1);
        } else {
            slot.reuse_count = slot.reuse_count.saturating_add(1);
        }
        slot.visible = true;
        slot.has_sensitive_state = has_sensitive_state;
        slot.visibility_generation = slot.visibility_generation.saturating_add(1);
        slot.visibility_generation
    }

    pub fn hide(&mut self, kind: TransientSurfaceKind, expected_gen: Option<u64>) -> bool {
        let Some(slot) = self.slots.get_mut(&kind) else {
            return false;
        };
        if let Some(exp) = expected_gen
            && slot.visibility_generation != exp
        {
            return false;
        }
        let was_active = slot.visible || slot.has_sensitive_state;
        slot.visible = false;
        slot.has_sensitive_state = false;
        if was_active {
            slot.hide_purge_count = slot.hide_purge_count.saturating_add(1);
            slot.visibility_generation = slot.visibility_generation.saturating_add(1);
        }
        was_active
    }

    pub fn hide_all_for_lock(&mut self) -> usize {
        let mut purged = 0;
        for slot in self.slots.values_mut() {
            if slot.visible || slot.has_sensitive_state {
                purged += 1;
                slot.hide_purge_count = slot.hide_purge_count.saturating_add(1);
            }
            slot.visible = false;
            slot.has_sensitive_state = false;
            slot.visibility_generation = slot.visibility_generation.saturating_add(1);
        }
        purged
    }

    pub fn slot(&self, kind: TransientSurfaceKind) -> Option<&CachedWindowSlot> {
        self.slots.get(&kind)
    }

    pub fn all_slots(&self) -> Vec<CachedWindowSlot> {
        self.slots.values().cloned().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChromeTone {
    Ready,
    Attention,
    Working,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DoorStatusKind {
    Open,
    Closed,
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncognitoHeroState {
    pub is_on: bool,
    pub status_label: String,
    pub tone: ChromeTone,
    /// Full non-truncated loopback address (`localhost:<port>`).
    pub host_display: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalModelTraySlot {
    Loading { name: String },
    Loaded { name: String, detail: String },
    EmptyNeedsFirstModel,
    IdleHidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayPanelInput {
    pub door_paused: bool,
    pub door_status: DoorStatusKind,
    pub port: u16,
    pub tor_running: bool,
    pub tor_starting: bool,
    pub needs_attention: bool,
    pub live_grant_count: usize,
    pub offline_session_enforced: bool,
    pub pending_proposals: usize,
    pub local_model: LocalModelTraySlot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayPanelModel {
    pub hero: IncognitoHeroState,
    pub external_apps_pill: Option<(String, ChromeTone)>,
    pub local_model: LocalModelTraySlot,
    pub offline_session_enforced: bool,
    pub pending_proposals: usize,
}

impl TrayPanelModel {
    pub fn build(input: TrayPanelInput) -> Self {
        let host_display = format!("localhost:{}", input.port);
        let (is_on, status_label, tone) = if input.door_paused {
            (false, "Paused".into(), ChromeTone::Attention)
        } else if let DoorStatusKind::Refused(detail) = input.door_status {
            (true, detail, ChromeTone::Attention)
        } else if input.needs_attention {
            (true, "Needs attention".into(), ChromeTone::Attention)
        } else if input.tor_starting {
            (true, "Starting Tor…".into(), ChromeTone::Working)
        } else if matches!(input.door_status, DoorStatusKind::Open) {
            (
                true,
                if input.tor_running { "On · Tor" } else { "On" }.into(),
                ChromeTone::Ready,
            )
        } else {
            (true, "Standby".into(), ChromeTone::Off)
        };
        let external_apps_pill = (!input.door_paused && input.live_grant_count > 0).then(|| {
            let lbl = if input.live_grant_count == 1 {
                "1 grant".into()
            } else {
                format!("{} grants", input.live_grant_count)
            };
            (lbl, ChromeTone::Ready)
        });
        Self {
            hero: IncognitoHeroState {
                is_on,
                status_label,
                tone,
                host_display,
            },
            external_apps_pill,
            local_model: input.local_model,
            offline_session_enforced: input.offline_session_enforced,
            pending_proposals: input.pending_proposals,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickBarModel {
    pub visible: bool,
    pub draft: String,
    pub selected_route: String,
    pub include_clipboard_opt_in: bool,
    pub visibility_generation: u64,
}

impl Default for QuickBarModel {
    fn default() -> Self {
        Self {
            visible: false,
            draft: String::new(),
            selected_route: "local".into(),
            include_clipboard_opt_in: false,
            visibility_generation: 0,
        }
    }
}

impl QuickBarModel {
    pub fn clamp_route(&mut self, profile_wire: &str, offline: bool) {
        if offline {
            self.selected_route = "local".into();
            return;
        }
        match profile_wire {
            "privateCloud" => {}
            "anonCloud" => {
                if !matches!(self.selected_route.as_str(), "local" | "zkapi") {
                    self.selected_route = "local".into();
                }
            }
            _ => self.selected_route = "local".into(),
        }
    }

    pub fn open(&mut self, mgr: &mut TransientWindowManager, profile_wire: &str, offline: bool) {
        self.clamp_route(profile_wire, offline);
        self.visibility_generation =
            mgr.show(TransientSurfaceKind::QuickBar, !self.draft.is_empty());
        self.visible = true;
    }

    pub fn dismiss_and_purge(&mut self, mgr: &mut TransientWindowManager) {
        self.draft.clear();
        self.include_clipboard_opt_in = false;
        self.visible = false;
        mgr.hide(
            TransientSurfaceKind::QuickBar,
            Some(self.visibility_generation),
        );
    }
}

/// 6 operational sectors of Cloak's Apps Radial Command Wheel (`Cloak-GPUI-Parity-Seed.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WheelSector {
    Ask,
    Local,
    Cloud,
    Private,
    Work,
    Regents,
}

impl WheelSector {
    pub const ALL: [Self; 6] = [
        Self::Ask,
        Self::Local,
        Self::Cloud,
        Self::Private,
        Self::Work,
        Self::Regents,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Local => "Local",
            Self::Cloud => "Cloud",
            Self::Private => "Private",
            Self::Work => "Work",
            Self::Regents => "Regents",
        }
    }

    pub const fn center_degrees(self) -> f64 {
        match self {
            Self::Ask => -90.0,
            Self::Local => -30.0,
            Self::Cloud => 30.0,
            Self::Private => 90.0,
            Self::Work => 150.0,
            Self::Regents => -150.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WheelActionItem {
    pub id: String,
    pub sector: WheelSector,
    pub title: String,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RadialCommandWheelSnapshot {
    pub hub_title: String,
    pub hub_subtitle: String,
    pub offline_session_enforced: bool,
    pub sectors: BTreeMap<WheelSector, Vec<WheelActionItem>>,
}

impl RadialCommandWheelSnapshot {
    pub fn build(
        profile_wire: &str,
        offline: bool,
        local_ready: bool,
        connected_apps_count: usize,
        apps_paused: bool,
    ) -> Self {
        let effective = if offline {
            "localOnly"
        } else {
            match profile_wire {
                "localOnly" | "anonCloud" | "privateCloud" => profile_wire,
                _ => "localOnly",
            }
        };
        let any_cloud = matches!(effective, "anonCloud" | "privateCloud");
        let full_cloud = effective == "privateCloud";
        let reason_cloud = if offline {
            "Paused while Offline Session is active"
        } else {
            "Disabled under Local only"
        };
        let reason_all = if offline {
            "Paused while Offline Session is active"
        } else {
            "Requires Private cloud in Settings -> General"
        };
        let mk = |sector, id: &str, title: &str, ok: bool, reason: &str| WheelActionItem {
            id: id.into(),
            sector,
            title: title.into(),
            enabled: ok,
            disabled_reason: (!ok).then(|| reason.into()),
        };

        let mut sectors = BTreeMap::new();
        sectors.insert(
            WheelSector::Ask,
            vec![
                mk(WheelSector::Ask, "quick_bar", "Quick Bar", true, ""),
                mk(WheelSector::Ask, "new_local_chat", "Local Chat", true, ""),
                mk(
                    WheelSector::Ask,
                    "new_cloud_chat",
                    "Cloud Chat",
                    any_cloud,
                    reason_cloud,
                ),
                mk(WheelSector::Ask, "voice_note", "Voice Note", true, ""),
            ],
        );
        sectors.insert(
            WheelSector::Local,
            vec![
                mk(WheelSector::Local, "local_models", "Local Models", true, ""),
                mk(
                    WheelSector::Local,
                    "local_files",
                    "Files & Search",
                    true,
                    "",
                ),
                mk(WheelSector::Local, "local_profile", "AI Profile", true, ""),
                mk(
                    WheelSector::Local,
                    "local_secrets",
                    "Secrets & SSH",
                    true,
                    "",
                ),
            ],
        );
        sectors.insert(
            WheelSector::Cloud,
            vec![
                mk(
                    WheelSector::Cloud,
                    "cloud_overview",
                    "Cloud Overview",
                    any_cloud,
                    reason_cloud,
                ),
                mk(
                    WheelSector::Cloud,
                    "cloud_zkapi",
                    "Anon Inference",
                    any_cloud,
                    reason_cloud,
                ),
                mk(
                    WheelSector::Cloud,
                    "cloud_near",
                    "NEAR AI",
                    full_cloud,
                    reason_all,
                ),
                mk(
                    WheelSector::Cloud,
                    "cloud_venice",
                    "Venice",
                    full_cloud,
                    reason_all,
                ),
            ],
        );
        sectors.insert(
            WheelSector::Private,
            vec![
                mk(
                    WheelSector::Private,
                    "private_ppv2",
                    "Privacy Pools v2",
                    any_cloud,
                    reason_cloud,
                ),
                mk(
                    WheelSector::Private,
                    "private_railgun",
                    "RAILGUN",
                    any_cloud,
                    reason_cloud,
                ),
                mk(
                    WheelSector::Private,
                    "private_zcash",
                    "Zcash Shielded",
                    any_cloud,
                    reason_cloud,
                ),
                mk(
                    WheelSector::Private,
                    "private_lock_now",
                    "Lock Private Funds",
                    true,
                    "",
                ),
            ],
        );
        sectors.insert(
            WheelSector::Work,
            vec![
                mk(
                    WheelSector::Work,
                    "work_taskmarket",
                    "Taskmarket",
                    full_cloud,
                    reason_all,
                ),
                mk(
                    WheelSector::Work,
                    "work_arkhai",
                    "Arkhai SCM",
                    full_cloud,
                    reason_all,
                ),
                mk(
                    WheelSector::Work,
                    "work_yukon",
                    "Yukon",
                    full_cloud,
                    reason_all,
                ),
                mk(WheelSector::Work, "work_bio", "Bio & marimo", true, ""),
            ],
        );
        sectors.insert(
            WheelSector::Regents,
            vec![
                mk(
                    WheelSector::Regents,
                    "regents_today",
                    "Today",
                    full_cloud,
                    reason_all,
                ),
                mk(
                    WheelSector::Regents,
                    "regents_keyfleet",
                    "Keyfleet",
                    full_cloud,
                    reason_all,
                ),
                mk(
                    WheelSector::Regents,
                    "regents_patchbay",
                    "Patchbay",
                    full_cloud,
                    reason_all,
                ),
                mk(
                    WheelSector::Regents,
                    "regents_pairing",
                    "Device Pairing",
                    full_cloud,
                    reason_all,
                ),
            ],
        );

        Self {
            hub_title: if offline {
                "Offline Session"
            } else {
                match effective {
                    "privateCloud" => "Private cloud",
                    "anonCloud" => "Anonymous cloud",
                    _ => "Local only",
                }
            }
            .into(),
            hub_subtitle: if apps_paused {
                "Apps paused".into()
            } else if connected_apps_count == 1 {
                "1 app".into()
            } else if connected_apps_count > 1 {
                format!("{connected_apps_count} apps")
            } else if local_ready {
                "Local ready".into()
            } else {
                "Ready".into()
            },
            offline_session_enforced: offline,
            sectors,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelHit {
    Center,
    Ring1(WheelSector),
    Ring2(WheelSector, usize),
}

pub struct RadialCommandWheelGeometry;

impl RadialCommandWheelGeometry {
    pub const PANEL_DIAMETER: f64 = 480.0;
    pub const HUB_RADIUS: f64 = 54.0;
    pub const RING1_OUTER_RADIUS: f64 = 128.0;

    pub fn hit_test(dx: f64, dy: f64, locked: Option<WheelSector>) -> WheelHit {
        if !dx.is_finite() || !dy.is_finite() {
            return WheelHit::Center;
        }
        let dist = dx.hypot(dy);
        if dist < Self::HUB_RADIUS {
            return WheelHit::Center;
        }
        let deg = dy.atan2(dx).to_degrees();
        let sector = Self::sector_for_degrees(deg);
        if dist <= Self::RING1_OUTER_RADIUS {
            return WheelHit::Ring1(sector);
        }
        let target = match locked {
            Some(prev) if Self::signed_delta(prev.center_degrees(), deg).abs() <= 38.0 => prev,
            _ => sector,
        };
        let delta = Self::signed_delta(target.center_degrees(), deg).clamp(-30.0, 29.999);
        let idx = (((delta + 30.0) / 60.0) * 4.0).floor() as usize;
        WheelHit::Ring2(target, idx.min(3))
    }

    pub fn sector_for_degrees(deg: f64) -> WheelSector {
        let n = Self::norm_deg(deg);
        if (-120.0..-60.0).contains(&n) {
            WheelSector::Ask
        } else if (-60.0..0.0).contains(&n) {
            WheelSector::Local
        } else if (0.0..60.0).contains(&n) {
            WheelSector::Cloud
        } else if (60.0..120.0).contains(&n) {
            WheelSector::Private
        } else if n >= 120.0 {
            WheelSector::Work
        } else {
            WheelSector::Regents
        }
    }

    fn norm_deg(deg: f64) -> f64 {
        let mut v = deg % 360.0;
        if v >= 180.0 {
            v -= 360.0;
        }
        if v < -180.0 {
            v += 360.0;
        }
        v
    }

    fn signed_delta(from: f64, to: f64) -> f64 {
        Self::norm_deg(to - from)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TripwireDecision {
    Block,
    ScrubAndSend,
    RerouteLocal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TripwirePrompt {
    pub id: String,
    pub app_name: String,
    pub destination: String,
    pub secret_kinds: Vec<String>,
    pub can_reroute_local: bool,
    pub remaining_ms: u64,
    pub total_ms: u64,
    pub is_preview: bool,
}

#[derive(Debug, Default, Clone)]
pub struct TripwireHudController {
    active: Option<TripwirePrompt>,
    queue: VecDeque<TripwirePrompt>,
    generation: u64,
    window_gen: Option<u64>,
}

impl TripwireHudController {
    pub fn enqueue(&mut self, prompt: TripwirePrompt, mgr: &mut TransientWindowManager) {
        if prompt.is_preview
            && (self.active.as_ref().is_some_and(|p| p.is_preview)
                || self.queue.iter().any(|p| p.is_preview))
        {
            return;
        }
        self.queue.push_back(prompt);
        if self.active.is_none() {
            self.advance(mgr);
        }
    }

    pub fn active(&self) -> Option<&TripwirePrompt> {
        self.active.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    /// Advances countdown timer; reaching 0 ms automatically resolves to `Block`.
    pub fn tick(
        &mut self,
        elapsed_ms: u64,
        expected_gen: u64,
        mgr: &mut TransientWindowManager,
    ) -> Option<(String, TripwireDecision)> {
        if expected_gen != self.generation {
            return None;
        }
        let expired = if let Some(cur) = self.active.as_mut() {
            cur.remaining_ms = cur.remaining_ms.saturating_sub(elapsed_ms);
            cur.remaining_ms == 0
        } else {
            false
        };
        if expired {
            self.resolve(expected_gen, TripwireDecision::Block, mgr)
        } else {
            None
        }
    }

    pub fn resolve(
        &mut self,
        expected_gen: u64,
        decision: TripwireDecision,
        mgr: &mut TransientWindowManager,
    ) -> Option<(String, TripwireDecision)> {
        if expected_gen != self.generation {
            return None;
        }
        let cur = self.active.take()?;
        let effective = if decision == TripwireDecision::RerouteLocal && !cur.can_reroute_local {
            TripwireDecision::Block
        } else {
            decision
        };
        self.advance(mgr);
        Some((cur.id, effective))
    }

    pub fn block_all_on_lock(&mut self, mgr: &mut TransientWindowManager) -> Vec<String> {
        let mut blocked = Vec::new();
        if let Some(a) = self.active.take() {
            blocked.push(a.id);
        }
        while let Some(q) = self.queue.pop_front() {
            blocked.push(q.id);
        }
        self.generation = self.generation.saturating_add(1);
        mgr.hide(TransientSurfaceKind::TripwireHud, self.window_gen.take());
        blocked
    }

    fn advance(&mut self, mgr: &mut TransientWindowManager) {
        self.generation = self.generation.saturating_add(1);
        if let Some(next) = self.queue.pop_front() {
            self.active = Some(next);
            self.window_gen = Some(mgr.show(TransientSurfaceKind::TripwireHud, true));
        } else {
            mgr.hide(TransientSurfaceKind::TripwireHud, self.window_gen.take());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionDecision {
    AllowOnce,
    AllowSession,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionPrompt {
    pub id: String,
    pub app_name: String,
    pub tool_name: String,
    pub resource_scope: String,
}

#[derive(Debug, Default, Clone)]
pub struct PermissionHudController {
    active: Option<PermissionPrompt>,
    queue: VecDeque<PermissionPrompt>,
    generation: u64,
    window_gen: Option<u64>,
}

impl PermissionHudController {
    pub fn enqueue(&mut self, prompt: PermissionPrompt, mgr: &mut TransientWindowManager) {
        self.queue.push_back(prompt);
        if self.active.is_none() {
            self.advance(mgr);
        }
    }

    pub fn active(&self) -> Option<&PermissionPrompt> {
        self.active.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    pub fn resolve(
        &mut self,
        expected_gen: u64,
        decision: PermissionDecision,
        mgr: &mut TransientWindowManager,
    ) -> Option<(String, PermissionDecision)> {
        if expected_gen != self.generation {
            return None;
        }
        let cur = self.active.take()?;
        self.advance(mgr);
        Some((cur.id, decision))
    }

    pub fn deny_all_on_lock(&mut self, mgr: &mut TransientWindowManager) -> Vec<String> {
        let mut denied = Vec::new();
        if let Some(a) = self.active.take() {
            denied.push(a.id);
        }
        while let Some(q) = self.queue.pop_front() {
            denied.push(q.id);
        }
        self.generation = self.generation.saturating_add(1);
        mgr.hide(TransientSurfaceKind::PermissionHud, self.window_gen.take());
        denied
    }

    fn advance(&mut self, mgr: &mut TransientWindowManager) {
        self.generation = self.generation.saturating_add(1);
        if let Some(next) = self.queue.pop_front() {
            self.active = Some(next);
            self.window_gen = Some(mgr.show(TransientSurfaceKind::PermissionHud, true));
        } else {
            mgr.hide(TransientSurfaceKind::PermissionHud, self.window_gen.take());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBrowserConfirmState {
    pub url: String,
    pub host: String,
    pub open_allowed: bool,
    pub copy_only_reason: Option<String>,
}

impl ExternalBrowserConfirmState {
    pub fn prepare(raw_url: &str, offline: bool) -> Result<Self, String> {
        let trimmed = raw_url.trim();
        let has_bidi = trimmed
            .chars()
            .any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'));
        if trimmed.is_empty()
            || trimmed.len() > 2048
            || trimmed.chars().any(|c| c.is_control())
            || has_bidi
        {
            return Err("Invalid or empty URL.".into());
        }
        let lower = trimmed.to_ascii_lowercase();
        let rest = if lower.starts_with("https://") {
            &trimmed[8..]
        } else if lower.starts_with("http://") {
            &trimmed[7..]
        } else {
            return Err("Only http:// and https:// web links can be opened.".into());
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
        if authority.is_empty() || authority.contains(char::is_whitespace) {
            return Err("URL is missing a valid hostname.".into());
        }
        if authority.contains('@') {
            return Err("Embedded credentials in URLs are blocked.".into());
        }
        let host_only = if let Some(inner) = authority.strip_prefix('[') {
            inner.split(']').next().unwrap_or("")
        } else {
            authority.split(':').next().unwrap_or("")
        };
        if host_only.is_empty() || host_only == "." {
            return Err("URL is missing a valid hostname.".into());
        }
        Ok(Self {
            url: trimmed.to_owned(),
            host: authority.to_owned(),
            open_allowed: !offline,
            copy_only_reason: offline.then(|| {
                "Offline Session is active — copy the link instead of opening a browser.".into()
            }),
        })
    }

    pub fn clamp_for_offline(&mut self, offline: bool) {
        if offline {
            self.open_allowed = false;
            self.copy_only_reason = Some(
                "Offline Session is active — copy the link instead of opening a browser.".into(),
            );
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PopOutChatState {
    pub popped_out_thread_id: Option<String>,
    pub unsaved_thread: bool,
    pub active_stream_owner: Option<String>,
    pub visibility_generation: u64,
}

impl PopOutChatState {
    pub fn toggle_pop_out(
        &mut self,
        thread_id: &str,
        unsaved_thread: bool,
        mgr: &mut TransientWindowManager,
    ) -> bool {
        let trimmed = thread_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.popped_out_thread_id.as_deref() == Some(trimmed) {
            self.dock(mgr);
            false
        } else {
            self.popped_out_thread_id = Some(trimmed.to_owned());
            self.unsaved_thread = unsaved_thread;
            self.active_stream_owner = Some(format!("popout:{trimmed}"));
            self.visibility_generation = mgr.show(TransientSurfaceKind::PopOutChat, true);
            true
        }
    }

    pub fn dock(&mut self, mgr: &mut TransientWindowManager) {
        if let Some(tid) = self.popped_out_thread_id.take() {
            self.active_stream_owner = Some(format!("main:{tid}"));
        }
        mgr.hide(
            TransientSurfaceKind::PopOutChat,
            Some(self.visibility_generation),
        );
    }

    pub fn close_on_lock(&mut self, mgr: &mut TransientWindowManager) {
        self.active_stream_owner = None;
        self.popped_out_thread_id = None;
        self.unsaved_thread = false;
        mgr.hide(
            TransientSurfaceKind::PopOutChat,
            Some(self.visibility_generation),
        );
    }
}
