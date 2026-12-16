//! Dev-only `/break-ui` preview fixtures for Cloud & Credits.
//! `BreakUiMode::Normal` and `BreakUiMode::Empty` NEVER fabricate balances, spend, or traces.

use super::state::NearTraceRow;
use chrono::{DateTime, Duration, Utc};
use cloak_core::cloud_usage::{
    ActivityRangeFilter, CloudActivityEvent, CloudCostSource, CloudFundingKind, CloudUsageStatus,
};
use cloak_ui_kit::{BreakUiMode, WORST_HASH, pick, pipe_parse};

#[derive(Debug, Clone)]
pub struct SpendBucketPoint {
    pub label: String,
    pub usd_f64: f64,
    pub turns: usize,
}

#[derive(Debug, Clone)]
pub struct RailBalanceFixture {
    pub rail_name: String,
    pub asset_label: String,
    pub amount_display: String,
    pub note: String,
    pub separate_from_wallet: bool,
}

pub fn build_rail_balances(mode: BreakUiMode) -> Vec<RailBalanceFixture> {
    const WORST: &[&str] = &[
        "Base Mainnet · Treasury Rail|USDC (EIP-3009)|$1,284,992.48|Venice x402 · 0x71C7656EC7ab88b098defB751B7401B5f6d8976F|0",
        "Tempo (Chain 4217)|USDC.e|$0.0042|Boundless MPP · Aleksandra Wiśniewska-Kowalczyk|0",
        "Arc Bridge (Chain 5042)|USDC|$84,210.00|Circle Gateway + CCTP lifecycle preview|0",
        "Ethereum (zkAPI)|ETH|0.048500 ETH|Unlinkable ticket pool · expires in 6d (Tor)|0",
        "Venice Account Credits (Separate)|DIEM + USD|14.25 DIEM · $19.50|API key bucket; never summed into wallet.|1",
    ];
    const HUGE: &[&str] = &[
        "Base|USDC|$42.50|Preview · Venice x402 & Surplus|0",
        "Tempo|USDC.e|$18.00|Preview · Boundless MPP|0",
        "Arc|USDC|$25.00|Preview · Circle Gateway & CCTP|0",
        "Ethereum|ETH|0.025000 ETH|Preview · zkAPI deposit|0",
        "Venice Account|DIEM + USD|4.75 DIEM · $12.50|Preview · Account credit bucket|1",
    ];
    let rows: &[&str] = match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => &[],
        BreakUiMode::One => &["Base|USDC|$1.00|Preview · Venice x402 / Surplus|0"],
        BreakUiMode::WorstCase => WORST,
        BreakUiMode::Huge => HUGE,
    };
    pipe_parse(rows, 5, |p| RailBalanceFixture {
        rail_name: p[0].into(),
        asset_label: p[1].into(),
        amount_display: p[2].into(),
        note: p[3].into(),
        separate_from_wallet: p[4] == "1",
    })
}

fn mk_ev(
    id: String,
    timestamp: DateTime<Utc>,
    meta: (&str, &str, &str, &str, &str),
    ks: (CloudFundingKind, CloudUsageStatus),
    costs: (Option<u64>, Option<u64>),
    note: Option<&str>,
) -> CloudActivityEvent {
    let usd = (ks.0 == CloudFundingKind::AccountCredit)
        .then(|| match costs {
            (Some(c), Some(d)) => c.checked_sub(d).filter(|&u| u > 0),
            (Some(c), None) => Some(c),
            (None, _) => None,
        })
        .flatten();
    let cost_source = match ks.1 {
        CloudUsageStatus::Unresolved => CloudCostSource::Unknown,
        CloudUsageStatus::Estimated => CloudCostSource::Estimated,
        _ => CloudCostSource::Reported,
    };
    CloudActivityEvent {
        id,
        timestamp,
        source: meta.0.into(),
        app_name: meta.1.into(),
        provider: meta.2.into(),
        model: meta.3.into(),
        funding_kind: ks.0,
        cost_source,
        status: ks.1,
        prompt_tokens: Some(1_240),
        completion_tokens: Some(418),
        compute_value_micro_usd: costs.0,
        diem_credits_micro_usd: costs.1,
        usd_credits_micro_usd: usd,
        eth_spent_gwei: None,
        rail_label: meta.4.into(),
        note: note.map(str::to_owned),
    }
}

pub fn build_cloud_activity_events(mode: BreakUiMode) -> Vec<CloudActivityEvent> {
    use CloudFundingKind::{AccountCredit as Acct, WalletPayment as Wal};
    use CloudUsageStatus::{Estimated as Est, Settled as Set, Unresolved as Unr};
    let now = Utc::now();
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![mk_ev(
            "ev-001".into(),
            now - Duration::minutes(12),
            (
                "chat",
                "Cloak Chat",
                "near",
                "Qwen/Qwen3.8-27B",
                "NEAR E2EE v4",
            ),
            (Acct, Set),
            (Some(14_200), None),
            None,
        )],
        BreakUiMode::WorstCase => [
            (
                "ev-wc-1",
                4i64,
                (
                    "app",
                    "Aleksandra Wiśniewska-Kowalczyk · bartholomew@northwind.example",
                    "blackthorn",
                    "arcium-gpu-cc/qwen4-35b-a3b-fp8",
                    "Blackthorn GPU-CC",
                ),
                (Acct, Set),
                (Some(1_482_900), None),
                Some("Policy SHA-256 verified"),
            ),
            (
                "ev-wc-2",
                180,
                (
                    "chat",
                    "Jo",
                    "pearl",
                    "enterprise-eu-01/llama-3.3-70b-zdr",
                    "Pearl Enterprise EU",
                ),
                (Acct, Unr),
                (None, None),
                Some("Stream interrupted; cost pending."),
            ),
            (
                "ev-wc-3",
                2880,
                (
                    "app",
                    "Claude Code · 日本語プロジェクト",
                    "venice",
                    "venice-uncensored",
                    "Venice DIEM",
                ),
                (Acct, Set),
                (Some(9_500), Some(9_500)),
                None,
            ),
            (
                "ev-wc-4",
                8640,
                (
                    "chat",
                    "=CMD|'calc'!A0",
                    "surplus",
                    "anthropic/claude-sonnet-4.5:zdr",
                    "Base USDC Permit2",
                ),
                (Wal, Est),
                (Some(42_500), None),
                Some("Strict :zdr · CSV formula neutralized."),
            ),
        ]
        .into_iter()
        .map(|(id, m, meta, ks, c, n)| mk_ev(id.into(), now - Duration::minutes(m), meta, ks, c, n))
        .collect(),
        BreakUiMode::Huge => {
            const PROVS: &[(&str, &str, &str, CloudFundingKind)] = &[
                ("near", "Qwen/Qwen3.8-27B", "NEAR E2EE v4", Acct),
                ("venice", "venice-uncensored", "Venice DIEM", Acct),
                ("pearl", "Llama-3.3-70B-EU", "Pearl Enterprise EU", Acct),
                (
                    "blackthorn",
                    "qwen4-35b-a3b-bllm",
                    "Blackthorn GPU-CC",
                    Acct,
                ),
                ("surplus", "claude-sonnet-4.5:zdr", "Base USDC Permit2", Wal),
                (
                    "malibu",
                    "glm-5.3-flash-uncensored",
                    "Malibu Apple Silicon",
                    Acct,
                ),
                (
                    "gray",
                    "deepseek/deepseek-v4.1-flash",
                    "MegaETH Gray.ai (gCREDIT)",
                    Acct,
                ),
                ("antseed", "qwen3-32b-instruct", "Antseed P2P Buyer", Wal),
                ("phala", "deepseek-v3-tee", "Phala ACI TEE", Acct),
            ];
            (0..1_050usize)
                .map(|i| {
                    let (prov, model, rail, fk) = PROVS[i % PROVS.len()];
                    let (cost, unr) = (((i as u64 * 1_733) % 85_000) + 1_200, i % 47 == 0);
                    let (src, app) = (
                        pick(i % 3 == 0, "chat", "app"),
                        pick(i % 3 == 0, "Cloak Chat", "Claude Code"),
                    );
                    mk_ev(
                        format!("ev-huge-{i:04}"),
                        now - Duration::minutes((i as i64) * 38),
                        (src, app, prov, model, rail),
                        (fk, if unr { Unr } else { Set }),
                        (
                            (!unr).then_some(cost),
                            (prov == "venice" && !unr).then_some(cost),
                        ),
                        None,
                    )
                })
                .collect()
        }
    }
}

pub fn preview_near_traces(mode: BreakUiMode) -> Vec<NearTraceRow> {
    const ALL: &[(&str, &str, &str, u32)] = &[
        (
            "near-tr-01",
            "Qwen/Qwen3.8-27B",
            "Stage 2 · Authenticated E2EE v4 stream",
            412,
        ),
        (
            "near-tr-02",
            "deepseek-ai/DeepSeek-V3.1",
            "Stage 1 · Enclave attestation verified",
            538,
        ),
    ];
    let n = match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => 0,
        BreakUiMode::One => 1,
        BreakUiMode::WorstCase | BreakUiMode::Huge => 2,
    };
    ALL[..n]
        .iter()
        .map(|&(id, model, stage, latency_ms)| NearTraceRow {
            id: id.into(),
            model: model.into(),
            stage_label: stage.into(),
            tdx_verified: true,
            ed25519_verified: true,
            gateway_tls_sha256: WORST_HASH.into(),
            wire_receipt_sha256:
                "sha256:3c7d91e2058ab4c16f0a4e91c22d84a7b9f3c610e2d4a8815c7b2f0e9183a4d2".into(),
            latency_ms,
        })
        .collect()
}

pub fn build_spend_series(
    events: &[CloudActivityEvent],
    range: ActivityRangeFilter,
    now: DateTime<Utc>,
) -> Vec<SpendBucketPoint> {
    let (count, span, fmt) = match range {
        ActivityRangeFilter::Today => (12usize, 7_200i64, "%H:00"),
        ActivityRangeFilter::SevenDays => (7, 86_400, "%b %d"),
        ActivityRangeFilter::ThirtyDays => (15, 172_800, "%b %d"),
        ActivityRangeFilter::All => (12, 259_200, "%b %d"),
    };
    let window = (count as i64) * span;
    let mut buckets: Vec<(String, u64, usize)> = (0..count)
        .rev()
        .map(|i| {
            (
                (now - Duration::seconds(i as i64 * span))
                    .format(fmt)
                    .to_string(),
                0,
                0,
            )
        })
        .collect();
    for ev in events {
        if matches!(
            ev.status,
            CloudUsageStatus::Released | CloudUsageStatus::Failed
        ) {
            continue;
        }
        let age = (now - ev.timestamp).num_seconds();
        if age < 0 || (range != ActivityRangeFilter::All && age >= window) {
            continue;
        }
        let offset = (age / span).min((count - 1) as i64) as usize;
        if let Some(slot) = buckets.get_mut((count - 1).saturating_sub(offset)) {
            slot.1 = slot
                .1
                .saturating_add(ev.compute_value_micro_usd.unwrap_or(0));
            slot.2 += 1;
        }
    }
    buckets
        .into_iter()
        .map(|(label, m, turns)| SpendBucketPoint {
            label,
            usd_f64: m as f64 / 1_000_000.0,
            turns,
        })
        .collect()
}
