//! Shell Chrome models, cached-handle transient window lifecycle manager, 6-sector Apps
//! Radial Command Wheel, HUD controllers, and typed `CloakDestination` routing contract.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Typed cross-sphere destination covering every sphere and nested sub-view so `router.rs`
/// never drops nested deep-link routes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "sphere", rename_all = "camelCase")]
pub enum CloakDestination {
    Chat {
        #[serde(default, alias = "threadId", skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
    },
    Local {
        sub: LocalSubRoute,
    },
    Cloud {
        sub: CloudSubRoute,
    },
    Apps {
        sub: AppsSubRoute,
    },
    PrivateFunds {
        sub: PrivateFundsSubRoute,
    },
    Work {
        sub: WorkSubRoute,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
    },
    Regents {
        sub: RegentsSubRoute,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
    },
    Settings {
        sub: SettingsSubRoute,
    },
    Help {
        page_key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<String>,
    },
    OAuthCallbackRedacted {
        provider: String,
    },
}

macro_rules! sub_route_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($var:ident => $canon:literal $(| [$($alias:literal),+])?),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name {
            $($var,)+
        }

        impl $name {
            pub const fn canonical_slug(self) -> &'static str {
                match self {
                    $(Self::$var => $canon,)+
                }
            }

            pub fn from_alias(slug: &str) -> Option<Self> {
                match slug {
                    $($canon $($( | $alias)+)? => Some(Self::$var),)+
                    _ => None,
                }
            }
        }
    };
}

sub_route_enum! {
    pub enum LocalSubRoute {
        Overview => "overview" | ["summary"],
        Models => "models" | ["local-models", "studio", "model-studio"],
        Benchmarks => "benchmarks" | ["bench"],
        Swarm => "swarm" | ["openface", "pirateface"],
        Files => "library" | ["files", "rag"],
        Websites => "websites" | ["web"],
        Notebooks => "notebooks" | ["marimo"],
        Recipes => "recipes",
        Voice => "voice" | ["translate", "voice-notes"],
        Media => "media" | ["photos"],
        Inbox => "inbox" | ["private-inbox"],
        AiProfile => "ai-profile" | ["profile", "aiprofile", "onefold", "default"],
        MemoryProjects => "memory-projects" | ["projects", "memory", "memoryprojects"],
        SecretsBroker => "secrets-broker" | ["secrets", "ssh", "pqc", "secretsbroker"],
        OfflinePacks => "datasets" | ["offline", "packs", "offline-packs"],
        Archive => "archive" | ["backup"],
        LocalAccess => "local-access" | ["access", "localaccess"],
    }
}

sub_route_enum! {
    pub enum CloudSubRoute {
        Overview => "overview" | ["credits", "wallets"],
        ZkApi => "zkapi" | ["anon-inference"],
        Near => "near" | ["near-ai"],
        Phala => "phala",
        Boundless => "boundless" | ["tempo", "mpp"],
        Venice => "venice",
        Surplus => "surplus",
        Pearl => "pearl" | ["pearl_global", "pearl_eu", "pearl-global", "pearl-eu"],
        Prime => "prime_inference" | ["prime", "prime-inference", "prime_gateway", "prime-gateway"],
        OpenRouter => "openrouter" | ["open-router"],
        Engy => "engy" | ["sn53"],
        DeepInfra => "deepinfra" | ["deep-infra"],
        AkashMl => "akashml" | ["akash-ml", "akash"],
        Malibu => "malibu",
        Chutes => "chutes" | ["sn64"],
        Orbio => "orbio" | ["orbio_incognito", "orbio_gateway", "orbio-incognito", "orbio-gateway"],
        OpenGradient => "opengradient" | [
            "opengradient_private",
            "opengradient_verified",
            "opengradient-private",
            "opengradient-verified"
        ],
        Blackthorn => "blackthorn" | ["arcium"],
        Activity => "activity",
    }
}

sub_route_enum! {
    pub enum AppsSubRoute {
        AppsAndRules => "apps" | ["rules", "apps-and-rules", "connected-apps"],
        AgentHome => "agent-home" | ["agenthome", "proposals"],
        LiveActivity => "activity" | ["live-activity"],
        Permissions => "permissions" | ["mcp"],
    }
}

sub_route_enum! {
    /// Canonical slugs match `PrivateFundsRailId::key()` in `PRIVATE_RAIL_SPECS` 1:1 while
    /// preserving short/legacy forms as aliases.
    pub enum PrivateFundsSubRoute {
        Overview => "overview",
        PrivacyPools => "privacy-pools-v2" | ["privacy-pools", "privacypools", "ppv2"],
        Railgun => "railgun",
        Zcash => "zcash" | ["zec"],
        PqaiEthereum => "pqai-ethereum" | ["pqai", "hegota"],
        Aztec => "aztec-zkmoney" | ["aztec", "zkmoney", "zk-money"],
        Tacit => "tacit" | ["starfish"],
        Seal => "seal-sepolia" | ["seal"],
        Zama => "zama-sepolia" | ["zama", "fhevm"],
        Monerium => "monerium-sepa" | ["monerium", "eure"],
        GnosisVpn => "gnosis-vpn-hopr" | ["gnosis-vpn", "gnosisvpn", "hopr"],
        HardwareCustody => "native-signer-defi" | [
            "hardware",
            "hardware-custody",
            "native-signer",
            "signer",
            "defi",
            "allowances",
            "safe"
        ],
    }
}

sub_route_enum! {
    pub enum WorkSubRoute {
        Overview => "overview" | ["work", "local-work", "localwork"],
        Darkbloom => "darkbloom",
        Antseed => "antseed",
        Malibu => "malibu",
        Taskmarket => "taskmarket",
        Poidh => "poidh",
        Arkhai => "arkhai" | ["arkhai-scm"],
        Yukon => "yukon",
        Bio => "bio" | ["molecule", "bio-molecule"],
        Pearl => "pearl",
        Imd => "imd",
        Visa => "visa" | ["visa-cli"],
    }
}

sub_route_enum! {
    /// Note: `Companion` canonically maps to `"mobile"` to match `RegentsSlug::from_slug`.
    pub enum RegentsSubRoute {
        Gallery => "gallery" | ["all-apps", "all_apps"],
        Today => "today" | ["activity", "overview"],
        Keyfleet => "keyfleet",
        Patchbay => "patchbay",
        Siwa => "siwa",
        Autolaunch => "autolaunch",
        Techtree => "techtree",
        Chainagent => "chainagent",
        Defend => "defend",
        Protocol => "protocol",
        Companion => "mobile" | ["companion", "pairing", "phone"],
    }
}

sub_route_enum! {
    pub enum SettingsSubRoute {
        General => "general" | ["preferences", "security", "updates"],
        RemoteHosts => "remote-hosts" | ["remotehosts", "hosts"],
        Interface => "interface" | ["appearance"],
        Themes => "themes" | ["theme"],
        Shortcuts => "shortcuts" | ["hotkeys"],
        Notifications => "notifications" | ["alerts"],
        StatusAndProofs => "status-proofs" | ["status", "status-and-proofs", "trust-proofs", "proofs"],
        Advanced => "advanced" | ["spend", "port"],
        Developer => "developer" | ["dev", "migration", "chrome", "break-ui"],
        Feedback => "feedback" | ["support", "bug"],
    }
}

impl CloakDestination {
    pub fn chat(item_id: Option<impl Into<String>>) -> Self {
        Self::Chat {
            item_id: item_id.and_then(|s| normalize_item_id(s.into())),
        }
    }

    pub const fn work(sub: WorkSubRoute) -> Self {
        Self::Work { sub, item_id: None }
    }

    pub fn work_item(sub: WorkSubRoute, item_id: impl Into<String>) -> Self {
        Self::Work {
            sub,
            item_id: normalize_item_id(item_id.into()),
        }
    }

    pub const fn regents(sub: RegentsSubRoute) -> Self {
        Self::Regents { sub, item_id: None }
    }

    pub fn regents_item(sub: RegentsSubRoute, item_id: impl Into<String>) -> Self {
        Self::Regents {
            sub,
            item_id: normalize_item_id(item_id.into()),
        }
    }

    pub fn item_id(&self) -> Option<&str> {
        match self {
            Self::Chat { item_id } | Self::Work { item_id, .. } | Self::Regents { item_id, .. } => {
                item_id.as_deref()
            }
            _ => None,
        }
    }

    /// Maps each of the 6 Apps Radial Command Wheel sectors to its default typed destination.
    pub const fn from_wheel_sector(sector: WheelSector) -> Self {
        match sector {
            WheelSector::Ask => Self::Chat { item_id: None },
            WheelSector::Local => Self::Local {
                sub: LocalSubRoute::Models,
            },
            WheelSector::Cloud => Self::Cloud {
                sub: CloudSubRoute::Overview,
            },
            WheelSector::Private => Self::PrivateFunds {
                sub: PrivateFundsSubRoute::Overview,
            },
            WheelSector::Work => Self::work(WorkSubRoute::Overview),
            WheelSector::Regents => Self::regents(RegentsSubRoute::Gallery),
        }
    }

    /// Maps a Command Wheel ring-2 action ID into its lossless typed destination.
    /// Returns `None` for non-navigation control actions (e.g. `private_lock_now`).
    pub fn from_wheel_action(action_id: &str) -> Option<Self> {
        let norm = action_id.trim().to_ascii_lowercase();
        match norm.as_str() {
            "quick_bar" | "quickbar" | "new_local_chat" | "newlocalchat" | "new_cloud_chat"
            | "newcloudchat" => Some(Self::Chat { item_id: None }),
            "voice_note" | "local_voice_notes" | "localvoicenotes" => Some(Self::Local {
                sub: LocalSubRoute::Voice,
            }),
            "local_models" | "localmodels" => Some(Self::Local {
                sub: LocalSubRoute::Models,
            }),
            "local_files" | "local_library" | "locallibrary" => Some(Self::Local {
                sub: LocalSubRoute::Files,
            }),
            "local_memory" | "localmemory" => Some(Self::Local {
                sub: LocalSubRoute::MemoryProjects,
            }),
            "local_profile" | "localprofile" => Some(Self::Local {
                sub: LocalSubRoute::AiProfile,
            }),
            "local_secrets" | "localsecrets" => Some(Self::Local {
                sub: LocalSubRoute::SecretsBroker,
            }),
            "cloud_overview" | "cloud_providers" | "cloudproviders" => Some(Self::Cloud {
                sub: CloudSubRoute::Overview,
            }),
            "cloud_zkapi" => Some(Self::Cloud {
                sub: CloudSubRoute::ZkApi,
            }),
            "cloud_near" => Some(Self::Cloud {
                sub: CloudSubRoute::Near,
            }),
            "cloud_venice" => Some(Self::Cloud {
                sub: CloudSubRoute::Venice,
            }),
            "connectedapps" | "connected_apps" => Some(Self::Apps {
                sub: AppsSubRoute::AppsAndRules,
            }),
            "liveactivity" | "live_activity" => Some(Self::Apps {
                sub: AppsSubRoute::LiveActivity,
            }),
            "trustproofs" | "trust_proofs" => Some(Self::Settings {
                sub: SettingsSubRoute::StatusAndProofs,
            }),
            "settings" => Some(Self::Settings {
                sub: SettingsSubRoute::General,
            }),
            "private_wallet" | "privatewallet" => Some(Self::PrivateFunds {
                sub: PrivateFundsSubRoute::Overview,
            }),
            "private_ppv2" => Some(Self::PrivateFunds {
                sub: PrivateFundsSubRoute::PrivacyPools,
            }),
            "private_railgun" => Some(Self::PrivateFunds {
                sub: PrivateFundsSubRoute::Railgun,
            }),
            "private_zcash" => Some(Self::PrivateFunds {
                sub: PrivateFundsSubRoute::Zcash,
            }),
            "work_overview" | "workoverview" => Some(Self::work(WorkSubRoute::Overview)),
            "work_taskmarket" => Some(Self::work(WorkSubRoute::Taskmarket)),
            "work_arkhai" => Some(Self::work(WorkSubRoute::Arkhai)),
            "work_yukon" => Some(Self::work(WorkSubRoute::Yukon)),
            "work_bio" => Some(Self::work(WorkSubRoute::Bio)),
            "regents_home" | "regentshome" => Some(Self::regents(RegentsSubRoute::Gallery)),
            "regents_today" => Some(Self::regents(RegentsSubRoute::Today)),
            "regents_keyfleet" => Some(Self::regents(RegentsSubRoute::Keyfleet)),
            "regents_patchbay" => Some(Self::regents(RegentsSubRoute::Patchbay)),
            "regents_pairing" => Some(Self::regents(RegentsSubRoute::Companion)),
            _ => {
                if let Some(slug) = norm.strip_prefix("workapp:") {
                    return WorkSubRoute::from_alias(slug).map(Self::work);
                }
                if let Some(slug) = norm.strip_prefix("regentsapp:") {
                    return RegentsSubRoute::from_alias(slug).map(Self::regents);
                }
                None
            }
        }
    }

    /// Formats a canonical, redacted `cloak://` URL (never emits query parameters or secrets).
    pub fn to_cloak_url(&self) -> String {
        match self {
            Self::Chat { item_id: Some(t) } => format!("cloak://chat/{t}"),
            Self::Chat { item_id: None } => "cloak://chat".into(),
            Self::Local { sub } => format!("cloak://local/{}", sub.canonical_slug()),
            Self::Cloud { sub } => format!("cloak://cloud/{}", sub.canonical_slug()),
            Self::Apps { sub } => format!("cloak://apps/{}", sub.canonical_slug()),
            Self::PrivateFunds { sub } => {
                format!("cloak://private-funds/{}", sub.canonical_slug())
            }
            Self::Work {
                sub,
                item_id: Some(id),
            } => {
                format!("cloak://work/{}/{}", sub.canonical_slug(), id)
            }
            Self::Work { sub, item_id: None } => format!("cloak://work/{}", sub.canonical_slug()),
            Self::Regents {
                sub,
                item_id: Some(id),
            } => format!("cloak://regents/{}/{}", sub.canonical_slug(), id),
            Self::Regents { sub, item_id: None } => {
                format!("cloak://regents/{}", sub.canonical_slug())
            }
            Self::Settings { sub } => format!("cloak://settings/{}", sub.canonical_slug()),
            Self::Help { page_key, anchor } => {
                let base = match page_key {
                    Some(k) => format!("cloak://help/{k}"),
                    None => "cloak://help".into(),
                };
                match anchor {
                    Some(a) => format!("{base}#{a}"),
                    None => base,
                }
            }
            Self::OAuthCallbackRedacted { provider } => {
                format!("cloak://oauth/{provider}/callback")
            }
        }
    }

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
        let rest = strip_ascii_prefix_ci(trimmed, "cloak://")
            .or_else(|| strip_ascii_prefix_ci(trimmed, "cloak-dev://"))
            .ok_or_else(|| "Only cloak:// and cloak-dev:// schemes are accepted.".to_owned())?;
        let (before_frag, anchor) = match rest.split_once('#') {
            Some((head, frag)) => {
                let a = frag.trim();
                (head, (!a.is_empty()).then(|| a.to_owned()))
            }
            None => (rest, None),
        };
        let route = before_frag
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
        let tail_item = |start: usize| -> Option<String> {
            (raw_parts.len() > start)
                .then(|| raw_parts[start..].join("/"))
                .and_then(normalize_item_id)
        };

        match host.as_str() {
            "" | "chat" => Ok(Self::Chat {
                item_id: tail_item(1),
            }),
            "help" | "guide" => {
                let page_key = (raw_parts.len() > 1).then(|| {
                    raw_parts[1..]
                        .iter()
                        .map(|s| s.to_ascii_lowercase())
                        .collect::<Vec<_>>()
                        .join("/")
                });
                Ok(Self::Help { page_key, anchor })
            }
            "wheel" | "command-wheel" => {
                let target = sub.as_deref().unwrap_or("ask");
                match target {
                    "ask" => Ok(Self::from_wheel_sector(WheelSector::Ask)),
                    "local" => Ok(Self::from_wheel_sector(WheelSector::Local)),
                    "cloud" => Ok(Self::from_wheel_sector(WheelSector::Cloud)),
                    "private" => Ok(Self::from_wheel_sector(WheelSector::Private)),
                    "work" => Ok(Self::from_wheel_sector(WheelSector::Work)),
                    "regents" => Ok(Self::from_wheel_sector(WheelSector::Regents)),
                    other => Self::from_wheel_action(other)
                        .ok_or_else(|| format!("Unsupported command wheel target '{other}'.")),
                }
            }
            "local" => {
                let slug = sub.as_deref().unwrap_or("models");
                let parsed = LocalSubRoute::from_alias(slug).unwrap_or(LocalSubRoute::Overview);
                Ok(Self::Local { sub: parsed })
            }
            "cloud" | "credits" => {
                let slug = sub.as_deref().unwrap_or("overview");
                if slug == "local" {
                    return Ok(Self::Local {
                        sub: LocalSubRoute::Models,
                    });
                }
                let parsed = CloudSubRoute::from_alias(slug).unwrap_or(CloudSubRoute::Overview);
                Ok(Self::Cloud { sub: parsed })
            }
            "apps" | "agent-home" | "agenthome" | "proposals" | "activity" | "permissions" => {
                let slug = if host == "apps" {
                    sub.as_deref().unwrap_or("apps")
                } else {
                    &host
                };
                let parsed = match slug {
                    "agent-home" | "agenthome" | "proposals" => AppsSubRoute::AgentHome,
                    "activity" | "live-activity" => AppsSubRoute::LiveActivity,
                    "permissions" | "mcp" => AppsSubRoute::Permissions,
                    _ => AppsSubRoute::AppsAndRules,
                };
                Ok(Self::Apps { sub: parsed })
            }
            "private-funds" | "privatefunds" | "shieldedwallet" | "private" => {
                let slug = sub.as_deref().unwrap_or("overview");
                let parsed = PrivateFundsSubRoute::from_alias(slug)
                    .unwrap_or(PrivateFundsSubRoute::Overview);
                Ok(Self::PrivateFunds { sub: parsed })
            }
            "work" | "local-work" | "localwork" => {
                let slug = sub.as_deref().unwrap_or("overview");
                let parsed = WorkSubRoute::from_alias(slug).unwrap_or(WorkSubRoute::Overview);
                Ok(Self::Work {
                    sub: parsed,
                    item_id: tail_item(2),
                })
            }
            "regents" => {
                let slug = sub.as_deref().unwrap_or("gallery");
                let parsed = RegentsSubRoute::from_alias(slug).unwrap_or(RegentsSubRoute::Gallery);
                Ok(Self::Regents {
                    sub: parsed,
                    item_id: tail_item(2),
                })
            }
            "settings" | "updates" | "status" | "trust-proofs" | "advanced" | "feedback"
            | "themes" | "shortcuts" | "notifications" | "remote-hosts" | "developer" => {
                let slug = if host == "settings" {
                    sub.as_deref().unwrap_or("general")
                } else {
                    &host
                };
                let parsed =
                    SettingsSubRoute::from_alias(slug).unwrap_or(SettingsSubRoute::General);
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
            // Top-level work integration routes (`cloak://taskmarket/<id>`, `cloak://arkhai/<id>`, ...)
            // Checked before Cloud for `pearl`, after explicit `malibu` Cloud precedence below.
            "taskmarket" | "arkhai" | "arkhai-scm" | "antseed" | "darkbloom" | "yukon"
            | "pearl" | "poidh" | "imd" | "bio" | "molecule" | "visa" | "visa-cli" => {
                let parsed = WorkSubRoute::from_alias(&host).unwrap_or(WorkSubRoute::Overview);
                Ok(Self::Work {
                    sub: parsed,
                    item_id: tail_item(1),
                })
            }
            other => {
                // Top-level aliases across Local (all 17), Cloud (21 routes), Private Funds (11 rails),
                // and Regents (11 slugs), excluding ambiguous generic words.
                if !matches!(other, "overview" | "summary" | "activity" | "default") {
                    if let Some(sub) = LocalSubRoute::from_alias(other) {
                        return Ok(Self::Local { sub });
                    }
                    if let Some(sub) = CloudSubRoute::from_alias(other) {
                        return Ok(Self::Cloud { sub });
                    }
                    if let Some(sub) = PrivateFundsSubRoute::from_alias(other) {
                        return Ok(Self::PrivateFunds { sub });
                    }
                    if let Some(sub) = RegentsSubRoute::from_alias(other) {
                        return Ok(Self::Regents {
                            sub,
                            item_id: tail_item(1),
                        });
                    }
                }
                Err("Unsupported deep link route.".into())
            }
        }
    }
}

fn strip_ascii_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn normalize_item_id(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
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
        // Gate levels: 0 = always available, 1 = any cloud (anon/private), 2 = private cloud.
        const WHEEL_SPEC: &[(WheelSector, &str, &str, u8)] = &[
            (WheelSector::Ask, "quick_bar", "Quick Bar", 0),
            (WheelSector::Ask, "new_local_chat", "Local Chat", 0),
            (WheelSector::Ask, "new_cloud_chat", "Cloud Chat", 1),
            (WheelSector::Ask, "voice_note", "Voice Note", 0),
            (WheelSector::Local, "local_models", "Local Models", 0),
            (WheelSector::Local, "local_files", "Files & Search", 0),
            (WheelSector::Local, "local_profile", "AI Profile", 0),
            (WheelSector::Local, "local_secrets", "Secrets & SSH", 0),
            (WheelSector::Cloud, "cloud_overview", "Cloud Overview", 1),
            (WheelSector::Cloud, "cloud_zkapi", "Anon Inference", 1),
            (WheelSector::Cloud, "cloud_near", "NEAR AI", 2),
            (WheelSector::Cloud, "cloud_venice", "Venice", 2),
            (WheelSector::Private, "private_ppv2", "Privacy Pools v2", 1),
            (WheelSector::Private, "private_railgun", "RAILGUN", 1),
            (WheelSector::Private, "private_zcash", "Zcash Shielded", 1),
            (
                WheelSector::Private,
                "private_lock_now",
                "Lock Private Funds",
                0,
            ),
            (WheelSector::Work, "work_taskmarket", "Taskmarket", 2),
            (WheelSector::Work, "work_arkhai", "Arkhai SCM", 2),
            (WheelSector::Work, "work_yukon", "Yukon", 2),
            (WheelSector::Work, "work_bio", "Bio & marimo", 0),
            (WheelSector::Regents, "regents_today", "Today", 2),
            (WheelSector::Regents, "regents_keyfleet", "Keyfleet", 2),
            (WheelSector::Regents, "regents_patchbay", "Patchbay", 2),
            (WheelSector::Regents, "regents_pairing", "Device Pairing", 2),
        ];

        let mut sectors: BTreeMap<WheelSector, Vec<WheelActionItem>> = BTreeMap::new();
        for &(sector, id, title, gate) in WHEEL_SPEC {
            let (enabled, reason) = match gate {
                0 => (true, ""),
                1 => (any_cloud, reason_cloud),
                _ => (full_cloud, reason_all),
            };
            sectors.entry(sector).or_default().push(WheelActionItem {
                id: id.into(),
                sector,
                title: title.into(),
                enabled,
                disabled_reason: (!enabled).then(|| reason.into()),
            });
        }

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
        if authority.is_empty()
            || authority.contains(char::is_whitespace)
            || authority.contains('\\')
        {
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
