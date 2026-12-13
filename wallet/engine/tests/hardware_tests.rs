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
