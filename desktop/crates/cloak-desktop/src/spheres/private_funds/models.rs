//! Schema-driven row models & `/break-ui` (`BreakUiMode`) data-boundary fixtures for all 11 rails.
//!
//! Strict honesty contract: `BreakUiMode::Normal` NEVER fabricates balances, spendable notes,
//! connected hardware, or active allowances; synthetic stress fixtures exist ONLY under explicit
//! `/break-ui` modes (`One`, `WorstCase`, `Huge`).

use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, PrivateFundsRailId, format_eur_cents, format_iban_display,
    format_zatoshis_exact,
};
use cloak_ui_kit::{BreakUiMode, NoticeTone, middle_truncate};
use wallet_clear_sign_core::{UntrustedSource, UntrustedText};

use super::state::{AllowanceItem, PrivateFundsUiState};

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
    let sample = [
        HardwareDeviceRow {
            id: "ledger-flex-usb",
            model: "Ledger Flex",
            transport: "USB HID",
            firmware: "FW v1.2.0 · ETH App v1.12.0",
            allowed: true,
            verified: true,
            note: "Vector-verified USB HID framing (physical audit pending).",
        },
        HardwareDeviceRow {
            id: "trezor-safe5-usb",
            model: "Trezor Safe 5",
            transport: "USB HID",
            firmware: "FW v2.8.7",
            allowed: true,
            verified: true,
            note: "USB HID messages 452/464 vector-verified; physical audit pending.",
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
        // Honest Normal & Empty: zero fabricated USB devices when no HID transport is attached.
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![sample[0]],
        BreakUiMode::WorstCase => vec![
            sample[2],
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
                note: "Firmware unverified automatically; manual device screen check required.",
            },
        ],
        BreakUiMode::Huge => sample.to_vec(),
    }
}

pub fn privacy_audit_rows(tor_available: bool, offline: bool) -> [PrivacyAuditRow; 6] {
    let (tor_status, tor_tone) = if offline {
        ("Offline", NoticeTone::Neutral)
    } else if tor_available {
        ("Active", NoticeTone::LiveGreen)
    } else {
        ("Attention", NoticeTone::SecurityOrange)
    };
    let (rpc_status, rpc_tone) = if offline {
        ("Offline", NoticeTone::Neutral)
    } else if tor_available {
        ("Tor gated", NoticeTone::InfoBlue)
    } else {
        ("Blocked (Tor off)", NoticeTone::SecurityOrange)
    };
    [
        PrivacyAuditRow {
            id: "state-enc",
            label: "Encrypted local state & 0600 permissions",
            status: "Enforced",
            tone: NoticeTone::LiveGreen,
            detail: "Owner-only 0600 vault policy and opaque local state filenames.",
        },
        PrivacyAuditRow {
            id: "pinned-artifacts",
            label: "Pinned ZK prover artifacts",
            status: "On-demand",
            tone: NoticeTone::InfoBlue,
            detail: "On-demand packs verify SHA-256 over Tor before first local proof.",
        },
        PrivacyAuditRow {
            id: "tor-isolation",
            label: "Private Funds Tor circuit policy",
            status: tor_status,
            tone: tor_tone,
            detail: "Enforced independently from Cloud AI token Tor; blocks when Tor is down.",
        },
        PrivacyAuditRow {
            id: "rpc-quorum",
            label: "Multi-provider RPC quorum",
            status: rpc_status,
            tone: rpc_tone,
            detail: "Pinned RPC quorum routes strictly over isolated Tor when sidecar connects.",
        },
        PrivacyAuditRow {
            id: "poi-tls",
            label: "PoI posture & TLS session isolation",
            status: "Enforced",
            tone: NoticeTone::LiveGreen,
            detail: "TLS resumption disabled · bulk-only ASP & local Merkle Proof of Innocence.",
        },
        PrivacyAuditRow {
            id: "ephemeral-sep",
            label: "Ephemeral funding vault & EOA separation",
            status: "Enforced",
            tone: NoticeTone::LiveGreen,
            detail: "Single-use ephemeral vaults isolated from main EOA; public 0x sweeps blocked.",
        },
    ]
}

fn mk_allowance(
    id: &str,
    token: (&str, u8, &str),
    spender: (String, &str),
    amt: &str,
    state: AllowanceBadgeState,
) -> AllowanceItem {
    AllowanceItem {
        id: id.into(),
        token_symbol: token.0.into(),
        token_decimals: token.1,
        token_address: token.2.into(),
        spender_label: spender.0,
        spender_address: spender.1.into(),
        amount_display: amt.into(),
        state,
    }
}

pub fn allowances_for_mode(base: &[AllowanceItem], mode: BreakUiMode) -> Vec<AllowanceItem> {
    let one_sample = || {
        mk_allowance(
            "allow-permit2-usdc",
            ("USDC", 6, "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"),
            (
                "Uniswap Permit2".into(),
                "0x000000000022D473030F116dDEE9F6B43aC78BA3",
            ),
            "Unlimited USDC",
            AllowanceBadgeState::UnlimitedRisk,
        )
    };
    match mode {
        BreakUiMode::Normal => base.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => {
            if base.is_empty() {
                vec![one_sample()]
            } else {
                base.iter().take(1).cloned().collect()
            }
        }
        BreakUiMode::WorstCase => vec![
            mk_allowance(
                "allow-worst-1",
                ("USDC.e", 6, "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
                (
                    sanitize_untrusted("Aleksandra Wiśniewska-Kowalczyk Vault v4.12\u{202E}evil"),
                    "0xdeadbeef00000000000000000000000000000000",
                ),
                "115,792,089,237,316,195,423,570 USDC.e",
                AllowanceBadgeState::UnlimitedRisk,
            ),
            mk_allowance(
                "allow-worst-2",
                ("wstETH", 18, "0x7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"),
                (
                    "northwind-treasury-router.long-subdomain-holdings.eth".into(),
                    "0x9641d764fc13c8B624c04430C7356C1C7C8102e2",
                ),
                "0.000000000000000001 wstETH",
                AllowanceBadgeState::RevokePending,
            ),
            mk_allowance(
                "allow-worst-3",
                ("J", 18, "0x1111111111111111111111111111111111111111"),
                ("Jo".into(), "0x2222222222222222222222222222222222222222"),
                "0 J",
                AllowanceBadgeState::RevokedVerified,
            ),
        ],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| {
                let state = match i % 4 {
                    0 => AllowanceBadgeState::UnlimitedRisk,
                    1 => AllowanceBadgeState::BoundedActive,
                    2 => AllowanceBadgeState::RevokePending,
                    _ => AllowanceBadgeState::RevokedVerified,
                };
                let (sym, dec) = if i % 2 == 0 {
                    ("USDC", 6)
                } else {
                    ("WETH", 18)
                };
                let amt = match state {
                    AllowanceBadgeState::UnlimitedRisk => format!("Unlimited {sym}"),
                    AllowanceBadgeState::BoundedActive => format!("{}.00 {sym}", (i % 500) + 1),
                    AllowanceBadgeState::RevokePending => format!("0 {sym} (pending)"),
                    AllowanceBadgeState::RevokedVerified => format!("0 {sym}"),
                };
                let tok = format!("0x{:040x}", i + 0x1000);
                let sp = format!("0x{:040x}", i + 0x9000);
                mk_allowance(
                    &format!("allow-huge-{i}"),
                    (sym, dec, &tok),
                    (format!("Protocol Spender #{:04} · Safe Module", i + 1), &sp),
                    &amt,
                    state,
                )
            })
            .collect(),
    }
}

pub fn rail_rows_for_mode(
    st: &PrivateFundsUiState,
    rail: PrivateFundsRailId,
) -> Vec<PrivateListRow> {
    let h = st.privacy_shield_hidden;
    let raw = match st.break_ui_mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::Normal => live_honest_rows(st, rail, h),
        BreakUiMode::One => one_sample_row(rail, h),
        BreakUiMode::WorstCase => worst_case_rows(rail, h),
        BreakUiMode::Huge => huge_rows(rail, h),
    };
    let q = st.filter_query.trim().to_ascii_lowercase();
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

/// Strictly honest rows in `BreakUiMode::Normal`:
/// - Zero fabricated spendable balances, notes, orders, or live probes.
/// - Shows real compile-time pinned protocol specs (PQAI devnet, Gnosis VPN exit catalog)
///   and real dry-run plans explicitly recorded by the user in this session.
fn live_honest_rows(
    st: &PrivateFundsUiState,
    rail: PrivateFundsRailId,
    h: bool,
) -> Vec<PrivateListRow> {
    let mut rows: Vec<PrivateListRow> = st
        .dry_run_records
        .iter()
        .filter(|r| r.rail == rail)
        .map(|r| {
            PrivateListRow::new(
                r.id.clone(),
                r.headline.clone(),
                r.detail.clone(),
                mask_if_shielded(&r.amount_display, h),
                ("Dry-run only", NoticeTone::InfoBlue),
                None,
            )
        })
        .collect();
    match rail {
        PrivateFundsRailId::PqaiEthereum => {
            rows.push(PrivateListRow::new(
                "pqai-hegota",
                "hegota-devnet-0 · EIP-8141 Expiry Verifier",
                "Pinned Chain 705632405 · 7 execution clients · Bogota fork spec",
                "Pinned Spec",
                ("Devnet", NoticeTone::InfoBlue),
                Some(("Dry-Run", "pqai-hegota".into())),
            ));
            rows.push(PrivateListRow::new(
                "pqai-eip8182",
                "EIP-8182 Draft · 6-Frame ShieldedPool",
                "EIP-8141 + EIP-8250 nullifiers + EIP-8272 roots + leanPCS (offline dry-run)",
                "Offline Only",
                ("Mainnet Locked", NoticeTone::SecurityOrange),
                None,
            ));
        }
        PrivateFundsRailId::GnosisVpn => {
            for (id, label, hops) in [
                ("ch-zurich-hopr-01", "Zurich, Switzerland", "2-hop HOPR"),
                ("de-frankfurt-hopr-02", "Frankfurt, Germany", "2-hop HOPR"),
                ("jp-tokyo-hopr-03", "Tokyo, Japan", "3-hop HOPR"),
            ] {
                let active = st.gnosis_selected_dest == id;
                rows.push(PrivateListRow::new(
                    id,
                    format!("{label} · {hops} exit"),
                    "Awaiting verified gnosis_vpn-ctl daemon probe for live RTT and slots",
                    if active { "Selected" } else { "Unprobed" },
                    if active {
                        ("Selected", NoticeTone::InfoBlue)
                    } else {
                        ("Daemon offline", NoticeTone::Neutral)
                    },
                    Some(("Select Exit", id.into())),
                ));
            }
        }
        PrivateFundsRailId::Aztec if st.aztec_handoff_qr.is_some() => {
            rows.push(PrivateListRow::new(
                "aztec-zktls-live",
                format!(
                    "Revolut → zkTLS → Aztec (Step {} of 4)",
                    st.aztec_revolut_step
                ),
                format!(
                    "Frozen Wire v1 ({}) · {}",
                    st.aztec_network.wire_name(),
                    st.aztec_zktls_scheme
                ),
                mask_if_shielded(
                    &format!("{} {}", st.aztec_fiat_currency, st.amount_draft),
                    h,
                ),
                ("Local draft", NoticeTone::InfoBlue),
                None,
            ));
        }
        _ => {}
    }
    rows
}

fn one_sample_row(rail: PrivateFundsRailId, h: bool) -> Vec<PrivateListRow> {
    let val = match rail {
        PrivateFundsRailId::Zcash => format_zatoshis_exact(100_000_000),
        PrivateFundsRailId::Monerium => format_eur_cents(10_000),
        PrivateFundsRailId::GnosisVpn => "Selected".into(),
        _ => "1.00 USDC".into(),
    };
    vec![PrivateListRow::new(
        format!("{}-one-1", rail.key()),
        format!("{} · Single Entry (Plural Check)", rail.spec().short_label),
        "Dev /break-ui single-item fixture (1 entry)",
        mask_if_shielded(&val, h),
        ("Preview", NoticeTone::InfoBlue),
        None,
    )]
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
                format!("Ref {} · Dev stress fixture", middle_truncate(&hash, 20)),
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
