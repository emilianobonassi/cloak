use alloy::{
    primitives::{Address, U256},
    transports::http::reqwest::Url,
};
use cloak_wallet::broadcast::{OracleFeeds, check_broadcaster_fee_sanity};
use cloak_wallet::chain::QuorumRpc;
use cloak_wallet::hardware::{HARDWARE_CUSTODY_DISCLOSURE, validate_device_policy};
use cloak_wallet::keys::{from_phrase, from_viewing_key};

const TEST_PHRASE: &str = "test test test test test test test test test test test junk";

#[test]
fn nano_s_eol_rejects_before_semver_even_with_unverified_firmware() {
    let err = validate_device_policy("ledger", "nano_s", "usb_hid", "0.0.0", None).unwrap_err();
    assert!(
        err.message.to_ascii_lowercase().contains("end-of-life"),
        "expected explicit EOL rejection before semver parse, got: {}",
        err.message
    );
    assert!(HARDWARE_CUSTODY_DISCLOSURE.contains("NOT on-device 0zk signing"));
    assert!(HARDWARE_CUSTODY_DISCLOSURE.contains("real hardware"));
}

#[test]
fn viewing_key_export_round_trips_as_view_only_wallet() {
    let keys = from_phrase(TEST_PHRASE).expect("valid test phrase");
    let exported = keys.export_viewing_key().expect("exports viewing key");
    let reimported = from_viewing_key(&exported).expect("re-imports viewing key");
    assert_eq!(reimported.wallet_id, keys.wallet_id);
    assert_eq!(
        reimported.railgun.address().to_string(),
        keys.railgun.address().to_string()
    );
    assert!(reimported.public.is_none());
}

#[tokio::test]
async fn broadcaster_usdc_fee_sanity_fails_closed_when_usdc_oracle_missing() {
    let sepolia_feeds = OracleFeeds::for_chain(11_155_111, None, None);
    assert!(sepolia_feeds.eth_usd.is_some());
    assert!(sepolia_feeds.usdc_usd.is_none());

    let rpc = QuorumRpc::new(&[Url::parse("http://127.0.0.1:1").unwrap()]).unwrap();
    let weth = Address::repeat_byte(0x11);
    let usdc = Address::repeat_byte(0x22);
    let err = check_broadcaster_fee_sanity(
        &rpc,
        sepolia_feeds,
        usdc,
        weth,
        usdc,
        U256::from(100_000_000_000_000u64),
        1_000_000,
        5_000_000,
    )
    .await
    .unwrap_err();
    assert_eq!(err.place, "chainlink usdc missing");
}
