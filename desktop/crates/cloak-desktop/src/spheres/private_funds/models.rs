//! Schema-driven row models & `/break-ui` (`BreakUiMode`) data-boundary fixtures for all 11 rails.

use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, PrivateFundsRailId, format_eur_cents, format_iban_display,
    format_zatoshis_exact,
};
use cloak_ui_kit::{BreakUiMode, NoticeTone, middle_truncate};
use wallet_clear_sign_core::{UntrustedSource, UntrustedText};

use super::state::AllowanceItem;

#[derive(Debug, Clone)]
pub struct PrivateListRow {
    pub id: String,
    pub primary: String,
    pub secondary: String,
    pub trailing_value: String,
    pub status_label: String,
    pub status_tone: NoticeTone,
    pub action_label: Option<&'static str>,
    pub action_payload: Option<String>,
}

impl PrivateListRow {
    fn new(
        id: impl Into<String>,
        primary: impl Into<String>,
        secondary: impl Into<String>,
        trailing_value: impl Into<String>,
        status: (&'static str, NoticeTone),
        action: Option<(&'static str, String)>,
    ) -> Self {
        Self {
            id: id.into(),
            primary: primary.into(),
            secondary: secondary.into(),
            trailing_value: trailing_value.into(),
            status_label: status.0.into(),
            status_tone: status.1,
            action_label: action.as_ref().map(|(l, _)| *l),
            action_payload: action.map(|(_, p)| p),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HardwareDeviceRow {
    pub id: &'static str,
    pub model: &'static str,
    pub transport: &'static str,
    pub firmware: &'static str,
    pub allowed: bool,
    pub verified: bool,
    pub note: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct PrivacyAuditRow {
    pub id: &'static str,
    pub label: &'static str,
    pub status: &'static str,
    pub tone: NoticeTone,
    pub detail: &'static str,
}

pub fn mask_if_shielded(value: &str, hidden: bool) -> String {
    if hidden {
        "••••••".into()
    } else {
        value.to_owned()
    }
}

pub fn sanitize_untrusted(raw: &str) -> String {
    UntrustedText::new(UntrustedSource::CallerNote, raw).sanitized_display()
}

pub fn hardware_devices_for_mode(mode: BreakUiMode) -> Vec<HardwareDeviceRow> {
    let all = [
        HardwareDeviceRow {
            id: "ledger-flex-usb",
            model: "Ledger Flex",
            transport: "USB HID",
            firmware: "FW v1.2.0 · ETH App v1.12.0",
            allowed: true,
            verified: true,
            note: "USB HID ready for ERC-7730 clear-sign framing and hardware-derived 0zk custody.",
        },
        HardwareDeviceRow {
            id: "trezor-safe5-usb",
            model: "Trezor Safe 5",
            transport: "USB HID",
            firmware: "FW v2.8.7",
            allowed: true,
            verified: true,
            note: "USB HID ready (messages 452/464 vector-verified; physical audit pending).",
        },
        HardwareDeviceRow {
            id: "ledger-nanos-eol",
            model: "Ledger Nano S (EOL)",
            transport: "USB HID",
            firmware: "FW v2.1.0",
            allowed: false,
            verified: false,
            note: "Blocked by minimum firmware policy: Nano S is end-of-life.",
        },
    ];
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![all[0]],
        BreakUiMode::WorstCase => vec![
            all[2],
            HardwareDeviceRow {
                id: "ledger-nanox-ble",
                model: "Ledger Nano X",
                transport: "Bluetooth (blocked)",
                firmware: "FW v2.2.4",
                allowed: false,
                verified: false,
                note: "Wireless bridges are refused. Connect directly with a USB cable.",
            },
            HardwareDeviceRow {
                id: "trezor-unverified",
                model: "Trezor Safe 5",
                transport: "USB HID",
                firmware: "Unverified firmware",
                allowed: true,
                verified: false,
                note: "Firmware could not be verified automatically; manual screen check required.",
            },
        ],
        BreakUiMode::Normal | BreakUiMode::Huge => all.to_vec(),
    }
}

pub fn privacy_audit_rows(tor_available: bool, offline: bool) -> [PrivacyAuditRow; 6] {
    [
        PrivacyAuditRow {
            id: "state-enc",
            label: "Encrypted local state & 0600 permissions",
            status: "Passed",
            tone: NoticeTone::LiveGreen,
            detail: "v2 encrypted vault · owner-only 0600 permissions · opaque state filenames.",
        },
        PrivacyAuditRow {
            id: "pinned-artifacts",
            label: "Pinned ZK prover artifacts",
            status: "Pending",
            tone: NoticeTone::SecurityOrange,
            detail: "On-demand packs verify SHA-256 over Tor before first local proof.",
        },
        PrivacyAuditRow {
            id: "tor-isolation",
            label: "Private Funds Tor circuit policy",
            status: if offline {
                "Offline"
            } else if tor_available {
                "Active"
            } else {
                "Attention"
            },
            tone: if offline {
                NoticeTone::Neutral
            } else if tor_available {
                NoticeTone::LiveGreen
            } else {
                NoticeTone::SecurityOrange
            },
            detail: "Enforced independently from Cloud AI token Tor; blocks when Tor is down.",
        },
        PrivacyAuditRow {
            id: "rpc-quorum",
            label: "Multi-provider RPC quorum",
            status: if offline { "Offline" } else { "Passed" },
            tone: if offline {
                NoticeTone::Neutral
            } else {
                NoticeTone::LiveGreen
            },
            detail: "3 pinned RPC providers over isolated Tor circuits · consensus verified.",
        },
        PrivacyAuditRow {
            id: "poi-tls",
            label: "PoI posture & TLS session isolation",
            status: "Passed",
            tone: NoticeTone::LiveGreen,
            detail: "TLS resumption disabled · bulk-only ASP & local Merkle Proof of Innocence.",
        },
        PrivacyAuditRow {
            id: "ephemeral-sep",
            label: "Ephemeral funding vault & EOA separation",
            status: "Passed",
            tone: NoticeTone::LiveGreen,
            detail: "0 reused vaults · 0 main-EOA collisions · public 0x sweeps blocked.",
        },
    ]
}

pub fn allowances_for_mode(base: &[AllowanceItem], mode: BreakUiMode) -> Vec<AllowanceItem> {
    match mode {
        BreakUiMode::Normal => base.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => base.iter().take(1).cloned().collect(),
        BreakUiMode::WorstCase => [
            (
                "allow-worst-1",
                "USDC.e",
                "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913",
                sanitize_untrusted("Aleksandra Wiśniewska-Kowalczyk Vault v4.12\u{202E}evil"),
                "0xdeadbeef00000000000000000000000000000000",
                "115,792,089,237,316,195,423,570 USDC.e",
                AllowanceBadgeState::UnlimitedRisk,
            ),
            (
                "allow-worst-2",
                "wstETH",
                "0x7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0",
                "northwind-treasury-router.long-subdomain-holdings.eth".into(),
                "0x9641d764fc13c8B624c04430C7356C1C7C8102e2",
                "0.000000000000000001 wstETH",
                AllowanceBadgeState::RevokePending,
            ),
            (
                "allow-worst-3",
                "J",
                "0x1111111111111111111111111111111111111111",
                "Jo".into(),
                "0x2222222222222222222222222222222222222222",
                "0 J",
                AllowanceBadgeState::RevokedVerified,
            ),
        ]
        .into_iter()
        .map(|(id, sym, tok, lbl, sp, amt, state)| AllowanceItem {
            id: id.into(),
            token_symbol: sym.into(),
            token_address: tok.into(),
            spender_label: lbl,
            spender_address: sp.into(),
            amount_display: amt.into(),
            state,
        })
        .collect(),
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| {
                let state = match i % 4 {
                    0 => AllowanceBadgeState::UnlimitedRisk,
                    1 => AllowanceBadgeState::BoundedActive,
                    2 => AllowanceBadgeState::RevokePending,
                    _ => AllowanceBadgeState::RevokedVerified,
                };
                AllowanceItem {
                    id: format!("allow-huge-{i}"),
                    token_symbol: if i % 2 == 0 { "USDC" } else { "WETH" }.into(),
                    token_address: format!("0x{:040x}", i + 0x1000),
                    spender_label: format!("Protocol Spender #{:04} · Safe Module", i + 1),
                    spender_address: format!("0x{:040x}", i + 0x9000),
                    amount_display: match state {
                        AllowanceBadgeState::UnlimitedRisk => "Unlimited".into(),
                        AllowanceBadgeState::BoundedActive => format!("{}.00 USDC", (i % 500) + 1),
                        AllowanceBadgeState::RevokePending => "0 (awaiting receipt)".into(),
                        AllowanceBadgeState::RevokedVerified => "0".into(),
                    },
                    state,
                }
            })
            .collect(),
    }
}

pub fn rail_rows_for_mode(
    rail: PrivateFundsRailId,
    mode: BreakUiMode,
    hidden: bool,
    filter_query: &str,
) -> Vec<PrivateListRow> {
    let raw = match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => normal_rows(rail, hidden).into_iter().take(1).collect(),
        BreakUiMode::WorstCase => worst_case_rows(rail, hidden),
        BreakUiMode::Huge => huge_rows(rail, hidden),
        BreakUiMode::Normal => normal_rows(rail, hidden),
    };
    let q = filter_query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return raw;
    }
    raw.into_iter()
        .filter(|r| {
            r.primary.to_ascii_lowercase().contains(&q)
                || r.secondary.to_ascii_lowercase().contains(&q)
                || r.status_label.to_ascii_lowercase().contains(&q)
                || r.trailing_value.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

fn normal_rows(rail: PrivateFundsRailId, h: bool) -> Vec<PrivateListRow> {
    let m = |s: &str| mask_if_shielded(s, h);
    let tr = |s: &str| middle_truncate(s, 18);
    match rail {
        PrivateFundsRailId::PrivacyPoolsV2 => vec![
            PrivateListRow::new(
                "ppv2-note-1",
                "Shielded Note · Base ETH Pool",
                format!(
                    "Commitment {} · ASP Approved · Isolated Tor",
                    tr("0x7f9c2810b4e3f6c9a0d1e2f34567890abcdef1234567890abcdef1234567894a2d")
                ),
                m("0.5000 ETH"),
                ("Spendable", NoticeTone::LiveGreen),
                Some(("Withdraw", "ppv2-note-1".into())),
            ),
            PrivateListRow::new(
                "ppv2-op-2",
                "Relayed Exit -> alice.regents.eth",
                "Outcome unknown after network reset · check status before retrying",
                m("250.00 USDC"),
                ("Check status", NoticeTone::SecurityOrange),
                Some(("Reconcile", "ppv2-op-2".into())),
            ),
        ],
        PrivateFundsRailId::Railgun => vec![
            PrivateListRow::new(
                "rg-1",
                "0zk Shielded Balance · Ethereum",
                format!(
                    "Local Merkle PoI synced · {}",
                    tr("0zk1qyq8f9w4e2r7t5y3u1i9o8p7a6s5d4f3g2h1j0k9l8m7n6")
                ),
                m("1,250.00 USDC"),
                ("PoI verified", NoticeTone::LiveGreen),
                Some(("Review Send", "rg-1".into())),
            ),
            PrivateListRow::new(
                "rg-2",
                "Shield Deposit · Arbitrum",
                "Standby window active (PoI verification pending)",
                m("0.2500 ETH"),
                ("Pending PoI", NoticeTone::SecurityOrange),
                None,
            ),
        ],
        PrivateFundsRailId::Zcash => vec![
            PrivateListRow::new(
                "zec-1",
                "Orchard Shielded Note · Confirmed",
                format!(
                    "UA {} · Height 3,184,220",
                    tr("utest1q9w8e7r6t5y4u3i2o1p0a9s8d7f6g5h4j3k2l1z0x9c8v7")
                ),
                m(&format_zatoshis_exact(145_250_000)),
                ("Confirmed", NoticeTone::LiveGreen),
                None,
            ),
            PrivateListRow::new(
                "zec-2",
                "Pending Shielded Send (Reconciliation Required)",
                format!(
                    "Tx {}",
                    tr("0x9d41e3b81f2a7091c5d6e4a8b0f2134567890abcdef1234567890abcdef12345")
                ),
                m(&format_zatoshis_exact(25_000_000)),
                ("Outcome unknown", NoticeTone::SecurityOrange),
                Some(("Reconcile", "zec-2".into())),
            ),
        ],
        PrivateFundsRailId::PqaiEthereum => vec![
            PrivateListRow::new(
                "pqai-hegota",
                "hegota-devnet-0 · EIP-8141 Expiry Verifier",
                "Chain 705632405 · 7 execution clients · Bogota fork active",
                "Live Devnet",
                ("Verified", NoticeTone::LiveGreen),
                Some(("Dry-Run", "pqai-hegota".into())),
            ),
            PrivateListRow::new(
                "pqai-eip8182",
                "EIP-8182 Draft · 6-Frame ShieldedPool",
                "EIP-8141 + EIP-8250 nullifiers + EIP-8272 roots + leanPCS (offline dry-run)",
                "Offline Only",
                ("Mainnet Locked", NoticeTone::SecurityOrange),
                None,
            ),
        ],
        PrivateFundsRailId::Tacit => vec![
            PrivateListRow::new(
                "tacit-bm-1",
                "Recovered Bookmark #104 · STARFISH V2",
                format!(
                    "Block 412 · Dest {} · ML-KEM-768 memo",
                    tr("0x0000000000000c9e1d42cbd694a1dd3715e22d83")
                ),
                m("0.75 ETH · 420 DAI"),
                ("Tor verified", NoticeTone::LiveGreen),
                Some(("Stage Exit", "tacit-bm-1".into())),
            ),
            PrivateListRow::new(
                "tacit-pq-eth",
                "ERC-8810 PQ Coverage · 4 Chains",
                "Ethereum & Base Protected · Arbitrum & OP Unregistered",
                "2 / 4 chains",
                ("Review", NoticeTone::InfoBlue),
                None,
            ),
        ],
        PrivateFundsRailId::Seal => vec![
            PrivateListRow::new(
                "seal-cash-1",
                "Private Cash · Sepolia USDC",
                "Zero ASP · Hash-based PQ SNARK · Pool 0x0B81…25d3",
                m("500.00 USDC"),
                ("Sepolia Preview", NoticeTone::InfoBlue),
                Some(("Quote Plan", "seal-cash-1".into())),
            ),
            PrivateListRow::new(
                "seal-aave-1",
                "Private Aave Earn · Sepolia aUSDC",
                "Outgoing reclaimable peer payment · 7-day reclaim window",
                m("210.00 aUSDC"),
                ("Reclaimable", NoticeTone::SecurityOrange),
                Some(("Plan Reclaim", "seal-aave-1".into())),
            ),
        ],
        PrivateFundsRailId::Aztec => vec![
            PrivateListRow::new(
                "aztec-note-1",
                "Private OXDAI Note · aztec-testnet",
                "BN254 UltraHonk · zk.money profile prod-v6 · single-use receive",
                m("150.00 OXDAI"),
                ("Preview Alpha", NoticeTone::InfoBlue),
                None,
            ),
            PrivateListRow::new(
                "aztec-zktls-1",
                "Revolut -> zkTLS -> Aztec Mobile Handoff",
                "Frozen Wire Contract v1 (aligned with iOS 29229ad8 & Android 75f398ec)",
                m("EUR 100.00"),
                ("Intent ready", NoticeTone::Neutral),
                Some(("Advance Step", "aztec-zktls-1".into())),
            ),
        ],
        PrivateFundsRailId::Zama => vec![
            PrivateListRow::new(
                "zama-op-1",
                "2-Phase Confidential Unwrap · cUSDC -> USDC",
                "Sepolia Wrapper Registry isValid=true · KMS decryption proof ready",
                m("75.00 cUSDC"),
                ("Ready to finish", NoticeTone::SecurityOrange),
                Some(("Finalize", "zama-op-1".into())),
            ),
            PrivateListRow::new(
                "zama-grant-1",
                "Viewer Decryption Grant · Auditor (Explicit Expiry)",
                "Expires in 14 days · Wildcard disabled · Onchain tx required to revoke",
                "Scoped",
                ("Active", NoticeTone::LiveGreen),
                Some(("Revoke Plan", "zama-grant-1".into())),
            ),
        ],
        PrivateFundsRailId::Monerium => vec![
            PrivateListRow::new(
                "mon-ord-1",
                "SEPA Instant Redeem -> Nordics Studio GmbH",
                format!(
                    "IBAN {} · Sandbox api.monerium.dev",
                    format_iban_display("DE89370400440532013000")
                ),
                m(&format_eur_cents(12_550)),
                ("Processed", NoticeTone::LiveGreen),
                None,
            ),
            PrivateListRow::new(
                "mon-ord-2",
                "SEPA Issue (IBAN -> EURe on Gnosis)",
                "Pending settlement reconciliation · idempotency key recorded",
                m(&format_eur_cents(50_000)),
                ("Pending", NoticeTone::SecurityOrange),
                Some(("Reconcile", "mon-ord-2".into())),
            ),
        ],
        PrivateFundsRailId::GnosisVpn => vec![
            PrivateListRow::new(
                "ch-zurich-hopr-01",
                "Zurich, Switzerland · 2-hop HOPR exit",
                "0x8a7d…3c1e · 42 ms probe · 18/32 slots · 98% of best",
                "Ready",
                ("Healthy", NoticeTone::LiveGreen),
                Some(("Select Exit", "ch-zurich-hopr-01".into())),
            ),
            PrivateListRow::new(
                "de-frankfurt-hopr-02",
                "Frankfurt, Germany · 2-hop HOPR exit",
                "0x4e1b…9f02 · 51 ms probe · 9/32 slots · 91% of best",
                "Ready",
                ("Healthy", NoticeTone::LiveGreen),
                Some(("Select Exit", "de-frankfurt-hopr-02".into())),
            ),
            PrivateListRow::new(
                "jp-tokyo-hopr-03",
                "Tokyo, Japan · 3-hop HOPR exit",
                "0x91aa…22c0 · 188 ms probe · 2/16 slots · Degraded",
                "High RTT",
                ("Degraded", NoticeTone::SecurityOrange),
                Some(("Select Exit", "jp-tokyo-hopr-03".into())),
            ),
        ],
        PrivateFundsRailId::NativeSignerDefi | PrivateFundsRailId::Overview => Vec::new(),
    }
}

fn worst_case_rows(rail: PrivateFundsRailId, h: bool) -> Vec<PrivateListRow> {
    let hash = "0xf4e3d2c1b0a99887766554433221100ffeeddccbbaa9988776655443322110ab";
    let ens = "aleksandra-wisniewska-kowalczyk.northwind-industries-holdings.eth";
    let iban = format_iban_display("MT84MALT011000012345MTLCAST001S");
    let bidi = sanitize_untrusted("Treasury Settlement — 日本語 \u{202E}0x0000evil");
    vec![
        PrivateListRow::new(
            format!("{}-w1", rail.key()),
            format!("{ens} · {bidi}"),
            format!("Hash {} · IBAN {iban}", middle_truncate(hash, 20)),
            mask_if_shielded("999,999,999.99999999", h),
            ("Outcome unknown", NoticeTone::ErrorRed),
            Some(("Reconcile", "worst-1".into())),
        ),
        PrivateListRow::new(
            format!("{}-w2", rail.key()),
            "Jo",
            "Missing optional memo · Zero spendable balance · Pack missing",
            mask_if_shielded("0.00", h),
            ("Pack missing", NoticeTone::SecurityOrange),
            Some(("Verify Pack", "worst-2".into())),
        ),
        PrivateListRow::new(
            format!("{}-w3", rail.key()),
            format!(
                "Long UA/PQ: {}",
                middle_truncate(
                    "utest1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq9z8y7x",
                    26
                )
            ),
            "Locked state · Mainnet guard active · Zero silent downgrade",
            mask_if_shielded(&format_zatoshis_exact(1), h),
            ("Locked", NoticeTone::Neutral),
            None,
        ),
    ]
}

fn huge_rows(rail: PrivateFundsRailId, h: bool) -> Vec<PrivateListRow> {
    (0..1_284usize)
        .map(|i| {
            let hash = format!("0x{:064x}", i.wrapping_mul(0x9e37_79b9) + 1);
            let status = match i % 5 {
                0 => ("Outcome unknown", NoticeTone::SecurityOrange),
                1 => ("Confirmed", NoticeTone::LiveGreen),
                2 => ("Pending", NoticeTone::InfoBlue),
                3 => ("Reverted", NoticeTone::ErrorRed),
                _ => ("Verified", NoticeTone::Neutral),
            };
            let amt = match rail {
                PrivateFundsRailId::Zcash => format_zatoshis_exact(((i as u64) + 1) * 125_000),
                PrivateFundsRailId::Monerium => format_eur_cents(((i as u64) + 1) * 175),
                PrivateFundsRailId::GnosisVpn => format!("{} ms · 2-hop", 28 + (i % 180)),
                _ => format!("{}.{:04} USDC", (i % 5000) + 1, (i * 37) % 10_000),
            };
            PrivateListRow::new(
                format!("{}-row-{i}", rail.key()),
                format!("{} Entry #{:04}", rail.spec().short_label, i + 1),
                format!("Ref {} · Verified local ledger", middle_truncate(&hash, 20)),
                mask_if_shielded(&amt, h),
                status,
                if i % 5 == 0 {
                    Some(("Reconcile", format!("row-{i}")))
                } else {
                    None
                },
            )
        })
        .collect()
}
