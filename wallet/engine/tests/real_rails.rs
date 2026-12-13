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
