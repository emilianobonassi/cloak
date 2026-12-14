use cloak_core::{
    opengradient::{
        opg_decimal_to_wei_string, opg_decimal_to_wei_string_allowing_zero,
        service::validate_x402_spend_policy,
        x402::{
            build_pinned_tee_http_client, classify_tx_receipt_status,
            encode_opg_permit2_approve_calldata,
        },
    },
    spend_guard::{PaymentNetworkId, SpendPolicy},
};

#[test]
fn opg_permit2_revoke_zero_pinned_tor_isolation_and_spend_policy_hold() {
    assert_eq!(opg_decimal_to_wei_string_allowing_zero("0").unwrap(), "0");
    assert_eq!(opg_decimal_to_wei_string_allowing_zero("0.0").unwrap(), "0");
    assert!(
        opg_decimal_to_wei_string("0").is_err()
            && opg_decimal_to_wei_string_allowing_zero("-1").is_err()
    );
    let revoke_data = encode_opg_permit2_approve_calldata("0").expect("zero revoke encodes");
    assert_eq!(revoke_data.len(), 68);
    assert_eq!(&revoke_data[36..], &[0u8; 32]);
    assert!(build_pinned_tee_http_client(&[1, 2, 3], Some("http://127.0.0.1:8080"), true).is_err());
    assert!(
        build_pinned_tee_http_client(&[1, 2, 3], Some("socks5h://127.0.0.1:9050"), true).is_ok()
    );
    let recipient = "0x1111111111111111111111111111111111111111";
    let mut pol = SpendPolicy::enabled_defaults();
    assert!(validate_x402_spend_policy(&pol, recipient).is_ok());
    pol.allowed_networks.remove(&PaymentNetworkId::Base);
    assert!(validate_x402_spend_policy(&pol, recipient).is_err());
    pol.allowed_networks.insert(PaymentNetworkId::Base);
    pol.allowed_recipients
        .insert("0x2222222222222222222222222222222222222222".into());
    assert!(validate_x402_spend_policy(&pol, recipient).is_err());
    pol.allowed_recipients.insert(recipient.to_uppercase());
    assert!(validate_x402_spend_policy(&pol, recipient).is_ok());
    pol.per_call_limit_micro_usd = 0;
    assert!(validate_x402_spend_policy(&pol, recipient).is_err());
}

#[test]
fn classify_tx_receipt_status_distinguishes_pending_success_and_revert() {
    use serde_json::{Value, json};
    assert_eq!(classify_tx_receipt_status(&Value::Null), None);
    assert_eq!(classify_tx_receipt_status(&json!({})), None);
    assert_eq!(classify_tx_receipt_status(&json!("0x1")), None);
    assert_eq!(
        classify_tx_receipt_status(&json!({ "status": "0x1" })),
        Some(true)
    );
    assert_eq!(
        classify_tx_receipt_status(&json!({ "status": "0X1" })),
        Some(true)
    );
    assert_eq!(
        classify_tx_receipt_status(&json!({ "status": "1" })),
        Some(true)
    );
    assert_eq!(
        classify_tx_receipt_status(&json!({ "status": "0x0" })),
        Some(false)
    );
    assert_eq!(
        classify_tx_receipt_status(&json!({ "status": "0" })),
        Some(false)
    );
}
