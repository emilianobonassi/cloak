//! Dev-only `/break-ui` preview fixtures for Cloud & Credits.
//!
//! Honesty contract: `BreakUiMode::Normal` NEVER fabricates balances, spend, traces, or pool
//! telemetry. Synthetic fixtures are strictly confined to explicit dev preview modes
//! (`BreakUiMode::One`, `WorstCase`, `Huge`).

use super::state::NearTraceRow;
use chrono::{DateTime, Duration, Utc};
use cloak_core::cloud_usage::{
    ActivityRangeFilter, CloudActivityEvent, CloudCostSource, CloudFundingKind, CloudUsageStatus,
};
use cloak_ui_kit::BreakUiMode;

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

struct EventSeed<'a> {
    id: String,
    timestamp: DateTime<Utc>,
    source: &'a str,
    app_name: &'a str,
    provider: &'a str,
    model: &'a str,
    funding_kind: CloudFundingKind,
    cost_source: CloudCostSource,
    status: CloudUsageStatus,
    compute_micro_usd: Option<u64>,
    diem_micro_usd: Option<u64>,
    rail_label: &'a str,
    note: Option<&'a str>,
}

fn rail(name: &str, asset: &str, amount: &str, note: &str, separate: bool) -> RailBalanceFixture {
    RailBalanceFixture {
        rail_name: name.into(),
        asset_label: asset.into(),
        amount_display: amount.into(),
        note: note.into(),
        separate_from_wallet: separate,
    }
}

/// Returns rail balances: STRICTLY empty in `Normal`/`Empty` (zero fabricated live balances!).
pub fn build_rail_balances(mode: BreakUiMode) -> Vec<RailBalanceFixture> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![rail(
            "Base",
            "USDC",
            "$1.00",
            "Preview · Venice x402 / Surplus Permit2",
            false,
        )],
        BreakUiMode::WorstCase => vec![
            rail(
                "Base Mainnet · Self-Custodial Treasury Rail",
                "USDC (ERC-20 / EIP-3009 Gasless)",
                "$1,284,992.48",
                "Venice x402 · 0x71C7656EC7ab88b098defB751B7401B5f6d8976F",
                false,
            ),
            rail(
                "Tempo (Chain 4217)",
                "USDC.e",
                "$0.0042",
                "Boundless MPP · Aleksandra Wiśniewska-Kowalczyk",
                false,
            ),
            rail(
                "Arc Bridge (Chain 5042)",
                "USDC",
                "$84,210.00",
                "Circle Gateway + CCTP burn/claim lifecycle preview",
                false,
            ),
            rail(
                "Ethereum (zkAPI)",
                "ETH",
                "0.048500 ETH",
                "Unlinkable ticket pool · expires in 6 days (Tor required)",
                false,
            ),
            rail(
                "Venice Account Credits (Separate from Wallet)",
                "DIEM + USD",
                "14.25 DIEM · $19.50 USD",
                "API key credit bucket; never summed into on-chain wallet total.",
                true,
            ),
        ],
        BreakUiMode::Huge => vec![
            rail(
                "Base",
                "USDC",
                "$42.50",
                "Preview · Venice x402 & Surplus",
                false,
            ),
            rail(
                "Tempo",
                "USDC.e",
                "$18.00",
                "Preview · Boundless MPP",
                false,
            ),
            rail(
                "Arc",
                "USDC",
                "$25.00",
                "Preview · Circle Gateway & CCTP",
                false,
            ),
            rail(
                "Ethereum",
                "ETH",
                "0.025000 ETH",
                "Preview · zkAPI deposit",
                false,
            ),
            rail(
                "Venice Account",
                "DIEM + USD",
                "4.75 DIEM · $12.50",
                "Preview · Account credit bucket (separate from wallet)",
                true,
            ),
        ],
    }
}

/// Returns cloud activity events: STRICTLY empty in `Normal`/`Empty` (zero fabricated spend!).
pub fn build_cloud_activity_events(mode: BreakUiMode) -> Vec<CloudActivityEvent> {
    let now = Utc::now();
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![build_event(EventSeed {
            id: "ev-001".into(),
            timestamp: now - Duration::minutes(12),
            source: "chat",
            app_name: "Cloak Chat",
            provider: "near",
            model: "Qwen/Qwen3.8-27B",
            funding_kind: CloudFundingKind::AccountCredit,
            cost_source: CloudCostSource::Reported,
            status: CloudUsageStatus::Settled,
            compute_micro_usd: Some(14_200),
            diem_micro_usd: None,
            rail_label: "NEAR E2EE v4",
            note: None,
        })],
        BreakUiMode::WorstCase => vec![
            build_event(EventSeed {
                id: "ev-wc-1".into(),
                timestamp: now - Duration::minutes(4),
                source: "app",
                app_name: "Aleksandra Wiśniewska-Kowalczyk · bartholomew.fitzgerald@northwind.example",
                provider: "blackthorn",
                model: "arcium-confidential-gpu-cc/qwen4-35b-a3b-abliterated-fp8-mtp-20261216",
                funding_kind: CloudFundingKind::AccountCredit,
                cost_source: CloudCostSource::Reported,
                status: CloudUsageStatus::Settled,
                compute_micro_usd: Some(1_482_900),
                diem_micro_usd: None,
                rail_label: "Arcium Blackthorn GPU-CC",
                note: Some("HTTP 429 retry recovered before first token · Policy SHA-256 verified"),
            }),
            build_event(EventSeed {
                id: "ev-wc-2".into(),
                timestamp: now - Duration::hours(3),
                source: "chat",
                app_name: "Jo",
                provider: "pearl",
                model: "enterprise-eu-frankfurt-cluster-01/meta-llama-3.3-70b-instruct-zdr",
                funding_kind: CloudFundingKind::AccountCredit,
                cost_source: CloudCostSource::Unknown,
                status: CloudUsageStatus::Unresolved,
                compute_micro_usd: None,
                diem_micro_usd: None,
                rail_label: "Pearl Enterprise EU",
                note: Some("Stream interrupted; cost stays pending until reconciled."),
            }),
            build_event(EventSeed {
                id: "ev-wc-3".into(),
                timestamp: now - Duration::days(2),
                source: "app",
                app_name: "Claude Code · 日本語プロジェクト",
                provider: "venice",
                model: "venice-uncensored",
                funding_kind: CloudFundingKind::AccountCredit,
                cost_source: CloudCostSource::Reported,
                status: CloudUsageStatus::Settled,
                compute_micro_usd: Some(9_500),
                diem_micro_usd: Some(9_500),
                rail_label: "Venice DIEM",
                note: None,
            }),
            build_event(EventSeed {
                id: "ev-wc-4".into(),
                timestamp: now - Duration::days(6),
                source: "chat",
                app_name: "=CMD|'calc'!A0",
                provider: "surplus",
                model: "anthropic/claude-sonnet-4.5:zdr",
                funding_kind: CloudFundingKind::WalletPayment,
                cost_source: CloudCostSource::Estimated,
                status: CloudUsageStatus::Estimated,
                compute_micro_usd: Some(42_500),
                diem_micro_usd: None,
                rail_label: "Base USDC Permit2",
                note: Some("Strict :zdr pinned · CSV formula injection neutralized on export."),
            }),
        ],
        BreakUiMode::Huge => {
            let providers = [
                (
                    "near",
                    "Qwen/Qwen3.8-27B",
                    "NEAR E2EE v4",
                    CloudFundingKind::AccountCredit,
                ),
                (
                    "venice",
                    "venice-uncensored",
                    "Venice DIEM",
                    CloudFundingKind::AccountCredit,
                ),
                (
                    "pearl",
                    "Llama-3.3-70B-EU",
                    "Pearl Enterprise EU",
                    CloudFundingKind::AccountCredit,
                ),
                (
                    "blackthorn",
                    "qwen4-35b-a3b-bllm",
                    "Blackthorn GPU-CC",
                    CloudFundingKind::AccountCredit,
                ),
                (
                    "surplus",
                    "claude-sonnet-4.5:zdr",
                    "Base USDC Permit2",
                    CloudFundingKind::WalletPayment,
                ),
                (
                    "malibu",
                    "glm-5.3-flash-uncensored",
                    "Malibu Apple Silicon",
                    CloudFundingKind::AccountCredit,
                ),
                (
                    "openrouter",
                    "claude-sonnet-4.5",
                    "OpenRouter ZDR",
                    CloudFundingKind::AccountCredit,
                ),
                (
                    "phala",
                    "deepseek-v3-tee",
                    "Phala ACI TEE",
                    CloudFundingKind::AccountCredit,
                ),
            ];
            (0..1_050usize)
                .map(|i| {
                    let (prov, model, rail_label, fk) = providers[i % providers.len()];
                    let cost = ((i as u64 * 1_733) % 85_000) + 1_200;
                    let unresolved = i % 47 == 0;
                    build_event(EventSeed {
                        id: format!("ev-huge-{i:04}"),
                        timestamp: now - Duration::minutes((i as i64) * 38),
                        source: if i % 3 == 0 { "chat" } else { "app" },
                        app_name: if i % 3 == 0 {
                            "Cloak Chat"
                        } else {
                            "Claude Code"
                        },
                        provider: prov,
                        model,
                        funding_kind: fk,
                        cost_source: if unresolved {
                            CloudCostSource::Unknown
                        } else {
                            CloudCostSource::Reported
                        },
                        status: if unresolved {
                            CloudUsageStatus::Unresolved
                        } else {
                            CloudUsageStatus::Settled
                        },
                        compute_micro_usd: (!unresolved).then_some(cost),
                        diem_micro_usd: (prov == "venice" && !unresolved).then_some(cost),
                        rail_label,
                        note: None,
                    })
                })
                .collect()
        }
    }
}

/// Returns preview NEAR AI traces strictly in explicit dev preview modes (`Normal`/`Empty` = empty).
pub fn preview_near_traces(mode: BreakUiMode) -> Vec<NearTraceRow> {
    match mode {
        BreakUiMode::Normal | BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![sample_near_trace(
            "near-tr-01",
            "Qwen/Qwen3.8-27B",
            "Stage 2 · Authenticated E2EE v4 stream",
            412,
        )],
        BreakUiMode::WorstCase | BreakUiMode::Huge => vec![
            sample_near_trace(
                "near-tr-01",
                "Qwen/Qwen3.8-27B",
                "Stage 2 · Authenticated E2EE v4 stream",
                412,
            ),
            sample_near_trace(
                "near-tr-02",
                "deepseek-ai/DeepSeek-V3.1",
                "Stage 1 · Enclave attestation verified",
                538,
            ),
        ],
    }
}

fn sample_near_trace(id: &str, model: &str, stage: &str, latency_ms: u32) -> NearTraceRow {
    NearTraceRow {
        id: id.into(),
        model: model.into(),
        stage_label: stage.into(),
        tdx_verified: true,
        ed25519_verified: true,
        gateway_tls_sha256:
            "sha256:9f4e2a8c7d10b4c6f891a2e554d0c7e138b6a192e5f0d8a3c4b712e904a6c11f".into(),
        wire_receipt_sha256:
            "sha256:3c7d91e2058ab4c16f0a4e91c22d84a7b9f3c610e2d4a8815c7b2f0e9183a4d2".into(),
        latency_ms,
    }
}

/// Buckets cloud spend strictly within the active `ActivityRangeFilter` (never clamps stale events
/// into the oldest bar!).
pub fn build_spend_series(
    events: &[CloudActivityEvent],
    range: ActivityRangeFilter,
    now: DateTime<Utc>,
) -> Vec<SpendBucketPoint> {
    let (bucket_count, span_secs, fmt) = match range {
        ActivityRangeFilter::Today => (12usize, 2 * 3600i64, "%H:00"),
        ActivityRangeFilter::SevenDays => (7usize, 86_400i64, "%b %d"),
        ActivityRangeFilter::ThirtyDays => (15usize, 2 * 86_400i64, "%b %d"),
        ActivityRangeFilter::All => (12usize, 3 * 86_400i64, "%b %d"),
    };
    let window_secs = (bucket_count as i64) * span_secs;
    let mut buckets: Vec<(String, u64, usize)> = (0..bucket_count)
        .rev()
        .map(|i| {
            let ts = now - Duration::seconds((i as i64) * span_secs);
            (ts.format(fmt).to_string(), 0, 0)
        })
        .collect();

    for ev in events {
        if matches!(
            ev.status,
            CloudUsageStatus::Released | CloudUsageStatus::Failed
        ) {
            continue;
        }
        let age_secs = (now - ev.timestamp).num_seconds();
        if age_secs < 0 || (range != ActivityRangeFilter::All && age_secs >= window_secs) {
            continue;
        }
        let offset = (age_secs / span_secs).min((bucket_count - 1) as i64) as usize;
        if let Some(slot) = buckets.get_mut((bucket_count - 1).saturating_sub(offset)) {
            slot.1 = slot
                .1
                .saturating_add(ev.compute_value_micro_usd.unwrap_or(0));
            slot.2 += 1;
        }
    }

    buckets
        .into_iter()
        .map(|(label, micros, turns)| SpendBucketPoint {
            label,
            usd_f64: (micros as f64) / 1_000_000.0,
            turns,
        })
        .collect()
}

fn build_event(s: EventSeed<'_>) -> CloudActivityEvent {
    // Strictly separate DIEM credits from USD account credits to prevent double-counting!
    let usd_credits_micro_usd = if s.funding_kind == CloudFundingKind::AccountCredit {
        match (s.compute_micro_usd, s.diem_micro_usd) {
            (Some(c), Some(d)) => c.checked_sub(d).filter(|&u| u > 0),
            (Some(c), None) => Some(c),
            (None, _) => None,
        }
    } else {
        None
    };
    CloudActivityEvent {
        id: s.id,
        timestamp: s.timestamp,
        source: s.source.into(),
        app_name: s.app_name.into(),
        provider: s.provider.into(),
        model: s.model.into(),
        funding_kind: s.funding_kind,
        cost_source: s.cost_source,
        status: s.status,
        prompt_tokens: Some(1_240),
        completion_tokens: Some(418),
        compute_value_micro_usd: s.compute_micro_usd,
        diem_credits_micro_usd: s.diem_micro_usd,
        usd_credits_micro_usd,
        eth_spent_gwei: None,
        rail_label: s.rail_label.into(),
        note: s.note.map(str::to_owned),
    }
}
