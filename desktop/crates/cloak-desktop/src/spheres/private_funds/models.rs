//! Schema-driven row models & `/break-ui` data-boundary fixtures for all 11 rails.
//! Honesty contract: `BreakUiMode::Normal` NEVER fabricates balances, notes, hardware, or allowances.

use cloak_desktop_service::domains::wallet_review::custody_bridge::{
    EphemeralVaultStatus, PoolStatsSnapshot,
};
use cloak_desktop_service::domains::wallet_review::private_funds_policy::{
    AllowanceBadgeState, PrivateFundsRailId, format_eur_cents, format_iban_display,
    format_zatoshis_exact,
};
use cloak_desktop_service::{
    ActivityOutcome, ClearSignActivityRecord, DesktopService, ServiceError,
};
use cloak_ui_kit::{BreakUiMode, NoticeTone, middle_truncate};
use wallet_clear_sign_core::{
    DisplayLocale, TxObservation, TxStatus, UntrustedSource, UntrustedText, parse_checked_decimal,
};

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
    pub fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [
                &self.primary,
                &self.secondary,
                &self.status_label,
                &self.trailing_value,
            ]
            .iter()
            .any(|field| field.to_ascii_lowercase().contains(query))
    }

    fn new(
        id: impl Into<String>,
        primary: impl Into<String>,
        secondary: impl Into<String>,
        trailing_value: impl Into<String>,
        status: (&'static str, NoticeTone),
        action: Option<(&'static str, String)>,
    ) -> Self {
        let (action_label, action_payload) = action.unzip();
        Self {
            id: id.into(),
            primary: primary.into(),
            secondary: secondary.into(),
            trailing_value: trailing_value.into(),
            status_label: status.0.into(),
            status_tone: status.1,
            action_label,
            action_payload,
        }
    }

    fn activity(id: &str, fields: [&str; 3], outcome: ActivityOutcome, hidden: bool) -> Self {
        let [headline, detail, amount] = fields.map(|value| mask_if_shielded(value, hidden));
        let badge = activity_outcome_badge(outcome);
        Self::new(id, headline, detail, amount, badge, None)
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

pub fn pool_summary(stats: &PoolStatsSnapshot) -> String {
    let mut parts = vec![format!("Block {}", stats.as_of_block)];
    if stats.is_stale() {
        parts.push("Sync for recent activity".into());
    }
    if let Some(usdc) = stats.tokens.iter().find(|t| t.token_symbol == "USDC") {
        parts.push(format!(
            "{} USDC · Reported in 24h · {} deposits, {} exits",
            usdc.pool_balance_decimal, usdc.deposits_24h, usdc.exits_24h
        ));
    }
    parts.join(" · ")
}

pub fn vault_summary(v: &EphemeralVaultStatus) -> String {
    let Some(chain) = v.polled_chain_id else {
        return format!(
            "Open the wallet on chain {} to check balances.",
            v.destination_chain_id
        );
    };
    if v.balance_read_failed {
        return "Couldn’t read balances. Refresh vaults to retry.".into();
    }
    let mut summary = format!(
        "Chain {chain} · {} USDC · {} ETH",
        v.live_usdc_decimal, v.live_eth_decimal
    );
    if let Some(weth) = &v.live_weth_decimal {
        summary.push_str(&format!(" · {weth} WETH"));
    }
    if let Some(reason) = &v.sweep_blocked_reason {
        summary.push_str(&format!(" · {}", sanitize_untrusted(reason)));
    }
    summary
}

pub fn hardware_devices_for_mode(mode: BreakUiMode) -> Vec<HardwareDeviceRow> {
    const FLEX: HardwareDeviceRow = HardwareDeviceRow {
        id: "ledger-flex-usb",
        model: "Ledger Flex",
        transport: "USB HID",
        firmware: "FW v1.2.0 · ETH v1.12.0",
        allowed: true,
        verified: true,
        note: "Vector-verified USB HID framing (physical audit pending).",
    };
    const SAFE_5: HardwareDeviceRow = HardwareDeviceRow {
        id: "trezor-safe5-usb",
        model: "Trezor Safe 5",
        transport: "USB HID",
        firmware: "FW v2.8.7",
        allowed: true,
        verified: true,
        note: "USB HID 452/464 vector-verified; physical audit pending.",
    };
    const NANO_S: HardwareDeviceRow = HardwareDeviceRow {
        id: "ledger-nanos-eol",
        model: "Ledger Nano S (EOL)",
        transport: "USB HID",
        firmware: "FW v2.1.0",
        allowed: false,
        verified: false,
        note: "Blocked by minimum firmware policy: Nano S is end-of-life.",
    };
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![FLEX],
        BreakUiMode::WorstCase => vec![
            NANO_S,
            HardwareDeviceRow {
                id: "ledger-nanox-ble",
                model: "Ledger Nano X",
                transport: "Bluetooth (blocked)",
                firmware: "FW v2.2.4",
                allowed: false,
                verified: false,
                note: "Wireless bridges refused. Connect via USB cable.",
            },
            HardwareDeviceRow {
                id: "trezor-unverified",
                firmware: "Unverified firmware",
                verified: false,
                note: "Firmware unverified; manual device check required.",
                ..SAFE_5
            },
        ],
        BreakUiMode::Huge => vec![FLEX, SAFE_5, NANO_S],
    }
}

pub fn allowances_for_mode(base: &[AllowanceItem], mode: BreakUiMode) -> Vec<AllowanceItem> {
    use AllowanceBadgeState::*;
    match mode {
        BreakUiMode::Normal => base.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One if !base.is_empty() => base.iter().take(1).cloned().collect(),
        BreakUiMode::One => vec![AllowanceItem {
            id: "allow-permit2-usdc".into(),
            token_symbol: "USDC".into(),
            token_decimals: 6,
            token_address: "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48".into(),
            spender_label: "Uniswap Permit2".into(),
            spender_address: "0x000000000022D473030F116dDEE9F6B43aC78BA3".into(),
            amount_display: "Unlimited USDC".into(),
            state: UnlimitedRisk,
        }],
        BreakUiMode::WorstCase => vec![
            AllowanceItem {
                id: "allow-worst-1".into(),
                token_symbol: "USDC.e".into(),
                token_decimals: 6,
                token_address: "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913".into(),
                spender_label: sanitize_untrusted(
                    "Aleksandra Wiśniewska-Kowalczyk Vault\u{202E}evil",
                ),
                spender_address: "0xdeadbeef00000000000000000000000000000000".into(),
                amount_display: "115,792,089,237,316,195,423,570 USDC.e".into(),
                state: UnlimitedRisk,
            },
            AllowanceItem {
                id: "allow-worst-2".into(),
                token_symbol: "wstETH".into(),
                token_decimals: 18,
                token_address: "0x7f39C581F595B53c5cb19bD0b3f8dA6c935E2Ca0".into(),
                spender_label: "northwind-treasury.long-subdomain.eth".into(),
                spender_address: "0x9641d764fc13c8B624c04430C7356C1C7C8102e2".into(),
                amount_display: "0.000000000000000001 wstETH".into(),
                state: RevokePending,
            },
            AllowanceItem {
                id: "allow-worst-3".into(),
                token_symbol: "J".into(),
                token_decimals: 18,
                token_address: "0x1111111111111111111111111111111111111111".into(),
                spender_label: "Jo".into(),
                spender_address: "0x2222222222222222222222222222222222222222".into(),
                amount_display: "0 J".into(),
                state: RevokedVerified,
            },
        ],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|index| {
                let (symbol, decimals) = if index.is_multiple_of(2) {
                    ("USDC", 6)
                } else {
                    ("WETH", 18)
                };
                let (state, amount) = match index % 4 {
                    0 => (UnlimitedRisk, format!("Unlimited {symbol}")),
                    1 => (BoundedActive, format!("{}.00 {symbol}", index % 500 + 1)),
                    2 => (RevokePending, format!("0 {symbol} (pending)")),
                    _ => (RevokedVerified, format!("0 {symbol}")),
                };
                AllowanceItem {
                    id: format!("allow-huge-{index}"),
                    token_symbol: symbol.into(),
                    token_decimals: decimals,
                    token_address: format!("0x{:040x}", index + 0x1000),
                    spender_label: format!("Protocol Spender #{:04}", index + 1),
                    spender_address: format!("0x{:040x}", index + 0x9000),
                    amount_display: amount,
                    state,
                }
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
    PrivateListRow::activity(
        &rec.attempt_id,
        [&rec.headline, &rec.detail, &rec.amount_display],
        rec.outcome,
        hidden,
    )
}

pub fn rail_rows_for_mode_with_live(
    st: &PrivateFundsUiState,
    rail: PrivateFundsRailId,
    mode: BreakUiMode,
    service_live_outcomes: &[ClearSignActivityRecord],
) -> Vec<PrivateListRow> {
    let hidden = st.privacy_shield_hidden;
    let raw = match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::Normal => live_honest_rows(st, rail, hidden, service_live_outcomes),
        BreakUiMode::One => one_sample_row(rail, hidden),
        BreakUiMode::WorstCase => worst_case_rows(rail, hidden),
        BreakUiMode::Huge => huge_rows(rail, hidden),
    };
    let query = st.filter_query.trim().to_ascii_lowercase();
    raw.into_iter().filter(|row| row.matches(&query)).collect()
}

pub struct ActivityEntry {
    pub source: &'static str,
    pub network: &'static str,
    pub updated: String,
    pub row: PrivateListRow,
}

fn transaction_badge(tx: &TxObservation) -> (&'static str, NoticeTone) {
    let outcome = match tx.status {
        TxStatus::PreparedNotSent => return ("Prepared · Not sent", NoticeTone::Neutral),
        TxStatus::Submitted | TxStatus::AwaitingConfirmation => ActivityOutcome::Submitted,
        TxStatus::Confirmed if tx.receipt_verified => ActivityOutcome::Confirmed,
        TxStatus::RevertedWithFees if tx.receipt_verified => ActivityOutcome::RevertedWithFees,
        TxStatus::Expired => ActivityOutcome::Expired,
        _ => ActivityOutcome::OutcomeUnknown,
    };
    activity_outcome_badge(outcome)
}

pub fn wallet_activity(service: &DesktopService) -> Result<Vec<ActivityEntry>, ServiceError> {
    let mut entries = Vec::new();
    for item in service.snapshot()?.inbox {
        let review = service.open_owner_review(&item.proposal_id)?;
        let Some(op) = review.operation else { continue };
        let network = review.plan.chain_context.network_class.persistent_badge();
        let headline = sanitize_untrusted(&review.plan.headline);
        if op.transactions.is_empty()
            && matches!(
                op.execution_stage.as_str(),
                "outcome_unknown" | "reorged_missing" | "submitted" | "dispatch_claimed"
            )
        {
            entries.push(ActivityEntry {
                source: "Transactions",
                network,
                updated: item.updated_at_rfc3339,
                row: PrivateListRow::new(
                    format!("activity-{}-operation", item.proposal_id),
                    format!("{network} · {headline}"),
                    wallet_clear_sign_core::types::UNCERTAIN_DISPATCH_MESSAGE,
                    "",
                    activity_outcome_badge(ActivityOutcome::OutcomeUnknown),
                    None,
                ),
            });
            continue;
        }
        for (index, tx) in op.transactions.into_iter().enumerate() {
            let badge = transaction_badge(&tx);
            entries.push(ActivityEntry {
                source: "Transactions",
                network,
                updated: item.updated_at_rfc3339.clone(),
                row: PrivateListRow::new(
                    format!("activity-{}-{index}", item.proposal_id),
                    format!("{network} · {headline}"),
                    sanitize_untrusted(&tx.tx_ref),
                    tx.fee_charged
                        .and_then(|fee| fee.format_with_unit(DisplayLocale::EnUs).ok())
                        .map(|fee| format!("Fee {fee}"))
                        .unwrap_or_default(),
                    badge,
                    None,
                ),
            });
        }
    }
    let review_network = if service.is_fixture_mode() {
        "Fixture"
    } else {
        ""
    };
    for rec in service.list_clear_sign_outcomes() {
        entries.push(ActivityEntry {
            source: if rec.outcome == ActivityOutcome::PreviewDryRun {
                "Previews"
            } else {
                "Reviews"
            },
            network: review_network,
            row: live_clear_sign_row(&rec, false),
            updated: rec.updated_at,
        });
    }
    entries.sort_by(|a, b| b.updated.cmp(&a.updated));
    Ok(entries)
}

// Export only typed fields. Titles, details, hashes and memos can all contain private data.
pub fn activity_csv<'a>(entries: impl Iterator<Item = &'a ActivityEntry>) -> String {
    use cloak_core::cloud_usage::csv_formula_safe;
    fn amount_only(value: &str) -> &str {
        match value.split_once(' ') {
            Some((n, "USDC" | "ETH" | "USDC.e" | "ZEC" | "TAZ" | "EUR" | "xDAI"))
                if parse_checked_decimal(n, 18).is_ok() =>
            {
                value
            }
            _ if value.is_empty() => "",
            _ => "[REDACTED]",
        }
    }
    let mut csv = String::from("updated,source,network,status,amount,fee\r\n");
    for entry in entries {
        let when = chrono::DateTime::parse_from_rfc3339(&entry.updated)
            .map(|date| date.to_rfc3339())
            .unwrap_or_default();
        let value = entry.row.trailing_value.as_str();
        let (amount, fee) = match value.strip_prefix("Fee ") {
            Some(fee) => ("", fee),
            None => (value, ""),
        };
        let fields = [
            when.as_str(),
            entry.source,
            entry.network,
            &entry.row.status_label,
            amount_only(amount),
            amount_only(fee),
        ];
        csv.push_str(&fields.map(csv_formula_safe).join(","));
        csv.push_str("\r\n");
    }
    csv
}

fn live_honest_rows(
    st: &PrivateFundsUiState,
    rail: PrivateFundsRailId,
    hidden: bool,
    service_live_outcomes: &[ClearSignActivityRecord],
) -> Vec<PrivateListRow> {
    use NoticeTone as T;
    let rail_key = format!("{rail:?}");
    let mut rows: Vec<PrivateListRow> = service_live_outcomes
        .iter()
        .filter(|record| record.rail_key == rail_key)
        .map(|record| live_clear_sign_row(record, hidden))
        .collect();
    for record in &st.dry_run_records {
        if rail == PrivateFundsRailId::Overview || record.rail == rail {
            rows.push(PrivateListRow::activity(
                &record.id,
                [&record.headline, &record.detail, &record.amount_display],
                ActivityOutcome::PreviewDryRun,
                hidden,
            ));
        }
    }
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
                    hidden,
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
