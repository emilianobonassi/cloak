//! Schema-driven row models & `/break-ui` data-boundary fixtures for all 11 rails.
//! Honesty contract: `BreakUiMode::Normal` NEVER fabricates balances, notes, hardware, or allowances.

use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, PrivateFundsRailId, format_eur_cents, format_iban_display,
    format_zatoshis_exact,
};
use cloak_desktop_service::{ActivityOutcome, ClearSignActivityRecord};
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

const fn hw(
    id: &'static str,
    model: &'static str,
    transport: &'static str,
    firmware: &'static str,
    flags: (bool, bool),
    note: &'static str,
) -> HardwareDeviceRow {
    HardwareDeviceRow {
        id,
        model,
        transport,
        firmware,
        allowed: flags.0,
        verified: flags.1,
        note,
    }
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
    const SAMPLE: [HardwareDeviceRow; 3] = [
        hw(
            "ledger-flex-usb",
            "Ledger Flex",
            "USB HID",
            "FW v1.2.0 · ETH v1.12.0",
            (true, true),
            "Vector-verified USB HID framing (physical audit pending).",
        ),
        hw(
            "trezor-safe5-usb",
            "Trezor Safe 5",
            "USB HID",
            "FW v2.8.7",
            (true, true),
            "USB HID 452/464 vector-verified; physical audit pending.",
        ),
        hw(
            "ledger-nanos-eol",
            "Ledger Nano S (EOL)",
            "USB HID",
            "FW v2.1.0",
            (false, false),
            "Blocked by minimum firmware policy: Nano S is end-of-life.",
        ),
    ];
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![SAMPLE[0]],
        BreakUiMode::WorstCase => vec![
            SAMPLE[2],
            hw(
                "ledger-nanox-ble",
                "Ledger Nano X",
                "Bluetooth (blocked)",
                "FW v2.2.4",
                (false, false),
                "Wireless bridges refused. Connect via USB cable.",
            ),
            hw(
                "trezor-unverified",
                "Trezor Safe 5",
                "USB HID",
                "Unverified firmware",
                (true, false),
                "Firmware unverified; manual device check required.",
            ),
        ],
        BreakUiMode::Huge => SAMPLE.to_vec(),
    }
}

pub fn privacy_audit_rows(tor_available: bool, offline: bool) -> [PrivacyAuditRow; 6] {
    use NoticeTone as T;
    let (tor_s, tor_t) = if offline {
        ("Offline", T::Neutral)
    } else if tor_available {
        ("Active", T::LiveGreen)
    } else {
        ("Attention", T::SecurityOrange)
    };
    let (rpc_s, rpc_t) = if offline {
        ("Offline", T::Neutral)
    } else if tor_available {
        ("Tor gated", T::InfoBlue)
    } else {
        ("Blocked (Tor off)", T::SecurityOrange)
    };
    [
        (
            "state-enc",
            "Encrypted local state & 0600 permissions",
            "Enforced",
            T::LiveGreen,
            "Owner-only 0600 vault policy and opaque local filenames.",
        ),
        (
            "pinned-artifacts",
            "Pinned ZK prover artifacts",
            "On-demand",
            T::InfoBlue,
            "On-demand packs verify SHA-256 over Tor before first proof.",
        ),
        (
            "tor-isolation",
            "Private Funds Tor circuit policy",
            tor_s,
            tor_t,
            "Separate from Cloud AI token Tor; blocks when Tor is down.",
        ),
        (
            "rpc-quorum",
            "Multi-provider RPC quorum",
            rpc_s,
            rpc_t,
            "Pinned RPC quorum routes strictly over isolated Tor.",
        ),
        (
            "poi-tls",
            "PoI posture & TLS session isolation",
            "Enforced",
            T::LiveGreen,
            "TLS resumption off · bulk-only ASP & local Merkle PoI.",
        ),
        (
            "ephemeral-sep",
            "Ephemeral funding vault & EOA separation",
            "Enforced",
            T::LiveGreen,
            "Single-use vaults isolated from EOA; public 0x sweeps blocked.",
        ),
    ]
    .map(|(id, label, status, tone, detail)| PrivacyAuditRow {
        id,
        label,
        status,
        tone,
        detail,
    })
}

fn mk_allowance(
    id: &str,
    tok: (&str, u8, &str),
    sp: (String, &str),
    amt: &str,
    state: AllowanceBadgeState,
) -> AllowanceItem {
    AllowanceItem {
        id: id.into(),
        token_symbol: tok.0.into(),
        token_decimals: tok.1,
        token_address: tok.2.into(),
        spender_label: sp.0,
        spender_address: sp.1.into(),
        amount_display: amt.into(),
        state,
    }
}

pub fn allowances_for_mode(base: &[AllowanceItem], mode: BreakUiMode) -> Vec<AllowanceItem> {
    use AllowanceBadgeState as A;
    match mode {
        BreakUiMode::Normal => base.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One if !base.is_empty() => base.iter().take(1).cloned().collect(),
        BreakUiMode::One => vec![mk_allowance(
            "allow-permit2-usdc",
            ("USDC", 6, "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"),
            (
                "Uniswap Permit2".into(),
                "0x000000000022D473030F116dDEE9F6B43aC78BA3",
            ),
            "Unlimited USDC",
            A::UnlimitedRisk,
        )],
        BreakUiMode::WorstCase => vec![
            mk_allowance(
                "allow-worst-1",
                ("USDC.e", 6, "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
                (
                    sanitize_untrusted("Aleksandra Wiśniewska-Kowalczyk Vault\u{202E}evil"),
                    "0xdeadbeef00000000000000000000000000000000",
                ),
                "115,792,089,237,316,195,423,570 USDC.e",
                A::UnlimitedRisk,
            ),
            mk_allowance(
                "allow-worst-2",
                ("wstETH", 18, "0x7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0"),
                (
                    "northwind-treasury.long-subdomain.eth".into(),
                    "0x9641d764fc13c8B624c04430C7356C1C7C8102e2",
                ),
                "0.000000000000000001 wstETH",
                A::RevokePending,
            ),
            mk_allowance(
                "allow-worst-3",
                ("J", 18, "0x1111111111111111111111111111111111111111"),
                ("Jo".into(), "0x2222222222222222222222222222222222222222"),
                "0 J",
                A::RevokedVerified,
            ),
        ],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| {
                let state = [
                    A::UnlimitedRisk,
                    A::BoundedActive,
                    A::RevokePending,
                    A::RevokedVerified,
                ][i % 4];
                let (sym, dec) = if i % 2 == 0 {
                    ("USDC", 6)
                } else {
                    ("WETH", 18)
                };
                let amt = match state {
                    A::UnlimitedRisk => format!("Unlimited {sym}"),
                    A::BoundedActive => format!("{}.00 {sym}", (i % 500) + 1),
                    A::RevokePending => format!("0 {sym} (pending)"),
                    A::RevokedVerified => format!("0 {sym}"),
                };
                mk_allowance(
                    &format!("allow-huge-{i}"),
                    (sym, dec, &format!("0x{:040x}", i + 0x1000)),
                    (
                        format!("Protocol Spender #{:04}", i + 1),
                        &format!("0x{:040x}", i + 0x9000),
                    ),
                    &amt,
                    state,
                )
            })
            .collect(),
    }
}

pub fn activity_outcome_badge(outcome: ActivityOutcome) -> (&'static str, NoticeTone) {
    use NoticeTone as T;
    let tone = match outcome {
        ActivityOutcome::PreviewDryRun => T::InfoBlue,
        ActivityOutcome::AwaitingSignature
        | ActivityOutcome::Submitted
        | ActivityOutcome::OutcomeUnknown => T::SecurityOrange,
        ActivityOutcome::Confirmed => T::LiveGreen,
        ActivityOutcome::RevertedWithFees => T::ErrorRed,
        ActivityOutcome::Expired => T::Neutral,
    };
    (outcome.label(), tone)
}

pub fn live_clear_sign_row(rec: &ClearSignActivityRecord, hidden: bool) -> PrivateListRow {
    PrivateListRow::new(
        &rec.attempt_id,
        &rec.headline,
        &rec.detail,
        mask_if_shielded(&rec.amount_display, hidden),
        activity_outcome_badge(rec.outcome),
        None,
    )
}

pub fn rail_rows_for_mode_with_live(
    st: &PrivateFundsUiState,
    rail: PrivateFundsRailId,
    mode: BreakUiMode,
    service_live_outcomes: &[ClearSignActivityRecord],
) -> Vec<PrivateListRow> {
    let h = st.privacy_shield_hidden;
    let raw = match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::Normal => live_honest_rows(st, rail, h, service_live_outcomes),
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
            [&r.primary, &r.secondary, &r.status_label, &r.trailing_value]
                .iter()
                .any(|f| f.to_ascii_lowercase().contains(&q))
        })
        .collect()
}

fn live_honest_rows(
    st: &PrivateFundsUiState,
    rail: PrivateFundsRailId,
    h: bool,
    service_live_outcomes: &[ClearSignActivityRecord],
) -> Vec<PrivateListRow> {
    use NoticeTone as T;
    let rail_key = format!("{rail:?}");
    let mut rows: Vec<PrivateListRow> = service_live_outcomes
        .iter()
        .filter(|r| r.rail_key == rail_key)
        .map(|r| live_clear_sign_row(r, h))
        .collect();
    rows.extend(
        st.dry_run_records
            .iter()
            .filter(|r| r.rail == rail)
            .map(|r| {
                PrivateListRow::new(
                    &r.id,
                    &r.headline,
                    &r.detail,
                    mask_if_shielded(&r.amount_display, h),
                    activity_outcome_badge(ActivityOutcome::PreviewDryRun),
                    None,
                )
            }),
    );
    match rail {
        PrivateFundsRailId::PqaiEthereum => rows.extend([
            PrivateListRow::new(
                "pqai-hegota",
                "hegota-devnet-0 · EIP-8141 Expiry Verifier",
                "Pinned Chain 705632405 · 7 clients · Bogota fork",
                "Pinned Spec",
                ("Devnet", T::InfoBlue),
                Some(("Dry-Run", "pqai-hegota".into())),
            ),
            PrivateListRow::new(
                "pqai-eip8182",
                "EIP-8182 Draft · 6-Frame ShieldedPool",
                "EIP-8141 + EIP-8250 + EIP-8272 + leanPCS (offline)",
                "Offline Only",
                ("Mainnet Locked", T::SecurityOrange),
                None,
            ),
        ]),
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
                ("Local draft", T::InfoBlue),
                None,
            ))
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
        format!("{} · Single Entry", rail.spec().short_label),
        "Dev /break-ui single-item fixture (1 entry)",
        mask_if_shielded(&val, h),
        ("Preview", NoticeTone::InfoBlue),
        None,
    )]
}

fn worst_case_rows(rail: PrivateFundsRailId, h: bool) -> Vec<PrivateListRow> {
    let hash = "0xf4e3d2c1b0a99887766554433221100ffeeddccbbaa9988776655443322110ab";
    let ens = "aleksandra-wisniewska-kowalczyk.northwind-holdings.eth";
    let iban = format_iban_display("MT84MALT011000012345MTLCAST001S");
    let bidi = sanitize_untrusted("Treasury Settlement — 日本語 \u{202E}0x0000evil");
    let ua = "utest1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq9z8y7x";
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
            "Missing memo · Zero spendable · Pack missing",
            mask_if_shielded("0.00", h),
            ("Pack missing", NoticeTone::SecurityOrange),
            Some(("Verify Pack", "worst-2".into())),
        ),
        PrivateListRow::new(
            format!("{}-w3", rail.key()),
            format!("Long UA/PQ: {}", middle_truncate(ua, 26)),
            "Locked · Mainnet guard active",
            mask_if_shielded(&format_zatoshis_exact(1), h),
            ("Locked", NoticeTone::Neutral),
            None,
        ),
    ]
}

fn huge_rows(rail: PrivateFundsRailId, h: bool) -> Vec<PrivateListRow> {
    const STATUS: [(&str, NoticeTone); 5] = [
        ("Outcome unknown", NoticeTone::SecurityOrange),
        ("Confirmed", NoticeTone::LiveGreen),
        ("Pending", NoticeTone::InfoBlue),
        ("Reverted", NoticeTone::ErrorRed),
        ("Verified", NoticeTone::Neutral),
    ];
    (0..1_284usize)
        .map(|i| {
            let hash = format!("0x{:064x}", i.wrapping_mul(0x9e37_79b9) + 1);
            let amt = match rail {
                PrivateFundsRailId::Zcash => format_zatoshis_exact(((i as u64) + 1) * 125_000),
                PrivateFundsRailId::Monerium => format_eur_cents(((i as u64) + 1) * 175),
                PrivateFundsRailId::GnosisVpn => format!("{} ms · 2-hop", 28 + (i % 180)),
                _ => format!("{}.{:04} USDC", (i % 5000) + 1, (i * 37) % 10_000),
            };
            PrivateListRow::new(
                format!("{}-row-{i}", rail.key()),
                format!("{} Entry #{:04}", rail.spec().short_label, i + 1),
                format!("Ref {} · Stress fixture", middle_truncate(&hash, 20)),
                mask_if_shielded(&amt, h),
                STATUS[i % 5],
                (i % 5 == 0).then(|| ("Reconcile", format!("row-{i}"))),
            )
        })
        .collect()
}

#[cfg(test)]
mod n2_activity_projection_tests {
    use super::*;
    use crate::spheres::private_funds::state::LocalDryRunRecord;

    #[test]
    fn live_clear_sign_outcomes_never_render_as_dry_run_only() {
        let mut st = PrivateFundsUiState::default();
        st.dry_run_records.push(LocalDryRunRecord {
            id: "dryrun-1".into(),
            rail: PrivateFundsRailId::NativeSignerDefi,
            headline: "Preview Swap".into(),
            detail: "Not broadcast".into(),
            amount_display: "1.0 USDC".into(),
        });
        let live = [
            ActivityOutcome::AwaitingSignature,
            ActivityOutcome::Submitted,
            ActivityOutcome::Confirmed,
            ActivityOutcome::RevertedWithFees,
            ActivityOutcome::Expired,
            ActivityOutcome::OutcomeUnknown,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, outcome)| ClearSignActivityRecord {
            attempt_id: format!("att-live-{i}"),
            proposal_id: format!("pf-plan-r1-{i:012}"),
            rail_key: format!("{:?}", PrivateFundsRailId::NativeSignerDefi),
            headline: format!("Live #{i}"),
            detail: "0xabc".into(),
            amount_display: "10.0 USDC".into(),
            outcome,
            tx_hash: Some("0xabc".into()),
            updated_at: "2026-12-17T00:00:00Z".into(),
        })
        .collect::<Vec<_>>();

        let rows = rail_rows_for_mode_with_live(
            &st,
            PrivateFundsRailId::NativeSignerDefi,
            BreakUiMode::Normal,
            &live,
        );
        for rec in &live {
            let row = rows
                .iter()
                .find(|r| r.id == rec.attempt_id)
                .expect("live row");
            assert_ne!(row.status_label, "Dry-run only");
            assert_eq!(row.status_label, rec.outcome.label());
        }
        let dry = rows.iter().find(|r| r.id == "dryrun-1").expect("dry row");
        assert_eq!(dry.status_label, "Dry-run only");
    }
}
