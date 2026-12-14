use cloak_wallet::{
    chains,
    phase3_swap_ai::{QUOTE_LIFETIME_SECS, clamp_quote_expiry_unix, compute_swap_price_impact_bps},
};

#[test]
fn cow_and_across_expiry_clamping_price_impact_and_supported_rails_hold() {
    assert_eq!(
        clamp_quote_expiry_unix(1_000, None),
        1_000 + QUOTE_LIFETIME_SECS
    );
    assert_eq!(clamp_quote_expiry_unix(1_000, Some(1_090)), 1_090);
    assert_eq!(
        clamp_quote_expiry_unix(1_000, Some(5_000)),
        1_000 + QUOTE_LIFETIME_SECS
    );
    assert_eq!(clamp_quote_expiry_unix(1_000, Some(950)), 950);

    assert_eq!(compute_swap_price_impact_bps(99_000_000, 100_000_000), 100);
    assert_eq!(compute_swap_price_impact_bps(101_000_000, 100_000_000), 0);

    let manifest = chains::supported_chains_response();
    for unsupported in [4_217u64, 5_042] {
        let info = manifest
            .chains
            .iter()
            .find(|c| c.chain_id == unsupported)
            .expect("chain present");
        assert!(
            !info.available_rails.iter().any(|r| r == "across"),
            "chain {unsupported} must not advertise unsupported Across rail"
        );
    }
}

#[test]
fn verify_swap_quote_enforces_fee_ratio_ceiling_digest_replay_and_mainnet_gate() {
    use cloak_wallet::{
        phase3_swap_ai::{HARD_MAX_FEE_RATIO_BPS, compute_swap_quote_sha256, verify_swap_quote},
        protocol::{ChainlinkOracleReference, PrivateSwapQuote, PrivateSwapQuoteRequest},
        real_rails::{canonical_token_address, execution_allowed_on_chain},
    };

    assert_eq!(HARD_MAX_FEE_RATIO_BPS, 1_500);
    let now: i64 = 1_765_100_000;
    let req = PrivateSwapQuoteRequest {
        source_chain_id: 1,
        destination_chain_id: 8_453,
        sell_token_symbol: "USDC".into(),
        sell_token_address: None,
        buy_token_symbol: "USDC".into(),
        buy_token_address: None,
        sell_amount_decimal: "100".into(),
        max_slippage_bps: 50,
        preferred_rail: Some("across".into()),
        recipient_address: None,
    };

    let make_quote = |fee_decimal: &str| {
        let mut q = PrivateSwapQuote {
            quote_id: "across-fee-test".into(),
            rail: "across".into(),
            source_chain_id: 1,
            destination_chain_id: 8_453,
            sell_token_symbol: "USDC".into(),
            sell_token_address: Some(chains::ETHEREUM_USDC.to_checksum(None)),
            buy_token_symbol: "USDC".into(),
            buy_token_address: Some(chains::BASE_USDC.to_checksum(None)),
            sell_amount_decimal: "100".into(),
            expected_buy_amount_decimal: "99.70".into(),
            min_buy_amount_decimal: "99.21".into(),
            fee_decimal: fee_decimal.into(),
            slippage_bps: 50,
            price_impact_bps: 30,
            chainlink_oracle: ChainlinkOracleReference {
                feed_address: chains::MAINNET_USDC_USD_FEED.to_checksum(None),
                pair_label: "USDC/USD".into(),
                reference_rate_decimal: "1".into(),
                updated_at_unix: now - 30,
                heartbeat_seconds: 3_600,
                round_id: Some("1001".into()),
            },
            isolated_tor_circuit_id: Some("tor-circuit-across-test".into()),
            router_address: Some(chains::COW_VAULT_RELAYER.to_checksum(None)),
            recipient_address: None,
            expires_at_unix: now + 180,
            exact_quote_sha256: String::new(),
        };
        q.exact_quote_sha256 = compute_swap_quote_sha256(&q);
        q
    };

    // Exactly 15.00% (1500 bps) is accepted; 15.01% (1501 bps) and predatory fees fail closed.
    let at_cap = make_quote("15");
    assert!(verify_swap_quote(&req, &at_cap, now, &[]).is_ok());

    let over_cap = make_quote("15.01");
    assert!(
        verify_swap_quote(&req, &over_cap, now, &[]).is_err(),
        "fee exceeding HARD_MAX_FEE_RATIO_BPS (15%) must fail closed"
    );

    // Already-consumed quote hash replay and tampered SHA-256 fail closed.
    assert!(verify_swap_quote(&req, &at_cap, now, std::slice::from_ref(&at_cap.exact_quote_sha256)).is_err());
    let mut tampered = at_cap.clone();
    tampered.exact_quote_sha256 = "0".repeat(64);
    assert!(verify_swap_quote(&req, &tampered, now, &[]).is_err());

    // Compile-time mainnet gate stays fail-closed by default while Sepolia/Local Testchain stay open.
    assert!(execution_allowed_on_chain(31_337));
    assert!(execution_allowed_on_chain(11_155_111));
    for mainnet in [1u64, 42_161, 137, 8_453] {
        assert_eq!(execution_allowed_on_chain(mainnet), cfg!(feature = "railgun-mainnet-audited"));
    }

    // Canonical token resolution maps supported chains and returns None for Arc/Tempo.
    assert_eq!(canonical_token_address(8_453, "USDC"), Some((chains::BASE_USDC, 6)));
    assert_eq!(canonical_token_address(1, "USDC"), Some((chains::ETHEREUM_USDC, 6)));
    assert_eq!(canonical_token_address(5_042, "USDC"), None);
    assert_eq!(canonical_token_address(4_217, "USDC.e"), None);
}
