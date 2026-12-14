use std::sync::Arc;

use alloy::{
    primitives::{Address, B256, Bytes, U256, address, b256, keccak256},
    signers::{SignerSync, local::PrivateKeySigner},
    sol_types::SolCall,
};
use cloak_wallet::{
    chain::Erc20,
    chains,
    clear_sign::{
        AllowanceRevokeBuildRequest, ClearSignPreviewRequest, ClearSignReviewBinding,
        IClearSignAbi, RiskSeverity, UnsignedEip1559Tx, build_allowance_revoke,
        clear_sign_consumption_key, decode_calldata, decode_revert_reason,
        enforce_rpc_privacy_gate, preview_clear_sign_offline,
    },
    hardware::{
        HARDWARE_TX_SIGNING_DISCLOSURE, HardwareSignTxRequest, LEDGER_CLA_ETH,
        LEDGER_INS_SIGN_EIP712, LEDGER_INS_SIGN_TRANSACTION, TREZOR_MSG_ETHEREUM_SIGN_TX_EIP1559,
        TREZOR_MSG_ETHEREUM_SIGN_TYPED_HASH, hardware_sign_tx, ledger_build_sign_eip712_apdu,
        ledger_build_sign_tx_apdus, ledger_frame_hid_packets, ledger_parse_signature_response,
        ledger_unframe_hid_packets, trezor_build_sign_eip1559_packets,
        trezor_build_sign_typed_hash_packets,
    },
    protocol::{Code, Reply},
    safe_vault::{
        AllowedTargetSelector, MultiSendCall, SAFE_DOMAIN_SEPARATOR_TYPEHASH,
        SAFE_MULTISEND_CALL_ONLY_V141, SAFE_TX_TYPEHASH, SafeTxInput, SafeTxPreviewRequest,
        SocialRecoveryConfig, ZodiacDailyCapPolicy, build_exact_approve_and_deposit_batch,
        compute_safe_tx_hashes, decode_multi_send_call_only, encode_multi_send_call_only,
        preview_safe_tx,
    },
    session::{Report, Session},
};

fn sample_tx(chain_id: u64, to: Address, value: U256, data: Vec<u8>) -> UnsignedEip1559Tx {
    UnsignedEip1559Tx {
        chain_id,
        nonce: 7,
        max_priority_fee_per_gas_wei: "1500000000".into(),
        max_fee_per_gas_wei: "30000000000".into(),
        gas_limit: 120_000,
        to: to.to_checksum(None),
        value_wei: value.to_string(),
        data_hex: format!("0x{}", hex::encode(data)),
        from: Some(address!("0x1111111111111111111111111111111111111111").to_checksum(None)),
        ens_name: None,
    }
}

#[test]
fn erc7730_decodes_erc20_weth_multisend_morpho_cow_aave_ens_and_flags_risks() {
    let recipient = address!("0x2222222222222222222222222222222222222222");
    let usdc = chains::ETHEREUM_USDC;

    // 1. ERC-20 transfer
    let transfer_data = Erc20::transferCall {
        to: recipient,
        value: U256::from(25_500_000u64),
    }
    .abi_encode();
    let (dec, risks) = decode_calldata(1, usdc, U256::ZERO, &transfer_data, None).unwrap();
    assert!(dec.verified_descriptor && !dec.blind_calldata_warning);
    assert_eq!(dec.action, "Transfer");
    assert_eq!(dec.token_symbol.as_deref(), Some("USDC"));
    assert_eq!(dec.amount_formatted.as_deref(), Some("25.5 USDC"));
    assert!(risks.is_empty());

    // 2. Unlimited ERC-20 approve (U256::MAX) -> Critical risk
    let unlim = Erc20::approveCall {
        spender: chains::COW_VAULT_RELAYER,
        value: U256::MAX,
    }
    .abi_encode();
    let (dec, risks) = decode_calldata(
        1,
        usdc,
        U256::ZERO,
        &unlim,
        Some(U256::from(100_000_000u64)),
    )
    .unwrap();
    assert!(dec.verified_descriptor);
    assert!(
        risks
            .iter()
            .any(|r| r.code == "unlimited_approval" && r.severity == RiskSeverity::Critical)
    );

    // 3. Approve > 10x balance -> High risk
    let big = Erc20::approveCall {
        spender: chains::COW_VAULT_RELAYER,
        value: U256::from(5_000_000_000u64),
    }
    .abi_encode();
    let (_, risks) =
        decode_calldata(1, usdc, U256::ZERO, &big, Some(U256::from(100_000_000u64))).unwrap();
    assert!(
        risks
            .iter()
            .any(|r| r.code == "approval_exceeds_10x_balance" && r.severity == RiskSeverity::High)
    );

    // 4. Revoke approve(spender, 0) -> clean Revoke approval with zero risk flags
    let revoke = Erc20::approveCall {
        spender: chains::COW_VAULT_RELAYER,
        value: U256::ZERO,
    }
    .abi_encode();
    let (dec, risks) = decode_calldata(1, usdc, U256::ZERO, &revoke, None).unwrap();
    assert_eq!(dec.action, "Revoke approval");
    assert!(dec.summary.contains("CoW VaultRelayer"));
    assert!(risks.is_empty());

    // 5. EIP-2612 permit with unlimited value
    let permit = IClearSignAbi::permitCall {
        owner: recipient,
        spender: chains::COW_VAULT_RELAYER,
        value: U256::MAX,
        deadline: U256::from(1_900_000_000u64),
        v: 27,
        r: B256::repeat_byte(0x11),
        s: B256::repeat_byte(0x22),
    }
    .abi_encode();
    let (dec, risks) = decode_calldata(1, usdc, U256::ZERO, &permit, None).unwrap();
    assert_eq!(dec.protocol, "ERC-20 Permit");
    assert!(risks.iter().any(|r| r.code == "unlimited_approval"));

    // 6. WETH wrap & unwrap
    let weth_dep = IClearSignAbi::deposit_0Call {}.abi_encode();
    let (dec, _) = decode_calldata(
        1,
        chains::ETHEREUM_WETH,
        U256::from(1_000_000_000_000_000_000u128),
        &weth_dep,
        None,
    )
    .unwrap();
    assert_eq!(dec.action, "Wrap ETH");
    let weth_wd = IClearSignAbi::withdraw_0Call {
        wad: U256::from(500_000_000_000_000_000u128),
    }
    .abi_encode();
    let (dec, _) = decode_calldata(1, chains::ETHEREUM_WETH, U256::ZERO, &weth_wd, None).unwrap();
    assert_eq!(dec.action, "Unwrap WETH");

    // 7. CoW setPreSignature, Morpho ERC-4626 deposit, Aave v3 supply, ENS setName
    let cow = IClearSignAbi::setPreSignatureCall {
        orderUid: Bytes::from(vec![0xaa; 56]),
        signed: true,
    }
    .abi_encode();
    assert_eq!(
        decode_calldata(1, chains::COW_VAULT_RELAYER, U256::ZERO, &cow, None)
            .unwrap()
            .0
            .protocol,
        "CoW Protocol"
    );
    let morpho = IClearSignAbi::deposit_1Call {
        assets: U256::from(50_000_000u64),
        receiver: recipient,
    }
    .abi_encode();
    assert_eq!(
        decode_calldata(1, recipient, U256::ZERO, &morpho, None)
            .unwrap()
            .0
            .protocol,
        "Morpho / ERC-4626"
    );
    let aave = IClearSignAbi::supply_1Call {
        asset: usdc,
        amount: U256::from(10_000_000u64),
        onBehalfOf: recipient,
        referralCode: 0,
    }
    .abi_encode();
    assert_eq!(
        decode_calldata(1, recipient, U256::ZERO, &aave, None)
            .unwrap()
            .0
            .protocol,
        "Aave v3"
    );
    let ens = IClearSignAbi::setNameCall {
        name: "alice.eth".into(),
    }
    .abi_encode();
    let (dec, _) = decode_calldata(1, recipient, U256::ZERO, &ens, None).unwrap();
    assert_eq!(dec.protocol, "ENS");
    assert!(dec.summary.contains("alice.eth"));

    // 8. Dangerous proxy upgrade -> Critical risk
    let upgrade = IClearSignAbi::upgradeToCall {
        newImplementation: recipient,
    }
    .abi_encode();
    let (_, risks) = decode_calldata(1, recipient, U256::ZERO, &upgrade, None).unwrap();
    assert!(
        risks
            .iter()
            .any(|r| r.code == "dangerous_admin_or_proxy_call"
                && r.severity == RiskSeverity::Critical)
    );

    // 9. Unknown selector -> Fail-closed blind calldata warning
    let (dec, risks) = decode_calldata(
        1,
        recipient,
        U256::ZERO,
        &[0xde, 0xad, 0xbe, 0xef, 0x01, 0x02],
        None,
    )
    .unwrap();
    assert!(!dec.verified_descriptor && dec.blind_calldata_warning);
    assert!(
        risks
            .iter()
            .any(|r| r.code == "unverified_blind_calldata" && r.severity == RiskSeverity::Critical)
    );
}

#[test]
fn multisend_call_only_hard_rejects_delegatecall_operation_1() {
    let target = address!("0x2222222222222222222222222222222222222222");
    // Construct malicious packed entry with operation == 1 (DELEGATECALL)
    let mut bad_packed = Vec::new();
    bad_packed.push(1u8); // operation = DELEGATECALL (FORBIDDEN!)
    bad_packed.extend_from_slice(target.as_slice());
    bad_packed.extend_from_slice(&U256::ZERO.to_be_bytes::<32>());
    bad_packed.extend_from_slice(&U256::from(4u64).to_be_bytes::<32>());
    bad_packed.extend_from_slice(&[0x36, 0x59, 0xcf, 0xe6]);

    let err = decode_multi_send_call_only(&bad_packed).unwrap_err();
    assert_eq!(err.place, "safe delegatecall_forbidden");

    let wrapped = IClearSignAbi::multiSendCall {
        transactions: Bytes::from(bad_packed),
    }
    .abi_encode();
    let err2 =
        decode_calldata(1, SAFE_MULTISEND_CALL_ONLY_V141, U256::ZERO, &wrapped, None).unwrap_err();
    assert_eq!(err2.place, "safe delegatecall_forbidden");

    // Outer Safe tx with operation=1 to arbitrary (non-MultiSendCallOnly) contract MUST hard-reject
    let bad_safe = SafeTxPreviewRequest {
        safe_tx: SafeTxInput {
            chain_id: 1,
            safe_address: address!("0x3333333333333333333333333333333333333333").to_checksum(None),
            to: target.to_checksum(None),
            value_wei: "0".into(),
            data_hex: "0x".into(),
            operation: 1,
            safe_tx_gas: "0".into(),
            base_gas: "0".into(),
            gas_price: "0".into(),
            gas_token: Address::ZERO.to_checksum(None),
            refund_receiver: Address::ZERO.to_checksum(None),
            nonce: 0,
        },
        policy: None,
        recovery: None,
    };
    assert_eq!(
        preview_safe_tx(&bad_safe).unwrap_err().place,
        "safe delegatecall_forbidden"
    );
}

#[test]
fn ambire_mutation_guard_rejects_every_single_field_mutation() {
    let usdc = chains::ETHEREUM_USDC;
    let spender = chains::COW_VAULT_RELAYER;
    let data = Erc20::approveCall {
        spender,
        value: U256::from(100_000_000u64),
    }
    .abi_encode();
    let tx = sample_tx(1, usdc, U256::ZERO, data);
    let preview = preview_clear_sign_offline(&ClearSignPreviewRequest {
        tx: tx.clone(),
        simulate: false,
        owner_balance_raw: None,
        security_profile: None,
    })
    .unwrap();

    // Unmutated passes cleanly
    preview.binding.verify_unmutated(&tx).unwrap();

    // Mutate every critical tx field one by one: to, value, data, chainId, nonce, maxFeePerGas, maxPriorityFeePerGas, gasLimit
    let mut mutated_cases = Vec::new();
    let mut m_to = tx.clone();
    m_to.to = address!("0x9999999999999999999999999999999999999999").to_checksum(None);
    mutated_cases.push(("to", m_to));
    let mut m_val = tx.clone();
    m_val.value_wei = "1".into();
    mutated_cases.push(("value", m_val));
    let mut m_data = tx.clone();
    m_data.data_hex = format!(
        "0x{}",
        hex::encode(
            Erc20::approveCall {
                spender,
                value: U256::MAX
            }
            .abi_encode()
        )
    );
    mutated_cases.push(("data", m_data));
    let mut m_chain = tx.clone();
    m_chain.chain_id = 8_453;
    mutated_cases.push(("chainId", m_chain));
    let mut m_nonce = tx.clone();
    m_nonce.nonce = tx.nonce + 1;
    mutated_cases.push(("nonce", m_nonce));
    let mut m_fee = tx.clone();
    m_fee.max_fee_per_gas_wei = "30000000001".into();
    mutated_cases.push(("maxFeePerGas", m_fee));
    let mut m_tip = tx.clone();
    m_tip.max_priority_fee_per_gas_wei = "1500000001".into();
    mutated_cases.push(("maxPriorityFeePerGas", m_tip));
    let mut m_gas = tx.clone();
    m_gas.gas_limit = tx.gas_limit + 1;
    mutated_cases.push(("gasLimit", m_gas));

    for (label, mutated) in mutated_cases {
        let err = preview.binding.verify_unmutated(&mutated).unwrap_err();
        assert_eq!(
            err.place, "clear_sign review_mutation_detected",
            "field {label} mutation must be rejected"
        );
    }

    // Mutating the displayed human intent inside binding MUST also fail!
    let mut tampered_binding = preview.binding.clone();
    tampered_binding.human_intent.action_summary = "Harmless summary".into();
    assert_eq!(
        tampered_binding.verify_unmutated(&tx).unwrap_err().place,
        "clear_sign review_mutation_detected"
    );
}

#[test]
fn safe_v141_eip712_safe_tx_hash_matches_official_upstream_golden_vector() {
    // Verify canonical EIP-712 typehashes from Safe.sol v1.4.1
    assert_eq!(
        keccak256("EIP712Domain(uint256 chainId,address verifyingContract)"),
        SAFE_DOMAIN_SEPARATOR_TYPEHASH
    );
    assert_eq!(
        keccak256(
            "SafeTx(address to,uint256 value,bytes data,uint8 operation,uint256 safeTxGas,uint256 baseGas,uint256 gasPrice,address gasToken,address refundReceiver,uint256 nonce)"
        ),
        SAFE_TX_TYPEHASH
    );

    // Official Safe v1.3.0 / v1.4.1 / v1.5.0 golden vector (safe-global/safe-eth-py test_hash_safe_multisig_tx_1_3)
    let stx = SafeTxInput {
        chain_id: 4,
        safe_address: "0x2B0b9cBDA3D7b0F760187c52A8FFB18C48E5d96A".into(),
        to: "0x79613FD49472C3C7a32188e45ff00e7bdC8a897d".into(),
        value_wei: "2".into(),
        data_hex: "0x1212".into(),
        operation: 0,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: "0xFA995c7a0d32A4e7497508a5C380369BE8dB49Db".into(),
        refund_receiver: "0x6b92f5E5360bfCa8F5d3FcE65D87382967847983".into(),
        nonce: 17,
    };
    let hashes = compute_safe_tx_hashes(&stx).unwrap();
    assert_eq!(
        hashes.safe_tx_hash,
        b256!("0x01d42a801ac44d3ebd43592be980dea0756d7f7b27d718d3016a42ea7ce85587")
    );
}

#[test]
fn safe_atomic_batch_and_zodiac_roles_daily_cap_and_social_recovery_invariants() {
    let safe_addr = address!("0x3333333333333333333333333333333333333333");
    let vault = address!("0x4444444444444444444444444444444444444444");
    let usdc = chains::BASE_USDC;

    // Unlimited or zero approval in atomic batch MUST be rejected
    let dep_call = Bytes::from(
        IClearSignAbi::deposit_1Call {
            assets: U256::from(50_000_000u64),
            receiver: safe_addr,
        }
        .abi_encode(),
    );
    assert_eq!(
        build_exact_approve_and_deposit_batch(
            usdc,
            vault,
            U256::MAX,
            vault,
            U256::ZERO,
            dep_call.clone(),
            true
        )
        .unwrap_err()
        .place,
        "safe batch_unlimited_approval"
    );
    assert_eq!(
        build_exact_approve_and_deposit_batch(
            usdc,
            vault,
            U256::ZERO,
            vault,
            U256::ZERO,
            dep_call.clone(),
            true
        )
        .unwrap_err()
        .place,
        "safe batch_zero_amount"
    );

    // Valid exact batch: approve(50 USDC) + deposit(50 USDC) + approve(0) reset
    let batch_calldata = build_exact_approve_and_deposit_batch(
        usdc,
        vault,
        U256::from(50_000_000u64),
        vault,
        U256::ZERO,
        dep_call,
        true,
    )
    .unwrap();
    let policy = ZodiacDailyCapPolicy {
        token: usdc.to_checksum(None),
        daily_limit_raw: "100000000".into(), // 100 USDC/day
        spent_today_raw: "40000000".into(),  // 40 USDC spent
        allowed_targets: vec![
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: "0x095ea7b3".into(),
            },
            AllowedTargetSelector {
                target: vault.to_checksum(None),
                selector_hex: "0x6e553f65".into(),
            },
        ],
        forbid_delegatecall: true,
        forbid_unlimited_approval: true,
    };
    let recovery_ok = SocialRecoveryConfig {
        guardians: vec![
            address!("0x5555555555555555555555555555555555555555").to_checksum(None),
            address!("0x6666666666666666666666666666666666666666").to_checksum(None),
        ],
        threshold: 2,
        delay_seconds: 7 * 86_400,
    };
    let stx = SafeTxInput {
        chain_id: 8_453,
        safe_address: safe_addr.to_checksum(None),
        to: SAFE_MULTISEND_CALL_ONLY_V141.to_checksum(None),
        value_wei: "0".into(),
        data_hex: format!("0x{}", hex::encode(&batch_calldata)),
        operation: 1, // Pinned MultiSendCallOnly DELEGATECALL with CALL-only inner items
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: Address::ZERO.to_checksum(None),
        refund_receiver: Address::ZERO.to_checksum(None),
        nonce: 3,
    };
    // 40 + 50 = 90 <= 100 USDC -> 1-tap Touch ID daily cap allowed!
    let resp = preview_safe_tx(&SafeTxPreviewRequest {
        safe_tx: stx.clone(),
        policy: Some(policy.clone()),
        recovery: Some(recovery_ok),
    })
    .unwrap();
    assert_eq!(resp.decoded.subcalls.len(), 3);
    assert_eq!(resp.decoded.subcalls[0].action, "Approve spending");
    assert_eq!(resp.decoded.subcalls[1].action, "Vault deposit");
    assert_eq!(resp.decoded.subcalls[2].action, "Revoke approval");
    let dec = resp.policy_decision.unwrap();
    assert!(dec.allowed_within_daily_cap && !dec.requires_owner_quorum && !dec.blocked);
    assert_eq!(dec.signer_tier, "touch_id_daily_cap");

    // Daily cap exceeded (spent_today = 60, + 50 = 110 > 100) -> escalates to owner quorum!
    let mut exceeded_policy = policy.clone();
    exceeded_policy.spent_today_raw = "60000000".into();
    let resp_over = preview_safe_tx(&SafeTxPreviewRequest {
        safe_tx: stx.clone(),
        policy: Some(exceeded_policy),
        recovery: None,
    })
    .unwrap();
    let dec_over = resp_over.policy_decision.unwrap();
    assert!(!dec_over.allowed_within_daily_cap && dec_over.requires_owner_quorum);
    assert_eq!(dec_over.signer_tier, "owner_quorum_required");

    // Social recovery < 7 days MUST fail closed
    let bad_rec = SocialRecoveryConfig {
        guardians: vec![vault.to_checksum(None)],
        threshold: 1,
        delay_seconds: 3_600,
    };
    assert_eq!(
        preview_safe_tx(&SafeTxPreviewRequest {
            safe_tx: stx,
            policy: None,
            recovery: Some(bad_rec)
        })
        .unwrap_err()
        .place,
        "safe recovery_delay"
    );

    // MultiSendCallOnly round-trip check
    let encoded = encode_multi_send_call_only(&[MultiSendCall {
        to: vault,
        value: U256::from(1u64),
        data: Bytes::from(vec![1, 2, 3, 4]),
    }])
    .unwrap();
    let call = IClearSignAbi::multiSendCall::abi_decode_validate(&encoded).unwrap();
    let decoded_calls = decode_multi_send_call_only(&call.transactions).unwrap();
    assert_eq!(decoded_calls.len(), 1);
    assert_eq!(decoded_calls[0].to, vault);
}

#[test]
fn ledger_0x04_0x0c_and_trezor_452_464_framing_mutation_guard_and_ecrecover() {
    let signer = PrivateKeySigner::random();
    let device_addr = signer.address().to_checksum(None);

    // 1. Multi-chunk Ledger 0x04 EIP-1559 APDU chunking (> 255 bytes calldata)
    let large_data = vec![0xab; 400];
    let tx = sample_tx(1, chains::ETHEREUM_USDC, U256::ZERO, large_data);
    let preview = preview_clear_sign_offline(&ClearSignPreviewRequest {
        tx: tx.clone(),
        simulate: false,
        owner_balance_raw: None,
        security_profile: None,
    })
    .unwrap();
    let (unsigned_payload, signing_hash) =
        cloak_wallet::clear_sign::encode_eip1559_for_signing(&tx).unwrap();
    let apdus = ledger_build_sign_tx_apdus(0, &unsigned_payload).unwrap();
    assert!(apdus.len() >= 2);
    assert_eq!(
        &apdus[0][0..4],
        &[LEDGER_CLA_ETH, LEDGER_INS_SIGN_TRANSACTION, 0x00, 0x00]
    );
    assert_eq!(
        &apdus[1][0..4],
        &[LEDGER_CLA_ETH, LEDGER_INS_SIGN_TRANSACTION, 0x80, 0x00]
    );
    let framed = ledger_frame_hid_packets(&apdus[0]);
    assert_eq!(ledger_unframe_hid_packets(&framed).unwrap(), apdus[0]);

    // 2. Ledger 0x0C EIP-712 single APDU format
    let d_hash = B256::repeat_byte(0x11);
    let m_hash = B256::repeat_byte(0x22);
    let eip712_apdu = ledger_build_sign_eip712_apdu(0, d_hash, m_hash);
    assert_eq!(
        &eip712_apdu[0..5],
        &[LEDGER_CLA_ETH, LEDGER_INS_SIGN_EIP712, 0x00, 0x00, 85]
    );
    assert_eq!(eip712_apdu.len(), 90);

    // 3. Ledger signature parser: valid, user cancel 6985, malformed, zero r/s
    let sig = signer.sign_hash_sync(&signing_hash).unwrap();
    let raw = sig.as_bytes();
    let mut ledger_resp = vec![raw[64]];
    ledger_resp.extend_from_slice(&raw[0..64]);
    ledger_resp.extend_from_slice(&[0x90, 0x00]);
    let parsed_sig = ledger_parse_signature_response(&ledger_resp).unwrap();
    assert_eq!(&parsed_sig[0..64], &raw[0..64]);
    assert_eq!(
        ledger_parse_signature_response(&[0x69, 0x85])
            .unwrap_err()
            .place,
        "ledger user_rejected"
    );
    assert_eq!(
        ledger_parse_signature_response(&[0x00; 10])
            .unwrap_err()
            .place,
        "ledger sig apdu"
    );
    let mut zero_r = vec![0u8; 67];
    zero_r[65] = 0x90;
    assert_eq!(
        ledger_parse_signature_response(&zero_r).unwrap_err().place,
        "ledger sig zero"
    );

    // 4. Trezor 452 & 464 wire framing
    let trezor_tx_pkts = trezor_build_sign_eip1559_packets(0, &tx).unwrap();
    assert_eq!(&trezor_tx_pkts[0][0..3], b"?##");
    assert_eq!(
        u16::from_be_bytes([trezor_tx_pkts[0][3], trezor_tx_pkts[0][4]]),
        TREZOR_MSG_ETHEREUM_SIGN_TX_EIP1559
    );
    let trezor_712_pkts = trezor_build_sign_typed_hash_packets(0, d_hash, m_hash);
    assert_eq!(
        u16::from_be_bytes([trezor_712_pkts[0][3], trezor_712_pkts[0][4]]),
        TREZOR_MSG_ETHEREUM_SIGN_TYPED_HASH
    );

    // 5. hardware_sign_tx end-to-end: verifies binding + USB policy + ecrecover + honest disclosure
    let mut sig_norm = raw;
    if sig_norm[64] < 27 {
        sig_norm[64] += 27;
    }
    let ok_req = HardwareSignTxRequest {
        vendor: "ledger".into(),
        model: "nano_x".into(),
        transport: "usb_hid".into(),
        firmware_version: "2.2.4".into(),
        app_version: Some("1.12.0".into()),
        account_index: 0,
        device_address: device_addr.clone(),
        binding: preview.binding.clone(),
        tx: Some(tx.clone()),
        safe_tx: None,
        signature_hex: Some(format!("0x{}", hex::encode(sig_norm))),
    };
    let ok_resp = hardware_sign_tx(&ok_req).unwrap();
    assert!(ok_resp.signature_verified);
    assert_eq!(
        ok_resp.verified_signer.as_deref(),
        Some(device_addr.as_str())
    );
    assert_eq!(ok_resp.disclosure_summary, HARDWARE_TX_SIGNING_DISCLOSURE);
    assert!(
        ok_resp
            .disclosure_summary
            .contains("NOT yet been independently verified on real hardware")
    );

    // Rejects Bluetooth, EOL Nano S, mutated tx, and wrong signer address
    assert!(
        hardware_sign_tx(&HardwareSignTxRequest {
            transport: "bluetooth".into(),
            ..ok_req.clone()
        })
        .is_err()
    );
    assert!(
        hardware_sign_tx(&HardwareSignTxRequest {
            model: "nano_s".into(),
            ..ok_req.clone()
        })
        .is_err()
    );
    let mut mutated_tx = tx.clone();
    mutated_tx.nonce += 1;
    assert_eq!(
        hardware_sign_tx(&HardwareSignTxRequest {
            tx: Some(mutated_tx),
            ..ok_req.clone()
        })
        .unwrap_err()
        .place,
        "clear_sign review_mutation_detected"
    );
    let other = PrivateKeySigner::random().address().to_checksum(None);
    assert_eq!(
        hardware_sign_tx(&HardwareSignTxRequest {
            device_address: other,
            ..ok_req
        })
        .unwrap_err()
        .place,
        "hw tx signer_mismatch"
    );
}

#[tokio::test]
async fn local_only_and_non_tor_rpc_gates_and_session_json_rpc_ops() {
    // 1. LocalOnly unconditionally blocks RPC simulation & allowance scan (even on testchain 31337)
    assert_eq!(
        enforce_rpc_privacy_gate(31_337, Some("localOnly"))
            .unwrap_err()
            .place,
        "clear_sign local_only_blocked"
    );
    assert_eq!(
        enforce_rpc_privacy_gate(1, Some("local_only"))
            .unwrap_err()
            .place,
        "clear_sign local_only_blocked"
    );
    // Live mainnet without HTTPS_PROXY Tor tunnel MUST be blocked
    if std::env::var("HTTPS_PROXY").is_err() {
        assert_eq!(
            enforce_rpc_privacy_gate(1, Some("privateCloud"))
                .unwrap_err()
                .place,
            "clear_sign tor_required"
        );
    }

    // 2. Solidity Error(string) & Panic(uint256) revert reason decoding
    let mut err_revert = vec![0x08, 0xc3, 0x79, 0xa0];
    err_revert.extend_from_slice(&U256::from(32u64).to_be_bytes::<32>());
    err_revert.extend_from_slice(&U256::from(12u64).to_be_bytes::<32>());
    err_revert.extend_from_slice(b"ERC20: fail!");
    assert_eq!(decode_revert_reason(&err_revert), "ERC20: fail!");
    let mut panic_revert = vec![0x4e, 0x48, 0x7b, 0x71];
    panic_revert.extend_from_slice(&U256::from(0x11u64).to_be_bytes::<32>());
    assert_eq!(decode_revert_reason(&panic_revert), "Solidity Panic(0x11)");

    // 3. Allowance revoke builder produces exact approve(spender, 0) + clear-sign preview
    let revoke_resp = build_allowance_revoke(
        &AllowanceRevokeBuildRequest {
            chain_id: 1,
            token: chains::ETHEREUM_USDC.to_checksum(None),
            spender: chains::COW_VAULT_RELAYER.to_checksum(None),
            nonce: Some(12),
            gas_limit: Some(65_000),
            max_fee_per_gas_wei: Some("2000000000".into()),
            max_priority_fee_per_gas_wei: Some("100000000".into()),
            from: None,
            simulate: false,
            populate_live_params: false,
            security_profile: Some("privateCloud".into()),
        },
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(revoke_resp.preview.decoded.action, "Revoke approval");
    assert_eq!(revoke_resp.preview.decoded.amount_raw.as_deref(), Some("0"));
    assert!(!revoke_resp.preview.requires_explicit_risk_ack);

    // 4. Session::handle dispatches clear_sign_preview, allowance_revoke_build, safe_tx_preview, hardware_sign_tx
    let mut session = Session::default();
    let report: Report = Arc::new(|_| {});
    let revoke_line = format!(
        r#"{{"op":"allowanceRevokeBuild","chainId":1,"token":"{}","spender":"{}","nonce":5,"simulate":false}}"#,
        chains::ETHEREUM_USDC.to_checksum(None),
        chains::COW_VAULT_RELAYER.to_checksum(None)
    );
    match session.handle(&revoke_line, &report).await.unwrap() {
        Reply::AllowanceRevokeBuild(r) => assert_eq!(r.preview.decoded.action, "Revoke approval"),
        _ => panic!("expected AllowanceRevokeBuild reply"),
    }

    // LocalOnly simulation via Session::handle MUST fail closed with Code::Rejected
    let local_only_line = format!(
        r#"{{"op":"clear_sign_preview","simulate":true,"securityProfile":"localOnly","tx":{{"chainId":1,"nonce":0,"maxPriorityFeePerGasWei":"1","maxFeePerGasWei":"2","gasLimit":21000,"to":"{}","valueWei":"0","dataHex":"0x"}}}}"#,
        chains::ETHEREUM_USDC.to_checksum(None)
    );
    let err = session
        .handle(&local_only_line, &report)
        .await
        .err()
        .expect("localOnly must reject");
    assert!(matches!(err.code, Code::Rejected));
    assert_eq!(err.place, "clear_sign local_only_blocked");
}

#[test]
fn watchdog_p1_regressions_safe_zodiac_multisend_hardware_and_gas_chain_guards() {
    let usdc = chains::BASE_USDC;
    let other_tok = chains::ETHEREUM_WETH;
    let vault = address!("0x1111111111111111111111111111111111111111");
    let evil = address!("0xdead00000000000000000000000000000000beef");
    let safe_addr = address!("0x2222222222222222222222222222222222222222");

    // P1-1a: Unpinned multiSend(bytes) on non-MultiSendCallOnly target MUST fall through to blind Critical risk
    let valid_batch = encode_multi_send_call_only(&[MultiSendCall {
        to: usdc,
        value: U256::ZERO,
        data: Bytes::from(
            Erc20::transferCall {
                to: vault,
                value: U256::from(10_000_000u64),
            }
            .abi_encode(),
        ),
    }])
    .unwrap();
    let (evil_dec, evil_risks) = decode_calldata(1, evil, U256::ZERO, &valid_batch, None).unwrap();
    assert!(!evil_dec.verified_descriptor);
    assert!(evil_dec.blind_calldata_warning);
    assert_ne!(evil_dec.protocol, "Safe MultiSendCallOnly");
    assert!(
        evil_risks
            .iter()
            .any(|r| r.code == "unverified_blind_calldata" && r.severity == RiskSeverity::Critical)
    );

    // P1-1b: Privileged admin/proxy calls MUST NEVER pass Zodiac Roles daily cap (even with empty allowed_targets)
    let empty_allowlist_policy = ZodiacDailyCapPolicy {
        token: usdc.to_checksum(None),
        daily_limit_raw: "100000000".into(),
        spent_today_raw: "40000000".into(),
        allowed_targets: vec![],
        forbid_delegatecall: true,
        forbid_unlimited_approval: true,
    };
    for admin_call in [
        IClearSignAbi::upgradeToCall {
            newImplementation: evil,
        }
        .abi_encode(),
        IClearSignAbi::transferOwnershipCall { newOwner: evil }.abi_encode(),
        IClearSignAbi::setApprovalForAllCall {
            operator: evil,
            approved: true,
        }
        .abi_encode(),
    ] {
        let stx = SafeTxInput {
            chain_id: 8_453,
            safe_address: safe_addr.to_checksum(None),
            to: vault.to_checksum(None),
            value_wei: "0".into(),
            data_hex: format!("0x{}", hex::encode(&admin_call)),
            operation: 0,
            safe_tx_gas: "0".into(),
            base_gas: "0".into(),
            gas_price: "0".into(),
            gas_token: Address::ZERO.to_checksum(None),
            refund_receiver: Address::ZERO.to_checksum(None),
            nonce: 1,
        };
        let dec = preview_safe_tx(&SafeTxPreviewRequest {
            safe_tx: stx,
            policy: Some(empty_allowlist_policy.clone()),
            recovery: None,
        })
        .unwrap()
        .policy_decision
        .unwrap();
        assert!(!dec.allowed_within_daily_cap && dec.blocked);
        assert_eq!(dec.signer_tier, "blocked_admin_or_proxy_call");
    }

    // P1-1c: Empty allowed_targets fails closed to owner_quorum_required even for tiny ERC-20 transfer
    let small_transfer = Erc20::transferCall {
        to: vault,
        value: U256::from(1_000_000u64),
    }
    .abi_encode();
    let transfer_stx = SafeTxInput {
        chain_id: 8_453,
        safe_address: safe_addr.to_checksum(None),
        to: usdc.to_checksum(None),
        value_wei: "0".into(),
        data_hex: format!("0x{}", hex::encode(&small_transfer)),
        operation: 0,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: Address::ZERO.to_checksum(None),
        refund_receiver: Address::ZERO.to_checksum(None),
        nonce: 2,
    };
    let empty_dec = preview_safe_tx(&SafeTxPreviewRequest {
        safe_tx: transfer_stx,
        policy: Some(empty_allowlist_policy),
        recovery: None,
    })
    .unwrap()
    .policy_decision
    .unwrap();
    assert!(!empty_dec.allowed_within_daily_cap && empty_dec.requires_owner_quorum);
    assert_eq!(empty_dec.signer_tier, "owner_quorum_required");

    // P1-1d: Nested MultiSendCallOnly (depth 2) spend MUST be recursively summed against daily cap
    let inner_batch = encode_multi_send_call_only(&[MultiSendCall {
        to: usdc,
        value: U256::ZERO,
        data: Bytes::from(
            Erc20::transferCall {
                to: vault,
                value: U256::from(70_000_000u64), // 40 + 70 = 110 > 100
            }
            .abi_encode(),
        ),
    }])
    .unwrap();
    let outer_batch = encode_multi_send_call_only(&[MultiSendCall {
        to: SAFE_MULTISEND_CALL_ONLY_V141,
        value: U256::ZERO,
        data: inner_batch,
    }])
    .unwrap();
    let strict_policy = ZodiacDailyCapPolicy {
        token: usdc.to_checksum(None),
        daily_limit_raw: "100000000".into(),
        spent_today_raw: "40000000".into(),
        allowed_targets: vec![
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(Erc20::transferCall::SELECTOR)),
            },
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: format!(
                    "0x{}",
                    hex::encode(IClearSignAbi::increaseAllowanceCall::SELECTOR)
                ),
            },
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(IClearSignAbi::permitCall::SELECTOR)),
            },
            AllowedTargetSelector {
                target: other_tok.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(Erc20::approveCall::SELECTOR)),
            },
        ],
        forbid_delegatecall: true,
        forbid_unlimited_approval: true,
    };
    let nested_stx = SafeTxInput {
        chain_id: 8_453,
        safe_address: safe_addr.to_checksum(None),
        to: SAFE_MULTISEND_CALL_ONLY_V141.to_checksum(None),
        value_wei: "0".into(),
        data_hex: format!("0x{}", hex::encode(&outer_batch)),
        operation: 1,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: Address::ZERO.to_checksum(None),
        refund_receiver: Address::ZERO.to_checksum(None),
        nonce: 3,
    };
    let nested_dec = preview_safe_tx(&SafeTxPreviewRequest {
        safe_tx: nested_stx,
        policy: Some(strict_policy.clone()),
        recovery: None,
    })
    .unwrap()
    .policy_decision
    .unwrap();
    assert!(!nested_dec.allowed_within_daily_cap && nested_dec.requires_owner_quorum);
    assert_eq!(nested_dec.signer_tier, "owner_quorum_required");

    // P1-1e: increaseAllowance, permit, non-zero ETH value under ERC-20 policy, and foreign ERC-20 all escalate
    let inc_data = IClearSignAbi::increaseAllowanceCall {
        spender: vault,
        addedValue: U256::from(70_000_000u64),
    }
    .abi_encode();
    let permit_data = IClearSignAbi::permitCall {
        owner: safe_addr,
        spender: vault,
        value: U256::from(70_000_000u64),
        deadline: U256::from(1_900_000_000u64),
        v: 27,
        r: B256::repeat_byte(0x11),
        s: B256::repeat_byte(0x22),
    }
    .abi_encode();
    let foreign_approve = Erc20::approveCall {
        spender: vault,
        value: U256::from(10u64),
    }
    .abi_encode();
    for (target, value_wei, data) in [
        (usdc, "0", inc_data),
        (usdc, "0", permit_data),
        (usdc, "1", small_transfer),
        (other_tok, "0", foreign_approve),
    ] {
        let stx = SafeTxInput {
            chain_id: 8_453,
            safe_address: safe_addr.to_checksum(None),
            to: target.to_checksum(None),
            value_wei: value_wei.into(),
            data_hex: format!("0x{}", hex::encode(&data)),
            operation: 0,
            safe_tx_gas: "0".into(),
            base_gas: "0".into(),
            gas_price: "0".into(),
            gas_token: Address::ZERO.to_checksum(None),
            refund_receiver: Address::ZERO.to_checksum(None),
            nonce: 4,
        };
        let dec = preview_safe_tx(&SafeTxPreviewRequest {
            safe_tx: stx,
            policy: Some(strict_policy.clone()),
            recovery: None,
        })
        .unwrap()
        .policy_decision
        .unwrap();
        assert!(!dec.allowed_within_daily_cap && dec.requires_owner_quorum);
        assert_eq!(dec.signer_tier, "owner_quorum_required");
    }

    // P1-2a: hardware_sign_tx MUST reject Safe DELEGATECALL (operation == 1 to non-MultiSend target)
    let signer = PrivateKeySigner::random();
    let device_addr = signer.address().to_checksum(None);
    let evil_safe_tx = SafeTxInput {
        chain_id: 1,
        safe_address: safe_addr.to_checksum(None),
        to: evil.to_checksum(None),
        value_wei: "0".into(),
        data_hex: "0x".into(),
        operation: 1,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: Address::ZERO.to_checksum(None),
        refund_receiver: Address::ZERO.to_checksum(None),
        nonce: 0,
    };
    let evil_hashes = compute_safe_tx_hashes(&evil_safe_tx).unwrap();
    let (evil_decoded, _) = decode_calldata(1, evil, U256::ZERO, &[], None).unwrap();
    let evil_binding = ClearSignReviewBinding::bind_digest(
        1,
        evil_hashes.safe_tx_hash,
        evil_hashes.struct_hash,
        &evil_decoded,
        "0".into(),
        "cloak-safe-v1.4.1/v1",
    );
    assert_eq!(
        hardware_sign_tx(&HardwareSignTxRequest {
            vendor: "ledger".into(),
            model: "nano_x".into(),
            transport: "usb_hid".into(),
            firmware_version: "2.2.4".into(),
            app_version: Some("1.12.0".into()),
            account_index: 0,
            device_address: device_addr.clone(),
            binding: evil_binding,
            tx: None,
            safe_tx: Some(evil_safe_tx),
            signature_hex: None,
        })
        .unwrap_err()
        .place,
        "safe delegatecall_forbidden"
    );

    // P1-2b: hardware_sign_tx MUST reject forged human_intent (even if local digest was recomputed over forged intent)
    let real_tx = sample_tx(1, chains::ETHEREUM_USDC, U256::from(100u64), vec![]);
    let real_preview = preview_clear_sign_offline(&ClearSignPreviewRequest {
        tx: real_tx.clone(),
        simulate: false,
        owner_balance_raw: None,
        security_profile: None,
    })
    .unwrap();
    let (_, signing_hash) = cloak_wallet::clear_sign::encode_eip1559_for_signing(&real_tx).unwrap();
    let mut forged_binding = real_preview.binding.clone();
    forged_binding.human_intent.action_summary = "Revoke approval".into();
    let forged_local = cloak_lean_interop::clear_sign::compute_local_clear_signing_digest(
        &forged_binding.human_intent,
        signing_hash.as_ref(),
    );
    forged_binding.local_clear_signing_digest_hex = format!("0x{}", hex::encode(forged_local));
    assert_eq!(
        hardware_sign_tx(&HardwareSignTxRequest {
            vendor: "ledger".into(),
            model: "nano_x".into(),
            transport: "usb_hid".into(),
            firmware_version: "2.2.4".into(),
            app_version: Some("1.12.0".into()),
            account_index: 0,
            device_address: device_addr.clone(),
            binding: forged_binding,
            tx: Some(real_tx.clone()),
            safe_tx: None,
            signature_hex: None,
        })
        .unwrap_err()
        .place,
        "clear_sign review_intent_mismatch"
    );

    // P1-2c: Zero device_address and Trezor > 1024B calldata MUST fail closed
    assert_eq!(
        hardware_sign_tx(&HardwareSignTxRequest {
            vendor: "ledger".into(),
            model: "nano_x".into(),
            transport: "usb_hid".into(),
            firmware_version: "2.2.4".into(),
            app_version: Some("1.12.0".into()),
            account_index: 0,
            device_address: Address::ZERO.to_checksum(None),
            binding: real_preview.binding,
            tx: Some(real_tx),
            safe_tx: None,
            signature_hex: None,
        })
        .unwrap_err()
        .place,
        "hw tx addr"
    );
    let oversized_tx = sample_tx(1, chains::ETHEREUM_USDC, U256::ZERO, vec![0xab; 1025]);
    assert_eq!(
        trezor_build_sign_eip1559_packets(0, &oversized_tx)
            .unwrap_err()
            .place,
        "trezor tx calldata_too_large"
    );

    // P1-2d: ledger_unframe_hid_packets MUST reject tampered channel or tag on continuation packets (idx >= 1)
    let long_apdu = vec![0x42u8; 100];
    let mut bad_chan = ledger_frame_hid_packets(&long_apdu);
    assert!(bad_chan.len() >= 2);
    bad_chan[1][0] = 0x02;
    assert_eq!(
        ledger_unframe_hid_packets(&bad_chan).unwrap_err().place,
        "ledger hid hdr"
    );
    let mut bad_tag = ledger_frame_hid_packets(&long_apdu);
    bad_tag[1][2] = 0x06;
    assert_eq!(
        ledger_unframe_hid_packets(&bad_tag).unwrap_err().place,
        "ledger hid hdr"
    );

    // P1-4: Zero chain_id and gas_limit < 21_000 MUST fail closed
    let mut zero_chain_tx = sample_tx(1, chains::ETHEREUM_USDC, U256::ZERO, vec![]);
    zero_chain_tx.chain_id = 0;
    assert_eq!(
        preview_clear_sign_offline(&ClearSignPreviewRequest {
            tx: zero_chain_tx,
            simulate: false,
            owner_balance_raw: None,
            security_profile: None,
        })
        .unwrap_err()
        .place,
        "clear_sign chain_id"
    );
    let mut low_gas_tx = sample_tx(1, chains::ETHEREUM_USDC, U256::ZERO, vec![]);
    low_gas_tx.gas_limit = 20_999;
    assert_eq!(
        preview_clear_sign_offline(&ClearSignPreviewRequest {
            tx: low_gas_tx,
            simulate: false,
            owner_balance_raw: None,
            security_profile: None,
        })
        .unwrap_err()
        .place,
        "clear_sign gas_limit"
    );
}

#[test]
fn watchdog_safe_vault_627_mixed_spend_accounting_cannot_bypass_daily_cap() {
    let usdc = chains::BASE_USDC;
    let safe_addr = address!("0x3333333333333333333333333333333333333333");
    let vault_a = address!("0x4444444444444444444444444444444444444444");
    let vault_b = address!("0x5555555555555555555555555555555555555555");
    let bob = address!("0x6666666666666666666666666666666666666666");
    let cap = U256::from(100_000_000u64);

    let policy = ZodiacDailyCapPolicy {
        token: usdc.to_checksum(None),
        daily_limit_raw: cap.to_string(),
        spent_today_raw: "0".into(),
        allowed_targets: vec![
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(Erc20::transferCall::SELECTOR)),
            },
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(Erc20::approveCall::SELECTOR)),
            },
            AllowedTargetSelector {
                target: vault_a.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(IClearSignAbi::deposit_1Call::SELECTOR)),
            },
            AllowedTargetSelector {
                target: vault_b.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(IClearSignAbi::deposit_1Call::SELECTOR)),
            },
        ],
        forbid_delegatecall: true,
        forbid_unlimited_approval: true,
    };

    let run = |calls: &[MultiSendCall]| {
        let batch = encode_multi_send_call_only(calls).unwrap();
        let stx = SafeTxInput {
            chain_id: 8_453,
            safe_address: safe_addr.to_checksum(None),
            to: SAFE_MULTISEND_CALL_ONLY_V141.to_checksum(None),
            value_wei: "0".into(),
            data_hex: format!("0x{}", hex::encode(&batch)),
            operation: 1,
            safe_tx_gas: "0".into(),
            base_gas: "0".into(),
            gas_price: "0".into(),
            gas_token: Address::ZERO.to_checksum(None),
            refund_receiver: Address::ZERO.to_checksum(None),
            nonce: 0,
        };
        preview_safe_tx(&SafeTxPreviewRequest {
            safe_tx: stx,
            policy: Some(policy.clone()),
            recovery: None,
        })
        .unwrap()
        .policy_decision
        .unwrap()
    };

    // Attack 1: [transfer(Bob, cap), vaultA.deposit(cap)] drains 2x cap -> MUST escalate!
    let attack_1 = run(&[
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::transferCall {
                    to: bob,
                    value: cap,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: vault_a,
            value: U256::ZERO,
            data: Bytes::from(
                IClearSignAbi::deposit_1Call {
                    assets: cap,
                    receiver: safe_addr,
                }
                .abi_encode(),
            ),
        },
    ]);
    assert!(!attack_1.allowed_within_daily_cap && attack_1.requires_owner_quorum);
    assert_eq!(attack_1.signer_tier, "owner_quorum_required");

    // Attack 2: [approve(vaultA, cap), vaultB.deposit(cap)] approves A AND spends B (2x cap) -> MUST escalate!
    let attack_2 = run(&[
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: cap,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: vault_b,
            value: U256::ZERO,
            data: Bytes::from(
                IClearSignAbi::deposit_1Call {
                    assets: cap,
                    receiver: safe_addr,
                }
                .abi_encode(),
            ),
        },
    ]);
    assert!(!attack_2.allowed_within_daily_cap && attack_2.requires_owner_quorum);
    assert_eq!(attack_2.signer_tier, "owner_quorum_required");

    // Legitimate paired atomic batch: [approve(vaultA, cap), vaultA.deposit(cap), approve(vaultA, 0)] -> exactly 1x cap -> allowed!
    let ok = run(&[
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: cap,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: vault_a,
            value: U256::ZERO,
            data: Bytes::from(
                IClearSignAbi::deposit_1Call {
                    assets: cap,
                    receiver: safe_addr,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: U256::ZERO,
                }
                .abi_encode(),
            ),
        },
    ]);
    assert!(ok.allowed_within_daily_cap && !ok.requires_owner_quorum);
    assert_eq!(ok.signer_tier, "touch_id_daily_cap");
}

#[test]
fn safe_signature_packing_sorts_ascending_supports_eip1271_and_rejects_dups_and_mismatch() {
    use cloak_wallet::safe_vault::{SafeSignatureInput, pack_safe_signatures};

    let hash = B256::repeat_byte(0x42);
    let s1 = PrivateKeySigner::random();
    let s2 = PrivateKeySigner::random();
    let sign_hex = |s: &PrivateKeySigner| {
        let mut raw = s.sign_hash_sync(&hash).unwrap().as_bytes();
        if raw[64] < 27 {
            raw[64] += 27;
        }
        format!("0x{}", hex::encode(raw))
    };
    let webauthn_signer = address!("0x9999999999999999999999999999999999999999");
    let eip1271_payload = vec![0xab; 64];

    // Intentionally pass out-of-order signers + mixed EOA & EIP-1271 P-256 contract signature
    let (packed, signers) = pack_safe_signatures(
        hash,
        &[
            SafeSignatureInput::ContractEip1271 {
                signer: webauthn_signer.to_checksum(None),
                signature_data_hex: format!("0x{}", hex::encode(&eip1271_payload)),
            },
            SafeSignatureInput::Eoa {
                signer: s2.address().to_checksum(None),
                signature_hex: sign_hex(&s2),
            },
            SafeSignatureInput::LocalWallet,
        ],
        Some(&s1),
    )
    .unwrap();
    assert_eq!(signers.len(), 3);
    assert!(signers[0] < signers[1] && signers[1] < signers[2]);
    // 3 * 65 static bytes + 32 length word + 64 dynamic bytes = 291 bytes
    assert_eq!(packed.len(), 3 * 65 + 32 + 64);

    // Duplicate signer rejected
    assert_eq!(
        pack_safe_signatures(
            hash,
            &[
                SafeSignatureInput::LocalWallet,
                SafeSignatureInput::Eoa {
                    signer: s1.address().to_checksum(None),
                    signature_hex: sign_hex(&s1),
                },
            ],
            Some(&s1),
        )
        .unwrap_err()
        .place,
        "safe duplicate_signer"
    );

    // Wrong signer signature rejected
    assert_eq!(
        pack_safe_signatures(
            hash,
            &[SafeSignatureInput::Eoa {
                signer: s1.address().to_checksum(None),
                signature_hex: sign_hex(&s2),
            }],
            None,
        )
        .unwrap_err()
        .place,
        "safe sig_mismatch"
    );
}

#[tokio::test]
async fn phase2_mainnet_opt_in_gate_and_all_four_native_defi_modules() {
    use cloak_wallet::{
        clear_sign::enforce_broadcast_chain_gate,
        defi_modules::{DefiBuildPlanRequest, MorphoMarketInput, build_defi_plan},
    };

    // 1. Mainnet broadcast gate: testchain (31337) & Sepolia (11155111) allowed by default; mainnets require opt-in!
    assert!(enforce_broadcast_chain_gate(31_337, false).is_ok());
    assert!(enforce_broadcast_chain_gate(11_155_111, false).is_ok());
    for mainnet in [1u64, 42_161, 137, 8_453] {
        assert_eq!(
            enforce_broadcast_chain_gate(mainnet, false)
                .unwrap_err()
                .place,
            "clear_sign mainnet_opt_in_required"
        );
        assert!(enforce_broadcast_chain_gate(mainnet, true).is_ok());
    }
    assert_eq!(
        enforce_broadcast_chain_gate(999_999, true)
            .unwrap_err()
            .place,
        "clear_sign unsupported_chain"
    );

    let owner = address!("0x1111111111111111111111111111111111111111");
    let safe = address!("0x2222222222222222222222222222222222222222");
    let vault = address!("0x3333333333333333333333333333333333333333");
    let base_req = |module: &str, action: &str| DefiBuildPlanRequest {
        module: module.into(),
        action: action.into(),
        chain_id: 1,
        from: Some(owner.to_checksum(None)),
        receiver: None,
        safe_address: None,
        safe_nonce: 0,
        safe_policy: None,
        reset_approval_after: false,
        vault_address: None,
        asset_token: None,
        amount_raw: None,
        market: None,
        sell_token: None,
        buy_token: None,
        part_sell_amount_raw: None,
        min_part_limit_raw: None,
        start_time_unix: None,
        num_parts: None,
        frequency_seconds: None,
        span_seconds: None,
        order_hash_hex: None,
        ens_name: None,
        ens_resolver: None,
        ens_target_address: None,
        ens_text_key: None,
        ens_text_value: None,
        nonce: Some(1),
        gas_limit: Some(250_000),
        max_fee_per_gas_wei: Some("2000000000".into()),
        max_priority_fee_per_gas_wei: Some("100000000".into()),
        simulate: false,
        populate_live_params: false,
        security_profile: None,
    };

    // 2. Morpho Earn atomic Safe MultiSendCallOnly [approve(exact), deposit(exact)]
    let mut morpho_req = base_req("morpho", "earn_deposit");
    morpho_req.safe_address = Some(safe.to_checksum(None));
    morpho_req.vault_address = Some(vault.to_checksum(None));
    morpho_req.asset_token = Some(chains::ETHEREUM_USDC.to_checksum(None));
    morpho_req.amount_raw = Some("25000000".into());
    morpho_req.reset_approval_after = true;
    let morpho_plan = build_defi_plan(&morpho_req, None, None).await.unwrap();
    assert_eq!(morpho_plan.execution_mode, "safe_vault");
    assert!(morpho_plan.atomic_batch);
    let sp = morpho_plan.safe_preview.unwrap();
    assert_eq!(sp.decoded.protocol, "Safe MultiSendCallOnly");
    assert_eq!(sp.decoded.subcalls.len(), 3);
    assert_eq!(sp.decoded.subcalls[1].protocol, "Morpho / ERC-4626");

    // Morpho Blue supplyCollateral + borrow + repay + withdrawCollateral decode cleanly
    let market = MorphoMarketInput {
        loan_token: chains::ETHEREUM_USDC.to_checksum(None),
        collateral_token: chains::ETHEREUM_WETH.to_checksum(None),
        oracle: address!("0x4444444444444444444444444444444444444444").to_checksum(None),
        irm: address!("0x5555555555555555555555555555555555555555").to_checksum(None),
        lltv_raw: "860000000000000000".into(),
    };
    for (act, expected_action) in [
        ("blue_supply_collateral", "Supply collateral"),
        ("blue_borrow", "Borrow"),
        ("blue_repay", "Repay"),
        ("blue_withdraw_collateral", "Withdraw collateral"),
    ] {
        let mut r = base_req("morpho", act);
        r.market = Some(market.clone());
        r.amount_raw = Some("1000000".into());
        let p = build_defi_plan(&r, None, None).await.unwrap();
        let dec = p.clear_sign_preview.unwrap().decoded;
        assert!(dec.verified_descriptor);
        assert_eq!(dec.protocol, "Morpho Blue");
        assert_eq!(dec.action, expected_action);
    }

    // 3. Stake ETH (Lido stake, Lido wrap Safe atomic, Lido unwrap, Rocket Pool stake)
    for (act, proto, exp) in [
        ("lido_stake", "Lido", "Stake ETH"),
        ("lido_unwrap", "Lido", "Unwrap wstETH"),
        ("rocketpool_stake", "Rocket Pool", "Stake ETH"),
    ] {
        let mut r = base_req("stake_eth", act);
        r.amount_raw = Some("1000000000000000000".into());
        let p = build_defi_plan(&r, None, None).await.unwrap();
        let dec = p.clear_sign_preview.unwrap().decoded;
        assert!(dec.verified_descriptor);
        assert_eq!(dec.protocol, proto);
        assert_eq!(dec.action, exp);
    }
    let mut wrap_safe = base_req("stake_eth", "lido_wrap");
    wrap_safe.safe_address = Some(safe.to_checksum(None));
    wrap_safe.amount_raw = Some("500000000000000000".into());
    let wrap_plan = build_defi_plan(&wrap_safe, None, None).await.unwrap();
    assert!(wrap_plan.atomic_batch);
    assert_eq!(
        wrap_plan.safe_preview.unwrap().decoded.subcalls[1].action,
        "Wrap stETH"
    );

    // 4. CoW Standing Orders (ComposableCoW TWAP create + Safe atomic + cancel)
    let mut cow_req = base_req("cow_orders", "create_twap");
    cow_req.safe_address = Some(safe.to_checksum(None));
    cow_req.sell_token = Some(chains::ETHEREUM_USDC.to_checksum(None));
    cow_req.buy_token = Some(chains::ETHEREUM_WETH.to_checksum(None));
    cow_req.part_sell_amount_raw = Some("10000000".into());
    cow_req.min_part_limit_raw = Some("1000000000000000".into());
    cow_req.num_parts = Some(7);
    cow_req.frequency_seconds = Some(86_400);
    let cow_plan = build_defi_plan(&cow_req, None, None).await.unwrap();
    assert!(cow_plan.atomic_batch);
    assert!(
        cow_plan
            .order_hash_hex
            .as_deref()
            .is_some_and(|h| h.starts_with("0x"))
    );
    let cow_sub = cow_plan.safe_preview.unwrap().decoded.subcalls;
    assert_eq!(cow_sub[0].action, "Approve spending");
    assert_eq!(cow_sub[0].amount_raw.as_deref(), Some("70000000")); // exact 7 * 10 USDC!
    assert_eq!(cow_sub[1].protocol, "ComposableCoW");

    let mut cow_cancel = base_req("cow_orders", "cancel_order");
    cow_cancel.safe_address = Some(safe.to_checksum(None));
    cow_cancel.order_hash_hex = cow_plan.order_hash_hex;
    let cancel_plan = build_defi_plan(&cow_cancel, None, None).await.unwrap();
    assert_eq!(cancel_plan.execution_mode, "safe_vault");
    assert_eq!(
        cancel_plan.safe_preview.unwrap().decoded.action,
        "Cancel standing order"
    );

    // 5. ENS Manager (set_primary_name, set_addr, set_text)
    let mut ens_name_req = base_req("ens", "set_primary_name");
    ens_name_req.ens_name = Some("cloak.eth".into());
    let ens_plan = build_defi_plan(&ens_name_req, None, None).await.unwrap();
    assert_eq!(
        ens_plan.clear_sign_preview.unwrap().decoded.action,
        "Set primary name"
    );

    let mut ens_text_req = base_req("ens", "set_text");
    ens_text_req.ens_name = Some("cloak.eth".into());
    ens_text_req.ens_resolver = Some(vault.to_checksum(None));
    ens_text_req.ens_text_key = Some("url".into());
    ens_text_req.ens_text_value = Some("https://regents.sh".into());
    let text_plan = build_defi_plan(&ens_text_req, None, None).await.unwrap();
    let dec = text_plan.clear_sign_preview.unwrap().decoded;
    assert!(dec.verified_descriptor);
    assert_eq!(dec.action, "Set text record");
    assert!(dec.summary.contains("https://regents.sh"));

    // 6. Session::handle dispatches defiBuildPlan over JSON-RPC
    let mut session = Session::default();
    let report: Report = Arc::new(|_| {});
    let json_line = format!(
        r#"{{"op":"defiBuildPlan","module":"stake_eth","action":"lido_stake","chainId":1,"from":"{}","amountRaw":"100000000000000000","nonce":1,"simulate":false}}"#,
        owner.to_checksum(None)
    );
    match session.handle(&json_line, &report).await.unwrap() {
        Reply::DefiBuildPlan(p) => {
            assert_eq!(p.clear_sign_preview.unwrap().decoded.protocol, "Lido")
        }
        _ => panic!("expected DefiBuildPlan reply"),
    }
}

#[tokio::test]
async fn watchdog_phase2_p1_and_p2_regressions() {
    use cloak_wallet::{
        clear_sign::{ClearSignReviewBinding, validate_secondary_rpc_url},
        defi_modules::{DefiBuildPlanRequest, build_defi_plan},
    };

    let owner = address!("0x1111111111111111111111111111111111111111");
    let safe = address!("0x2222222222222222222222222222222222222222");
    let vault_a = address!("0x4444444444444444444444444444444444444444");
    let base_req = |module: &str, action: &str, chain_id: u64| DefiBuildPlanRequest {
        module: module.into(),
        action: action.into(),
        chain_id,
        from: Some(owner.to_checksum(None)),
        receiver: None,
        safe_address: None,
        safe_nonce: 0,
        safe_policy: None,
        reset_approval_after: false,
        vault_address: None,
        asset_token: None,
        amount_raw: Some("100000000000000000".into()),
        market: None,
        sell_token: Some(chains::ETHEREUM_USDC.to_checksum(None)),
        buy_token: Some(chains::ETHEREUM_WETH.to_checksum(None)),
        part_sell_amount_raw: Some("10000000".into()),
        min_part_limit_raw: Some("1000000000000000".into()),
        start_time_unix: None,
        num_parts: Some(7),
        frequency_seconds: Some(86_400),
        span_seconds: None,
        order_hash_hex: Some(format!("0x{}", "ab".repeat(32))),
        ens_name: None,
        ens_resolver: None,
        ens_target_address: None,
        ens_text_key: None,
        ens_text_value: None,
        nonce: Some(1),
        gas_limit: Some(250_000),
        max_fee_per_gas_wei: Some("2000000000".into()),
        max_priority_fee_per_gas_wei: Some("100000000".into()),
        simulate: false,
        populate_live_params: false,
        security_profile: None,
    };

    // P1-1: Stake ETH (Lido & Rocket Pool) MUST reject non-mainnet / non-testchain chains (loss-of-funds guard)
    for bad_chain in [11_155_111u64, 8_453, 42_161, 137] {
        for act in ["lido_stake", "lido_wrap", "lido_unwrap", "rocketpool_stake"] {
            let err = build_defi_plan(&base_req("stake_eth", act, bad_chain), None, None)
                .await
                .unwrap_err();
            assert_eq!(
                err.place, "stake unsupported_chain",
                "chain {bad_chain} action {act} must fail closed"
            );
        }
    }
    for ok_chain in [1u64, 31_337] {
        let ok = build_defi_plan(&base_req("stake_eth", "lido_stake", ok_chain), None, None).await;
        assert!(ok.is_ok(), "chain {ok_chain} must allow lido_stake");
    }

    // P1-2: ComposableCoW requires Safe Vault (ERC-1271) and span <= frequency
    for act in ["create_twap", "cancel_order"] {
        let err = build_defi_plan(&base_req("cow_orders", act, 1), None, None)
            .await
            .unwrap_err();
        assert_eq!(err.place, "cow safe_required", "EOA {act} must fail closed");
    }
    let mut bad_span = base_req("cow_orders", "create_twap", 1);
    bad_span.safe_address = Some(safe.to_checksum(None));
    bad_span.frequency_seconds = Some(3_600);
    bad_span.span_seconds = Some(7_200);
    assert_eq!(
        build_defi_plan(&bad_span, None, None)
            .await
            .unwrap_err()
            .place,
        "cow invalid_span"
    );
    bad_span.span_seconds = Some(3_600);
    assert!(build_defi_plan(&bad_span, None, None).await.is_ok());

    // P1-3: validate_secondary_rpc_url blocks SSRF/loopback/private/cleartext/credentials
    for bad_url in [
        "http://evil.example/rpc",
        "http://127.0.0.1:8545",
        "https://127.0.0.1:8545",
        "https://localhost:443/rpc",
        "https://10.0.0.1/rpc",
        "https://169.254.169.254/latest/meta-data",
        "https://user:pass@rpc.example.org",
    ] {
        let err = validate_secondary_rpc_url(1, Some(bad_url)).unwrap_err();
        assert_eq!(err.place, "clear_sign secondary_rpc_ssrf", "url={bad_url}");
    }
    assert_eq!(
        validate_secondary_rpc_url(1, Some("https://ethereum-rpc.publicnode.com"))
            .unwrap()
            .as_deref(),
        Some("https://ethereum-rpc.publicnode.com/")
    );
    assert_eq!(
        validate_secondary_rpc_url(31_337, Some("http://127.0.0.1:8545"))
            .unwrap()
            .as_deref(),
        Some("http://127.0.0.1:8545/")
    );
    for bad_local in [
        "http://10.0.0.1:8545",
        "http://127.0.0.1:8545@evil.com",
        "http://127.0.0.1:8545@evil.com/rpc",
        "http://user@127.0.0.1:8545",
        "http://127.0.0.1/rpc",
    ] {
        assert_eq!(
            validate_secondary_rpc_url(31_337, Some(bad_local))
                .unwrap_err()
                .place,
            "clear_sign secondary_rpc_ssrf",
            "local url={bad_local}"
        );
    }

    // P1-4a: Cryptographic binding of requires_explicit_risk_ack prevents dropping simulated risk ack
    let tx = sample_tx(31_337, chains::ETHEREUM_USDC, U256::ZERO, vec![]);
    let (decoded, _) =
        decode_calldata(31_337, chains::ETHEREUM_USDC, U256::ZERO, &[], None).unwrap();
    let sim_risk_binding =
        ClearSignReviewBinding::bind_eip1559_with_risk(&tx, &decoded, true).unwrap();
    assert!(sim_risk_binding.requires_explicit_risk_ack);
    assert!(
        sim_risk_binding
            .human_intent
            .protocol_profile_id
            .ends_with("+risk_ack")
    );
    // Hardware sign accepts a valid simulated +risk_ack binding!
    let hw_signer = PrivateKeySigner::random();
    let hw_ok = hardware_sign_tx(&HardwareSignTxRequest {
        vendor: "ledger".into(),
        model: "nano_x".into(),
        transport: "usb_hid".into(),
        firmware_version: "2.2.4".into(),
        app_version: Some("1.12.0".into()),
        account_index: 0,
        device_address: hw_signer.address().to_checksum(None),
        binding: sim_risk_binding.clone(),
        tx: Some(tx.clone()),
        safe_tx: None,
        signature_hex: None,
    });
    assert!(
        hw_ok.is_ok(),
        "simulated +risk_ack binding must verify cleanly"
    );
    // Passing a simulated +risk_ack binding with risk_acknowledged = false to broadcast MUST fail closed!
    let dummy_rpc =
        cloak_wallet::chain::QuorumRpc::new(&["http://127.0.0.1:1".parse().unwrap()]).unwrap();
    let risk_err = cloak_wallet::clear_sign::sign_and_broadcast_eip1559(
        31_337,
        &dummy_rpc,
        Some(&hw_signer),
        &cloak_wallet::clear_sign::Eip1559SignAndBroadcastRequest {
            tx: tx.clone(),
            binding: sim_risk_binding.clone(),
            allow_mainnet: false,
            risk_acknowledged: false,
            hardware_signature_hex: None,
            hardware_signer_address: None,
            secondary_rpc_url: None,
            security_profile: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(risk_err.place, "clear_sign risk_ack_required");
    // Tampering requires_explicit_risk_ack to false without matching digest MUST fail closed!
    let mut tampered = sim_risk_binding.clone();
    tampered.requires_explicit_risk_ack = false;
    assert_eq!(
        tampered.verify_unmutated(&tx).unwrap_err().place,
        "clear_sign review_mutation_detected"
    );
    // Trying to submit an un-flagged binding for a tx that offline-requires risk ack MUST fail closed!
    let unlim_data = Erc20::approveCall {
        spender: vault_a,
        value: U256::MAX,
    }
    .abi_encode();
    let unlim_tx = sample_tx(
        31_337,
        chains::ETHEREUM_USDC,
        U256::ZERO,
        unlim_data.clone(),
    );
    let (unlim_dec, _) =
        decode_calldata(31_337, chains::ETHEREUM_USDC, U256::ZERO, &unlim_data, None).unwrap();
    let downgraded =
        ClearSignReviewBinding::bind_eip1559_with_risk(&unlim_tx, &unlim_dec, false).unwrap();
    assert_eq!(
        hardware_sign_tx(&HardwareSignTxRequest {
            vendor: "ledger".into(),
            model: "nano_x".into(),
            transport: "usb_hid".into(),
            firmware_version: "2.2.4".into(),
            app_version: Some("1.12.0".into()),
            account_index: 0,
            device_address: hw_signer.address().to_checksum(None),
            binding: downgraded,
            tx: Some(unlim_tx),
            safe_tx: None,
            signature_hex: None,
        })
        .unwrap_err()
        .place,
        "clear_sign review_intent_mismatch"
    );

    // P2-1: Sequential Zodiac allowance tracking catches [approve(v, 50), deposit(50), approve(v, 50)] = 100 > 80!
    let usdc = chains::BASE_USDC;
    let fifty = U256::from(50_000_000u64);
    let eighty = U256::from(80_000_000u64);
    let seq_policy = ZodiacDailyCapPolicy {
        token: usdc.to_checksum(None),
        daily_limit_raw: eighty.to_string(),
        spent_today_raw: "0".into(),
        allowed_targets: vec![
            AllowedTargetSelector {
                target: usdc.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(Erc20::approveCall::SELECTOR)),
            },
            AllowedTargetSelector {
                target: vault_a.to_checksum(None),
                selector_hex: format!("0x{}", hex::encode(IClearSignAbi::deposit_1Call::SELECTOR)),
            },
        ],
        forbid_delegatecall: true,
        forbid_unlimited_approval: true,
    };
    let run_seq = |calls: &[MultiSendCall]| {
        let batch = encode_multi_send_call_only(calls).unwrap();
        let stx = SafeTxInput {
            chain_id: 8_453,
            safe_address: safe.to_checksum(None),
            to: SAFE_MULTISEND_CALL_ONLY_V141.to_checksum(None),
            value_wei: "0".into(),
            data_hex: format!("0x{}", hex::encode(&batch)),
            operation: 1,
            safe_tx_gas: "0".into(),
            base_gas: "0".into(),
            gas_price: "0".into(),
            gas_token: Address::ZERO.to_checksum(None),
            refund_receiver: Address::ZERO.to_checksum(None),
            nonce: 0,
        };
        preview_safe_tx(&SafeTxPreviewRequest {
            safe_tx: stx,
            policy: Some(seq_policy.clone()),
            recovery: None,
        })
        .unwrap()
        .policy_decision
        .unwrap()
    };
    let reapprove_attack = run_seq(&[
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: fifty,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: vault_a,
            value: U256::ZERO,
            data: Bytes::from(
                IClearSignAbi::deposit_1Call {
                    assets: fifty,
                    receiver: safe,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: fifty,
                }
                .abi_encode(),
            ),
        },
    ]);
    assert!(
        !reapprove_attack.allowed_within_daily_cap && reapprove_attack.requires_owner_quorum,
        "50 spent + 50 lingering allowance = 100 > 80 cap must escalate"
    );
    let clean_reset = run_seq(&[
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: fifty,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: vault_a,
            value: U256::ZERO,
            data: Bytes::from(
                IClearSignAbi::deposit_1Call {
                    assets: fifty,
                    receiver: safe,
                }
                .abi_encode(),
            ),
        },
        MultiSendCall {
            to: usdc,
            value: U256::ZERO,
            data: Bytes::from(
                Erc20::approveCall {
                    spender: vault_a,
                    value: U256::ZERO,
                }
                .abi_encode(),
            ),
        },
    ]);
    assert!(clean_reset.allowed_within_daily_cap && !clean_reset.requires_owner_quorum);
}

#[test]
fn clear_sign_consumption_key_canonicalizes_case_scope_and_chain_id() {
    let usdc = chains::BASE_USDC;
    let spender = chains::COW_VAULT_RELAYER;
    let revoke = Erc20::approveCall {
        spender,
        value: U256::ZERO,
    }
    .abi_encode();
    let tx = sample_tx(8_453, usdc, U256::ZERO, revoke);
    let preview = preview_clear_sign_offline(&ClearSignPreviewRequest {
        tx,
        simulate: false,
        owner_balance_raw: None,
        security_profile: None,
    })
    .unwrap();
    let mut upper = preview.binding.clone();
    upper.local_clear_signing_digest_hex = upper.local_clear_signing_digest_hex.to_uppercase();
    let k1 = clear_sign_consumption_key("eip1559", 8_453, &preview.binding);
    let k2 = clear_sign_consumption_key("eip1559", 8_453, &upper);
    assert_eq!(k1, k2);
    assert_ne!(
        k1,
        clear_sign_consumption_key("eip1559", 1, &preview.binding)
    );
    assert_ne!(
        k1,
        clear_sign_consumption_key("safe", 8_453, &preview.binding)
    );
}
