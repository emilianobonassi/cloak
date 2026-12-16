//! Declarative schema for the Regents Sphere:
//! - `All Apps` (`gallery`) + all 11 Regents slugs (preserving `tauri.regents.today` alias
//!   cleanly while NEVER displaying `"Today"` in any primary header)
//! - Distinct colored 13-block Crown logos across every Regents product
//! - Regents Account OAuth PKCE + Techtree orders & verified SHA-256 downloads
//! - Regents Agents (SIWA) modal state
//! - Phone Companion (`cloak-handoff`) + byte-for-byte `aztec-zktls` Revolut handoff wire types
//!   matching landed Regents Mobile iOS (`29229ad8`) & Android (`75f398ec`)
//! - Dev-only `/break-ui` (`BreakUiMode`) stress datasets.

use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::BreakUiMode;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

/// Exact 13-block Regents Crown matrix (5 columns x 3 rows).
pub const CROWN_13_BLOCKS: &[(usize, usize)] = &[
    (0, 0),
    (2, 0),
    (4, 0),
    (0, 1),
    (1, 1),
    (2, 1),
    (3, 1),
    (4, 1),
    (0, 2),
    (1, 2),
    (2, 2),
    (3, 2),
    (4, 2),
];

/// Renders the 13-block Regents Crown mark in the given brand accent color.
pub fn regents_crown_logo(accent_hex: u32, tile_size: f32, with_tile: bool) -> Div {
    let block = (tile_size * 0.115).max(2.0);
    let pitch = block + (block * 0.2).max(1.0);
    let grid_w = pitch * 4.0 + block;
    let grid_h = pitch * 2.0 + block;
    let color = rgb(accent_hex);

    let mut crown = div().relative().w(px(grid_w)).h(px(grid_h)).flex_shrink_0();
    for &(col, row) in CROWN_13_BLOCKS {
        crown = crown.child(
            div()
                .absolute()
                .left(px(col as f32 * pitch))
                .top(px(row as f32 * pitch))
                .w(px(block))
                .h(px(block))
                .rounded(px((block * 0.18).max(0.5)))
                .bg(color),
        );
    }

    if !with_tile {
        return crown;
    }

    div()
        .w(px(tile_size))
        .h(px(tile_size))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px((tile_size * 0.24).round()))
        .bg(rgba((accent_hex << 8) | 0x22))
        .border_1()
        .border_color(rgba((accent_hex << 8) | 0x55))
        .child(crown)
}

/// All 11 Regents slugs matching `Cloak-GPUI-Parity-Seed.json` (`tauri.regents.*`).
/// `Today` preserves `tauri.regents.today` cleanly while displaying `"Activity & Overview"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum RegentsSlug {
    #[default]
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
    Mobile,
}

impl RegentsSlug {
    pub const ALL: &'static [Self] = &[
        Self::Gallery,
        Self::Today,
        Self::Keyfleet,
        Self::Patchbay,
        Self::Siwa,
        Self::Autolaunch,
        Self::Techtree,
        Self::Chainagent,
        Self::Defend,
        Self::Protocol,
        Self::Mobile,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Gallery => "gallery",
            Self::Today => "today",
            Self::Keyfleet => "keyfleet",
            Self::Patchbay => "patchbay",
            Self::Siwa => "siwa",
            Self::Autolaunch => "autolaunch",
            Self::Techtree => "techtree",
            Self::Chainagent => "chainagent",
            Self::Defend => "defend",
            Self::Protocol => "protocol",
            Self::Mobile => "mobile",
        }
    }

    pub fn from_slug(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gallery" | "all-apps" | "all_apps" | "" => Self::Gallery,
            "today" | "activity" | "overview" => Self::Today,
            "keyfleet" => Self::Keyfleet,
            "patchbay" => Self::Patchbay,
            "siwa" => Self::Siwa,
            "autolaunch" => Self::Autolaunch,
            "techtree" => Self::Techtree,
            "chainagent" => Self::Chainagent,
            "defend" => Self::Defend,
            "protocol" => Self::Protocol,
            "mobile" => Self::Mobile,
            _ => Self::Gallery,
        }
    }

    pub fn spec(self) -> &'static RegentsProductSpec {
        REGENTS_PRODUCTS
            .iter()
            .find(|p| p.slug == self)
            .expect("every RegentsSlug has a declarative spec")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RegentsProductSpec {
    pub slug: RegentsSlug,
    pub parity_id: &'static str,
    pub display_title: &'static str,
    pub sidebar_group: Option<&'static str>,
    pub detail: &'static str,
    pub accent_hex: u32,
    pub primary_op: &'static str,
    pub primary_action_label: &'static str,
    pub alt_op: Option<(&'static str, &'static str)>,
    pub local_only_capable: bool,
    pub draft_label: Option<&'static str>,
    pub web_url: &'static str,
}

macro_rules! regents_spec {
    (
        $slug:ident, $pid:expr, $title:expr, $grp:expr, $detail:expr,
        $hex:expr, $op:expr, $act:expr, $alt:expr, $local:expr, $draft:expr, $url:expr
    ) => {
        RegentsProductSpec {
            slug: RegentsSlug::$slug,
            parity_id: $pid,
            display_title: $title,
            sidebar_group: $grp,
            detail: $detail,
            accent_hex: $hex,
            primary_op: $op,
            primary_action_label: $act,
            alt_op: $alt,
            local_only_capable: $local,
            draft_label: $draft,
            web_url: $url,
        }
    };
}

pub const REGENTS_PRODUCTS: &[RegentsProductSpec] = &[
    regents_spec!(
        Gallery,
        "tauri.regents.gallery",
        "All Apps",
        None,
        "Explore Regents apps, local identities, Account sync, and Phone Companion.",
        0x0A84FF,
        "catalog",
        "Browse All Apps",
        None,
        true,
        None,
        "https://regents.sh"
    ),
    regents_spec!(
        Today,
        "tauri.regents.today",
        "Activity & Overview",
        Some("Overview"),
        "Recent Regents activity, local session drafts, and connected device readiness.",
        0x14B8A6,
        "pulse",
        "Refresh activity",
        None,
        true,
        None,
        "https://regents.sh"
    ),
    regents_spec!(
        Techtree,
        "tauri.regents.techtree",
        "Techtree",
        Some("Apps"),
        "Compare Skill & Environment Uplift experiments, receipts, and verified downloads.",
        0x10B981,
        "experiments",
        "Compare experiments",
        Some(("publications", "Browse publications")),
        false,
        Some("Prepare evaluation brief"),
        "https://regents.sh/techtree/results"
    ),
    regents_spec!(
        Keyfleet,
        "tauri.regents.keyfleet",
        "Keyfleet",
        None,
        "Explore public fleet activity, agent check-ins, and draft room updates.",
        0x6366F1,
        "fleets",
        "Browse fleets",
        Some(("pulse", "Read activity")),
        false,
        Some("Draft room update"),
        "https://regents.sh/keyfleet/app"
    ),
    regents_spec!(
        Patchbay,
        "tauri.regents.patchbay",
        "Patchbay",
        None,
        "Search verified known fixes, inspect code cautions, or draft a question locally.",
        0xF59E0B,
        "fixes",
        "Search fixes",
        Some(("threads", "Search threads")),
        false,
        Some("Draft question"),
        "https://regents.sh/patchbay/app"
    ),
    regents_spec!(
        Autolaunch,
        "tauri.regents.autolaunch",
        "Autolaunch",
        None,
        "Inspect public auction and stock market snapshots. Check live terms on the web.",
        0xF43F5E,
        "auctions",
        "Browse auctions",
        Some(("stocks", "Browse stocks")),
        false,
        Some("Save snapshot"),
        "https://regents.sh/autolaunch/auctions"
    ),
    regents_spec!(
        Chainagent,
        "tauri.regents.chainagent",
        "Chainagent",
        None,
        "Read public claims from chainagent.ai and save verifiable citations locally.",
        0x06B6D4,
        "chains",
        "Read from Chainagent",
        None,
        false,
        Some("Save citation"),
        "https://chainagent.ai/"
    ),
    regents_spec!(
        Siwa,
        "tauri.regents.siwa",
        "SIWA",
        Some("Account"),
        "Review Sign-In With Agent identities and scoped grants on this device.",
        0x8B5CF6,
        "identities",
        "Check local identities",
        None,
        true,
        None,
        "https://regents.sh/account/agents"
    ),
    regents_spec!(
        Protocol,
        "tauri.regents.protocol",
        "Protocol",
        None,
        "Check public REGENT staking totals, USDC credits, and pause state.",
        0xEAB308,
        "staking",
        "Check staking totals",
        None,
        false,
        None,
        "https://regents.sh/stake"
    ),
    regents_spec!(
        Defend,
        "tauri.regents.defend",
        "Defend",
        Some("On your devices"),
        "Inspect a local regents.repair-record.v1 JSON file offline without running checks.",
        0xEF4444,
        "defend",
        "Validate local record",
        None,
        true,
        None,
        "https://regents.sh/docs/cli"
    ),
    regents_spec!(
        Mobile,
        "tauri.regents.mobile",
        "Mobile",
        None,
        "Phone Companion (cloak-handoff), Guardian Vault, Mesh, and aztec-zktls Revolut queue.",
        0x3B82F6,
        "mobile",
        "Check companion",
        None,
        true,
        None,
        "https://regents.sh/mobile"
    ),
];

#[derive(Debug, Clone)]
pub struct RegentsResultItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub url: String,
    pub drill_op: Option<String>,
    pub updated_label: String,
}

#[derive(Debug, Clone)]
pub struct RegentsLocalDraft {
    pub slug: RegentsSlug,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PkceDeviceLinkState {
    Disconnected,
    Pending {
        short_code: String,
        qr_url: String,
        code_challenge_s256: String,
        expires_at_unix: i64,
        poll_interval_secs: u64,
    },
    Connected {
        handle: String,
        privy_user_id: String,
        linked_devices: Vec<(String, String)>,
        linked_wallets: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone)]
pub struct TechtreeOrderItem {
    pub id: String,
    pub title: String,
    pub payment_rail: String,
    pub verdict: String,
    pub package_ready: bool,
    pub package_filename: Option<String>,
    pub package_sha256: Option<String>,
    pub verified_saved_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SiwaAgentIdentity {
    pub agent_id: String,
    pub name: String,
    pub address: String,
    pub status: String,
    pub paired: bool,
    pub active_grants_summary: String,
}

#[derive(Debug, Clone)]
pub struct MeshPeerItem {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub spki_sha256_pin: String,
    pub ed25519_pubkey_hex: String,
    pub enabled: bool,
}

pub const CLOAK_HANDOFF_BONJOUR_SERVICE: &str = "_cloak-handoff._tcp.";
pub const CLOAK_HANDOFF_DEFAULT_PORT: u16 = 17654;
pub const CLOAK_HANDOFF_CAPABILITIES: &str =
    "wallets,approvals,guardian,chat,screenshots,transfers,control,earn,aztec-zktls";

// ---------------------------------------------------------------------------
// Byte-for-byte `aztec-zktls` Revolut Handoff wire schema matching landed
// Regents Mobile iOS (`29229ad8`), Android (`75f398ec`), and `c800d6b6`.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AztecZkTlsAction {
    Fund,
    Claim,
    Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AztecZkTlsStatus {
    IntentReady,
    PaymentInitiated,
    ProofVerifiedLocally,
    AwaitingDesktopApproval,
    ProvingAztecNote,
    SettledShielded,
    Rejected,
    Expired,
}

impl AztecZkTlsStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::SettledShielded | Self::Rejected | Self::Expired)
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::IntentReady => "Intent Ready",
            Self::PaymentInitiated => "Payment Initiated",
            Self::ProofVerifiedLocally => "Proof Verified",
            Self::AwaitingDesktopApproval => "Awaiting Approval",
            Self::ProvingAztecNote => "Proving Note",
            Self::SettledShielded => "Shielded (Preview)",
            Self::Rejected => "Rejected",
            Self::Expired => "Expired",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AztecZkTlsScheme {
    #[serde(rename = "peer_tee_nitro_v3")]
    PeerTeeNitroV3,
    #[serde(rename = "zktls_tlsnotary_v1")]
    ZkTlsNotaryV1,
    #[serde(rename = "zktls_primus_v1")]
    ZkTlsPrimusV1,
    #[serde(rename = "zkemail_dkim_v1")]
    ZkEmailDkimV1,
}

impl AztecZkTlsScheme {
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::PeerTeeNitroV3 => "Peer Nitro TEE v3",
            Self::ZkTlsNotaryV1 => "TLSNotary zkTLS",
            Self::ZkTlsPrimusV1 => "Primus zkTLS",
            Self::ZkEmailDkimV1 => "zkEmail DKIM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AztecFiatCurrency {
    #[serde(rename = "EUR")]
    Eur,
    #[serde(rename = "GBP")]
    Gbp,
    #[serde(rename = "USD")]
    Usd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AztecTargetAsset {
    #[serde(rename = "OXDAI")]
    Oxdai,
    #[serde(rename = "DAI")]
    Dai,
    #[serde(rename = "USDC")]
    Usdc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecCompanionSummary {
    pub status: String,
    pub network: String,
    pub is_preview_network: bool,
    pub pxe_ready: bool,
    pub tor_posture: String,
    pub note_count: usize,
    pub shielded_balance_text: Option<String>,
    pub asset_symbol: Option<String>,
    pub aztec_address_short: Option<String>,
    pub revolut_rail_enabled: bool,
    pub pending_handoff_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecZkTlsPublicSignals {
    pub fiat_currency: String,
    pub fiat_amount_minor: i64,
    pub timestamp_bucket: i64,
    pub recipient_commitment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecZkTlsCreateRequest {
    pub action: AztecZkTlsAction,
    pub fiat_currency: AztecFiatCurrency,
    pub fiat_amount_minor: i64,
    pub target_asset: AztecTargetAsset,
    pub network: String,
    pub zk_tls_scheme: Option<AztecZkTlsScheme>,
    pub revolut_revtag: Option<String>,
    pub memo_tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecZkTlsProofSubmission {
    pub session_id: String,
    pub proof_scheme: AztecZkTlsScheme,
    pub notary_label: String,
    pub proof_commitment: String,
    pub nullifier_hash: String,
    pub public_signals: AztecZkTlsPublicSignals,
    pub proof_payload_base64: String,
    pub local_proof_verified: bool,
    pub network_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecZkTlsHandoffSession {
    pub session_id: String,
    pub status: AztecZkTlsStatus,
    pub action: AztecZkTlsAction,
    pub network: String,
    pub is_preview_network: bool,
    pub fiat_rail: String,
    pub revolut_revtag: Option<String>,
    pub revolut_pay_url: Option<String>,
    pub expected_amount_display: String,
    pub fiat_currency: AztecFiatCurrency,
    pub fiat_amount_minor: i64,
    pub target_asset: AztecTargetAsset,
    pub zk_tls_scheme: AztecZkTlsScheme,
    pub notary_label: String,
    pub intent_hash: String,
    pub recipient_commitment: String,
    pub aztec_recipient_short: Option<String>,
    pub qr_url: Option<String>,
    pub tor_routed: bool,
    pub local_proof_verified: bool,
    pub proof_commitment: Option<String>,
    pub nullifier_hash: Option<String>,
    pub approval_id: Option<String>,
    pub note_commitment: Option<String>,
    pub tx_hash: Option<String>,
    pub memo_tag: Option<String>,
    pub revision: u64,
    pub created_at: String,
    pub expires_at: String,
    pub updated_at: String,
    pub error_message: Option<String>,
}

impl AztecZkTlsHandoffSession {
    /// Side-effect-free read projection computing expired status without mutating stored state.
    pub fn effective_status(&self, now_unix: i64) -> AztecZkTlsStatus {
        if self.status.is_terminal() {
            return self.status;
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&self.expires_at)
            && dt.timestamp() <= now_unix
        {
            return AztecZkTlsStatus::Expired;
        }
        self.status
    }
}

pub fn regents_online_allowed(profile: SecurityProfile, offline: bool) -> bool {
    !offline && profile == SecurityProfile::PrivateCloud
}

/// Compact declarative Regents seeds (`id|kind|title|detail|url|drill|updated`).
const REGENTS_SEED_LINES: &[(RegentsSlug, &str)] = &[
    (
        RegentsSlug::Today,
        concat!(
            "act-techtree-1|Techtree|Skill uplift eval · Rust state-machine audit (+18.4%)|",
            "Independently reproduced · Receipt sha256:9f2a4c1d8801e5a3.|",
            "https://regents.sh/techtree/results|publication|5m ago"
        ),
    ),
    (
        RegentsSlug::Today,
        concat!(
            "act-keyfleet-2|Keyfleet|Fleet pulse · 42 agents checked in over 24 hours|",
            "Public read-only snapshot · Zero account details transmitted.|",
            "https://regents.sh/keyfleet/app|pulse|14m ago"
        ),
    ),
    (
        RegentsSlug::Today,
        concat!(
            "act-mobile-3|Mobile Companion|Phone Companion on _cloak-handoff._tcp. (17654)|",
            "Capabilities: wallets, approvals, guardian, chat, transfers, aztec-zktls.|",
            "https://regents.sh/mobile||Local"
        ),
    ),
    (
        RegentsSlug::Techtree,
        concat!(
            "tt-exp-1|Factory experiment|Skill uplift · gpui-kit-virtual-list (71% -> 94%)|",
            "64 holdout tasks · Independently reproduced · Base x402 verified.|",
            "https://regents.sh/techtree/results|publication|Recent"
        ),
    ),
    (
        RegentsSlug::Techtree,
        concat!(
            "tt-pub-2|Publication|Environment uplift · clear-sign-adversarial-suite v2|",
            "Receipt sha256:41bc8d90e7a1 · Accepted · Tempo MPP package ready.|",
            "https://regents.sh/techtree/results|publication|Yesterday"
        ),
    ),
    (
        RegentsSlug::Keyfleet,
        concat!(
            "kf-1|Fleet|Classic Fleet · 18 active rooms · 42 check-ins (24h)|",
            "Public fleet directory · Select to inspect recent pulse activity.|",
            "https://regents.sh/keyfleet/app|pulse|Live"
        ),
    ),
    (
        RegentsSlug::Patchbay,
        concat!(
            "pb-fix-1|Known fix|Wayland fractional scaling crisp fonts on GPUI Kit 1.0|",
            "Applies when Vulkan Wayland surface uses 150% scale · Code caution checked.|",
            "https://regents.sh/patchbay/app|fix|Verified"
        ),
    ),
    (
        RegentsSlug::Autolaunch,
        concat!(
            "al-auc-1|Auction|Base USDC Liquidity Auction · Active|",
            "Chain · Base · Quote asset · USDC · Verify live terms on regents.sh.|",
            "https://regents.sh/autolaunch/auctions||Snapshot"
        ),
    ),
    (
        RegentsSlug::Chainagent,
        concat!(
            "ca-1|Public claim|EIP-7730 clear-sign descriptor registry checksum verification|",
            "ChainAgent is a separate service · 6 citations · Revision 4.|",
            "https://chainagent.ai/||Public"
        ),
    ),
    (
        RegentsSlug::Siwa,
        concat!(
            "siwa-local-1|On this device|local-builder-agent|",
            "0x4a2f…91c8 · Active · Scoped grants: 12 calls left|",
            "https://regents.sh/account/agents||Local"
        ),
    ),
    (
        RegentsSlug::Protocol,
        concat!(
            "proto-stake-1|Staking|Base Mainnet · REGENT Staking Summary|",
            "Paused · No · Public read-only snapshot (no wallet key touched).|",
            "https://regents.sh/stake||Public"
        ),
    ),
    (
        RegentsSlug::Defend,
        concat!(
            "def-rec-1|Repair record|regents.repair-record.v1 · recipe: ssh-known-hosts-pin|",
            "Before · fail, After · pass · Local JSON view without running checks.|",
            "https://regents.sh/docs/cli||Local JSON"
        ),
    ),
    (
        RegentsSlug::Mobile,
        concat!(
            "mob-status-1|Local Companion|cloak-handoff · _cloak-handoff._tcp. (port 17654)|",
            "Aligned with iOS (29229ad8) & Android (75f398ec) incl. aztec-zktls queue.|",
            "https://regents.sh/mobile||Local"
        ),
    ),
];

pub fn build_regents_results(slug: RegentsSlug, mode: BreakUiMode) -> Vec<RegentsResultItem> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => seed_results_for(slug).into_iter().take(1).collect(),
        BreakUiMode::Normal => seed_results_for(slug),
        BreakUiMode::WorstCase => worst_case_results(slug),
        BreakUiMode::Huge => huge_results(slug, 1_024),
    }
}

fn seed_results_for(slug: RegentsSlug) -> Vec<RegentsResultItem> {
    let target = if slug == RegentsSlug::Gallery {
        RegentsSlug::Today
    } else {
        slug
    };
    REGENTS_SEED_LINES
        .iter()
        .filter(|&&(s, _)| s == target)
        .filter_map(|&(_, raw)| {
            let p: Vec<&str> = raw.split('|').collect();
            if p.len() < 7 {
                return None;
            }
            Some(RegentsResultItem {
                id: p[0].into(),
                kind: p[1].into(),
                title: p[2].into(),
                detail: p[3].into(),
                url: p[4].into(),
                drill_op: (!p[5].is_empty()).then(|| p[5].into()),
                updated_label: p[6].into(),
            })
        })
        .collect()
}

fn worst_case_results(slug: RegentsSlug) -> Vec<RegentsResultItem> {
    vec![
        RegentsResultItem {
            id: format!("{}-wc-1", slug.slug()),
            kind: "Long Unbreakable".into(),
            title: concat!(
                "Aleksandra Wiśniewska-Kowalczyk · Multi-Region Verification ",
                "Record Testing Wrapping and Truncation at 320px Width"
            )
            .into(),
            detail: concat!(
                "bartholomew.fitzgerald@northwind-industries-holdings.example.com · ",
                "sha256:9f2a4c1d8801e5a39f2a4c1d8801e5a3 · <b>literal-html</b>"
            )
            .into(),
            url: concat!(
                "https://regents.sh/techtree/results/",
                "sha256:9f2a4c1d8801e5a39f2a4c1d8801e5a39f2a4c1d8801e5a39f2a4c1d8801e5a3"
            )
            .into(),
            drill_op: Some("publication".into()),
            updated_label: "2026-12-16".into(),
        },
        RegentsResultItem {
            id: format!("{}-wc-2", slug.slug()),
            kind: "1 item".into(),
            title: "Jo".into(),
            detail: String::new(),
            url: String::new(),
            drill_op: None,
            updated_label: "Now".into(),
        },
        RegentsResultItem {
            id: format!("{}-wc-3", slug.slug()),
            kind: "CJK / RTL".into(),
            title: "日本語・한국어・Tiếng Việt Kiểm Tra · مرحبا بالعالم".into(),
            detail: "Non-Latin diacritics & RTL alignment across Light & Dark themes.".into(),
            url: "https://regents.sh/".into(),
            drill_op: None,
            updated_label: "Local".into(),
        },
    ]
}

fn huge_results(slug: RegentsSlug, count: usize) -> Vec<RegentsResultItem> {
    let prefix = slug.spec().display_title;
    (0..count)
        .map(|idx| RegentsResultItem {
            id: format!("{}-h-{:04}", slug.slug(), idx + 1),
            kind: prefix.into(),
            title: format!("{prefix} record #{:04} · verified snapshot", idx + 1),
            detail: format!(
                "Virtualized item {} of {count} · sha256:{:016x}",
                idx + 1,
                (idx as u64 + 1) * 0x9e3779b9
            ),
            url: slug.spec().web_url.into(),
            drill_op: None,
            updated_label: format!("{}m ago", (idx % 59) + 1),
        })
        .collect()
}

pub fn default_techtree_orders() -> Vec<TechtreeOrderItem> {
    vec![
        TechtreeOrderItem {
            id: "ord-tt-001".into(),
            title: "GPUI Kit Virtual List Skill Uplift Pack".into(),
            payment_rail: "Base x402".into(),
            verdict: "Accepted (+18.4%)".into(),
            package_ready: true,
            package_filename: Some("gpui-virtual-list-uplift-v1.tar.gz".into()),
            package_sha256: Some(
                "4b7f2c90e1d4a83b5c9f00112233445566778899aabbccddeeff001122334455".into(),
            ),
            verified_saved_path: None,
        },
        TechtreeOrderItem {
            id: "ord-tt-002".into(),
            title: "Clear-Sign State-Machine Eval Suite".into(),
            payment_rail: "Tempo MPP".into(),
            verdict: "Evaluating".into(),
            package_ready: false,
            package_filename: None,
            package_sha256: None,
            verified_saved_path: None,
        },
    ]
}

pub fn default_aztec_zktls_sessions() -> Vec<AztecZkTlsHandoffSession> {
    let now = chrono::Utc::now();
    let created = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let expires =
        (now + chrono::Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    vec![
        AztecZkTlsHandoffSession {
            session_id: "7a1d4f90-8c3b-4e1a-9f22-112233445566".into(),
            status: AztecZkTlsStatus::AwaitingDesktopApproval,
            action: AztecZkTlsAction::Fund,
            network: "aztec-testnet".into(),
            is_preview_network: true,
            fiat_rail: "revolut".into(),
            revolut_revtag: Some("@revolut-preview-escrow".into()),
            revolut_pay_url: Some("https://revolut.me/revolut-preview-escrow".into()),
            expected_amount_display: "€25.00 EUR -> OXDAI".into(),
            fiat_currency: AztecFiatCurrency::Eur,
            fiat_amount_minor: 2500,
            target_asset: AztecTargetAsset::Oxdai,
            zk_tls_scheme: AztecZkTlsScheme::PeerTeeNitroV3,
            notary_label: "Peer AWS Nitro Attester (Preview)".into(),
            intent_hash: "sha256:88f1c2d3e4a5b6c7d8e9f00112233445566778899aabbccddeeff0011223344"
                .into(),
            recipient_commitment:
                "0x2a7b9c4d1e0f8877665544332211aabbccddeeff00112233445566778899aa11".into(),
            aztec_recipient_short: Some("0x2a7b…aa11".into()),
            qr_url: Some("cloak-handoff://aztec-zktls/7a1d4f90-8c3b-4e1a-9f22-112233445566".into()),
            tor_routed: true,
            local_proof_verified: true,
            proof_commitment: Some(
                "sha256:55aa11bb22cc33dd44ee55ff6600771188229933aa44bb55cc66dd77ee88ff99".into(),
            ),
            nullifier_hash: Some(
                "0x99887766554433221100ffeeddccbbaa99887766554433221100ffeeddccbbaa".into(),
            ),
            approval_id: Some("apv-aztec-7a1d4f90".into()),
            note_commitment: None,
            tx_hash: None,
            memo_tag: Some("zk-preview-01".into()),
            revision: 3,
            created_at: created.clone(),
            expires_at: expires.clone(),
            updated_at: created.clone(),
            error_message: None,
        },
        AztecZkTlsHandoffSession {
            session_id: "3e9b1c22-4a7f-4d19-8a01-aabbccddeeff".into(),
            status: AztecZkTlsStatus::IntentReady,
            action: AztecZkTlsAction::Claim,
            network: "aztec-testnet".into(),
            is_preview_network: true,
            fiat_rail: "revolut".into(),
            revolut_revtag: Some("@revolut-preview-claim".into()),
            revolut_pay_url: None,
            expected_amount_display: "£15.00 GBP -> OXDAI".into(),
            fiat_currency: AztecFiatCurrency::Gbp,
            fiat_amount_minor: 1500,
            target_asset: AztecTargetAsset::Oxdai,
            zk_tls_scheme: AztecZkTlsScheme::ZkTlsNotaryV1,
            notary_label: "TLSNotary MPC Verifier (Preview)".into(),
            intent_hash: "sha256:11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff"
                .into(),
            recipient_commitment:
                "0x7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d".into(),
            aztec_recipient_short: Some("0x7c8d…7c8d".into()),
            qr_url: Some("cloak-handoff://aztec-zktls/3e9b1c22-4a7f-4d19-8a01-aabbccddeeff".into()),
            tor_routed: true,
            local_proof_verified: false,
            proof_commitment: None,
            nullifier_hash: None,
            approval_id: None,
            note_commitment: None,
            tx_hash: None,
            memo_tag: None,
            revision: 1,
            created_at: created.clone(),
            expires_at: expires,
            updated_at: created,
            error_message: None,
        },
    ]
}
