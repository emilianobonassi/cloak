//! Dev-only `/break-ui` worst-case data fixtures for Cloud & Credits.
//! Swaps data cleanly at the fixture boundary (`BreakUiMode`: Normal, WorstCase, Empty, One, Huge).

use chrono::{DateTime, Duration, Utc};
use cloak_core::cloud_usage::{
    CloudActivityEvent, CloudCostSource, CloudFundingKind, CloudUsageStatus,
};
use cloak_ui_kit::BreakUiMode;

#[derive(Debug, Clone)]
pub struct DailySpendPoint {
    pub day_label: String,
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

pub fn build_rail_balances(mode: BreakUiMode) -> Vec<RailBalanceFixture> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![rail(
            "Base",
            "USDC",
            "$1.00",
            "Venice x402 / Surplus Permit2",
            false,
        )],
        BreakUiMode::WorstCase => vec![
            rail(
                "Base Mainnet · Self-Custodial Treasury Rail",
                "USDC (ERC-20 / EIP-3009 Gasless)",
                "$1,284,992.48",
                "Venice x402 · Surplus Permit2 · 0x71C7656EC7ab88b098defB751B7401B5f6d8976F",
                false,
            ),
            rail(
                "Tempo (Chain 4217)",
                "USDC.e",
                "$0.0042",
                "Boundless MPP channel · Aleksandra Wiśniewska-Kowalczyk",
                false,
            ),
            rail(
                "Arc Bridge (Chain 5042)",
                "USDC",
                "$84,210.00",
                "Circle Gateway + CCTP burn/claim lifecycle active",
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
                "API key credit bucket; never summed into on-chain spendable wallet total.",
                true,
            ),
        ],
        BreakUiMode::Normal | BreakUiMode::Huge => vec![
            rail(
                "Base",
                "USDC",
                "$42.50",
                "Venice x402 & Surplus Permit2",
                false,
            ),
            rail("Tempo", "USDC.e", "$18.00", "Boundless MPP channels", false),
            rail("Arc", "USDC", "$25.00", "Circle Gateway & CCTP", false),
            rail(
                "Ethereum",
                "ETH",
                "0.025000 ETH",
                "zkAPI unlinkable deposit (macOS Sealed VM)",
                false,
            ),
            rail(
                "Venice Account",
                "DIEM + USD",
                "4.75 DIEM · $12.50",
                "Account credit bucket (separate from on-chain wallet total)",
                true,
            ),
        ],
    }
}

pub fn build_cloud_activity_events(mode: BreakUiMode) -> Vec<CloudActivityEvent> {
    let now = Utc::now();
    match mode {
        BreakUiMode::Empty => Vec::new(),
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
                note: Some(
                    "Stream interrupted after 1,420 tokens; cost stays pending until reconciled.",
                ),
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
        BreakUiMode::Normal => {
            let specs: &[(&str, &str, &str, CloudFundingKind, u64, &str)] = &[
                (
                    "near",
                    "Qwen/Qwen3.8-27B",
                    "Cloak Chat",
                    CloudFundingKind::AccountCredit,
                    18_400,
                    "NEAR E2EE v4",
                ),
                (
                    "venice",
                    "venice-uncensored",
                    "Claude Code",
                    CloudFundingKind::AccountCredit,
                    12_100,
                    "Venice DIEM",
                ),
                (
                    "pearl",
                    "meta-llama/Llama-3.3-70B-Instruct",
                    "Hermes",
                    CloudFundingKind::AccountCredit,
                    38_000,
                    "Pearl Enterprise EU",
                ),
                (
                    "blackthorn",
                    "qwen4-35b-a3b-bllm",
                    "Cloak Chat",
                    CloudFundingKind::AccountCredit,
                    21_600,
                    "Blackthorn GPU-CC",
                ),
                (
                    "surplus",
                    "anthropic/claude-sonnet-4.5:zdr",
                    "OpenCode",
                    CloudFundingKind::WalletPayment,
                    64_000,
                    "Base USDC Permit2",
                ),
                (
                    "malibu",
                    "glm-5.3-flash-uncensored",
                    "Aider",
                    CloudFundingKind::AccountCredit,
                    0,
                    "Malibu Free Tier",
                ),
                (
                    "orbio_incognito",
                    "deepseek/deepseek-v3.2",
                    "Cloak Chat",
                    CloudFundingKind::AccountCredit,
                    15_200,
                    "Orbio Incognito TEE",
                ),
                (
                    "openrouter",
                    "anthropic/claude-sonnet-4.5",
                    "Codex",
                    CloudFundingKind::AccountCredit,
                    51_000,
                    "OpenRouter ZDR",
                ),
                (
                    "phala",
                    "deepseek/deepseek-v3",
                    "Cloak Chat",
                    CloudFundingKind::AccountCredit,
                    14_900,
                    "Phala Verified TEE",
                ),
                (
                    "tempo",
                    "boundless/llama-3.3-70b",
                    "Goose",
                    CloudFundingKind::WalletPayment,
                    27_300,
                    "Tempo USDC.e",
                ),
            ];
            specs
                .iter()
                .enumerate()
                .map(|(ix, &(prov, model, app, fk, cost, rail_label))| {
                    build_event(EventSeed {
                        id: format!("ev-norm-{}", ix + 1),
                        timestamp: now - Duration::hours((ix as i64) * 18 + 2),
                        source: if app == "Cloak Chat" { "chat" } else { "app" },
                        app_name: app,
                        provider: prov,
                        model,
                        funding_kind: fk,
                        cost_source: CloudCostSource::Reported,
                        status: CloudUsageStatus::Settled,
                        compute_micro_usd: Some(cost),
                        diem_micro_usd: (prov == "venice").then_some(cost),
                        rail_label,
                        note: None,
                    })
                })
                .collect()
        }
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

pub fn build_30d_spend_series(events: &[CloudActivityEvent]) -> Vec<DailySpendPoint> {
    let now = Utc::now().date_naive();
    let mut buckets: Vec<(String, u64, usize)> = (0..14)
        .rev()
        .map(|d| {
            (
                (now - Duration::days(d * 2)).format("%b %d").to_string(),
                0,
                0,
            )
        })
        .collect();
    for ev in events {
        let age_days = (now - ev.timestamp.date_naive()).num_days().clamp(0, 27) as usize;
        if let Some(slot) = buckets.get_mut(13usize.saturating_sub(age_days / 2)) {
            slot.1 = slot
                .1
                .saturating_add(ev.compute_value_micro_usd.unwrap_or(0));
            slot.2 += 1;
        }
    }
    buckets
        .into_iter()
        .map(|(day_label, micros, turns)| DailySpendPoint {
            day_label,
            usd_f64: (micros as f64) / 1_000_000.0,
            turns,
        })
        .collect()
}

fn build_event(s: EventSeed<'_>) -> CloudActivityEvent {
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
        usd_credits_micro_usd: (s.funding_kind == CloudFundingKind::AccountCredit)
            .then_some(s.compute_micro_usd)
            .flatten(),
        eth_spent_gwei: None,
        rail_label: s.rail_label.into(),
        note: s.note.map(str::to_owned),
    }
}
