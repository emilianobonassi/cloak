//! Offline synthetic fixtures for the GPUI Kit pilot (Changes A–C).
//!
//! No real-world token, live balance, production account, network endpoint, or signer key exists here.

use crate::amount::{AssetAmount, PrecisionProvenance};
use crate::decode::{
    SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxInputCore, compute_safe_tx_hashes_pure,
};
use crate::types::{
    CallerIdentity, CallerKind, ChainContext, DescriptorProvenance, DisclosureSummary,
    EffectiveRoute, ExecutionMode, FreshnessStatus, NetworkClass, OperationCapability,
    OperationSnapshot, Position, PrivacyContext, REVIEW_PLAN_PURPOSE, REVIEW_PLAN_SCHEMA_VERSION,
    RailKind, RecoveryAction, RedactionClass, RequiredAcknowledgment, ReviewPlanV1, ReviewRisk,
    ReviewSemantics, RiskCode, RiskSeverity, SafeBatchSemantics, SignerRoute,
    SimulationObservation, SimulationStatus, TxObservation, TxStatus, TypedEffect,
    UNCERTAIN_DISPATCH_MESSAGE, UntrustedSource, UntrustedText, VisibilityCode,
};
use std::collections::BTreeMap;

pub const FIXTURE_CHAIN_CAIP2: &str = "eip155:31337";
pub const FIXTURE_CHAIN_INSTANCE_GEN_1: &str = "fixture-local-anvil-gen-1";
pub const FIXTURE_DEMO_USD_CONTRACT: &str = "0xD00000000000000000000000000000000000000D";
pub const FIXTURE_ACCOUNT_A_ADDR: &str = "0xA00000000000000000000000000000000000000A";
pub const FIXTURE_ACCOUNT_B_ADDR: &str = "0xB00000000000000000000000000000000000000B";
pub const FIXTURE_ACCOUNT_C_ADDR: &str = "0xC00000000000000000000000000000000000000C";
pub const FIXTURE_ACCOUNT_D_ADDR: &str = "0xD1000000000000000000000000000000000000D1";
pub const FIXTURE_SAFE_ADDR: &str = "0x5afe000000000000000000000000000000001410";

pub fn fixture_demo_usd(atomic_decimal: &str) -> AssetAmount {
    AssetAmount::new(
        FIXTURE_CHAIN_CAIP2,
        format!("erc20:{FIXTURE_DEMO_USD_CONTRACT}"),
        Some("Demo USD".into()),
        atomic_decimal,
        6,
        PrecisionProvenance::VerifiedFixture,
    )
    .expect("valid fixture Demo USD")
}

pub fn fixture_demo_eth(atomic_decimal: &str) -> AssetAmount {
    AssetAmount::new(
        FIXTURE_CHAIN_CAIP2,
        "native:demo-eth",
        Some("Demo ETH".into()),
        atomic_decimal,
        18,
        PrecisionProvenance::VerifiedFixture,
    )
    .expect("valid fixture Demo ETH")
}

pub fn fixture_evm_chain_context(preview_only: bool) -> ChainContext {
    let mut caps = BTreeMap::new();
    caps.insert(
        "evm.transfer".into(),
        OperationCapability {
            supported: !preview_only,
            reason: if preview_only {
                Some("Preview-only fixture — live and simulated execution disabled.".into())
            } else {
                None
            },
            remedy: if preview_only {
                Some("Inspect decoded fields or decline this request.".into())
            } else {
                None
            },
        },
    );
    caps.insert(
        "evm.simulated_test_transfer".into(),
        OperationCapability {
            supported: true,
            reason: None,
            remedy: None,
        },
    );
    caps.insert(
        "safe.multisend_call_only".into(),
        OperationCapability {
            supported: false,
            reason: Some("Safe batch review fixture is read-only in this pilot.".into()),
            remedy: Some(
                "Review all ordered inner calls and Safe hash before qualifying execution.".into(),
            ),
        },
    );
    ChainContext {
        caip2: FIXTURE_CHAIN_CAIP2.into(),
        rail_kind: RailKind::Evm,
        network_class: NetworkClass::LocalFixture,
        chain_name: "Local Fixture Chain (31337)".into(),
        instance_generation: FIXTURE_CHAIN_INSTANCE_GEN_1.into(),
        privacy_context: PrivacyContext::Public,
        effective_route: EffectiveRoute::OfflineFixture,
        operation_capabilities: caps,
    }
}

/// Worked fixture `p1`, revision 7, generation 3 (review-only EVM transfer).
///
/// Displays "Test account A would send 25 Demo USD to Test account B", separate Demo ETH fee,
/// "Simulation unavailable", full synthetic addresses, and NO execution action.
pub fn fixture_p1_rev7() -> ReviewPlanV1 {
    build_p1(7, 3, "25000000", "Test account B", FIXTURE_ACCOUNT_B_ADDR)
}

/// Mutated fixture `p1`, revision 8 (+1 atomic unit -> `"25000001"` = `"25.000001"` Demo USD).
pub fn fixture_p1_rev8_amount() -> ReviewPlanV1 {
    let mut plan = build_p1(8, 3, "25000001", "Test account B", FIXTURE_ACCOUNT_B_ADDR);
    plan.risks.push(ReviewRisk {
        severity: RiskSeverity::Warning,
        code: RiskCode::RevisionMutated,
        title: "Request changed while open".into(),
        detail: "Amount changed from 25 to 25.000001 Demo USD (+1 atomic unit). Review again."
            .into(),
        requires_ack: true,
    });
    plan.required_acknowledgments.push(RequiredAcknowledgment {
        ack_id: "ack_revision_change_rev8".into(),
        label: "I reviewed the updated amount (25.000001 Demo USD).".into(),
        risk_code: RiskCode::RevisionMutated,
    });
    plan
}

/// Mutated fixture `p1`, revision 8 (recipient changed to Test account C).
pub fn fixture_p1_rev8_recipient() -> ReviewPlanV1 {
    let mut plan = build_p1(8, 3, "25000000", "Test account C", FIXTURE_ACCOUNT_C_ADDR);
    plan.risks.push(ReviewRisk {
        severity: RiskSeverity::High,
        code: RiskCode::RevisionMutated,
        title: "Recipient changed while open".into(),
        detail: "Recipient changed from Test account B to Test account C. Review again.".into(),
        requires_ack: true,
    });
    plan.required_acknowledgments.push(RequiredAcknowledgment {
        ack_id: "ack_recipient_change_rev8".into(),
        label: "I verified the new recipient address (Test account C).".into(),
        risk_code: RiskCode::RevisionMutated,
    });
    plan
}

fn build_p1(
    revision: u64,
    service_generation: u64,
    atomic_amount: &str,
    recipient_label: &str,
    recipient_addr: &str,
) -> ReviewPlanV1 {
    let amount = fixture_demo_usd(atomic_amount);
    let display_qty = amount.format_exact().expect("exact decimal");
    let fee = fixture_demo_eth("42000000000000");
    let headline = format!("Test account A would send {display_qty} Demo USD to {recipient_label}");
    ReviewPlanV1 {
        schema_version: REVIEW_PLAN_SCHEMA_VERSION,
        purpose: REVIEW_PLAN_PURPOSE.into(),
        proposal_id: "p1".into(),
        operation_kind: "evm.transfer".into(),
        headline: headline.clone(),
        caller: CallerIdentity {
            authenticated_id: "agent.pilot.fixture-1".into(),
            authenticated_label: "Local Fixture Agent".into(),
            caller_kind: CallerKind::CodingAgent,
            grant_id: "grant-fixture-readonly-1".into(),
            grant_revision: 2,
            caller_note: Some(UntrustedText::new(
                UntrustedSource::CallerNote,
                "Caller note: sample settlement for sprint verification.",
            )),
        },
        account_id: "acct-fixture-a".into(),
        account_role: "Test account A (Fixture EVM)".into(),
        signer_route: SignerRoute {
            signer_id: "signer-preview-none".into(),
            signer_label: "Preview only (no signer attached)".into(),
            signer_address: FIXTURE_ACCOUNT_A_ADDR.into(),
            simulated_only: true,
        },
        submitting_account: Some(FIXTURE_ACCOUNT_A_ADDR.into()),
        chain_context: fixture_evm_chain_context(true),
        execution_mode: ExecutionMode::PreviewOnly,
        semantics: ReviewSemantics::EvmTransfer {
            from_label: "Test account A".into(),
            from_address: FIXTURE_ACCOUNT_A_ADDR.into(),
            to_label: recipient_label.into(),
            to_address: recipient_addr.into(),
            token_contract: Some(FIXTURE_DEMO_USD_CONTRACT.into()),
            amount: amount.clone(),
        },
        effects: vec![TypedEffect {
            index: 0,
            action: "ERC-20 Transfer".into(),
            counterparty_label: recipient_label.into(),
            counterparty_address: recipient_addr.into(),
            amount: Some(amount),
            summary: headline,
            verified_local_decode: true,
        }],
        max_fees: vec![fee],
        descriptor_provenance: DescriptorProvenance {
            source: "Local fixture ERC-20 descriptor (verified 6 decimals)".into(),
            verified_deployment_context: true,
            local_decode_only: true,
        },
        simulation: SimulationObservation {
            status: SimulationStatus::Unavailable,
            label: "Simulation unavailable".into(),
            observation_ref: None,
            revert_reason: None,
        },
        disclosure: DisclosureSummary {
            caller_receives: "Only the final status for request p1 (no other account balances).".into(),
            network_services_see: "None in offline fixture mode. On a live chain, the RPC sees the signed transaction."
                .into(),
            becomes_public: "Offline fixture only. On a public EVM network, sender, recipient, token, and amount become public on chain."
                .into(),
            online_checks_required: Vec::new(),
        },
        risks: vec![ReviewRisk {
            severity: RiskSeverity::Warning,
            code: RiskCode::SimulationUnavailable,
            title: "Simulation unavailable".into(),
            detail: "Balance changes were not simulated against a live node.".into(),
            requires_ack: false,
        }],
        visibility_codes: vec![
            VisibilityCode::OwnerFullEffects,
            VisibilityCode::InboxOpaqueReferenceOnly,
            VisibilityCode::CallerScopedResponseOnly,
            VisibilityCode::NoRemoteArtworkDuringReview,
            VisibilityCode::OfflineFixtureNoNetwork,
        ],
        required_acknowledgments: Vec::new(),
        service_generation,
        revision,
    }
}

/// Second fixture `p2`: Private operation with two independent transaction references
/// (Tx 1 submitted, Tx 2 uncertain), zero note material, and zero generic retry action.
pub fn fixture_p2_private_two_tx() -> (ReviewPlanV1, OperationSnapshot) {
    let mut caps = BTreeMap::new();
    caps.insert(
        "zcash.shielded_send".into(),
        OperationCapability {
            supported: false,
            reason: Some("Read-only private operation replay fixture.".into()),
            remedy: Some("Check status on each transaction reference independently.".into()),
        },
    );
    let zec_fee = AssetAmount::new(
        "bip122:zcash-testnet",
        "native:taz",
        Some("TAZ".into()),
        "20000",
        8,
        PrecisionProvenance::VerifiedFixture,
    )
    .expect("valid TAZ fee");

    let plan = ReviewPlanV1 {
        schema_version: REVIEW_PLAN_SCHEMA_VERSION,
        purpose: REVIEW_PLAN_PURPOSE.into(),
        proposal_id: "p2".into(),
        operation_kind: "zcash.shielded_send".into(),
        headline: "Private shielded send split across 2 transactions (Fixture)".into(),
        caller: CallerIdentity {
            authenticated_id: "owner.local.desktop".into(),
            authenticated_label: "Local Desktop Owner".into(),
            caller_kind: CallerKind::LocalGui,
            grant_id: "owner-direct".into(),
            grant_revision: 1,
            caller_note: None,
        },
        account_id: "acct-fixture-zcash-shielded".into(),
        account_role: "Shielded Test Account (Fixture)".into(),
        signer_route: SignerRoute {
            signer_id: "signer-zcash-fixture-readonly".into(),
            signer_label: "Read-only private fixture".into(),
            signer_address: "utest1fixture00000000000000000000000000000000000000000000000000"
                .into(),
            simulated_only: true,
        },
        submitting_account: None,
        chain_context: ChainContext {
            caip2: "bip122:zcash-testnet".into(),
            rail_kind: RailKind::ZcashShielded,
            network_class: NetworkClass::LocalFixture,
            chain_name: "Zcash Testnet (Offline Fixture)".into(),
            instance_generation: "fixture-zcash-testnet-gen-1".into(),
            privacy_context: PrivacyContext::Shielded,
            effective_route: EffectiveRoute::OfflineFixture,
            operation_capabilities: caps,
        },
        execution_mode: ExecutionMode::PreviewOnly,
        semantics: ReviewSemantics::PrivateMultiTx {
            account_label: "Shielded Test Account (Fixture)".into(),
            public_effects_summary: "Two shielded transaction submissions with network fee only.".into(),
            private_effects_summary: "Shielded output transfer to recipient (note commitments hidden).".into(),
            expected_tx_count: 2,
            contains_note_material: false,
        },
        effects: vec![TypedEffect {
            index: 0,
            action: "Shielded Transfer (2 transactions)".into(),
            counterparty_label: "Shielded Test Recipient".into(),
            counterparty_address:
                "utest1recipient000000000000000000000000000000000000000000000000".into(),
            amount: None,
            summary: "Public effect: fee only. Private effect: shielded transfer (no note material displayed)."
                .into(),
            verified_local_decode: true,
        }],
        max_fees: vec![zec_fee.clone()],
        descriptor_provenance: DescriptorProvenance {
            source: "Local Zcash multi-transaction fixture".into(),
            verified_deployment_context: true,
            local_decode_only: true,
        },
        simulation: SimulationObservation {
            status: SimulationStatus::Unavailable,
            label: "Simulation unavailable".into(),
            observation_ref: None,
            revert_reason: None,
        },
        disclosure: DisclosureSummary {
            caller_receives: "Opaque operation status only; shielded notes are never disclosed.".into(),
            network_services_see: "Offline fixture only. Over Tor, a lightwalletd server sees submitted shielded transaction bytes."
                .into(),
            becomes_public: "Shielded amounts and recipients stay private; transaction IDs and fees are visible on chain."
                .into(),
            online_checks_required: Vec::new(),
        },
        risks: vec![ReviewRisk {
            severity: RiskSeverity::High,
            code: RiskCode::UnknownDispatchOutcome,
            title: "Second transaction status is uncertain".into(),
            detail: UNCERTAIN_DISPATCH_MESSAGE.into(),
            requires_ack: false,
        }],
        visibility_codes: vec![
            VisibilityCode::OwnerFullEffects,
            VisibilityCode::InboxOpaqueReferenceOnly,
            VisibilityCode::NoPrivateNoteMaterial,
            VisibilityCode::OfflineFixtureNoNetwork,
        ],
        required_acknowledgments: Vec::new(),
        service_generation: 3,
        revision: 1,
    };

    let fee_half = AssetAmount::new(
        "bip122:zcash-testnet",
        "native:taz",
        Some("TAZ".into()),
        "10000",
        8,
        PrecisionProvenance::VerifiedFixture,
    )
    .expect("valid half fee");

    let op = OperationSnapshot {
        request_id: "req-fixture-p2".into(),
        proposal_id: "p2".into(),
        attempt_id: Some("att-fixture-p2-001".into()),
        review_state: "authorized".into(),
        execution_stage: "outcome_unknown".into(),
        chain_instance_generation: "fixture-zcash-testnet-gen-1".into(),
        transactions: vec![
            TxObservation {
                tx_ref: "zcash-tx-fixture-001".into(),
                status: TxStatus::Submitted,
                status_message: "Submitted to test relay; awaiting confirmation.".into(),
                block_ref: None,
                fee_charged: Some(fee_half),
                principal_settled: false,
                receipt_verified: false,
            },
            TxObservation {
                tx_ref: "zcash-tx-fixture-002".into(),
                status: TxStatus::OutcomeUnknown,
                status_message: UNCERTAIN_DISPATCH_MESSAGE.into(),
                block_ref: None,
                fee_charged: None,
                principal_settled: false,
                receipt_verified: false,
            },
        ],
        principal_amount: None,
        actual_fee_charged: None,
        recovery_actions: vec![
            RecoveryAction::CheckStatus,
            RecoveryAction::RefreshObservation,
            RecoveryAction::InspectDetails,
        ],
        status_summary: UNCERTAIN_DISPATCH_MESSAGE.into(),
        version: 2,
        sequence: 2,
        redaction_class: RedactionClass::OwnerAuthorized,
    };

    (plan, op)
}

/// Simulated confirmation fixture `p3` for Change C decision & restart persistence verification.
pub fn fixture_p3_simulated_confirm() -> ReviewPlanV1 {
    let amount = fixture_demo_usd("12500000");
    let fee = fixture_demo_eth("21000000000000");
    let headline = "Test account A would send 12.5 Demo USD to Test account D".to_owned();
    ReviewPlanV1 {
        schema_version: REVIEW_PLAN_SCHEMA_VERSION,
        purpose: REVIEW_PLAN_PURPOSE.into(),
        proposal_id: "p3".into(),
        operation_kind: "evm.simulated_test_transfer".into(),
        headline: headline.clone(),
        caller: CallerIdentity {
            authenticated_id: "agent.pilot.fixture-2".into(),
            authenticated_label: "Simulated Decision Agent".into(),
            caller_kind: CallerKind::CodingAgent,
            grant_id: "grant-fixture-sim-1".into(),
            grant_revision: 1,
            caller_note: Some(UntrustedText::new(
                UntrustedSource::CallerNote,
                "Caller note: fake-signer restart persistence check.",
            )),
        },
        account_id: "acct-fixture-a".into(),
        account_role: "Test account A (Fake Custody Worker)".into(),
        signer_route: SignerRoute {
            signer_id: "fake-custody-worker-dev-only".into(),
            signer_label: "Fake test signer (dev fixture only)".into(),
            signer_address: FIXTURE_ACCOUNT_A_ADDR.into(),
            simulated_only: true,
        },
        submitting_account: Some(FIXTURE_ACCOUNT_A_ADDR.into()),
        chain_context: fixture_evm_chain_context(false),
        execution_mode: ExecutionMode::SimulatedTestTransfer,
        semantics: ReviewSemantics::EvmTransfer {
            from_label: "Test account A".into(),
            from_address: FIXTURE_ACCOUNT_A_ADDR.into(),
            to_label: "Test account D".into(),
            to_address: FIXTURE_ACCOUNT_D_ADDR.into(),
            token_contract: Some(FIXTURE_DEMO_USD_CONTRACT.into()),
            amount: amount.clone(),
        },
        effects: vec![TypedEffect {
            index: 0,
            action: "Simulated Test Transfer".into(),
            counterparty_label: "Test account D".into(),
            counterparty_address: FIXTURE_ACCOUNT_D_ADDR.into(),
            amount: Some(amount),
            summary: headline,
            verified_local_decode: true,
        }],
        max_fees: vec![fee],
        descriptor_provenance: DescriptorProvenance {
            source: "Local fixture ERC-20 descriptor (verified 6 decimals)".into(),
            verified_deployment_context: true,
            local_decode_only: true,
        },
        simulation: SimulationObservation {
            status: SimulationStatus::SimulatedClean,
            label: "Simulated locally at fixture block #100".into(),
            observation_ref: Some("fixture-block:100".into()),
            revert_reason: None,
        },
        disclosure: DisclosureSummary {
            caller_receives: "Simulated tx reference and final status for request p3 only.".into(),
            network_services_see: "None — handled entirely by the in-process fake worker.".into(),
            becomes_public: "Nothing leaves this machine in fixture mode.".into(),
            online_checks_required: Vec::new(),
        },
        risks: vec![ReviewRisk {
            severity: RiskSeverity::Warning,
            code: RiskCode::SimulatedTestEnvironment,
            title: "Simulated test transfer".into(),
            detail: "Uses the dev-only fake worker and local SQLite ledger; no real funds move."
                .into(),
            requires_ack: true,
        }],
        visibility_codes: vec![
            VisibilityCode::OwnerFullEffects,
            VisibilityCode::InboxOpaqueReferenceOnly,
            VisibilityCode::CallerScopedResponseOnly,
            VisibilityCode::NoRemoteArtworkDuringReview,
            VisibilityCode::OfflineFixtureNoNetwork,
        ],
        required_acknowledgments: vec![RequiredAcknowledgment {
            ack_id: "ack_sim_test_transfer_p3".into(),
            label: "I verified recipient Test account D and exact amount 12.5 Demo USD.".into(),
            risk_code: RiskCode::SimulatedTestEnvironment,
        }],
        service_generation: 3,
        revision: 1,
    }
}

/// Fixture `p4`: Gnosis Safe v1.4.1 `MultiSendCallOnly` batch preserving Safe hash, threshold,
/// nonce, separate signer vs. executor vs. fee payer, and ordered CALL-only inner effects.
pub fn fixture_p4_safe_v141_batch() -> ReviewPlanV1 {
    let safe_input = SafeTxInputCore {
        chain_id: 31_337,
        safe_address: FIXTURE_SAFE_ADDR.into(),
        to: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
        value_wei: "0".into(),
        data_hex: "0x8d80ff0a".into(),
        operation: 1,
        safe_tx_gas: "0".into(),
        base_gas: "0".into(),
        gas_price: "0".into(),
        gas_token: "0x0000000000000000000000000000000000000000".into(),
        refund_receiver: "0x0000000000000000000000000000000000000000".into(),
        nonce: 4,
    };
    let hashes = compute_safe_tx_hashes_pure(&safe_input).expect("valid Safe fixture hash");
    let amount = fixture_demo_usd("50000000");
    let fee = fixture_demo_eth("120000000000000");
    ReviewPlanV1 {
        schema_version: REVIEW_PLAN_SCHEMA_VERSION,
        purpose: REVIEW_PLAN_PURPOSE.into(),
        proposal_id: "p4".into(),
        operation_kind: "safe.multisend_call_only".into(),
        headline: "Safe 2-of-3 batch: approve and transfer 50 Demo USD".into(),
        caller: CallerIdentity {
            authenticated_id: "agent.pilot.safe-1".into(),
            authenticated_label: "Safe Treasury Fixture".into(),
            caller_kind: CallerKind::McpClient,
            grant_id: "grant-safe-preview".into(),
            grant_revision: 1,
            caller_note: None,
        },
        account_id: "acct-fixture-safe-1".into(),
        account_role: "Safe v1.4.1 Treasury (2 of 3 owners)".into(),
        signer_route: SignerRoute {
            signer_id: "signer-safe-owner-1".into(),
            signer_label: "Owner Key #1 (Hardware / Passkey)".into(),
            signer_address: FIXTURE_ACCOUNT_A_ADDR.into(),
            simulated_only: true,
        },
        submitting_account: Some(FIXTURE_ACCOUNT_C_ADDR.into()),
        chain_context: fixture_evm_chain_context(true),
        execution_mode: ExecutionMode::PreviewOnly,
        semantics: ReviewSemantics::SafeBatchV141(SafeBatchSemantics {
            safe_address: FIXTURE_SAFE_ADDR.into(),
            safe_tx_hash_hex: hashes.safe_tx_hash_hex,
            domain_separator_hex: hashes.domain_separator_hex,
            struct_hash_hex: hashes.struct_hash_hex,
            threshold: 2,
            owner_count: 3,
            nonce: 4,
            outer_target: SAFE_MULTISEND_CALL_ONLY_V141_HEX.into(),
            outer_operation: 1,
            pinned_multisend_call_only: hashes.pinned_multisend_call_only,
            executor_account: FIXTURE_ACCOUNT_C_ADDR.into(),
            fee_payer_account: FIXTURE_ACCOUNT_C_ADDR.into(),
            signer_set: vec![
                FIXTURE_ACCOUNT_A_ADDR.into(),
                FIXTURE_ACCOUNT_B_ADDR.into(),
                FIXTURE_ACCOUNT_C_ADDR.into(),
            ],
            policy_summary: "Pinned MultiSendCallOnly v1.4.1; inner CALL-only enforced.".into(),
        }),
        effects: vec![
            TypedEffect {
                index: 0,
                action: "ERC-20 Approve (exact)".into(),
                counterparty_label: "Fixture Settlement Vault".into(),
                counterparty_address: FIXTURE_ACCOUNT_D_ADDR.into(),
                amount: Some(amount.clone()),
                summary: "Approve exact 50 Demo USD for Fixture Settlement Vault".into(),
                verified_local_decode: true,
            },
            TypedEffect {
                index: 1,
                action: "ERC-20 Transfer".into(),
                counterparty_label: "Test account B".into(),
                counterparty_address: FIXTURE_ACCOUNT_B_ADDR.into(),
                amount: Some(amount),
                summary: "Transfer 50 Demo USD to Test account B".into(),
                verified_local_decode: true,
            },
        ],
        max_fees: vec![fee],
        descriptor_provenance: DescriptorProvenance {
            source: "Local Safe v1.4.1 + MultiSendCallOnly decoder".into(),
            verified_deployment_context: true,
            local_decode_only: true,
        },
        simulation: SimulationObservation {
            status: SimulationStatus::Unavailable,
            label: "Simulation unavailable".into(),
            observation_ref: None,
            revert_reason: None,
        },
        disclosure: DisclosureSummary {
            caller_receives: "Safe transaction proposal hash only.".into(),
            network_services_see: "None in offline fixture mode.".into(),
            becomes_public:
                "On live execution, Safe nonce, inner calls, executor, and fee payer become public."
                    .into(),
            online_checks_required: Vec::new(),
        },
        risks: vec![ReviewRisk {
            severity: RiskSeverity::Warning,
            code: RiskCode::SimulationUnavailable,
            title: "Simulation unavailable".into(),
            detail: "Safe batch effects were decoded locally without node simulation.".into(),
            requires_ack: false,
        }],
        visibility_codes: vec![
            VisibilityCode::OwnerFullEffects,
            VisibilityCode::InboxOpaqueReferenceOnly,
            VisibilityCode::NoRemoteArtworkDuringReview,
            VisibilityCode::OfflineFixtureNoNetwork,
        ],
        required_acknowledgments: Vec::new(),
        service_generation: 3,
        revision: 1,
    }
}

pub fn fixture_initial_positions() -> Vec<Position> {
    vec![
        Position {
            account_id: "acct-fixture-a".into(),
            privacy_context: PrivacyContext::Public,
            observed: fixture_demo_usd("250000000"),
            observed_source: "Offline fixture snapshot".into(),
            observed_block_ref: "fixture-block:100".into(),
            freshness: FreshnessStatus::Fresh,
            holds: Vec::new(),
            valuation: None,
        },
        Position {
            account_id: "acct-fixture-a".into(),
            privacy_context: PrivacyContext::Public,
            observed: fixture_demo_eth("1000000000000000000"),
            observed_source: "Offline fixture snapshot".into(),
            observed_block_ref: "fixture-block:100".into(),
            freshness: FreshnessStatus::Fresh,
            holds: Vec::new(),
            valuation: None,
        },
    ]
}
