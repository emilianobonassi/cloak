//! Phase 3 Verified Private Swaps (CoW Protocol & Across) and 1-Click
//! "Fund Private AI From Shielded Pool" (`zkapi_eth`, `venice_base_usdc`,
//! `boundless_tempo_usdce`).
//!
//! Security invariants enforced fail-closed:
//! 1. Canonical SHA-256 exact quote binding (`cloak.private_swap_quote.v1` and
//!    `cloak.private_ai_fund_quote.v1`, `\u{1F}`-delimited — matching macOS Phase 3A
//!    and Windows Phase 3B byte-for-byte).
//! 2. Single-use quote consumption persisted in encrypted `.state2` (`consumed_quote_hashes`).
//! 3. Fresh, monotonic, never-reused ephemeral HD addresses (`m/44'/60'/1984'/1'/<index>`)
//!    strictly disjoint from the user's main EOA (`used_ephemeral_addresses` persisted in `.state2`).
//! 4. On-chain Chainlink `AggregatorV3Interface` freshness, non-zero positive answer,
//!    future-skew (<= 120s), slippage (<= 300 bps), price impact (<= 500 bps), fee ratio
//!    (<= 1500 bps), and oracle deviation (<= 250 bps) verification.
//! 5. Isolated Tor circuit ID per swap and Private AI funding operation (`http::build_client`).

use std::time::Duration;

use alloy::primitives::{Address, U256};
use rand::{TryRng, rngs::SysRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    action::hex_address,
    broadcast::ChainlinkReading,
    http,
    protocol::{
        ChainlinkOracleReference, Code, Failure, PrivateAIFundingExecuteRequest,
        PrivateAIFundingQuote, PrivateSwapExecuteRequest, PrivateSwapQuote,
        PrivateSwapQuoteRequest,
    },
};

/// Hard maximum slippage ceiling (3.00% = 300 bps).
pub const HARD_MAX_SLIPPAGE_BPS: u32 = 300;
/// Hard maximum price impact ceiling (5.00% = 500 bps).
pub const HARD_MAX_PRICE_IMPACT_BPS: u32 = 500;
/// Hard maximum fee ratio vs source amount (15.00% = 1500 bps).
pub const HARD_MAX_FEE_RATIO_BPS: u32 = 1_500;
/// Maximum allowed divergence between quoted rate and Chainlink reference rate (2.50% = 250 bps).
pub const MAX_ORACLE_DEVIATION_BPS: u32 = 250;
/// Maximum allowed future timestamp skew on Chainlink oracle responses.
pub const MAX_ORACLE_FUTURE_SKEW_SECS: i64 = 120;
/// Maximum allowed Chainlink heartbeat ceiling (24h + 5m) to reject spoofed staleness windows.
pub const MAX_ORACLE_HEARTBEAT_SECS: i64 = 86_700;
/// Quote lifetime in seconds (5 minutes).
pub const QUOTE_LIFETIME_SECS: i64 = 300;
/// Hard upper ceiling on accepted quote lifetime (30 minutes) to reject unbounded far-future TTLs.
pub const MAX_QUOTE_LIFETIME_SECS: i64 = 1_800;

/// Clamps an optional upstream quote deadline (`validTo` / `fillDeadline`) to `now + QUOTE_LIFETIME_SECS`
/// while preserving already-expired timestamps so downstream quote verification fails closed.
pub fn clamp_quote_expiry_unix(now_unix: i64, upstream_valid_until: Option<i64>) -> i64 {
    let local_cap = now_unix.saturating_add(QUOTE_LIFETIME_SECS);
    upstream_valid_until.map_or(local_cap, |u| u.min(local_cap))
}

/// Computes adverse price impact in basis points against the Chainlink reference expectation.
pub fn compute_swap_price_impact_bps(expected_e8: u128, oracle_expected_e8: u128) -> u32 {
    if oracle_expected_e8 == 0 || expected_e8 >= oracle_expected_e8 {
        return 0;
    }
    ((oracle_expected_e8 - expected_e8).saturating_mul(10_000) / oracle_expected_e8)
        .min(u128::from(u32::MAX)) as u32
}

fn invalid_amount(msg: &str, place: &'static str) -> Failure {
    Failure::new(Code::InvalidAmount, msg, place)
}

/// Exact base-unit decimal parser (POSIX `.`, zero floating-point drift).
pub fn parse_decimal_to_units(raw: &str, decimals: u8) -> Result<u128, Failure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid_amount(
            "The amount must be more than zero.",
            "decimal parse",
        ));
    }
    let mut parts = trimmed.split('.');
    let whole = parts.next().unwrap_or("");
    let frac = parts.next().unwrap_or("");
    if parts.next().is_some()
        || (whole.is_empty() && frac.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid_amount(
            "That amount is not a valid decimal number.",
            "decimal parse",
        ));
    }
    if frac.len() > usize::from(decimals) {
        return Err(invalid_amount(
            "That amount has too many decimal places.",
            "decimal precision",
        ));
    }
    let mut digits = String::with_capacity(whole.len() + usize::from(decimals));
    digits.push_str(whole);
    digits.push_str(frac);
    digits.extend(std::iter::repeat_n('0', usize::from(decimals) - frac.len()));
    digits
        .parse::<u128>()
        .map_err(|_| invalid_amount("That amount is out of range.", "decimal overflow"))
}

fn parse_decimal_u256_18(raw: &str) -> Result<U256, Failure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return Err(Failure::new(Code::InvalidAmount, "The amount must be more than zero.", "decimal parse")); }
    let mut parts = trimmed.split('.');
    let (whole, frac) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if parts.next().is_some() || (whole.is_empty() && frac.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Failure::new(Code::InvalidAmount, "That amount is not a valid decimal number.", "decimal parse"));
    }
    if frac.len() > 18 { return Err(Failure::new(Code::InvalidAmount, "That amount has too many decimal places.", "decimal precision")); }
    let mut digits = String::with_capacity(whole.len() + 18);
    digits.push_str(whole);
    digits.push_str(frac);
    for _ in 0..(18 - frac.len()) { digits.push('0'); }
    U256::from_str_radix(&digits, 10).map_err(|_| Failure::new(Code::InvalidAmount, "That amount is out of range.", "decimal overflow"))
}

/// Formats base units into a canonical trimmed POSIX decimal string (`100`, `0.25`).
pub fn format_units_decimal(units: u128, decimals: u8) -> String {
    if decimals == 0 { return units.to_string(); }
    if decimals > 38 { return "0".to_owned(); }
    let scale = 10u128.pow(u32::from(decimals));
    let whole = units / scale;
    let frac = units % scale;
    if frac == 0 {
        return whole.to_string();
    }
    let padded = format!("{frac:0width$}", width = usize::from(decimals));
    let trimmed = padded.trim_end_matches('0');
    format!("{whole}.{trimmed}")
}

/// Generates a fresh 128-bit random identifier (e.g. quote ID or isolated Tor circuit ID).
pub fn random_id(prefix: &str) -> Result<String, Failure> {
    let mut bytes = [0u8; 16];
    SysRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| Failure::internal("random id"))?;
    Ok(format!("{prefix}-{}", hex::encode(bytes)))
}

fn opt_lower(v: &Option<String>) -> String {
    v.as_deref().unwrap_or("").to_lowercase()
}

fn oracle_fields(o: &ChainlinkOracleReference) -> [String; 6] {
    [
        o.feed_address.to_lowercase(),
        o.pair_label.clone(),
        o.reference_rate_decimal.trim().to_owned(),
        o.updated_at_unix.to_string(),
        o.heartbeat_seconds.to_string(),
        o.round_id.clone().unwrap_or_default(),
    ]
}

/// Applies a basis-point slippage tolerance to a base-unit amount (`amount * (10000 - bps) / 10000`).
pub fn apply_slippage_bps(amount: u128, slippage_bps: u32) -> u128 {
    amount.saturating_mul(10_000u128.saturating_sub(u128::from(slippage_bps))) / 10_000
}

/// Canonical SHA-256 digest for `PrivateSwapQuote` (`cloak.private_swap_quote.v1`),
/// matching `ShieldedWalletMultiChain.swift::PrivateSwapQuote.canonicalDigest` byte-for-byte.
pub fn compute_swap_quote_sha256(quote: &PrivateSwapQuote) -> String {
    let mut fields = vec![
        "cloak.private_swap_quote.v1".to_owned(),
        quote.quote_id.clone(),
        quote.rail.clone(),
        quote.source_chain_id.to_string(),
        quote.destination_chain_id.to_string(),
        quote.sell_token_symbol.to_uppercase(),
        opt_lower(&quote.sell_token_address),
        quote.buy_token_symbol.to_uppercase(),
        opt_lower(&quote.buy_token_address),
        quote.sell_amount_decimal.trim().to_owned(),
        quote.expected_buy_amount_decimal.trim().to_owned(),
        quote.min_buy_amount_decimal.trim().to_owned(),
        quote.fee_decimal.trim().to_owned(),
        quote.slippage_bps.to_string(),
        quote.price_impact_bps.to_string(),
    ];
    fields.extend(oracle_fields(&quote.chainlink_oracle));
    fields.extend([
        quote.isolated_tor_circuit_id.clone().unwrap_or_default(),
        opt_lower(&quote.router_address),
        opt_lower(&quote.recipient_address),
        quote.expires_at_unix.to_string(),
    ]);
    hex::encode(Sha256::digest(fields.join("\u{001F}").as_bytes()))
}

/// Canonical SHA-256 digest for `PrivateAIFundingQuote` (`cloak.private_ai_fund_quote.v1`),
/// matching `ShieldedWalletPrivateAIFund.swift::PrivateAIFundingQuote.canonicalDigest` byte-for-byte.
pub fn compute_ai_fund_quote_sha256(quote: &PrivateAIFundingQuote) -> String {
    let mut fields = vec![
        "cloak.private_ai_fund_quote.v1".to_owned(),
        quote.quote_id.clone(),
        quote.target.clone(),
        quote.source_chain_id.to_string(),
        quote.destination_chain_id.to_string(),
        quote.source_token_symbol.to_uppercase(),
        opt_lower(&quote.source_token_address),
        quote.source_amount_decimal.trim().to_owned(),
        quote.destination_token_symbol.to_uppercase(),
        quote.fresh_ephemeral_address.to_lowercase(),
        quote.address_index.to_string(),
        quote.isolated_tor_circuit_id.trim().to_owned(),
        quote.route_summary.clone(),
        quote.estimated_ai_credits_usd.trim().to_owned(),
        quote.min_received_decimal.trim().to_owned(),
        quote.fee_decimal.trim().to_owned(),
        quote.chainlink_reference_rate_decimal.trim().to_owned(),
    ];
    fields.extend(oracle_fields(&quote.chainlink_oracle));
    fields.push(quote.expires_at_unix.to_string());
    if let Some(dest) = quote.destination_deposit_address.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        fields.push(dest.to_lowercase());
    }
    hex::encode(Sha256::digest(fields.join("\u{001F}").as_bytes()))
}

/// Normalizes a Private AI target name (accepting `snake_case` and `camelCase`) into
/// the canonical camelCase token expected by `PrivateAIFundingQuote.canonicalDigest`.
pub fn normalize_ai_target(
    raw: &str,
) -> Result<(&'static str, u64, &'static str, &'static str), Failure> {
    let norm = raw.trim().replace(['_', '-'], "").to_ascii_lowercase();
    match norm.as_str() {
        "zkapieth" | "zkapi" => Ok(("zkapiEth", 1, "ETH", "direct")),
        "venicebaseusdc" | "veniceusdc" | "venice" => {
            Ok(("veniceBaseUsdc", 8_453, "USDC", "across"))
        }
        "boundlesstempousdce" | "boundlessusdce" | "tempo" | "boundless" => {
            Ok(("boundlessTempoUsdce", 4_217, "USDC.e", "across"))
        }
        _ => Err(Failure::invalid_request(
            "Unknown Private AI funding target.",
            "ai target",
        )),
    }
}

fn require_eip55_address(raw: &str, place: &'static str) -> Result<Address, Failure> {
    hex_address(raw).ok_or_else(|| {
        Failure::new(
            Code::InvalidAddress,
            "That address is not a valid EIP-55 Ethereum address.",
            place,
        )
    })
}

/// Verifies a Chainlink reading for freshness and zero future skew.
pub fn verify_oracle_reference(
    oracle: &ChainlinkOracleReference,
    now_unix: i64,
) -> Result<(), Failure> {
    require_eip55_address(&oracle.feed_address, "chainlink feed")?;
    if oracle.updated_at_unix <= 0 || oracle.heartbeat_seconds <= 0 || oracle.heartbeat_seconds > MAX_ORACLE_HEARTBEAT_SECS {
        return Err(Failure::rejected("The Chainlink oracle returned an invalid timestamp or heartbeat.", "chainlink meta"));
    }
    if oracle.updated_at_unix.saturating_sub(now_unix) > MAX_ORACLE_FUTURE_SKEW_SECS {
        return Err(Failure::rejected("The Chainlink oracle timestamp is too far in the future.", "chainlink skew"));
    }
    if now_unix.saturating_sub(oracle.updated_at_unix) > oracle.heartbeat_seconds {
        return Err(Failure::rejected("The Chainlink oracle price is stale.", "chainlink stale"));
    }
    if parse_decimal_to_units(&oracle.reference_rate_decimal, 8)? == 0 {
        return Err(Failure::rejected("The Chainlink oracle rate must be positive.", "chainlink zero"));
    }
    Ok(())
}

fn verify_quote_window_and_oracle(
    expires_at_unix: i64,
    now_unix: i64,
    canonical_sha: &str,
    consumed_hashes: &[String],
    oracle: &ChainlinkOracleReference,
    kind: (&str, &str),
    places: (&'static str, &'static str, &'static str),
) -> Result<(), Failure> {
    let (lower, title) = kind;
    if expires_at_unix <= now_unix {
        return Err(Failure::rejected(format!("This {lower} quote has expired. Request a fresh quote."), places.0));
    }
    if expires_at_unix.saturating_sub(now_unix) > MAX_QUOTE_LIFETIME_SECS {
        return Err(Failure::rejected(format!("{title} quote lifetime exceeds the maximum 30-minute safety ceiling."), places.1));
    }
    if consumed_hashes.iter().any(|h| h.eq_ignore_ascii_case(canonical_sha)) {
        return Err(Failure::rejected(format!("This {lower} quote was already executed. Request a fresh quote."), places.2));
    }
    verify_oracle_reference(oracle, now_unix)
}

/// Fail-closed verification of a `PrivateSwapQuote` against request terms, Chainlink
/// reference rate, slippage/price-impact ceilings, EIP-55 checksums, and canonical SHA-256.
pub fn verify_swap_quote(
    req: &PrivateSwapQuoteRequest,
    quote: &PrivateSwapQuote,
    now_unix: i64,
    consumed_hashes: &[String],
) -> Result<(), Failure> {
    if quote.source_chain_id != req.source_chain_id || quote.destination_chain_id != req.destination_chain_id {
        return Err(Failure::rejected("Swap quote chains do not match your request.", "swap chain"));
    }
    if !quote.sell_token_symbol.eq_ignore_ascii_case(&req.sell_token_symbol)
        || !quote.buy_token_symbol.eq_ignore_ascii_case(&req.buy_token_symbol)
    {
        return Err(Failure::rejected("Swap quote tokens do not match your request.", "swap tokens"));
    }
    if quote.slippage_bps > HARD_MAX_SLIPPAGE_BPS || quote.slippage_bps > req.max_slippage_bps {
        return Err(Failure::rejected("Swap slippage exceeds the allowed safety ceiling.", "swap slippage"));
    }
    if quote.price_impact_bps > HARD_MAX_PRICE_IMPACT_BPS {
        return Err(Failure::rejected("Swap price impact exceeds the allowed safety ceiling.", "swap impact"));
    }
    if let Some(router) = &quote.router_address {
        require_eip55_address(router, "swap router")?;
    }
    if let Some(recipient) = &quote.recipient_address {
        require_eip55_address(recipient, "swap recipient")?;
    }
    let expected_sha = compute_swap_quote_sha256(quote);
    if !quote.exact_quote_sha256.eq_ignore_ascii_case(&expected_sha) {
        return Err(Failure::rejected("Swap quote digest does not match the quoted terms.", "swap sha256"));
    }
    verify_quote_window_and_oracle(
        quote.expires_at_unix, now_unix, &expected_sha, consumed_hashes,
        &quote.chainlink_oracle, ("swap", "Swap"),
        ("swap expired", "swap ttl ceiling", "swap replay"),
    )?;

    let sell_e18 = parse_decimal_u256_18(&quote.sell_amount_decimal)?;
    let expected_e18 = parse_decimal_u256_18(&quote.expected_buy_amount_decimal)?;
    let min_buy_e18 = parse_decimal_u256_18(&quote.min_buy_amount_decimal)?;
    let oracle_rate_e18 = parse_decimal_u256_18(&quote.chainlink_oracle.reference_rate_decimal)?;
    if sell_e18.is_zero() || expected_e18.is_zero() || min_buy_e18.is_zero() {
        return Err(Failure::rejected("Swap quote amounts must be strictly positive.", "swap zero"));
    }
    let bps_scale = U256::from(10_000u64);
    let floor = expected_e18.checked_mul(U256::from(10_000 - u64::from(quote.slippage_bps)))
        .ok_or_else(|| Failure::rejected("Swap quote overflow.", "swap overflow"))? / bps_scale;
    if min_buy_e18 < floor {
        return Err(Failure::rejected("Minimum buy amount is below the declared slippage floor.", "swap floor"));
    }
    let e18 = U256::from(1_000_000_000_000_000_000u128);
    let oracle_expected_e18 = sell_e18.checked_mul(oracle_rate_e18)
        .ok_or_else(|| Failure::rejected("Swap oracle calculation overflowed.", "swap oracle overflow"))? / e18;
    if oracle_expected_e18.is_zero() {
        return Err(Failure::rejected("Swap amount is too small to verify against Chainlink.", "swap oracle underflow"));
    }
    let diff = expected_e18.abs_diff(oracle_expected_e18);
    let dev_bps = diff.checked_mul(bps_scale).map(|n| n / oracle_expected_e18);
    if dev_bps.is_none_or(|bps| bps > U256::from(MAX_ORACLE_DEVIATION_BPS)) {
        return Err(Failure::rejected("Swap quote diverges too far from the on-chain Chainlink price.", "swap oracle divergence"));
    }
    Ok(())
}

/// Fail-closed verification before executing a cached swap quote.
pub fn verify_swap_execute(
    req: &PrivateSwapExecuteRequest,
    quote: &PrivateSwapQuote,
    now_unix: i64,
    consumed_hashes: &[String],
) -> Result<(), Failure> {
    if req.quote_id != quote.quote_id {
        return Err(Failure::rejected("Swap execute quoteId does not match the reviewed quote.", "swap execute id"));
    }
    let canonical = compute_swap_quote_sha256(quote);
    if !req.exact_quote_sha256.eq_ignore_ascii_case(&canonical) {
        return Err(Failure::rejected("Swap execute digest does not match the reviewed quote.", "swap execute sha256"));
    }
    verify_quote_window_and_oracle(
        quote.expires_at_unix, now_unix, &canonical, consumed_hashes,
        &quote.chainlink_oracle, ("swap", "Swap"),
        ("swap execute expired", "swap execute ttl ceiling", "swap execute replay"),
    )
}

/// Fail-closed verification before executing a 1-click Private AI funding quote.
pub fn verify_ai_fund_execute(
    req: &PrivateAIFundingExecuteRequest,
    quote: &PrivateAIFundingQuote,
    main_eoa: Option<Address>,
    used_ephemerals: &[String],
    consumed_hashes: &[String],
    now_unix: i64,
) -> Result<Address, Failure> {
    if req.quote_id != quote.quote_id {
        return Err(Failure::rejected("Private AI funding quoteId does not match the reviewed quote.", "ai execute id"));
    }
    let canonical = compute_ai_fund_quote_sha256(quote);
    if !req.exact_quote_sha256.eq_ignore_ascii_case(&canonical) {
        return Err(Failure::rejected("Private AI funding quote digest does not match the reviewed quote.", "ai execute sha256"));
    }
    if req.isolated_tor_circuit_id.trim().is_empty() || req.isolated_tor_circuit_id != quote.isolated_tor_circuit_id {
        return Err(Failure::rejected("An isolated Tor circuit matching the reviewed quote is required.", "ai execute tor"));
    }
    let ephemeral = require_eip55_address(&req.fresh_ephemeral_address, "ai ephemeral")?;
    if !req.fresh_ephemeral_address.eq_ignore_ascii_case(&quote.fresh_ephemeral_address) {
        return Err(Failure::rejected("Ephemeral funding address does not match the reviewed quote.", "ai execute addr"));
    }
    if main_eoa == Some(ephemeral) {
        return Err(Failure::rejected("Ephemeral funding address cannot equal your main public wallet address.", "ai execute eoa link"));
    }
    let lower_ephemeral = format!("{ephemeral:#x}");
    if used_ephemerals.iter().any(|u| u.eq_ignore_ascii_case(&lower_ephemeral)) {
        return Err(Failure::rejected("That ephemeral funding address was already used. Request a fresh quote.", "ai execute addr reuse"));
    }
    verify_quote_window_and_oracle(
        quote.expires_at_unix, now_unix, &canonical, consumed_hashes,
        &quote.chainlink_oracle, ("Private AI funding", "Private AI funding"),
        ("ai execute expired", "ai execute ttl ceiling", "ai execute replay"),
    )?;
    if let Some(dest_raw) = quote.destination_deposit_address.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let dest = require_eip55_address(dest_raw, "ai destination")?;
        if main_eoa == Some(dest) {
            return Err(Failure::rejected("Destination deposit address cannot equal your main public wallet address.", "ai dest eoa link"));
        }
        if dest == ephemeral {
            return Err(Failure::rejected("Destination deposit address must be distinct from the ephemeral hop address.", "ai dest eq eph"));
        }
    }
    Ok(ephemeral)
}

fn scaled_rate_e8(num: u128, den: u128) -> Result<u128, Failure> {
    num.saturating_mul(100_000_000)
        .checked_div(den)
        .ok_or_else(|| Failure::new(Code::Rejected, "Oracle rate is zero.", "rate"))
}

/// Computes buy-per-sell reference rate scaled to 8 decimals from Chainlink USD readings.
pub fn compute_pair_rate_e8(
    sell_symbol: &str,
    buy_symbol: &str,
    eth_usd: &ChainlinkReading,
    usdc_usd: &ChainlinkReading,
) -> Result<(u128, String, Address), Failure> {
    let eth_e8 = rescale_u256_to_e8(eth_usd.answer, eth_usd.decimals)?;
    let usdc_e8 = rescale_u256_to_e8(usdc_usd.answer, usdc_usd.decimals)?;
    match (normalize_token_sym(sell_symbol), normalize_token_sym(buy_symbol)) {
        // 1 USDC in ETH = usdc_usd / eth_usd
        ("USDC", "ETH") => Ok((scaled_rate_e8(usdc_e8, eth_e8)?, "USDC/ETH".to_owned(), eth_usd.feed)),
        // 1 ETH in USDC = eth_usd / usdc_usd
        ("ETH", "USDC") => Ok((scaled_rate_e8(eth_e8, usdc_e8)?, "ETH/USDC".to_owned(), eth_usd.feed)),
        ("USDC", "USDC") => Ok((100_000_000, "USDC/USD".to_owned(), usdc_usd.feed)),
        ("ETH", "ETH") => Ok((100_000_000, "ETH/USD".to_owned(), eth_usd.feed)),
        _ => Err(Failure::invalid_request(
            "Unsupported token pair for oracle-verified private swap.",
            "swap pair",
        )),
    }
}

pub(crate) fn normalize_token_sym(sym: &str) -> &'static str {
    let upper = sym.trim().to_ascii_uppercase();
    match upper.as_str() {
        "USDC" | "USDC.E" => "USDC",
        "ETH" | "WETH" => "ETH",
        _ => "OTHER",
    }
}

fn rescale_u256_to_e8(value: alloy::primitives::U256, decimals: u8) -> Result<u128, Failure> {
    if decimals > 38 { return Err(Failure::rejected("Chainlink feed reported unsupported decimals.", "oracle decimals")); }
    let raw: u128 = value.try_into().map_err(|_| Failure::internal("oracle u128"))?;
    if decimals == 8 { Ok(raw) }
    else if decimals > 8 { Ok(raw / 10u128.pow(u32::from(decimals - 8))) }
    else { Ok(raw.saturating_mul(10u128.pow(u32::from(8 - decimals)))) }
}

/// Optional wire quote from a local mock or live CoW/Across quote API over an isolated Tor circuit.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSwapQuoteRequest<'a> {
    pub rail: &'a str,
    pub source_chain_id: u64,
    pub destination_chain_id: u64,
    pub sell_token: &'a str,
    pub buy_token: &'a str,
    pub sell_amount_decimal: &'a str,
    pub max_slippage_bps: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSwapQuoteResponse {
    pub expected_buy_amount_decimal: String,
    pub fee_decimal: String,
    pub price_impact_bps: u32,
    pub router_address: String,
}

pub async fn fetch_external_swap_quote(
    endpoint_base: &str,
    circuit_id: &str,
    req: &ExternalSwapQuoteRequest<'_>,
) -> Result<ExternalSwapQuoteResponse, Failure> {
    http::post_json(
        &format!("swap-{circuit_id}"),
        Duration::from_secs(30),
        &format!("{}/quote", endpoint_base.trim_end_matches('/')),
        req,
        Some("The swap quote service could not be reached over Tor."),
        "swap quote",
        "The swap quote service refused the request.",
        "swap quote status",
        "swap quote decode",
    )
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalNotifyPayload<'a> {
    pub quote_id: &'a str,
    pub exact_quote_sha256: &'a str,
    pub tx_hash: &'a str,
    pub recipient: &'a str,
    pub isolated_tor_circuit_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSwapExecutePayload<'a> {
    pub quote_id: &'a str,
    pub exact_quote_sha256: &'a str,
    pub tx_hash: &'a str,
    pub sell_token: &'a str,
    pub buy_token: &'a str,
    pub sell_amount_decimal: &'a str,
    pub min_buy_amount_decimal: &'a str,
    pub recipient: &'a str,
    pub isolated_tor_circuit_id: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSwapExecuteResponse {
    pub ok: bool,
    #[serde(default)]
    pub settlement_tx_hash: Option<String>,
    #[serde(default)]
    pub delivered_amount_decimal: Option<String>,
}

/// Notifies a mock/testchain settlement solver to verify the unshield receipt and
/// deliver the real buy token on-chain, returning the settlement tx hash.
pub async fn post_isolated_swap_execute(
    endpoint_url: &str,
    circuit_id: &str,
    payload: &ExternalSwapExecutePayload<'_>,
) -> Result<ExternalSwapExecuteResponse, Failure> {
    let parsed: ExternalSwapExecuteResponse = http::post_json(
        &format!("swap-settle-{circuit_id}"),
        Duration::from_secs(30),
        endpoint_url,
        payload,
        None,
        "swap settle",
        "The swap settlement solver rejected the execution.",
        "swap settle status",
        "swap settle decode",
    )
    .await?;
    if !parsed.ok {
        return Err(Failure::rejected("Swap settlement did not succeed.", "swap settle ok"));
    }
    Ok(parsed)
}

/// Notifies a mock/testchain Private AI credit receiver over an isolated circuit.
pub async fn post_isolated_settlement_notice(
    endpoint_url: &str,
    circuit_id: &str,
    payload: &ExternalNotifyPayload<'_>,
) -> Result<(), Failure> {
    http::post_json_ok(
        &format!("settle-{circuit_id}"),
        Duration::from_secs(30),
        endpoint_url,
        payload,
        "settlement notify",
        "The settlement receiver rejected the execution notice.",
        "settlement status",
    )
    .await
}

/// Requests a neutral relayer gas stipend on the local testchain so a zero-ETH
/// ephemeral AI vault holding ERC-20 tokens can sign `approve + shield` back
/// into the user's shielded `0zk` pool without ever touching the user's main EOA.
pub async fn request_testchain_sweep_sponsor(
    endpoint_base: &str,
    ephemeral_address: &str,
) -> Result<(), Failure> {
    http::post_json_ok(
        "sweep-sponsor",
        Duration::from_secs(30),
        &format!("{}/sponsor-sweep", endpoint_base.trim_end_matches('/')),
        &serde_json::json!({ "ephemeralAddress": ephemeral_address }),
        "sweep sponsor",
        "The local relayer refused to sponsor the ephemeral sweep.",
        "sweep sponsor status",
    )
    .await
}

#[cfg(test)]
mod tests {
    use alloy::primitives::address;
    use super::*;

    fn sample_swap_quote(now: i64) -> PrivateSwapQuote {
        let mut q = PrivateSwapQuote {
            quote_id: "swap-q1".to_owned(), rail: "cow".to_owned(), source_chain_id: 1, destination_chain_id: 1,
            sell_token_symbol: "USDC".to_owned(), sell_token_address: Some("0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48".to_owned()),
            buy_token_symbol: "ETH".to_owned(), buy_token_address: None,
            sell_amount_decimal: "2500".to_owned(), expected_buy_amount_decimal: "0.995".to_owned(), min_buy_amount_decimal: "0.990025".to_owned(),
            fee_decimal: "12.5".to_owned(), slippage_bps: 50, price_impact_bps: 15,
            chainlink_oracle: ChainlinkOracleReference {
                feed_address: "0x5f4eC3Df9cbd43714FE2740f5E3616155c5b8419".to_owned(), pair_label: "USDC/ETH".to_owned(),
                reference_rate_decimal: "0.0004".to_owned(), updated_at_unix: now - 30, heartbeat_seconds: 3_600, round_id: Some("1".to_owned()),
            },
            isolated_tor_circuit_id: Some("cloak-swap-test".to_owned()),
            router_address: Some("0xC92E8bdf79f0507f65a392b0ab4667716BFE0110".to_owned()),
            recipient_address: Some("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed".to_owned()),
            expires_at_unix: now + 300, exact_quote_sha256: String::new(),
        };
        q.exact_quote_sha256 = compute_swap_quote_sha256(&q);
        q
    }

    fn sample_ai_quote(now: i64, fresh: &str) -> PrivateAIFundingQuote {
        let mut q = PrivateAIFundingQuote {
            quote_id: "ai-q1".to_owned(), target: "veniceBaseUsdc".to_owned(), source_chain_id: 1, destination_chain_id: 8_453,
            source_token_symbol: "USDC".to_owned(), source_token_address: Some("0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48".to_owned()),
            source_amount_decimal: "25".to_owned(), destination_token_symbol: "USDC".to_owned(),
            fresh_ephemeral_address: fresh.to_owned(), destination_deposit_address: None, address_index: 0,
            isolated_tor_circuit_id: "cloak-ai-circuit-1".to_owned(), route_summary: "Shielded USDC -> Across -> fresh Base ephemeral".to_owned(),
            estimated_ai_credits_usd: "24.75".to_owned(), min_received_decimal: "24.5".to_owned(), fee_decimal: "0.25".to_owned(),
            chainlink_reference_rate_decimal: "1".to_owned(),
            chainlink_oracle: ChainlinkOracleReference {
                feed_address: "0x8fFfFfd4AfB6115b954Bd326cbe7B4BA576818f6".to_owned(), pair_label: "USDC/USD".to_owned(),
                reference_rate_decimal: "1".to_owned(), updated_at_unix: now - 10, heartbeat_seconds: 3_600, round_id: Some("1".to_owned()),
            },
            expires_at_unix: now + 300, exact_quote_sha256: String::new(),
            privacy_guarantees: vec!["Fresh single-use ephemeral address".to_owned()],
            residual_risks: vec!["Amount/timing correlation on public bridge exit".to_owned()],
        };
        q.exact_quote_sha256 = compute_ai_fund_quote_sha256(&q);
        q
    }

    #[test]
    fn swap_quote_verifier_accepts_valid_and_rejects_stale_tampered_and_replay() {
        let now = 1_765_000_000;
        let req = PrivateSwapQuoteRequest {
            source_chain_id: 1, destination_chain_id: 1, sell_token_symbol: "USDC".to_owned(),
            sell_token_address: Some("0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48".to_owned()),
            buy_token_symbol: "ETH".to_owned(), buy_token_address: None, sell_amount_decimal: "2500".to_owned(),
            max_slippage_bps: 50, preferred_rail: Some("cow".to_owned()), recipient_address: None,
        };
        let valid = sample_swap_quote(now);
        assert!(verify_swap_quote(&req, &valid, now, &[]).is_ok());

        let mut stale = valid.clone();
        stale.chainlink_oracle.updated_at_unix = now - 7_200;
        stale.exact_quote_sha256 = compute_swap_quote_sha256(&stale);
        assert!(verify_swap_quote(&req, &stale, now, &[]).is_err());

        assert!(verify_swap_quote(&req, &valid, now, std::slice::from_ref(&valid.exact_quote_sha256)).is_err());

        let mut tampered = valid.clone();
        tampered.min_buy_amount_decimal = "0.991".to_owned();
        assert!(verify_swap_quote(&req, &tampered, now, &[]).is_err());

        let mut bad_rate = valid;
        bad_rate.expected_buy_amount_decimal = "0.80".to_owned();
        bad_rate.min_buy_amount_decimal = "0.796".to_owned();
        bad_rate.exact_quote_sha256 = compute_swap_quote_sha256(&bad_rate);
        assert!(verify_swap_quote(&req, &bad_rate, now, &[]).is_err());
    }

    #[test]
    fn ai_fund_execute_blocks_eoa_linkage_ephemeral_reuse_and_replay() {
        let (now, main_eoa, fresh) = (1_765_000_000, address!("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"), "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359");
        let quote = sample_ai_quote(now, fresh);
        let mk_exec = |q: &PrivateAIFundingQuote| PrivateAIFundingExecuteRequest {
            quote_id: q.quote_id.clone(), exact_quote_sha256: q.exact_quote_sha256.clone(),
            fresh_ephemeral_address: q.fresh_ephemeral_address.clone(), isolated_tor_circuit_id: q.isolated_tor_circuit_id.clone(),
        };
        let exec_req = mk_exec(&quote);
        assert!(verify_ai_fund_execute(&exec_req, &quote, Some(main_eoa), &[], &[], now).is_ok());
        assert!(verify_ai_fund_execute(&exec_req, &quote, Some(main_eoa), &[fresh.to_lowercase()], &[], now).is_err());

        let mut linked_quote = quote;
        linked_quote.fresh_ephemeral_address = main_eoa.to_checksum(None);
        linked_quote.exact_quote_sha256 = compute_ai_fund_quote_sha256(&linked_quote);
        assert!(verify_ai_fund_execute(&mk_exec(&linked_quote), &linked_quote, Some(main_eoa), &[], &[], now).is_err());
    }

    /// Deterministic golden SHA-256 vectors cross-verified verbatim in Swift
    /// (`ShieldedWalletCrossLanguageParityTests.swift`) so Rust, macOS SwiftUI,
    /// and Windows Tauri can never drift on canonical quote hashing.
    #[test]
    fn golden_sha256_vectors_match_cross_language_contract() {
        let fixed_now: i64 = 1_760_000_000;
        let mut swap = sample_swap_quote(fixed_now);
        swap.quote_id = "golden-swap-1".to_owned();
        swap.sell_amount_decimal = "100".to_owned();
        swap.expected_buy_amount_decimal = "0.03988".to_owned();
        swap.min_buy_amount_decimal = "0.0396806".to_owned();
        swap.fee_decimal = "0.3".to_owned();
        swap.price_impact_bps = 10;
        swap.chainlink_oracle.round_id = Some("18446744073709561299".to_owned());
        swap.isolated_tor_circuit_id = Some("cloak-swap-golden-01".to_owned());
        swap.expires_at_unix = fixed_now + 180;
        swap.exact_quote_sha256 = String::new();
        assert_eq!(compute_swap_quote_sha256(&swap), "ae0a8fce32962a07d75413c9cf5eafb7ccd52b6ca2811034bab70402fbc6eed4");

        let mut ai = sample_ai_quote(fixed_now, "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359");
        ai.quote_id = "golden-ai-1".to_owned();
        ai.isolated_tor_circuit_id = "cloak-ai-golden-01".to_owned();
        ai.route_summary = "Shielded USDC -> Across -> fresh one-time USDC ephemeral address (index #0)".to_owned();
        ai.estimated_ai_credits_usd = "24.875".to_owned();
        ai.min_received_decimal = "24.750625".to_owned();
        ai.fee_decimal = "0.125".to_owned();
        ai.chainlink_oracle.updated_at_unix = fixed_now - 30;
        ai.chainlink_oracle.round_id = Some("18446744073709561299".to_owned());
        ai.expires_at_unix = fixed_now + 180;
        ai.exact_quote_sha256 = String::new();
        ai.privacy_guarantees = vec![];
        ai.residual_risks = vec![];
        let ai_hash = compute_ai_fund_quote_sha256(&ai);
        assert_eq!(ai_hash, "0ec9b700b762be7a3e780dac85084b9d1575c2bcc26c16182a4c19c2c7c1fe5e");

        let mut ai_two_hop = ai;
        ai_two_hop.destination_deposit_address = Some("0x000000000000000000000000000000000000a101".to_owned());
        assert_ne!(compute_ai_fund_quote_sha256(&ai_two_hop), ai_hash, "adding destinationDepositAddress must cryptographically bind into exactQuoteSha256");
    }
}
