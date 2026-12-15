//! Characterization parity tests between `wallet-clear-sign-core` and `cloak_wallet`
//! (`clear_sign.rs` + `safe_vault.rs`). Zero legacy policy code is removed here.

use alloy::{
    primitives::{Address, Bytes, U256 as AlloyU256, address},
    sol_types::SolCall,
};
use cloak_wallet::{
    chain::Erc20,
    clear_sign::decode_calldata,
    safe_vault::{
        MultiSendCall, SAFE_MULTISEND_CALL_ONLY_V141, SafeTxInput, compute_safe_tx_hashes,
        encode_multi_send_call_only,
    },
};
use wallet_clear_sign_core::{
    RiskCode, SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxInputCore, U256,
    compute_safe_tx_hashes_pure, decode_evm_calldata_local,
};

const USDC_SEPOLIA: Address = address!("0x1c7D4B196Cb0C7B01d743Fbc6116a902379C7238");
const RECIPIENT: Address = address!("0xB00000000000000000000000000000000000000B");
const SPENDER: Address = address!("0x3fC91A3afd70395Cd496C647d5a6CC9D4B2b7FAD");

#[test]
fn erc20_transfer_and_approve_parity_matches_engine() {
    // 1. ERC-20 transfer 25.000001 USDC (6 decimals).
    let transfer_data = Erc20::transferCall {
        to: RECIPIENT,
        value: AlloyU256::from(25_000_001u64),
    }
    .abi_encode();

    let (eng_dec, eng_risks) = decode_calldata(
        11_155_111,
        USDC_SEPOLIA,
        AlloyU256::ZERO,
        &transfer_data,
        None,
    )
    .expect("engine decode");
    let core_dec = decode_evm_calldata_local(
        11_155_111,
        &USDC_SEPOLIA.to_checksum(None),
        U256::ZERO,
        &transfer_data,
        Some("USDC"),
        Some(6),
    )
    .expect("core decode");

    assert_eq!(core_dec.protocol, eng_dec.protocol);
    assert_eq!(core_dec.action, eng_dec.action);
    assert_eq!(core_dec.selector_hex, eng_dec.selector_hex);
    assert_eq!(core_dec.target, eng_dec.target);
    assert_eq!(core_dec.counterparty, eng_dec.spender_or_recipient);
    assert_eq!(core_dec.amount_atomic, eng_dec.amount_raw);
    assert_eq!(core_dec.amount_formatted.as_deref(), Some("25.000001"));
    assert_eq!(
        core_dec.blind_calldata_warning,
        eng_dec.blind_calldata_warning
    );
    assert!(eng_risks.is_empty());
    assert!(core_dec.risks.is_empty());

    // 2. ERC-20 unlimited approval parity.
    let approve_data = Erc20::approveCall {
        spender: SPENDER,
        value: AlloyU256::MAX,
    }
    .abi_encode();
    let (eng_app, eng_app_risks) = decode_calldata(
        11_155_111,
        USDC_SEPOLIA,
        AlloyU256::ZERO,
        &approve_data,
        None,
    )
    .expect("engine approve decode");
    let core_app = decode_evm_calldata_local(
        11_155_111,
        &USDC_SEPOLIA.to_checksum(None),
        U256::ZERO,
        &approve_data,
        Some("USDC"),
        Some(6),
    )
    .expect("core approve decode");

    assert_eq!(core_app.action, eng_app.action);
    assert_eq!(core_app.counterparty, eng_app.spender_or_recipient);
    assert_eq!(core_app.amount_atomic, eng_app.amount_raw);
    assert!(eng_app_risks.iter().any(|r| r.code == "unlimited_approval"));
    assert!(
        core_app
            .risks
            .iter()
            .any(|r| r.code == RiskCode::UnlimitedApproval && r.requires_ack)
    );
}

#[test]
fn safe_v141_hashes_and_multisend_batch_parity_matches_engine() {
    let sub1_data = Erc20::approveCall {
        spender: SPENDER,
        value: AlloyU256::from(50_000_000u64),
    }
    .abi_encode();
    let sub2_data = Erc20::transferCall {
        to: RECIPIENT,
        value: AlloyU256::from(50_000_000u64),
    }
    .abi_encode();
    let batch_bytes = encode_multi_send_call_only(&[
        MultiSendCall {
            to: USDC_SEPOLIA,
            value: AlloyU256::ZERO,
            data: Bytes::from(sub1_data),
        },
        MultiSendCall {
            to: USDC_SEPOLIA,
            value: AlloyU256::ZERO,
            data: Bytes::from(sub2_data),
        },
    ])
    .expect("encode multisend");

    let safe_addr = "0x5afe000000000000000000000000000000001410";
    let eng_input = SafeTxInput {
        chain_id: 11_155_111,
        safe_address: safe_addr.into(),
        to: SAFE_MULTISEND_CALL_ONLY_V141.to_checksum(None),
        value_wei: "0".into(),
        data_hex: format!("0x{}", hex::encode(&batch_bytes)),
        operation: 1,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: Address::ZERO.to_checksum(None),
        refund_receiver: Address::ZERO.to_checksum(None),
        nonce: 4,
    };
    let core_input = SafeTxInputCore {
        chain_id: 11_155_111,
        safe_address: safe_addr.into(),
        to: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
        value_wei: "0".into(),
        data_hex: format!("0x{}", hex::encode(&batch_bytes)),
        operation: 1,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: Address::ZERO.to_checksum(None),
        refund_receiver: Address::ZERO.to_checksum(None),
        nonce: 4,
    };

    let eng_hashes = compute_safe_tx_hashes(&eng_input).expect("engine safe hashes");
    let core_hashes = compute_safe_tx_hashes_pure(&core_input).expect("core safe hashes");
    assert_eq!(
        core_hashes.domain_separator_hex,
        format!("{:#x}", eng_hashes.domain)
    );
    assert_eq!(
        core_hashes.struct_hash_hex,
        format!("{:#x}", eng_hashes.struct_hash)
    );
    assert_eq!(
        core_hashes.safe_tx_hash_hex,
        format!("{:#x}", eng_hashes.safe_tx_hash)
    );
    assert!(core_hashes.pinned_multisend_call_only);

    let (eng_batch, _) = decode_calldata(
        11_155_111,
        SAFE_MULTISEND_CALL_ONLY_V141,
        AlloyU256::ZERO,
        &batch_bytes,
        None,
    )
    .expect("engine batch decode");
    let core_batch = decode_evm_calldata_local(
        11_155_111,
        SAFE_MULTISEND_CALL_ONLY_V141_HEX,
        U256::ZERO,
        &batch_bytes,
        Some("USDC"),
        Some(6),
    )
    .expect("core batch decode");

    assert_eq!(core_batch.subcalls.len(), 2);
    assert_eq!(eng_batch.subcalls.len(), 2);
    assert_eq!(core_batch.subcalls[0].action, eng_batch.subcalls[0].action);
    assert_eq!(core_batch.subcalls[1].action, eng_batch.subcalls[1].action);
    assert_eq!(
        core_batch.subcalls[1].counterparty,
        eng_batch.subcalls[1].spender_or_recipient
    );
}
