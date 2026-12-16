//! Declarative schema for the Regents Sphere:
//! `All Apps` + 11 Regents slugs (`tauri.regents.today` -> `"Activity & Overview"`),
//! 13-block Crown logos, OAuth PKCE, Techtree, SIWA, Phone Companion, frozen `aztec-zktls`
//! Revolut wire types & `AztecHandoffQRCodec`, and dev-only `/break-ui` fixtures.

use cloak_core::security_profile::SecurityProfile;
use cloak_ui_kit::{BreakUiMode, WORST_CJK_RTL, WORST_EMAIL, WORST_NAME};
use gpui_kit::*;
use serde::{Deserialize, Serialize};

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

pub fn regents_crown_logo(accent_hex: u32, tile_size: f32, with_tile: bool) -> Div {
    let block = (tile_size * 0.115).max(2.0);
    let pitch = block + (block * 0.2).max(1.0);
    let color = rgb(accent_hex);
    let mut crown = div()
        .relative()
        .w(px(pitch * 4.0 + block))
        .h(px(pitch * 2.0 + block))
        .flex_shrink_0();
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
    pub const fn slug(self) -> &'static str {
        REGENTS_PRODUCTS[self as usize].slug_str
    }
    pub const fn spec(self) -> &'static RegentsProductSpec {
        &REGENTS_PRODUCTS[self as usize]
    }
    pub fn from_slug(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase();
        if let Some(p) = REGENTS_PRODUCTS
            .iter()
            .find(|p| p.parity_id.eq_ignore_ascii_case(&norm))
        {
            return p.slug;
        }
        match norm.as_str() {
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

const fn prod(
    slug: RegentsSlug,
    meta: (
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
    ),
    info: (&'static str, u32, &'static str),
    ops: (
        &'static str,
        &'static str,
        Option<(&'static str, &'static str)>,
    ),
    opts: (bool, Option<&'static str>),
) -> RegentsProductSpec {
    RegentsProductSpec {
        slug,
        slug_str: meta.0,
        parity_id: meta.1,
        display_title: meta.2,
        sidebar_group: meta.3,
        detail: info.0,
        accent_hex: info.1,
        primary_op: ops.0,
        primary_action_label: ops.1,
        alt_op: ops.2,
        local_only_capable: opts.0,
        draft_label: opts.1,
        web_url: info.2,
    }
}

/// Static 11-product Regents directory; every `web_url` passes `cloak_core::regents_work::valid_url`.
pub const REGENTS_PRODUCTS: [RegentsProductSpec; 11] = [
    prod(
        RegentsSlug::Gallery,
        ("gallery", "tauri.regents.gallery", "All Apps", None),
        (
            "Explore Regents apps, local identities, Account sync, and Phone Companion.",
            0x0A84FF,
            "https://regents.sh/cloak",
        ),
        ("catalog", "Browse All Apps", None),
        (true, None),
    ),
    prod(
        RegentsSlug::Today,
        (
            "today",
            "tauri.regents.today",
            "Activity & Overview",
            Some("Overview"),
        ),
        (
            "Recent Regents activity, local session drafts, and connected device readiness.",
            0x14B8A6,
            "https://regents.sh/cloak",
        ),
        ("pulse", "Refresh activity", None),
        (true, None),
    ),
    prod(
        RegentsSlug::Techtree,
        (
            "techtree",
            "tauri.regents.techtree",
            "Techtree",
            Some("Apps"),
        ),
        (
            "Compare Skill & Environment Uplift experiments, receipts, and verified downloads.",
            0x10B981,
            "https://regents.sh/techtree/results",
        ),
        (
            "experiments",
            "Compare experiments",
            Some(("publications", "Browse publications")),
        ),
        (false, Some("Prepare evaluation brief")),
    ),
    prod(
        RegentsSlug::Keyfleet,
        ("keyfleet", "tauri.regents.keyfleet", "Keyfleet", None),
        (
            "Explore public fleet activity, agent check-ins, and draft room updates.",
            0x6366F1,
            "https://regents.sh/keyfleet/app",
        ),
        ("fleets", "Browse fleets", Some(("pulse", "Read activity"))),
        (false, Some("Draft room update")),
    ),
    prod(
        RegentsSlug::Patchbay,
        ("patchbay", "tauri.regents.patchbay", "Patchbay", None),
        (
            "Search verified known fixes, inspect code cautions, or draft a question locally.",
            0xF59E0B,
            "https://regents.sh/patchbay/app",
        ),
        ("fixes", "Search fixes", Some(("threads", "Search threads"))),
        (false, Some("Draft question")),
    ),
    prod(
        RegentsSlug::Autolaunch,
        ("autolaunch", "tauri.regents.autolaunch", "Autolaunch", None),
        (
            "Inspect public auction and stock market snapshots. Check live terms on the web.",
            0xF43F5E,
            "https://regents.sh/autolaunch/auctions",
        ),
        (
            "auctions",
            "Browse auctions",
            Some(("stocks", "Browse stocks")),
        ),
        (false, Some("Save snapshot")),
    ),
    prod(
        RegentsSlug::Chainagent,
        ("chainagent", "tauri.regents.chainagent", "Chainagent", None),
        (
            "Read public claims from chainagent.ai and save verifiable citations locally.",
            0x06B6D4,
            "https://chainagent.ai/",
        ),
        ("chains", "Read from Chainagent", None),
        (false, Some("Save citation")),
    ),
    prod(
        RegentsSlug::Siwa,
        ("siwa", "tauri.regents.siwa", "SIWA", Some("Account")),
        (
            "Review Sign-In With Agent identities and scoped grants on this device.",
            0x8B5CF6,
            "https://regents.sh/account/agents",
        ),
        ("identities", "Check local identities", None),
        (true, None),
    ),
    prod(
        RegentsSlug::Protocol,
        ("protocol", "tauri.regents.protocol", "Protocol", None),
        (
            "Check public REGENT staking totals, USDC credits, and pause state.",
            0xEAB308,
            "https://regents.sh/stake",
        ),
        ("staking", "Check staking totals", None),
        (false, None),
    ),
    prod(
        RegentsSlug::Defend,
        (
            "defend",
            "tauri.regents.defend",
            "Defend",
            Some("On your devices"),
        ),
        (
            "Inspect a local regents.repair-record.v1 JSON file offline without running checks.",
            0xEF4444,
            "https://regents.sh/docs/cli",
        ),
        ("defend", "Validate local record", None),
        (true, None),
    ),
    prod(
        RegentsSlug::Mobile,
        ("mobile", "tauri.regents.mobile", "Mobile", None),
        (
            "Phone Companion (cloak-handoff), Guardian Vault, Mesh, and aztec-zktls queue.",
            0x3B82F6,
            "https://regents.sh/mobile",
        ),
        ("mobile", "Check companion", None),
        (true, None),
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

pub const CLOAK_HANDOFF_BONJOUR_SERVICE: &str = "_cloak-handoff._tcp.";
pub const CLOAK_HANDOFF_DEFAULT_PORT: u16 = 17654;
pub const CLOAK_HANDOFF_CAPABILITIES: &str = concat!(
    "chat,stream,models,embeddings,decisions,wallets,approvals,",
    "control,screenshots,transfers,aztec-zktls"
);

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
    const fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::PeerTeeNitroV3 => ("Peer Nitro TEE v3", "Peer AWS Nitro Attester (Preview)"),
            Self::ZkTlsNotaryV1 => ("TLSNotary zkTLS", "TLSNotary MPC Verifier (Preview)"),
            Self::ZkTlsPrimusV1 => ("Primus zkTLS", "Primus zkTLS Attester (Preview)"),
            Self::ZkEmailDkimV1 => ("zkEmail DKIM", "Revolut DKIM Verifier (Preview)"),
        }
    }
    pub const fn display_label(self) -> &'static str {
        self.labels().0
    }
    pub const fn default_notary_label(self) -> &'static str {
        self.labels().1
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

pub fn format_aztec_amount(currency: AztecFiatCurrency, amount_minor: i64, target: &str) -> String {
    let abs = amount_minor.unsigned_abs();
    let sign = if amount_minor < 0 { "-" } else { "" };
    format!(
        "{sign}{}{}.{:02} {} -> {target}",
        currency.symbol(),
        abs / 100,
        abs % 100,
        currency.code()
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AztecCompanionSummary {
    pub status: &'static str,
    pub network: &'static str,
    pub is_preview_network: bool,
    pub pxe_ready: bool,
    pub tor_posture: &'static str,
    pub shielded_balance_text: Option<String>,
    pub revolut_rail_enabled: bool,
    pub pending_handoff_count: usize,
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
    pub target_asset: String,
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
    pub memo_tag: Option<String>,
    pub revision: u64,
    pub created_at: String,
    pub expires_at: String,
    pub updated_at: String,
    pub error_message: Option<String>,
}

impl AztecZkTlsHandoffSession {
    pub fn new_intent(
        session_id: String,
        params: (AztecZkTlsAction, AztecFiatCurrency, i64, AztecZkTlsScheme),
        revtag: Option<String>,
        links: (String, Option<String>),
        timestamps: (String, String),
    ) -> Self {
        let (
            (action, currency, amount_minor, scheme),
            (intent_hash, qr_url),
            (created_at, expires_at),
        ) = (params, links, timestamps);
        Self {
            session_id,
            status: AztecZkTlsStatus::IntentReady,
            action,
            network: "aztec-testnet".into(),
            is_preview_network: true,
            fiat_rail: "revolut".into(),
            revolut_pay_url: revtag
                .as_deref()
                .map(|r| format!("https://revolut.me/{}", r.trim_start_matches('@'))),
            revolut_revtag: revtag,
            expected_amount_display: format_aztec_amount(currency, amount_minor, "OXDAI"),
            fiat_currency: currency,
            fiat_amount_minor: amount_minor,
            target_asset: "OXDAI".into(),
            zk_tls_scheme: scheme,
            notary_label: scheme.default_notary_label().into(),
            intent_hash,
            recipient_commitment:
                "0x2a7b9c4d1e0f8877665544332211aabbccddeeff00112233445566778899aa11".into(),
            aztec_recipient_short: Some("0x2a7b…aa11".into()),
            qr_url,
            tor_routed: true,
            local_proof_verified: false,
            proof_commitment: None,
            nullifier_hash: None,
            approval_id: None,
            memo_tag: None,
            revision: 1,
            updated_at: created_at.clone(),
            created_at,
            expires_at,
            error_message: None,
        }
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AztecHandoffQRPointer {
    pub v: u32,
    pub session_id: String,
    pub action: AztecZkTlsAction,
    pub network: String,
    pub fingerprint: String,
    pub expires_at: String,
}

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
        fp: &str,
        expires_at: &str,
    ) -> Option<String> {
        uuid::Uuid::parse_str(session_id).ok()?;
        if !Self::is_preview_network(network)
            || !Self::is_valid_fingerprint(fp)
            || chrono::DateTime::parse_from_rfc3339(expires_at).is_err()
        {
            return None;
        }
        let exp = expires_at.replace(':', "%3A").replace('+', "%2B");
        Some(format!(
            "regentsmobile://aztec-handoff?v=1&sessionId={}&action={}&network={network}&fp={}&expiresAt={exp}",
            session_id.to_ascii_lowercase(),
            action.wire_str(),
            fp.to_ascii_lowercase()
        ))
    }

    pub fn parse_url(raw: &str) -> Option<AztecHandoffQRPointer> {
        let rest = raw.trim().strip_prefix("regentsmobile://aztec-handoff?")?;
        let (mut v, mut sid, mut act, mut net, mut fp, mut exp) =
            (None, None, None, None, None, None);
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

fn preview_one_result(slug: RegentsSlug) -> RegentsResultItem {
    let target = if slug == RegentsSlug::Gallery {
        RegentsSlug::Today
    } else {
        slug
    };
    let sp = target.spec();
    RegentsResultItem {
        id: format!("{}-preview-1", sp.slug_str),
        kind: sp.display_title.into(),
        lane: if target == RegentsSlug::Techtree {
            "Skills"
        } else {
            ""
        }
        .into(),
        title: format!("{} · Preview verified snapshot", sp.display_title),
        detail: sp.detail.into(),
        url: sp.web_url.into(),
        drill_op: matches!(
            target,
            RegentsSlug::Today
                | RegentsSlug::Techtree
                | RegentsSlug::Keyfleet
                | RegentsSlug::Patchbay
        )
        .then(|| sp.primary_op.into()),
        updated_label: "Preview".into(),
    }
}

pub fn build_regents_results(slug: RegentsSlug, mode: BreakUiMode) -> Vec<RegentsResultItem> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![preview_one_result(slug)],
        BreakUiMode::WorstCase => {
            let s = slug.slug();
            vec![
                RegentsResultItem {
                    id: format!("{s}-wc-1"),
                    kind: "Long Unbreakable".into(),
                    lane: "Skills".into(),
                    title: format!("{WORST_NAME} · 320px Record"),
                    detail: format!("{WORST_EMAIL} · <b>literal-html</b>"),
                    url: "https://regents.sh/techtree/results/sha256:9f2a4c1d8801e5a3".into(),
                    drill_op: Some("publication".into()),
                    updated_label: "2026-12-16".into(),
                },
                RegentsResultItem {
                    id: format!("{s}-wc-2"),
                    kind: "1 item".into(),
                    lane: "Models".into(),
                    title: "Jo".into(),
                    detail: String::new(),
                    url: String::new(),
                    drill_op: None,
                    updated_label: "Now".into(),
                },
                RegentsResultItem {
                    id: format!("{s}-wc-3"),
                    kind: "CJK / RTL".into(),
                    lane: "Environments".into(),
                    title: WORST_CJK_RTL.into(),
                    detail: "Non-Latin diacritics & RTL alignment.".into(),
                    url: "https://regents.sh/cloak".into(),
                    drill_op: None,
                    updated_label: "Local".into(),
                },
            ]
        }
        BreakUiMode::Huge => {
            let prefix = slug.spec().display_title;
            const LANES: &[&str] = &["Skills", "Models", "Environments", "Evals"];
            (0..1_024usize)
                .map(|idx| RegentsResultItem {
                    id: format!("{}-h-{:04}", slug.slug(), idx + 1),
                    kind: prefix.into(),
                    lane: LANES[idx % LANES.len()].into(),
                    title: format!("{prefix} record #{:04} · verified snapshot", idx + 1),
                    detail: format!(
                        "Virtualized {} of 1024 · sha256:{:016x}",
                        idx + 1,
                        (idx as u64 + 1) * 0x9e3779b9
                    ),
                    url: slug.spec().web_url.into(),
                    drill_op: None,
                    updated_label: format!("{}m ago", (idx % 59) + 1),
                })
                .collect()
        }
    }
}

pub fn preview_techtree_orders() -> Vec<TechtreeOrderItem> {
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

pub fn preview_siwa_agents() -> Vec<SiwaAgentIdentity> {
    vec![SiwaAgentIdentity {
        agent_id: "siwa-preview-001".into(),
        name: "local-builder-agent".into(),
        address: "0x4a2f8c90112233445566778899aabbccddeeff91c8".into(),
        status: "Active".into(),
        paired: false,
        active_grants_summary: "Preview · 0 remote grants".into(),
    }]
}

pub fn preview_aztec_zktls_sessions() -> Vec<AztecZkTlsHandoffSession> {
    let now = chrono::Utc::now();
    let created = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let expires =
        (now + chrono::Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (fp, sid1, sid2) = (
        "a1b2c3d4e5f60718",
        "7a1d4f90-8c3b-4e1a-9f22-112233445566",
        "3e9b1c22-4a7f-4d19-8a01-aabbccddeeff",
    );
    let mut s1 = AztecZkTlsHandoffSession::new_intent(
        sid1.into(),
        (
            AztecZkTlsAction::Fund,
            AztecFiatCurrency::Eur,
            2500,
            AztecZkTlsScheme::PeerTeeNitroV3,
        ),
        Some("@revolut-preview-escrow".into()),
        (
            "sha256:88f1c2d3e4a5b6c7d8e9f00112233445566778899aabbccddeeff0011223344".into(),
            AztecHandoffQRCodec::encode_url(
                sid1,
                AztecZkTlsAction::Fund,
                "aztec-testnet",
                fp,
                &expires,
            ),
        ),
        (created.clone(), expires.clone()),
    );
    s1.status = AztecZkTlsStatus::AwaitingDesktopApproval;
    s1.local_proof_verified = true;
    s1.proof_commitment =
        Some("sha256:55aa11bb22cc33dd44ee55ff6600771188229933aa44bb55cc66dd77ee88ff99".into());
    s1.nullifier_hash =
        Some("0x99887766554433221100ffeeddccbbaa99887766554433221100ffeeddccbbaa".into());
    s1.approval_id = Some("apv-aztec-7a1d4f90".into());
    s1.memo_tag = Some("zk-preview-01".into());
    s1.revision = 3;
    let s2 = AztecZkTlsHandoffSession::new_intent(
        sid2.into(),
        (
            AztecZkTlsAction::Claim,
            AztecFiatCurrency::Gbp,
            1500,
            AztecZkTlsScheme::ZkTlsNotaryV1,
        ),
        Some("@revolut-preview-claim".into()),
        (
            "sha256:11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff".into(),
            AztecHandoffQRCodec::encode_url(
                sid2,
                AztecZkTlsAction::Claim,
                "aztec-testnet",
                fp,
                &expires,
            ),
        ),
        (created, expires),
    );
    vec![s1, s2]
}
