use crate::ui::*;
use cloak_core::security_profile::DoorRoute;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Area {
    Chat,
    Local,
    Cloud,
    Apps,
    Private,
    Work,
    Regents,
    Settings,
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Route {
    pub area: Area,
    pub key: String,
    pub detail: Option<String>,
}

#[derive(Clone,Copy)]
pub struct Tab {
    pub key: &'static str,
    pub title: &'static str,
    pub guide: &'static str,
    pub icon: Glyph,
}

const fn tab(key: &'static str, title: &'static str, icon: Glyph, guide: &'static str) -> Tab {
    Tab { key, title, icon, guide }
}

impl Area {
    pub const MAIN: [Self; 7] = [
        Self::Chat, Self::Local, Self::Cloud, Self::Apps, Self::Private, Self::Work, Self::Regents
    ];

    fn identity(self) -> (&'static str, Glyph) {
        match self {
            Self::Chat => ("Chat", Glyph::MessagesSquare),
            Self::Local => ("Local", Glyph::Laptop),
            Self::Cloud => ("Cloud", Glyph::Cloud),
            Self::Apps => ("Connected Apps", Glyph::Blocks),
            Self::Private => ("Private Funds", Glyph::Wallet),
            Self::Work => ("Work", Glyph::BriefcaseBusiness),
            Self::Regents => ("Regents", Glyph::Crown),
            Self::Settings => ("Settings", Glyph::Settings),
            Self::Help => ("Cloak Guide", Glyph::BookOpen),
        }
    }
    pub fn label(self) -> &'static str {self.identity().0}
    pub fn icon(self) -> Glyph {self.identity().1}
    pub fn short(self) -> &'static str {
        match self {Self::Apps=>"Apps",Self::Private=>"Private",Self::Help=>"Help",_=>self.label()}
    }

    pub fn at(self, key: impl Into<String>) -> Route {
        Route { area: self, key: key.into(), detail: None }
    }

    pub fn home(self) -> Route {
        self.at(match self {
            Self::Chat => "",
            Self::Help => "cloak/desktop-workflow",
            _ => self.tabs().first().map_or("", |t| t.key),
        })
    }

    pub fn tabs(self) -> &'static [Tab] {
        use Glyph::*;
        match self {
            Self::Chat | Self::Help => &[],
            Self::Local => const { &[
                tab("overview", "Summary", LayoutDashboard, "local/models"),
                tab("models", "Models", Cpu, "local/models"),
                tab("files", "Files & Search", Files, "local/projects"),
                tab("projects", "Memory & Projects", FolderOpen, "local/projects"),
                tab("profile", "AI Profile", UserRound, "desktop-workflow"),
                tab("notebooks", "Notebooks", NotebookPen, "local/projects"),
                tab("recipes", "Recipes", CookingPot, "chat"),
                tab("websites", "Websites", Globe, "local/projects"),
                tab("voice", "Voice Notes", Mic, "local/voice-notes"),
                tab("media", "Media", Image, "chat"),
                tab("inbox", "Private Inbox", Inbox, "local/access"),
                tab("swarm", "OpenFace Swarm", Network, "local/openface-swarm"),
                tab("benchmarks", "Benchmarks", Gauge, "local/benchmarks"),
                tab("secrets", "Secrets & SSH", KeyRound, "local/secrets-broker"),
                tab("access", "Local Access", LockKeyhole, "local/access"),
                tab("offline", "Offline Packs", Package, "local/offline-data"),
                tab("legacy", "Import chats", MessageSquare, "legacy"),
                tab("archive", "Backup & Restore", Archive, "desktop-workflow"),
            ] },
            Self::Cloud => {
                static CLOUD:std::sync::OnceLock<Vec<Tab>>=std::sync::OnceLock::new();
                CLOUD.get_or_init(||{
                let mut tabs = vec![
                    tab("providers", "Providers", Cloud, "cloud"),
                    tab("wallets", "Wallets & Credits", Wallet, "wallets"),
                    tab("usage", "Usage", ChartNoAxesCombined, "trust-and-receipts"),
                ];
                tabs.extend(DoorRoute::ALL.into_iter().filter(|r| r.is_cloud()).map(|r| {
                    let guide = match r {
                        DoorRoute::Near => "cloud/near-ai",
                        DoorRoute::Venice => "cloud/venice",
                        DoorRoute::Tempo => "cloud/boundless",
                        DoorRoute::Surplus => "cloud/surplus",
                        DoorRoute::Zkapi => "cloud/zkapi",
                        DoorRoute::PrimeInference => "cloud/prime",
                        DoorRoute::OpenRouter => "cloud/openrouter",
                        DoorRoute::Engy => "cloud/engy",
                        DoorRoute::DeepInfra => "cloud/deepinfra",
                        DoorRoute::AkashMl => "cloud/akashml",
                        DoorRoute::Malibu => "work/malibu",
                        DoorRoute::Antseed => "work/antseed",
                        DoorRoute::Chutes => "cloud/chutes",
                        DoorRoute::OrbioIncognito | DoorRoute::OrbioGateway => "cloud/orbio",
                        DoorRoute::OpenGradientPrivate | DoorRoute::OpenGradientVerified => "cloud/opengradient",
                        DoorRoute::Phala => "cloud/phala",
                        DoorRoute::Pearl => "cloud/pearl",
                        DoorRoute::Local => "local/models",
                    };
                    tab(r.as_str(), r.short_title(), Cloud, guide)
                }));
                tabs
                })
            }
            Self::Apps => const { &[
                tab("apps", "Apps & Rules", Blocks, "apps"),
                tab("home", "Agent Home", Bot, "apps"),
                tab("activity", "Live Activity", Activity, "trust-and-receipts"),
                tab("permissions", "Permissions", ShieldCheck, "firewall"),
                tab("tools", "Tool access", List, "apps"),
                tab("incognito", "Cloak Incognito", VenetianMask, "apps"),
                tab("api", "Local API", Cable, "reference"),
                tab("hermes", "Hermes", Terminal, "apps"),
                tab("mcp", "Remote MCP", Network, "apps"),
            ] },
            Self::Private => const { &[
                tab("overview", "Overview", Wallet, "private"),
                tab("privacy-pools", "Privacy Pools v2", WavesHorizontal, "private/privacy-pools-v2"),
                tab("railgun", "RAILGUN", Shield, "private/railgun"),
                tab("zcash", "Zcash", Coins, "private"),
                tab("ethereum", "PQAI Ethereum", KeyRound, "private/kohaku-pq-ethereum"),
                tab("aztec", "Aztec", Layers, "private/aztec-tacit"),
                tab("tacit", "Tacit", Layers, "private/aztec-tacit"),
                tab("seal", "SEAL", Stamp, "private"),
                tab("zama", "Zama", LockKeyhole, "private"),
                tab("swaps", "Swaps", ArrowLeftRight, "wallets"),
                tab("funding", "Fund AI", CircleDollarSign, "wallets"),
                tab("signer", "Signing & DeFi", PenLine, "wallets"),
                tab("vaults", "Vaults & Recovery", Vault, "wallets"),
                tab("activity", "Activity", Clock, "trust-and-receipts"),
            ] },
            Self::Work => const { &[
                tab("overview", "Overview", BriefcaseBusiness, "apps"),
                tab("darkbloom", "Darkbloom", Flower, "work/darkbloom"),
                tab("antseed", "Antseed", Sprout, "work/antseed"),
                tab("malibu", "Malibu", Sun, "work/malibu"),
                tab("taskmarket", "Taskmarket", ClipboardList, "work/taskmarket"),
                tab("poidh", "POIDH", Camera, "work/poidh"),
                tab("imd", "IMD", ChartLine, "work/imd"),
                tab("arkhai", "Arkhai SCM", Cpu, "work/arkhai"),
                tab("bio", "Bio", FlaskConical, "work/bio-molecule"),
                tab("yukon", "Yukon", Mountain, "work/yukon"),
                tab("pearl", "Pearl", CircleDot, "cloud/pearl"),
            ] },
            Self::Regents => const { &[
                tab("gallery", "Gallery", LayoutGrid, ""),
                tab("today", "Today", CalendarDays, ""),
                tab("keyfleet", "Keyfleet", KeyRound, "wallets"),
                tab("patchbay", "Patchbay", Cable, "apps"),
                tab("siwa", "SIWA", FingerprintPattern, "apps"),
                tab("autolaunch", "Autolaunch", Rocket, ""),
                tab("techtree", "Techtree", GitBranch, ""),
                tab("chainagent", "Chainagent", Bot, "apps"),
                tab("defend", "Defend", Shield, "firewall"),
                tab("protocol", "Protocol", Network, "reference"),
                tab("mobile", "Mobile & Devices", Smartphone, "devices-and-mobile"),
                tab("account", "Account", User, "devices-and-mobile"),
            ] },
            Self::Settings => const { &[
                tab("general", "General", Settings2, "settings"),
                tab("hosts", "Remote Hosts", Server, "devices-and-mobile"),
                tab("interface", "Interface", PanelsTopLeft, "settings"),
                tab("themes", "Themes", Palette, "settings"),
                tab("shortcuts", "Shortcuts", Keyboard, "quick-controls"),
                tab("notifications", "Notifications", Bell, "settings"),
                tab("status", "Status & Proofs", Activity, "trust-and-receipts"),
                tab("advanced", "Advanced", SlidersHorizontal, "settings/security"),
                tab("developer", "Developer", Terminal, "reference"),
                tab("welcome", "Get started", Compass, "desktop-workflow"),
                tab("feedback", "Feedback", MessageSquare, "reference"),
            ] },
        }
    }
}

pub const MODEL_PAGES:&[(&str,&str,&str)]=&[
    ("pins","Pinned models","recipes tuning temperature context seed top p"),
    ("hub","Hugging Face","hub search hf gguf mlx repositories"),
    ("servers","Local servers","ollama loopback endpoints"),
    ("apple","Apple Intelligence","foundation models"),
    ("readiness.","Offline readiness","disk storage checklist memory packs"),
];

impl Route {
    pub fn setting(page:&str,key:&str)->Self{
        let route=Area::Settings.at(page);
        if page==key{route}else{route.detail(key)}
    }

    pub fn detail(mut self, value: impl Into<String>) -> Self {
        self.detail = Some(value.into());
        self
    }

    pub fn tab(&self) -> Option<Tab> {
        self.area.tabs().iter().copied().find(|tab| tab.key == self.key)
    }

    pub fn guide(&self) -> Route {
        let topic = self.tab().map_or("chat", |t| t.guide);
        Area::Help.at(if topic.is_empty() { "cloak".into() } else { format!("cloak/{topic}") })
    }

    /// Opening a URL only selects a page. Commands and credentials never enter navigation.
    pub fn from_url(input: &str) -> Option<Self> {
        let url = url::Url::parse(input).ok()?;
        if !matches!(url.scheme(), "cloak-dev-t" | "cloak" | "cloak-dev")
            || url.query().is_some() || url.port().is_some() || !url.username().is_empty() || url.password().is_some()
        {
            return None;
        }
        let area = match url.host_str()? {
            "credits" if url.path().trim_matches('/').is_empty()=>return Some(Area::Cloud.at("wallets")),
            "quick" if url.path().trim_matches('/').is_empty()=>return Some(Area::Chat.at("quick")),
            "chat" => Area::Chat, "local" => Area::Local, "cloud" | "credits" => Area::Cloud,
            "apps" => Area::Apps, "private" | "wallet" => Area::Private, "work" => Area::Work,
            "regents" => Area::Regents, "settings" => Area::Settings, "help" => Area::Help,
            _ => return None,
        };
        let path = url.path().trim_matches('/');
        if path.is_empty() { return Some(area.home()); }
        if area == Area::Help { return Some(area.at(format!("cloak/{path}"))); }
        if area==Area::Chat{return uuid::Uuid::parse_str(path).ok().map(|id|area.at(id.to_string()));}
        let key = match (area, path) {
            (Area::Settings, "preferences") => "general",
            (Area::Local, "local-models") => "models",
            (Area::Local, _) if path.starts_with("models/")=>{
                let name=path.strip_prefix("models/")?;
                return MODEL_PAGES.iter().find(|(key,_,_)|key.trim_end_matches('.')==name).map(|(key,_,_)|area.at("models").detail(*key));
            }
            (Area::Settings, _) if path.contains('/')=>{
                let (page,topic)=path.split_once('/')?;
                return crate::settings::TOPICS.iter().any(|e|e.0==page&&e.1==topic).then(||Self::setting(page,topic));
            }
            (Area::Local, "library") => "files",
            (Area::Local, "memory-projects") => "projects",
            (Area::Local, "ai-profile") => "profile",
            (Area::Local, "datasets") => "offline",
            (Area::Apps, "agent-home") => "home",
            (Area::Cloud, slug) => DoorRoute::from_cli_slug(slug).map_or(slug, |r| r.as_str()),
            _ => path,
        };
        area.tabs().iter().any(|t| t.key == key).then(|| area.at(key))
    }
}
