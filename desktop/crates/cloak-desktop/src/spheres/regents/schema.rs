//! Declarative schema for the Regents Sphere:
//! - `All Apps` (`gallery`) + all 11 Regents slugs (preserving `tauri.regents.today` alias
//!   cleanly while NEVER displaying `"Today"` in any primary header)
//! - Distinct colored 13-block Crown logos across every Regents product
//! - Regents Account OAuth PKCE + Techtree orders & verified SHA-256 downloads
//! - Regents Agents (SIWA) modal state
//! - Phone Companion (`cloak-handoff`) + byte-for-byte `aztec-zktls` Revolut handoff wire types
//!   and `AztecHandoffQRCodec` matching landed Regents Mobile iOS (`29229ad8`) & Android (`75f398ec`)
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
    Techtree,
    Keyfleet,
    Patchbay,
    Autolaunch,
    Chainagent,
    Siwa,
    Protocol,
    Defend,
    Mobile,
}

impl RegentsSlug {
    pub const ALL: &'static [Self] = &[
        Self::Gallery,
        Self::Today,
        Self::Techtree,
        Self::Keyfleet,
        Self::Patchbay,
        Self::Autolaunch,
        Self::Chainagent,
        Self::Siwa,
        Self::Protocol,
        Self::Defend,
        Self::Mobile,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn slug(self) -> &'static str {
        REGENTS_PRODUCTS[self.index()].slug_str
    }

    pub fn from_slug(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase();
        if let Some(found) = REGENTS_PRODUCTS
            .iter()
            .find(|p| p.parity_id.eq_ignore_ascii_case(&norm))
        {
            return found.slug;
        }
        match norm.as_str() {
            "gallery" | "all-apps" | "all_apps" | "default" | "" => Self::Gallery,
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

    pub const fn spec(self) -> &'static RegentsProductSpec {
        &REGENTS_PRODUCTS[self.index()]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RegentsProductSpec {
    pub slug: RegentsSlug,
    pub slug_str: &'static str,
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
        $slug:ident, $s:expr, $pid:expr, $title:expr, $grp:expr, $detail:expr,
        $hex:expr, $op:expr, $act:expr, $alt:expr, $local:expr, $draft:expr, $url:expr
    ) => {
        RegentsProductSpec {
            slug: RegentsSlug::$slug,
            slug_str: $s,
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

/// Every `web_url` below is an official `cloak_core::regents_work::valid_url` destination.
pub const REGENTS_PRODUCTS: [RegentsProductSpec; 11] = [
    regents_spec!(
        Gallery,
        "gallery",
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
        "https://regents.sh/cloak"
    ),
    regents_spec!(
        Today,
        "today",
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
        "https://regents.sh/cloak"
    ),
    regents_spec!(
        Techtree,
        "techtree",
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
        "keyfleet",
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
        "patchbay",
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
        "autolaunch",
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
        "chainagent",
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
        "siwa",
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
        "protocol",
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
        "defend",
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
        "mobile",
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
    pub lane: String,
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
        code_challenge_s256: String,
        expires_at_unix: i64,
        poll_interval_secs: u64,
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

/// Exact `cloak-handoff` Bonjour & capability allowlist matching `c800d6b6:handoff/companion.go`.
pub const CLOAK_HANDOFF_BONJOUR_SERVICE: &str = "_cloak-handoff._tcp.";
pub const CLOAK_HANDOFF_DEFAULT_PORT: u16 = 17654;
pub const CLOAK_HANDOFF_CAPABILITIES: &str = "\
chat,stream,models,embeddings,decisions,wallets,approvals,control,screenshots,transfers,aztec-zktls";

// ---------------------------------------------------------------------------
// Byte-for-byte `aztec-zktls` Revolut Handoff wire schema & QR codec matching
// landed Regents Mobile iOS (`29229ad8`), Android (`75f398ec`), and `c800d6b6`.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AztecZkTlsAction {
    Fund,
    Claim,
    Status,
}

impl AztecZkTlsAction {
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::Fund => "fund",
            Self::Claim => "claim",
            Self::Status => "status",
        }
    }

    pub fn parse_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fund" => Some(Self::Fund),
            "claim" => Some(Self::Claim),
            "status" => Some(Self::Status),
            _ => None,
        }
    }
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

    pub const fn default_notary_label(self) -> &'static str {
        match self {
            Self::PeerTeeNitroV3 => "Peer AWS Nitro Attester (Preview)",
            Self::ZkTlsNotaryV1 => "TLSNotary MPC Verifier (Preview)",
            Self::ZkTlsPrimusV1 => "Primus zkTLS Attester (Preview)",
            Self::ZkEmailDkimV1 => "Revolut DKIM Verifier (Preview)",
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

impl AztecFiatCurrency {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Eur => "EUR",
            Self::Gbp => "GBP",
            Self::Usd => "USD",
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Eur => "€",
            Self::Gbp => "£",
            Self::Usd => "$",
        }
    }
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

impl AztecTargetAsset {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Oxdai => "OXDAI",
            Self::Dai => "DAI",
            Self::Usdc => "USDC",
        }
    }
}

pub fn format_aztec_amount(
    currency: AztecFiatCurrency,
    amount_minor: i64,
    target: AztecTargetAsset,
) -> String {
    let abs = amount_minor.unsigned_abs();
    let sign = if amount_minor < 0 { "-" } else { "" };
    format!(
        "{sign}{}{}.{:02} {} -> {}",
        currency.symbol(),
        abs / 100,
        abs % 100,
        currency.code(),
        target.code()
    )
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
pub struct AztecZkTlsApprovalMetadata {
    pub protocol_badge: String,
    pub network: String,
    pub is_preview_network: bool,
    pub fiat_rail: String,
    pub fiat_amount_display: String,
    pub zk_tls_scheme: String,
    pub notary_label: String,
    pub proof_commitment: String,
    pub nullifier_hash: String,
    pub aztec_recipient_short: Option<String>,
    pub tor_routed: bool,
    pub local_proof_verified: bool,
    pub warnings: Vec<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecZkTlsHandoffListResponse {
    pub handoffs: Vec<AztecZkTlsHandoffSession>,
    pub network: String,
    pub is_preview_network: bool,
    pub pxe_ready: bool,
    pub tor_posture: String,
    pub revolut_rail_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AztecHandoffQRPointer {
    pub v: u32,
    pub session_id: String,
    pub action: AztecZkTlsAction,
    pub network: String,
    #[serde(rename = "fp")]
    pub fingerprint: String,
    pub expires_at: String,
}

/// Authoritative QR codec matching `c800d6b6:AztecHandoffQRCodec` (iOS `29229ad8` & Android `75f398ec`).
pub struct AztecHandoffQRCodec;

impl AztecHandoffQRCodec {
    pub fn is_valid_fingerprint(fp: &str) -> bool {
        fp.len() == 16 && fp.bytes().all(|b| b.is_ascii_hexdigit())
    }

    pub fn is_preview_network(network: &str) -> bool {
        matches!(network, "aztec-testnet" | "aztec-devnet" | "aztec-sandbox")
    }

    pub fn encode_url(
        session_id: &str,
        action: AztecZkTlsAction,
        network: &str,
        fingerprint: &str,
        expires_at: &str,
    ) -> Option<String> {
        uuid::Uuid::parse_str(session_id).ok()?;
        if !Self::is_preview_network(network)
            || !Self::is_valid_fingerprint(fingerprint)
            || chrono::DateTime::parse_from_rfc3339(expires_at).is_err()
        {
            return None;
        }
        let exp_encoded = expires_at.replace(':', "%3A").replace('+', "%2B");
        Some(format!(
            "regentsmobile://aztec-handoff?v=1&sessionId={}&action={}&network={network}&fp={}&expiresAt={exp_encoded}",
            session_id.to_ascii_lowercase(),
            action.wire_str(),
            fingerprint.to_ascii_lowercase(),
        ))
    }

    pub fn parse_url(raw: &str) -> Option<AztecHandoffQRPointer> {
        let rest = raw.trim().strip_prefix("regentsmobile://aztec-handoff?")?;
        let mut v = None;
        let mut sid = None;
        let mut act = None;
        let mut net = None;
        let mut fp = None;
        let mut exp = None;
        for pair in rest.split('&') {
            let (k, val) = pair.split_once('=')?;
            match k {
                "v" => v = val.parse::<u32>().ok(),
                "sessionId" => sid = Some(val.to_ascii_lowercase()),
                "action" => act = AztecZkTlsAction::parse_wire(val),
                "network" => net = Some(val.to_owned()),
                "fp" => fp = Some(val.to_ascii_lowercase()),
                "expiresAt" => exp = Some(val.replace("%3A", ":").replace("%2B", "+")),
                _ => {}
            }
        }
        let (v, session_id, action, network, fingerprint, expires_at) =
            (v?, sid?, act?, net?, fp?, exp?);
        if v != 1
            || uuid::Uuid::parse_str(&session_id).is_err()
            || !Self::is_preview_network(&network)
            || !Self::is_valid_fingerprint(&fingerprint)
            || chrono::DateTime::parse_from_rfc3339(&expires_at).is_err()
        {
            return None;
        }
        Some(AztecHandoffQRPointer {
            v,
            session_id,
            action,
            network,
            fingerprint,
            expires_at,
        })
    }
}

pub fn regents_online_allowed(profile: SecurityProfile, offline: bool) -> bool {
    !offline && profile == SecurityProfile::PrivateCloud
}

/// Compact declarative Regents seeds (`id|kind|lane|title|detail|url|drill|updated`).
const REGENTS_SEED_LINES: &[(RegentsSlug, &str)] = &[
    (
        RegentsSlug::Today,
        "act-techtree-1|Techtree|Skills|Skill uplift eval · Rust state-machine audit (+18.4%)|\
         Independently reproduced · Receipt sha256:9f2a4c1d8801e5a3.|\
         https://regents.sh/techtree/results|publication|5m ago",
    ),
    (
        RegentsSlug::Today,
        "act-keyfleet-2|Keyfleet||Fleet pulse · 42 agents checked in over 24 hours|\
         Public read-only snapshot · Zero account details transmitted.|\
         https://regents.sh/keyfleet/app|pulse|14m ago",
    ),
    (
        RegentsSlug::Today,
        "act-mobile-3|Mobile Companion||Phone Companion on _cloak-handoff._tcp. (17654)|\
         Capabilities: wallets, approvals, chat, transfers, aztec-zktls.|\
         https://regents.sh/mobile||Local",
    ),
    (
        RegentsSlug::Techtree,
        "tt-exp-1|Factory experiment|Skills|Skill uplift · gpui-kit-virtual-list (71% -> 94%)|\
         64 holdout tasks · Independently reproduced · Base x402 verified.|\
         https://regents.sh/techtree/results|publication|Recent",
    ),
    (
        RegentsSlug::Techtree,
        "tt-pub-2|Publication|Environments|Environment uplift · clear-sign-adversarial-suite v2|\
         Receipt sha256:41bc8d90e7a1 · Accepted · Tempo MPP package ready.|\
         https://regents.sh/techtree/results|publication|Yesterday",
    ),
    (
        RegentsSlug::Techtree,
        "tt-mod-3|Factory experiment|Models|Model climb · Qwen3-32B tool-call precision (+9.2%)|\
         Evaluated locally · Verifiable benchmark receipt.|\
         https://regents.sh/techtree/results|publication|2d ago",
    ),
    (
        RegentsSlug::Techtree,
        "tt-eval-4|Publication|Evals|Eval suite · zero-network offline manual gate|\
         100% deterministic checks across 3 desktop OSes.|\
         https://regents.sh/techtree/results|publication|3d ago",
    ),
    (
        RegentsSlug::Keyfleet,
        "kf-1|Fleet||Classic Fleet · 18 active rooms · 42 check-ins (24h)|\
         Public fleet directory · Select to inspect recent pulse activity.|\
         https://regents.sh/keyfleet/app|pulse|Live",
    ),
    (
        RegentsSlug::Patchbay,
        "pb-fix-1|Known fix||Wayland fractional scaling crisp fonts on GPUI Kit 1.0|\
         Applies when Vulkan Wayland surface uses 150% scale · Code caution checked.|\
         https://regents.sh/patchbay/app|fix|Verified",
    ),
    (
        RegentsSlug::Autolaunch,
        "al-auc-1|Auction||Base USDC Liquidity Auction · Snapshot|\
         Chain · Base · Quote asset · USDC · Verify live terms on regents.sh.|\
         https://regents.sh/autolaunch/auctions||Snapshot",
    ),
    (
        RegentsSlug::Chainagent,
        "ca-1|Public claim||EIP-7730 clear-sign descriptor registry checksum verification|\
         ChainAgent is a separate service · 6 citations · Revision 4.|\
         https://chainagent.ai/||Public",
    ),
    (
        RegentsSlug::Siwa,
        "siwa-local-1|On this device||local-builder-agent|\
         0x4a2f…91c8 · Active · Scoped grants: 12 calls left|\
         https://regents.sh/account/agents||Local",
    ),
    (
        RegentsSlug::Protocol,
        "proto-stake-1|Staking||Base Mainnet · REGENT Staking Summary|\
         Paused · No · Public read-only snapshot (no wallet key touched).|\
         https://regents.sh/stake||Public",
    ),
    (
        RegentsSlug::Defend,
        "def-rec-1|Repair record||regents.repair-record.v1 · recipe: ssh-known-hosts-pin|\
         Before · fail, After · pass · Local JSON view without running checks.|\
         https://regents.sh/docs/cli||Local JSON",
    ),
    (
        RegentsSlug::Mobile,
        "mob-status-1|Local Companion||cloak-handoff · _cloak-handoff._tcp. (port 17654)|\
         Aligned with iOS (29229ad8) & Android (75f398ec) incl. aztec-zktls queue.|\
         https://regents.sh/mobile||Local",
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
            if p.len() < 8 {
                return None;
            }
            Some(RegentsResultItem {
                id: p[0].into(),
                kind: p[1].into(),
                lane: p[2].into(),
                title: p[3].into(),
                detail: p[4].into(),
                url: p[5].into(),
                drill_op: (!p[6].is_empty()).then(|| p[6].into()),
                updated_label: p[7].into(),
            })
        })
        .collect()
}

fn worst_case_results(slug: RegentsSlug) -> Vec<RegentsResultItem> {
    vec![
        RegentsResultItem {
            id: format!("{}-wc-1", slug.slug()),
            kind: "Long Unbreakable".into(),
            lane: "Skills".into(),
            title: "Aleksandra Wiśniewska-Kowalczyk · Multi-Region Verification Record at 320px Width"
                .into(),
            detail: "bartholomew.fitzgerald@northwind-industries-holdings.example.com · sha256:9f2a4c1d8801e5a3 · <b>literal-html</b>"
                .into(),
            url: "https://regents.sh/techtree/results/sha256:9f2a4c1d8801e5a39f2a4c1d8801e5a39f2a4c1d8801e5a39f2a4c1d8801e5a3"
                .into(),
            drill_op: Some("publication".into()),
            updated_label: "2026-12-16".into(),
        },
        RegentsResultItem {
            id: format!("{}-wc-2", slug.slug()),
            kind: "1 item".into(),
            lane: "Models".into(),
            title: "Jo".into(),
            detail: String::new(),
            url: String::new(),
            drill_op: None,
            updated_label: "Now".into(),
        },
        RegentsResultItem {
            id: format!("{}-wc-3", slug.slug()),
            kind: "CJK / RTL".into(),
            lane: "Environments".into(),
            title: "日本語・한국어・Tiếng Việt Kiểm Tra · مرحبا بالعالم".into(),
            detail: "Non-Latin diacritics & RTL alignment across Light & Dark themes.".into(),
            url: "https://regents.sh/cloak".into(),
            drill_op: None,
            updated_label: "Local".into(),
        },
    ]
}

fn huge_results(slug: RegentsSlug, count: usize) -> Vec<RegentsResultItem> {
    let prefix = slug.spec().display_title;
    const LANES: &[&str] = &["Skills", "Models", "Environments", "Evals"];
    (0..count)
        .map(|idx| RegentsResultItem {
            id: format!("{}-h-{:04}", slug.slug(), idx + 1),
            kind: prefix.into(),
            lane: LANES[idx % LANES.len()].into(),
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
    let fp = "a1b2c3d4e5f60718";
    let sid1 = "7a1d4f90-8c3b-4e1a-9f22-112233445566";
    let sid2 = "3e9b1c22-4a7f-4d19-8a01-aabbccddeeff";
    vec![
        AztecZkTlsHandoffSession {
            session_id: sid1.into(),
            status: AztecZkTlsStatus::AwaitingDesktopApproval,
            action: AztecZkTlsAction::Fund,
            network: "aztec-testnet".into(),
            is_preview_network: true,
            fiat_rail: "revolut".into(),
            revolut_revtag: Some("@revolut-preview-escrow".into()),
            revolut_pay_url: Some("https://revolut.me/revolut-preview-escrow".into()),
            expected_amount_display: format_aztec_amount(
                AztecFiatCurrency::Eur,
                2500,
                AztecTargetAsset::Oxdai,
            ),
            fiat_currency: AztecFiatCurrency::Eur,
            fiat_amount_minor: 2500,
            target_asset: AztecTargetAsset::Oxdai,
            zk_tls_scheme: AztecZkTlsScheme::PeerTeeNitroV3,
            notary_label: AztecZkTlsScheme::PeerTeeNitroV3
                .default_notary_label()
                .into(),
            intent_hash: "sha256:88f1c2d3e4a5b6c7d8e9f00112233445566778899aabbccddeeff0011223344"
                .into(),
            recipient_commitment:
                "0x2a7b9c4d1e0f8877665544332211aabbccddeeff00112233445566778899aa11".into(),
            aztec_recipient_short: Some("0x2a7b…aa11".into()),
            qr_url: AztecHandoffQRCodec::encode_url(
                sid1,
                AztecZkTlsAction::Fund,
                "aztec-testnet",
                fp,
                &expires,
            ),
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
            session_id: sid2.into(),
            status: AztecZkTlsStatus::IntentReady,
            action: AztecZkTlsAction::Claim,
            network: "aztec-testnet".into(),
            is_preview_network: true,
            fiat_rail: "revolut".into(),
            revolut_revtag: Some("@revolut-preview-claim".into()),
            revolut_pay_url: None,
            expected_amount_display: format_aztec_amount(
                AztecFiatCurrency::Gbp,
                1500,
                AztecTargetAsset::Oxdai,
            ),
            fiat_currency: AztecFiatCurrency::Gbp,
            fiat_amount_minor: 1500,
            target_asset: AztecTargetAsset::Oxdai,
            zk_tls_scheme: AztecZkTlsScheme::ZkTlsNotaryV1,
            notary_label: AztecZkTlsScheme::ZkTlsNotaryV1
                .default_notary_label()
                .into(),
            intent_hash: "sha256:11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff"
                .into(),
            recipient_commitment:
                "0x7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d".into(),
            aztec_recipient_short: Some("0x7c8d…7c8d".into()),
            qr_url: AztecHandoffQRCodec::encode_url(
                sid2,
                AztecZkTlsAction::Claim,
                "aztec-testnet",
                fp,
                &expires,
            ),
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
