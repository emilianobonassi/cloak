use serde_json::Value;
use wallet_clear_sign_core::{
    AssetAmount, DecimalParseError, DecisionKind, DisplayLocale, ExecutionMode, FreshnessStatus,
    HoldKind, Position, PositionHold, PrecisionProvenance, PrivacyContext, RecoveryAction,
    RedactionClass, RiskCode, SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxInputCore, TxStatus, U256,
    UntrustedSource, UntrustedText, canonical_jcs_string, compute_safe_tx_hashes_pure,
    decision_signing_payload, decode_evm_calldata_local, decode_multisend_call_only_local,
    diff_review_plans, eip55_checksum, fixtures, format_exact_decimal,
    format_exact_decimal_with_locale, parse_checked_decimal, parse_eip55_or_hex_address,
    parse_hex_bytes_strict, parse_localized_exact_decimal, parse_strict_json_no_dups,
    project_for_accessibility, project_for_audit, project_for_caller, project_for_inbox,
    project_for_owner, sha256_prefixed_jcs,
};

const SHARED_JCS_VECTORS: &str =
    include_str!("../../../reference/fixtures/jcs-policy-vectors.v1.json");

#[test]
fn jcs_vectors_and_decision_signing_bytes_match_repo_conformance_fixture() {
    let doc: Value = serde_json::from_str(SHARED_JCS_VECTORS).expect("valid vectors json");
    let vectors = doc["vectors"].as_array().expect("vectors array");
    assert!(vectors.len() >= 9, "expected >= 9 vectors");
    for v in vectors {
        let name = v["name"].as_str().expect("name");
        let expected_canon = v["canonicalJson"].as_str().expect("canonicalJson");
        let expected_hash = v["sha256"].as_str().expect("sha256");
        let actual_canon = canonical_jcs_string(&v["payload"]).expect("jcs");
        let actual_hash = sha256_prefixed_jcs(&v["payload"]).expect("sha256");
        assert_eq!(actual_canon, expected_canon, "canonical mismatch on {name}");
        assert_eq!(actual_hash, expected_hash, "sha256 mismatch on {name}");
        if let Some(map) = v.get("decisionSigningPayloads").and_then(Value::as_object) {
            for (decision_str, expected_obj) in map {
                let kind = match decision_str.as_str() {
                    "approved" => DecisionKind::Approved,
                    "rejected" => DecisionKind::Rejected,
                    other => panic!("unexpected decision {other}"),
                };
                let (actual_payload, actual_digest) = decision_signing_payload(&actual_canon, kind);
                assert_eq!(
                    actual_payload,
                    expected_obj["payload"].as_str().unwrap(),
                    "decision payload mismatch on {name}/{decision_str}"
                );
                assert_eq!(
                    actual_digest,
                    expected_obj["sha256"].as_str().unwrap(),
                    "decision digest mismatch on {name}/{decision_str}"
                );
            }
        }
    }

    let invalids = doc["invalidPayloads"].as_array().expect("invalidPayloads");
    assert!(invalids.len() >= 4);
    for inv in invalids {
        let name = inv["name"].as_str().unwrap();
        let raw = inv["rawJson"].as_str().unwrap();
        let expected = inv["expectedError"].as_str().unwrap();
        match expected {
            "duplicateKey" => {
                let err = parse_strict_json_no_dups(raw.as_bytes()).unwrap_err();
                assert!(
                    matches!(err, wallet_clear_sign_core::JcsError::DuplicateKey(_)),
                    "expected duplicateKey on {name}, got {err:?}"
                );
            }
            "unsupportedNumber" => {
                let parsed = parse_strict_json_no_dups(raw.as_bytes()).expect("valid json");
                let err = canonical_jcs_string(&parsed).unwrap_err();
                assert!(
                    matches!(err, wallet_clear_sign_core::JcsError::UnsupportedNumber),
                    "expected unsupportedNumber on {name}, got {err:?}"
                );
            }
            other => panic!("unexpected expectedError {other}"),
        }
    }
}

#[test]
fn u256_exact_decimal_edge_cases_and_locale_round_trip() {
    // 0, 1 wei, 2^53 + 1 (9007199254740993), 2^128, and U256::MAX.
    let two_128 = U256::from_limbs([0, 0, 1, 0]);
    let cases: &[(U256, u8, &str)] = &[
        (U256::ZERO, 18, "0"),
        (U256::ONE, 18, "0.000000000000000001"),
        (U256::from_u64(9_007_199_254_740_993), 0, "9007199254740993"),
        (
            U256::from_u64(9_007_199_254_740_993),
            6,
            "9007199254.740993",
        ),
        (two_128, 0, "340282366920938463463374607431768211456"),
        (
            U256::MAX,
            0,
            "115792089237316195423570985008687907853269984665640564039457584007913129639935",
        ),
        (
            U256::MAX,
            18,
            "115792089237316195423570985008687907853269984665640564039457.584007913129639935",
        ),
        (U256::from_u64(25_000_000), 6, "25"),
        (U256::from_u64(25_000_001), 6, "25.000001"),
    ];

    for &(val, dec, expected) in cases {
        let formatted = format_exact_decimal(val, dec, true);
        assert_eq!(formatted, expected);
        let reparsed = parse_checked_decimal(&formatted, dec).expect("reparse exact");
        assert_eq!(reparsed, val);

        for locale in [
            DisplayLocale::EnUs,
            DisplayLocale::DeDe,
            DisplayLocale::FrFr,
        ] {
            let loc_str = format_exact_decimal_with_locale(val, dec, locale);
            let loc_parsed =
                parse_localized_exact_decimal(&loc_str, dec, locale).expect("locale round-trip");
            assert_eq!(loc_parsed, val);
        }
    }

    // Invalid inputs & incomplete edit preservation.
    assert_eq!(parse_checked_decimal("", 6), Err(DecimalParseError::Empty));
    assert_eq!(
        parse_checked_decimal(".", 6),
        Err(DecimalParseError::IncompleteEdit)
    );
    assert_eq!(
        parse_checked_decimal("25.", 6),
        Err(DecimalParseError::IncompleteEdit)
    );
    assert_eq!(
        parse_checked_decimal("-1", 6),
        Err(DecimalParseError::NegativeNotAllowed)
    );
    assert_eq!(
        parse_checked_decimal("1,000", 6),
        Err(DecimalParseError::AmbiguousSeparator)
    );
    assert_eq!(
        parse_checked_decimal("25,5", 6),
        Err(DecimalParseError::AmbiguousSeparator)
    );
    assert_eq!(
        parse_checked_decimal("1e6", 6),
        Err(DecimalParseError::InvalidCharacter)
    );
    assert_eq!(
        parse_checked_decimal("25.0000001", 6),
        Err(DecimalParseError::ExcessPrecision {
            max_decimals: 6,
            got: 7
        })
    );
    // Overflow past U256::MAX
    let max_plus_one =
        "115792089237316195423570985008687907853269984665640564039457584007913129639936";
    assert_eq!(
        parse_checked_decimal(max_plus_one, 0),
        Err(DecimalParseError::Overflow)
    );
}

#[test]
fn worked_fixtures_digest_locale_invariance_diff_and_audience_redaction() {
    let p1_r7 = fixtures::fixture_p1_rev7();
    let p1_r8_amt = fixtures::fixture_p1_rev8_amount();
    let p1_r8_rcpt = fixtures::fixture_p1_rev8_recipient();

    let d7 = p1_r7.canonical_digest_sha256().expect("digest rev 7");
    let d8_amt = p1_r8_amt
        .canonical_digest_sha256()
        .expect("digest rev 8 amt");
    let d8_rcpt = p1_r8_rcpt
        .canonical_digest_sha256()
        .expect("digest rev 8 rcpt");
    assert_ne!(d7, d8_amt);
    assert_ne!(d7, d8_rcpt);

    // Display locale changes never change the canonical semantic digest.
    assert_eq!(
        p1_r8_amt
            .formatted_primary_amount(DisplayLocale::EnUs)
            .as_deref(),
        Some("25.000001 Demo USD")
    );
    assert_eq!(
        p1_r8_amt
            .formatted_primary_amount(DisplayLocale::DeDe)
            .as_deref(),
        Some("25,000001 Demo USD")
    );
    assert_eq!(p1_r8_amt.canonical_digest_sha256().unwrap(), d8_amt);

    let amt_diffs = diff_review_plans(&p1_r7, &p1_r8_amt);
    assert!(
        amt_diffs
            .iter()
            .any(|d| d.field == "Amount" && d.after.contains("25.000001"))
    );

    let rcpt_diffs = diff_review_plans(&p1_r7, &p1_r8_rcpt);
    assert!(
        rcpt_diffs
            .iter()
            .any(|d| d.field == "Recipient" && d.after.contains("Test account C"))
    );

    // Owner preview projection for p1 rev 7 MUST have can_execute == false.
    let owner_p1 = project_for_owner(&p1_r7, "chal-1", "awaiting_review", vec![], None).unwrap();
    assert_eq!(p1_r7.execution_mode, ExecutionMode::PreviewOnly);
    assert!(!owner_p1.can_execute);

    // Global inbox projection MUST contain zero amounts, addresses, recipients, or caller notes.
    let inbox = project_for_inbox(&p1_r7, "awaiting_review", "2026-12-15T16:00:00Z");
    let inbox_json = serde_json::to_string(&inbox).unwrap();
    assert_eq!(inbox.summary_label, "Wallet review requested");
    assert_eq!(inbox.redaction_class, RedactionClass::GlobalInboxOpaque);
    for forbidden in [
        "25000000",
        "Demo USD",
        "Test account B",
        fixtures::FIXTURE_ACCOUNT_B_ADDR,
        "sprint verification",
    ] {
        assert!(
            !inbox_json.contains(forbidden),
            "inbox leaked forbidden token {forbidden}: {inbox_json}"
        );
    }

    // Caller projection enforces strict caller isolation.
    assert!(project_for_caller("agent.other.untrusted", &p1_r7, "req-1", None).is_none());
    let own = project_for_caller("agent.pilot.fixture-1", &p1_r7, "req-1", None).unwrap();
    assert_eq!(own.proposal_id, "p1");
    assert_eq!(own.redaction_class, RedactionClass::CallerScoped);

    // Audit & accessibility projections contain zero financial secrets.
    let audit = project_for_audit(
        1,
        "p1",
        7,
        "stale_callback_ignored",
        "Stale rev 7 callback ignored.",
    );
    let a11y = project_for_accessibility("p1", "mutated_review_required");
    assert!(!audit.opaque_message.contains("25"));
    assert!(!a11y.text.contains("0x"));
    assert!(!a11y.text.contains("Demo USD"));

    // Fixture p2: private two-tx operation with 1 submitted + 1 uncertain, zero generic retry.
    let (p2_plan, p2_op) = fixtures::fixture_p2_private_two_tx();
    assert_eq!(p2_op.transactions.len(), 2);
    assert_eq!(p2_op.transactions[0].status, TxStatus::Submitted);
    assert_eq!(p2_op.transactions[1].status, TxStatus::OutcomeUnknown);
    assert_eq!(
        p2_op.transactions[1].status_message,
        "We couldn’t confirm whether it was sent. Check status before trying again."
    );
    assert!(
        p2_op
            .recovery_actions
            .contains(&RecoveryAction::CheckStatus)
    );
    assert!(
        !serde_json::to_string(&p2_plan)
            .unwrap()
            .contains("note_secret")
    );
}

#[test]
fn position_holds_prevent_double_counting_across_inclusion_reorg_and_duplicate_snapshots() {
    let mut pos = Position {
        account_id: "acct-fixture-a".into(),
        privacy_context: PrivacyContext::Public,
        observed: fixtures::fixture_demo_usd("100000000"), // 100 Demo USD
        observed_source: "fixture".into(),
        observed_block_ref: "block:100".into(),
        freshness: FreshnessStatus::Fresh,
        holds: Vec::new(),
        valuation: None,
    };

    let hold = PositionHold {
        hold_id: "hold-att-1".into(),
        operation_id: "op-1".into(),
        kind: HoldKind::Reserved,
        amount: fixtures::fixture_demo_usd("25000000"), // 25 Demo USD
        reflected_in_observed: false,
    };
    pos.upsert_hold(hold.clone()).unwrap();
    // Repeated identical snapshot upsert must be idempotent.
    pos.upsert_hold(hold).unwrap();
    assert_eq!(pos.holds.len(), 1);
    assert_eq!(
        pos.available_spendable().unwrap(),
        U256::from_u64(75_000_000)
    );

    // Observed balance drops to 75 Demo USD after inclusion AND hold is marked reflected:
    // spendable MUST stay 75 Demo USD (NOT double-subtracted to 50!).
    pos.observed = fixtures::fixture_demo_usd("75000000");
    assert!(pos.set_hold_reflected("hold-att-1", true));
    assert_eq!(
        pos.available_spendable().unwrap(),
        U256::from_u64(75_000_000)
    );
    assert_eq!(
        pos.total_unresolved_holds().unwrap(),
        U256::from_u64(25_000_000)
    );

    // Reorg removes tx from observed block (observed jumps back to 100 Demo USD, hold unreflected):
    // spendable STILL stays 75 Demo USD until reconciled!
    pos.observed = fixtures::fixture_demo_usd("100000000");
    assert!(pos.set_hold_reflected("hold-att-1", false));
    assert_eq!(
        pos.available_spendable().unwrap(),
        U256::from_u64(75_000_000)
    );
}

#[test]
fn safe_v141_multisend_and_calldata_decoder_enforce_call_only_and_risk_flags() {
    // 1. Pinned outer MultiSendCallOnly allowed with operation=1.
    let valid_safe = SafeTxInputCore {
        chain_id: 31_337,
        safe_address: fixtures::FIXTURE_SAFE_ADDR.into(),
        to: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
        value_wei: "0".into(),
        data_hex: "0x".into(),
        operation: 1,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: "0x0000000000000000000000000000000000000000".into(),
        refund_receiver: "0x0000000000000000000000000000000000000000".into(),
        nonce: 4,
    };
    let h = compute_safe_tx_hashes_pure(&valid_safe).expect("pinned outer delegatecall allowed");
    assert!(h.pinned_multisend_call_only);
    assert!(h.safe_tx_hash_hex.starts_with("0x") && h.safe_tx_hash_hex.len() == 66);

    // 2. Non-pinned outer delegatecall MUST be rejected.
    let mut bad_outer = valid_safe.clone();
    bad_outer.to = fixtures::FIXTURE_ACCOUNT_B_ADDR.into();
    assert!(compute_safe_tx_hashes_pure(&bad_outer).is_err());

    // 3. Inner MultiSend subcall with operation == 1 (DELEGATECALL) MUST be rejected.
    let mut bad_packed = vec![1u8]; // op = DELEGATECALL
    bad_packed.extend_from_slice(&[0x11u8; 20]);
    bad_packed.extend_from_slice(&[0u8; 32]);
    bad_packed.extend_from_slice(&[0u8; 32]);
    assert!(decode_multisend_call_only_local(&bad_packed).is_err());

    // 4. Unknown selector produces blind calldata risk requiring explicit acknowledgment.
    let blind = decode_evm_calldata_local(
        31_337,
        fixtures::FIXTURE_ACCOUNT_B_ADDR,
        U256::ZERO,
        &parse_hex_bytes_strict("0xdeadbeef01020304").unwrap(),
        None,
        Some(6),
    )
    .unwrap();
    assert!(blind.blind_calldata_warning);
    assert!(
        blind
            .risks
            .iter()
            .any(|r| r.code == RiskCode::BlindCalldata && r.requires_ack)
    );

    // 5. EIP-55 checksum round-trip & BiDi control stripping.
    let raw_addr = parse_eip55_or_hex_address(SAFE_MULTISEND_CALL_ONLY_V141_HEX).unwrap();
    assert_eq!(eip55_checksum(&raw_addr), SAFE_MULTISEND_CALL_ONLY_V141_HEX);
    let untrusted = UntrustedText::new(UntrustedSource::CallerNote, "Hello\u{202E}dlrow\x07\nSafe");
    assert_eq!(untrusted.sanitized_display(), "HellodlrowSafe");

    // 6. AssetAmount rejects unverified symbol equality assumptions (different asset_id = different asset).
    let a = AssetAmount::new(
        "eip155:1",
        "erc20:0x0000000000000000000000000000000000000001",
        Some("USDC".into()),
        "1000000",
        6,
        PrecisionProvenance::VerifiedRegistry,
    )
    .unwrap();
    let spoof = AssetAmount::new(
        "eip155:1",
        "erc20:0x0000000000000000000000000000000000000099",
        Some("USDC".into()),
        "1000000",
        6,
        PrecisionProvenance::UnverifiedMetadata,
    )
    .unwrap();
    assert!(!a.same_asset(&spoof));
    assert!(a.is_policy_comparable());
    assert!(!spoof.is_policy_comparable());
}
