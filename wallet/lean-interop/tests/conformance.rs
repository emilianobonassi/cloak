//! Comprehensive conformance, hostile-mutation, Daisugi, ZKNOX clear-signing,
//! Leafguard/JARDÍN stateful fault, and 0xbow Privacy Pools safety test suite.

use cloak_lean_interop::{
    InteropError,
    auth_pq::StatefulFewTimeProvider,
    derivation::Erc8499Root,
    prover::PrototypeKeccakMerkleProver,
    spec_profile::SpecFingerprint,
    traits::{ProofProvider, WitnessClassification},
};
#[cfg(any(feature = "leanvm-native", feature = "leanpcs-whir"))]
use cloak_lean_interop::EvidenceLevel;
#[cfg(feature = "leanpcs-whir")]
use cloak_lean_interop::spec_profile::HidingMode;
#[cfg(feature = "leanvm-native")]
use cloak_lean_interop::{
    CryptoPosture,
    aggregator::{AggregationStage, build_mock_aggregate_proof_hex, submit_with_sync_transport},
    auth_pq::LeanSphincsProvider,
    clear_sign::{ClearSigningRecord, HumanReadableIntent},
    derivation::DerivationProfile,
    envelope::{
        DependencyEnvelope, DependencyTriple, FrameTransactionPayload, LeanPcsProofFrame,
        WrapperProofMode, compute_canonical_signing_hash, compute_deps_hash,
    },
    prover::PROTOTYPE_MERKLE_PIOP_ADDRESS,
    traits::{AggregatorAck, AuthorizationProvider, SyncAggregatorTransport},
    verifier::{AuthorizationRequirement, LocalVerifier},
};
#[cfg(feature = "leanvm-native")]
use sha3::{Digest, Keccak256};

const TEST_MNEMONIC: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

#[cfg(feature = "leanvm-native")]
fn build_signed_leanpcs_envelope() -> (
    SpecFingerprint,
    DependencyEnvelope,
    ClearSigningRecord,
    Vec<u8>,
) {
    let spec = SpecFingerprint::leanpcs_draft_pr15(31_337);
    let root = Erc8499Root::from_bip39(TEST_MNEMONIC, "").unwrap();
    let deriv = DerivationProfile::erc8499_leansphincs_primary();
    let (mut signer, _) = LeanSphincsProvider::from_erc8499(&root, 0, deriv.clone()).unwrap();

    let prover = PrototypeKeccakMerkleProver::new(spec.clone());
    let req = PrototypeKeccakMerkleProver::synthetic_depth32_fixture(99);
    let witness_preimage = req.leaf_preimage.clone();
    let bundle = prover.prove_membership(&req).unwrap();

    let frame = LeanPcsProofFrame {
        verifier_key: bundle.verifier_key,
        statement: bundle.statement,
        piop_address: PROTOTYPE_MERKLE_PIOP_ADDRESS,
        piop_key: bundle.piop_key,
        transcript: bundle.transcript,
        pcs_claims: bundle.pcs_claims,
    };

    let deps = vec![
        DependencyTriple {
            scheme: spec.proof_scheme,
            data_hash: frame.statement,
            verification_key_hash: frame.verifier_key,
        },
        DependencyTriple {
            scheme: spec.pq_sig_scheme,
            data_hash: Keccak256::digest(signer.public_key_bytes()).into(),
            verification_key_hash: [0x22u8; 32],
        },
    ];
    let deps_hash = compute_deps_hash(spec.dialect, &deps).unwrap();

    let tx = FrameTransactionPayload {
        chain_id: spec.chain_id,
        nonce_key: [0u8; 24],
        nonce_seq: 1,
        sender: [0x11u8; 20],
        recipient: [0x22u8; 20],
        value_wei: "1000000000000000".to_string(),
        calldata: vec![0xaa, 0xbb, 0xcc, 0xdd],
        max_fee_per_gas: 20_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        verification_gas_limit: 250_000,
        execution_gas_limit: 150_000,
        signature_byte_length: signer.signature_byte_length(),
        frame_order: vec![
            "verify:leansphincs".to_string(),
            "proof:leanpcs-merkle-d32".to_string(),
            "execute:shielded-call".to_string(),
        ],
    };

    let canonical_hash = compute_canonical_signing_hash(&spec, &tx, &deps_hash).unwrap();
    let auth = signer.authorize_canonical_hash(&canonical_hash).unwrap();

    let envelope = DependencyEnvelope {
        spec: spec.clone(),
        tx,
        wrapper_mode: WrapperProofMode::PerStatement,
        dependencies: deps,
        lean_pcs_frames: vec![frame],
        canonical_signing_hash: canonical_hash,
        authorization_signature: auth.signature_bytes,
        authorization_public_key: auth.public_key_bytes,
        wrapper_proof_bytes: vec![0x01, 0x02, 0x03],
    };

    let intent = HumanReadableIntent {
        action_summary: "Synthetic depth-32 membership prototype frame".to_string(),
        chain_id: spec.chain_id,
        recipient_display: "0x2222222222222222222222222222222222222222".to_string(),
        asset_symbol: "ETH".to_string(),
        amount_decimal: "0.001".to_string(),
        max_network_fee_wei: "8000000000000000".to_string(),
        protocol_profile_id: spec.profile_id.clone(),
        crypto_posture: CryptoPosture::prototype_non_zk_membership(&deriv.derivation_profile_id),
    };
    let clear_sign = ClearSigningRecord::bind(intent, &envelope).unwrap();
    (spec, envelope, clear_sign, witness_preimage)
}

#[cfg(feature = "leanvm-native")]
#[test]
fn hostile_single_field_mutations_all_fail_closed() {
    let (spec, base_env, clear_sign, witness) = build_signed_leanpcs_envelope();
    let verifier = LocalVerifier::new(spec.clone());

    // Baseline valid envelope passes completely (including zero witness egress).
    verifier
        .verify_envelope(&base_env, Some(&clear_sign), &[&witness])
        .expect("baseline valid envelope must pass");

    let mutate_env = |mutate: fn(&mut DependencyEnvelope)| {
        let mut e = base_env.clone();
        mutate(&mut e);
        verifier.verify_envelope(&e, Some(&clear_sign), &[])
    };

    // 1-8, 11-14: Single-field & dependency mutations all fail closed.
    type EnvMut = (&'static str, fn(&mut DependencyEnvelope));
    let generic_mutations: [EnvMut; 12] = [
        ("chain_id", |e| e.tx.chain_id += 1),
        ("nonce_seq", |e| e.tx.nonce_seq += 1),
        ("nonce_key", |e| e.tx.nonce_key[0] ^= 0xff),
        ("recipient", |e| e.tx.recipient[19] ^= 0x01),
        ("value_wei", |e| e.tx.value_wei = "2000000000000000".to_string()),
        ("calldata", |e| e.tx.calldata[0] ^= 0x80),
        ("max_fee_per_gas", |e| e.tx.max_fee_per_gas += 1),
        ("frame_order", |e| e.tx.frame_order.swap(0, 1)),
        ("pcs_eval_point", |e| e.lean_pcs_frames[0].pcs_claims[0].eval_point[0][0] ^= 0x01),
        ("pcs_claimed_value", |e| e.lean_pcs_frames[0].pcs_claims[0].claimed_value[0] ^= 0x01),
        ("vk_hash", |e| e.dependencies[0].verification_key_hash[0] ^= 0x01),
        ("dup_dep", |e| e.dependencies.push(e.dependencies[0].clone())),
    ];
    for (name, m) in generic_mutations {
        assert!(mutate_env(m).is_err(), "mutation {name} must fail closed");
    }

    // 9, 10, 15, 18: Typed error-variant mutations.
    assert!(matches!(
        mutate_env(|e| e.spec.verifier_id_hex = Some("0x0000000000000000000000000000000000009999".to_string())),
        Err(InteropError::SpecMismatch { .. })
    ));
    assert!(matches!(
        mutate_env(|e| e.lean_pcs_frames[0].pcs_claims[0].commitment.truncate(16)),
        Err(InteropError::CommitmentMalleability(_))
    ));
    assert!(matches!(
        mutate_env(|e| { let f = e.lean_pcs_frames[0].clone(); for _ in 0..4 { e.lean_pcs_frames.push(f.clone()); } }),
        Err(InteropError::InvalidEnvelope(_))
    ));
    assert!(matches!(
        mutate_env(|e| e.authorization_signature.clear()),
        Err(InteropError::InvalidSignature(_))
    ));

    // 16. Unsalted witness hash leaked inside transcript/calldata
    let mut e = base_env.clone();
    let unsalted: [u8; 32] = Keccak256::digest(&witness).into();
    e.wrapper_proof_bytes = unsalted.to_vec();
    assert!(matches!(
        verifier.verify_envelope(&e, Some(&clear_sign), &[&witness]),
        Err(InteropError::WitnessEgressBlocked(_))
    ));

    // 17. Post-review Ambire/ZKNOX mutation detection
    let mut bad_clear = clear_sign.clone();
    bad_clear.canonical_protocol_signing_hash[0] ^= 0x01;
    assert!(matches!(
        verifier.verify_envelope(&base_env, Some(&bad_clear), &[]),
        Err(InteropError::ReviewMutationDetected(_))
    ));

    // 19. ClearSigningRecord::bind must reject spoofed recipient_display or amount_decimal
    let mut spoofed_recipient = clear_sign.intent.clone();
    spoofed_recipient.recipient_display = "0x3333333333333333333333333333333333333333".to_string();
    assert!(matches!(ClearSigningRecord::bind(spoofed_recipient, &base_env), Err(InteropError::ReviewMutationDetected(_))));
    let mut spoofed_amount = clear_sign.intent.clone();
    spoofed_amount.amount_decimal = "9.999".to_string();
    assert!(matches!(ClearSigningRecord::bind(spoofed_amount, &base_env), Err(InteropError::ReviewMutationDetected(_))));
}

#[cfg(feature = "leanvm-native")]
#[test]
fn daisugi_devnet_0_profile_wrapper_encoding_and_unknown_scheme_rejection() {
    let spec = SpecFingerprint::daisugi_devnet_0();
    let root = Erc8499Root::from_bip39(TEST_MNEMONIC, "").unwrap();
    let (mut signer, _) = LeanSphincsProvider::from_erc8499(
        &root,
        0,
        DerivationProfile::erc8499_leansphincs_primary(),
    )
    .unwrap();

    let deps = vec![DependencyTriple {
        scheme: 0x10, // Daisugi leanSPHINCS
        data_hash: [0x33u8; 32],
        verification_key_hash: Keccak256::digest(signer.public_key_bytes()).into(),
    }];
    let deps_hash = compute_deps_hash(spec.dialect, &deps).unwrap();
    let tx = FrameTransactionPayload {
        chain_id: spec.chain_id,
        nonce_key: [0u8; 24],
        nonce_seq: 0,
        sender: [0xaa; 20],
        recipient: [0xbb; 20],
        value_wei: "0".to_string(),
        calldata: vec![],
        max_fee_per_gas: 10_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        verification_gas_limit: 500_000,
        execution_gas_limit: 100_000,
        signature_byte_length: signer.signature_byte_length(),
        frame_order: vec!["verify:daisugi-leansphincs".to_string()],
    };
    let canonical_hash = compute_canonical_signing_hash(&spec, &tx, &deps_hash).unwrap();
    let auth = signer.authorize_canonical_hash(&canonical_hash).unwrap();
    let env = DependencyEnvelope {
        spec: spec.clone(),
        tx,
        wrapper_mode: WrapperProofMode::PerStatement,
        dependencies: deps,
        lean_pcs_frames: vec![],
        canonical_signing_hash: canonical_hash,
        authorization_signature: auth.signature_bytes,
        authorization_public_key: auth.public_key_bytes,
        wrapper_proof_bytes: vec![],
    };

    let verifier = LocalVerifier::new(spec.clone());
    verifier.verify_envelope(&env, None, &[]).unwrap();
    let rpc = env.to_rpc_wrapper_payload().unwrap();
    assert_eq!(rpc.tx_type, "0x06");
    assert_eq!(rpc.profile_id, "daisugi-devnet-0-abc42c65");

    // Unknown scheme 0x12 rejected on Daisugi (only 0x10 and 0x11 valid on devnet-0).
    let bad_deps = vec![DependencyTriple {
        scheme: 0x12,
        data_hash: [0x33u8; 32],
        verification_key_hash: [0x44u8; 32],
    }];
    assert!(compute_deps_hash(spec.dialect, &bad_deps).is_err());
}

#[cfg(feature = "leanvm-native")]
struct MockTransport {
    ack: AggregatorAck,
}
#[cfg(feature = "leanvm-native")]
impl SyncAggregatorTransport for MockTransport {
    fn submit_envelope(
        &self,
        _envelope: &DependencyEnvelope,
    ) -> Result<AggregatorAck, InteropError> {
        Ok(self.ack.clone())
    }
}

#[cfg(feature = "leanvm-native")]
#[test]
fn five_stage_aggregation_lifecycle_distinguishes_ack_verified_included_finalized() {
    let (spec, env, clear_sign, witness) = build_signed_leanpcs_envelope();
    let verifier = LocalVerifier::new(spec.clone());
    let deps_hash = compute_deps_hash(spec.dialect, &env.dependencies).unwrap();
    let deps_hex = format!("0x{}", hex::encode(deps_hash));
    let spec_hex = format!("0x{}", hex::encode(spec.canonical_digest()));

    // Verify evidence levels for signed vs. explicit unsigned drafts.
    let (_, sig_ev) = verifier
        .verify_envelope_with_evidence(
            &env,
            AuthorizationRequirement::Required,
            Some(&clear_sign),
            &[&witness],
        )
        .unwrap();
    assert_eq!(sig_ev.level(), EvidenceLevel::SignatureVerified);
    assert!(sig_ev.require(EvidenceLevel::ApplicationRelationVerified).is_err());
    assert!(sig_ev.require(EvidenceLevel::PcsOpeningVerified).is_err());

    let mut unsigned_env = env.clone();
    unsigned_env.authorization_signature.clear();
    assert!(matches!(
        verifier.verify_envelope(&unsigned_env, None, &[]),
        Err(InteropError::InvalidSignature(_))
    ));
    let (_, draft_ev) = verifier
        .verify_envelope_with_evidence(
            &unsigned_env,
            AuthorizationRequirement::ExplicitUnsignedDraft,
            None,
            &[],
        )
        .unwrap();
    assert_eq!(draft_ev.level(), EvidenceLevel::StructurallyValid);
    assert!(draft_ev.require(EvidenceLevel::SignatureVerified).is_err());

    let submit_ack = |receipt_id: &str, agg: Option<String>, covered: Vec<String>| {
        let transport = MockTransport {
            ack: AggregatorAck {
                receipt_id: receipt_id.to_string(),
                profile_id: spec.profile_id.clone(),
                spec_digest_hex: spec_hex.clone(),
                deps_hash_hex: deps_hex.clone(),
                returned_aggregate_hex: agg,
                covered_deps_hashes_hex: covered,
            },
        };
        submit_with_sync_transport(&verifier, &env, Some(&clear_sign), &[&witness], "https://builder.local", &transport)
    };

    // Case A: Ack-only (builder aggregates later at block build time) -> SubmittedToAggregator
    let mut lc = submit_ack("rcpt-001", None, vec![]).unwrap();
    assert!(matches!(lc.stage, AggregationStage::SubmittedToAggregator { .. }));
    assert_eq!(lc.evidence_level, EvidenceLevel::SignatureVerified);
    // Cannot jump straight to finalized before inclusion or include block 0 / empty tx hash
    assert!(lc.mark_finalized(12, 2).is_err());
    assert!(lc.mark_included(0, "0xdeadbeef".to_string()).is_err());
    assert!(lc.mark_included(100, "   ".to_string()).is_err());
    lc.mark_included(100, "0xdeadbeef".to_string()).unwrap();
    assert_eq!(lc.evidence_level, EvidenceLevel::Included);
    assert!(lc.mark_finalized(0, 0).is_err());
    assert!(lc.mark_finalized(1, 2).is_err());
    lc.mark_finalized(2, 2).unwrap();
    assert!(matches!(lc.stage, AggregationStage::FinalizedUnderChainPolicy { .. }));
    assert_eq!(lc.evidence_level, EvidenceLevel::Finalized);
    // Orthogonal property check: Inclusion/Finality MUST NOT imply ApplicationRelationVerified or AggregateVerified!
    assert!(lc.satisfies(EvidenceLevel::SignatureVerified) && lc.satisfies(EvidenceLevel::Included) && lc.satisfies(EvidenceLevel::Finalized));
    assert!(!lc.satisfies(EvidenceLevel::ApplicationRelationVerified) && !lc.satisfies(EvidenceLevel::AggregateVerified));

    // Case B: Legacy header-only fake aggregate MUST ALWAYS fail closed!
    let fake_header_agg = build_mock_aggregate_proof_hex(&spec, std::slice::from_ref(&deps_hex), b"header-only-fake");
    assert!(matches!(
        submit_ack("rcpt-fake-header", Some(fake_header_agg), vec![deps_hex.clone()]),
        Err(InteropError::AggregateVerificationFailed(_))
    ));

    // Case C: Real WHIR LWHIR1 metadata-bound PCS opening fixture verifies ONLY as PcsOpeningVerified
    // (NEVER promotes to ApplicationRelationVerified or AggregateVerified!).
    #[cfg(feature = "leanpcs-whir")]
    {
        let valid_agg = cloak_lean_interop::aggregator::build_whir_aggregate_proof_hex(&spec, std::slice::from_ref(&deps_hex), b"valid-whir-proof");
        let lc2 = submit_ack("rcpt-002", Some(valid_agg), vec![deps_hex.clone()]).unwrap();
        assert!(matches!(lc2.stage, AggregationStage::ReturnedMetadataOpeningVerified { .. }));
        assert_eq!(lc2.evidence_level, EvidenceLevel::PcsOpeningVerified);
        assert!(lc2.satisfies(EvidenceLevel::SignatureVerified) && lc2.satisfies(EvidenceLevel::PcsOpeningVerified));
        assert!(!lc2.satisfies(EvidenceLevel::ApplicationRelationVerified) && !lc2.satisfies(EvidenceLevel::AggregateVerified));
    }

    // Case D: Corrupt aggregate returned -> rejected fail-closed!
    assert!(matches!(
        submit_ack("rcpt-bad", Some(format!("0x{}", hex::encode([0x11u8; 64]))), vec![deps_hex.clone()]),
        Err(InteropError::AggregateVerificationFailed(_))
    ));
}

#[test]
fn leafguard_stateful_cloned_device_and_non_zk_real_note_guards() {
    let root = Erc8499Root::from_bip39(TEST_MNEMONIC, "").unwrap();
    let mut device_a =
        StatefulFewTimeProvider::from_erc8499_stateful(&root, 0, &[1u8; 32], &[2u8; 32], 3)
            .unwrap();
    let a0 = device_a
        .sign_with_reservation(&[0x10; 32], |_| Ok(()))
        .unwrap();
    assert_eq!(a0.stateful_index_reserved, Some(0));

    // Simulate stale backup restored with persistence_epoch=0 when observed_min_epoch=1
    let mut stale_device =
        StatefulFewTimeProvider::from_erc8499_stateful(&root, 0, &[1u8; 32], &[2u8; 32], 3)
            .unwrap();
    stale_device.observed_min_epoch = 1;
    assert!(matches!(
        stale_device.sign_with_reservation(&[0x11; 32], |_| Ok(())),
        Err(InteropError::StatefulReservationRequired(_))
    ));

    // Confirm real wallet note is blocked under NonZkPrototypeGf192
    let prover = PrototypeKeccakMerkleProver::new(SpecFingerprint::leanpcs_draft_pr15(31_337));
    let mut req = PrototypeKeccakMerkleProver::synthetic_depth32_fixture(1);
    req.classification = WitnessClassification::RealWalletNote;
    assert!(matches!(
        prover.prove_membership(&req),
        Err(InteropError::NonZkPrototypeGuard(_))
    ));
}

#[cfg(feature = "leanpcs-whir")]
#[test]
fn real_upstream_leanpcs_whir_commit_open_verify_and_non_zk_guard() {
    use cloak_lean_interop::prover::run_upstream_whir_pcs_roundtrip;

    let spec = SpecFingerprint::leanpcs_draft_pr15(31_337);
    let tel = run_upstream_whir_pcs_roundtrip(
        &spec,
        WitnessClassification::SyntheticTestFixture,
        15,
        1337,
    )
    .expect("real upstream leanPCS WHIR n=15 roundtrip");
    assert!(tel.verified_by_upstream_whir);
    assert!(!tel.is_zero_knowledge);
    assert_eq!(tel.evidence_level, EvidenceLevel::PcsOpeningVerified);
    assert_eq!(tel.evidence.level(), EvidenceLevel::PcsOpeningVerified);
    assert!(
        tel.evidence
            .require(EvidenceLevel::ApplicationRelationVerified)
            .is_err()
    );
    assert_eq!(tel.claim_wire_bytes, 82 + 24 * 15);

    let err =
        run_upstream_whir_pcs_roundtrip(&spec, WitnessClassification::RealWalletNote, 15, 1337);
    assert!(matches!(err, Err(InteropError::NonZkPrototypeGuard(_))));

    let mut forged = spec.clone();
    forged.hiding_mode = HidingMode::ZkWhirGf128V1;
    let forged_err =
        run_upstream_whir_pcs_roundtrip(&forged, WitnessClassification::RealWalletNote, 15, 1337);
    assert!(matches!(forged_err, Err(InteropError::SpecMismatch { .. })));
}
