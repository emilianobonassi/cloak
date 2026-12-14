#![cfg(feature = "dev-private-funds")]

use chrono::{Duration, Utc};
use cloak_core::SecurityProfile;
use cloak_core::agent_home::{PolicyDimensions, PolicyEpochStore};
use cloak_core::app_platform::{
    DomainMcpCallContext, OwnerOnlyJournal, PendingProposalStatus, all_domain_mcp_tool_definitions,
    collect_pending_proposals, dispatch_domain_mcp_tool_sync, domain_mcp_registry,
    is_registered_remote_safe_tool,
};
use cloak_core::approval_contract::ApprovalStage;
use cloak_core::zama::journal::ZamaVerifiedWrapperCache;
use cloak_core::zama::{
    SEPOLIA_ACL_CONTRACT_ADDRESS, SEPOLIA_USDC_ADDRESS, SEPOLIA_WRAPPER_REGISTRY_ADDRESS,
    ZAMA_MAINNET_AUDITED, ZamaAccessGrantRequest, ZamaAgentBalanceGrant, ZamaApprovalIntent,
    ZamaEndpointRole, ZamaExecuteRequest, ZamaJournal, ZamaNetwork, ZamaOperationKind,
    ZamaOperationPhase, ZamaOperationRecord, ZamaProposalStatus, ZamaSignEip1559Request,
    ZamaTokenObserverPolicy, ZamaUserDecryptSignRequest, ZamaWrapperVerificationStatus,
    advance_unwrap_to_ready_to_finish, build_zama_disclosure_summary, complete_unwrap_finalization,
    dismiss_zama_proposal_batch, evaluate_zama_egress, execute_verified_zama_action,
    is_blocked_zama_telemetry_header, load_zama_journal_read_only, manage_zama_access_grant,
    mark_interrupted_ops_for_reconcile, persist_verified_wrapper, prepare_zama_approval_review,
    reconcile_zama_operation_receipt, record_zama_operation, reviewed_zama_deployment,
    sign_zama_eip1559_tx, sign_zama_user_decrypt_eip712, validate_zama_broker_url_for_role,
    validate_zama_endpoint_url, verify_wrapper_registry_lookup,
};
use serde_json::json;
use tempfile::tempdir;
use uuid::Uuid;
use zeroize::Zeroizing;

fn sync_live_policy(dir: &std::path::Path, offline: bool) -> u64 {
    let mut store = PolicyEpochStore::open(dir);
    let dims = PolicyDimensions {
        security_profile: SecurityProfile::PrivateCloud,
        offline_session_enforced: offline,
        ..Default::default()
    };
    store.observe(dims, Utc::now()).unwrap().policy_epoch
}

#[test]
fn zama_egress_blocks_local_offline_anon_plain_socks5_and_unaudited_mainnet() {
    let tor = Some("socks5h://127.0.0.1:9050");
    const { assert!(!ZAMA_MAINNET_AUDITED) };

    // Offline, LocalOnly, and AnonCloud (even with Tor) are hard-blocked.
    assert_eq!(
        evaluate_zama_egress(
            SecurityProfile::PrivateCloud,
            true,
            true,
            tor,
            ZamaNetwork::Sepolia,
            false
        )
        .code,
        "offline_session_active"
    );
    assert_eq!(
        evaluate_zama_egress(
            SecurityProfile::LocalOnly,
            false,
            true,
            tor,
            ZamaNetwork::Sepolia,
            false
        )
        .code,
        "local_only_profile"
    );
    assert_eq!(
        evaluate_zama_egress(
            SecurityProfile::AnonCloud,
            false,
            true,
            tor,
            ZamaNetwork::Sepolia,
            false
        )
        .code,
        "anon_profile_linkable_activity"
    );

    // Plain socks5:// leaks DNS locally and MUST be rejected; socks5h:// succeeds.
    assert_eq!(
        evaluate_zama_egress(
            SecurityProfile::PrivateCloud,
            false,
            true,
            Some("socks5://127.0.0.1:9050"),
            ZamaNetwork::Sepolia,
            false
        )
        .code,
        "invalid_tor_proxy"
    );
    assert_eq!(
        evaluate_zama_egress(
            SecurityProfile::PrivateCloud,
            false,
            true,
            None,
            ZamaNetwork::Sepolia,
            false
        )
        .code,
        "tor_not_running"
    );
    let sep_ok = evaluate_zama_egress(
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        ZamaNetwork::Sepolia,
        false,
    );
    assert!(sep_ok.allowed && sep_ok.use_tor && sep_ok.telemetry_disabled);

    // Mainnet is compile-locked off even when a user relayer key is configured.
    let mainnet = evaluate_zama_egress(
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        ZamaNetwork::EthereumMainnet,
        true,
    );
    assert!(!mainnet.allowed);
    assert_eq!(mainnet.code, "mainnet_not_audited");
}

#[test]
fn zama_endpoint_validation_pins_role_origins_blocks_ssrf_and_strips_telemetry() {
    assert!(
        validate_zama_endpoint_url(
            "https://relayer.testnet.zama.org/v1/input-proof",
            ZamaEndpointRole::RelayerApi,
            false
        )
        .is_ok()
    );
    for bad in [
        "http://relayer.testnet.zama.org",
        "https://127.0.0.1:8545",
        "https://169.254.169.254/latest/meta-data",
        "https://[::ffff:127.0.0.1]/rpc",
        "https://0x7f000001/rpc",
        "https://user:pass@relayer.testnet.zama.org",
    ] {
        assert!(validate_zama_endpoint_url(bad, ZamaEndpointRole::ChainRpc, false).is_err());
    }

    // Pinned per-role origin blocks exfiltration to arbitrary public HTTPS hosts!
    assert!(
        validate_zama_broker_url_for_role(
            "https://relayer.testnet.zama.org/v1/public-decrypt",
            ZamaEndpointRole::RelayerApi,
            "https://relayer.testnet.zama.org",
            false
        )
        .is_ok()
    );
    assert!(
        validate_zama_broker_url_for_role(
            "https://evil.example/steal",
            ZamaEndpointRole::RelayerApi,
            "https://relayer.testnet.zama.org",
            false
        )
        .is_err()
    );

    assert!(is_blocked_zama_telemetry_header("X-Zama-SDK-Version"));
    assert!(is_blocked_zama_telemetry_header("Cookie"));
    assert!(!is_blocked_zama_telemetry_header("content-type"));
}

#[test]
fn zama_registry_rejects_revoked_wrappers_and_serializes_camel_case_variants() {
    let sep = reviewed_zama_deployment(ZamaNetwork::Sepolia);
    assert_eq!(
        sep.wrapper_registry_address.as_deref(),
        Some(SEPOLIA_WRAPPER_REGISTRY_ADDRESS)
    );
    assert_eq!(sep.telemetry_mode, "off");

    let wrapper = "0x1111111111111111111111111111111111111111";
    let (revoked_status, revoked_addr) =
        verify_wrapper_registry_lookup(SEPOLIA_USDC_ADDRESS, false, Some(wrapper)).unwrap();
    assert_eq!(revoked_status, ZamaWrapperVerificationStatus::Revoked);
    assert_eq!(revoked_addr.as_deref(), Some(wrapper));

    let (unreg_status, unreg_addr) = verify_wrapper_registry_lookup(
        SEPOLIA_USDC_ADDRESS,
        true,
        Some("0x0000000000000000000000000000000000000000"),
    )
    .unwrap();
    assert_eq!(unreg_status, ZamaWrapperVerificationStatus::Unregistered);
    assert!(unreg_addr.is_none());

    let (valid_status, _) =
        verify_wrapper_registry_lookup(SEPOLIA_USDC_ADDRESS, true, Some(wrapper)).unwrap();
    assert_eq!(valid_status, ZamaWrapperVerificationStatus::VerifiedValid);

    let unknown = ZamaTokenObserverPolicy::Unknown {
        reason: "RPC offline".into(),
        holder_revocable: false,
    };
    assert!(!unknown.is_holder_revocable());
    assert_eq!(
        serde_json::to_value(&unknown).unwrap()["holderRevocable"],
        false
    );
    let scoped = cloak_core::zama::ZamaDecryptionScope::ContractScoped {
        wrapper_address: wrapper.into(),
    };
    assert_eq!(
        serde_json::to_value(&scoped).unwrap()["wrapperAddress"],
        wrapper
    );
    assert!(
        build_zama_disclosure_summary(1, &unknown, false)
            .token_observers
            .contains("Unknown")
    );
}

#[test]
fn zama_two_phase_approval_binding_detects_policy_drift_and_requires_real_tx_hash() {
    let dir = tempdir().unwrap();
    let now = Utc::now();
    let wrapper = "0x2222222222222222222222222222222222222222";
    let recipient = "0x3333333333333333333333333333333333333333";
    let tor = Some("socks5h://127.0.0.1:9050");
    let principal = Uuid::new_v4();
    let tx_hash_1 = "0x1111111111111111111111111111111111111111111111111111111111111111";
    let tx_hash_2 = "0x2222222222222222222222222222222222222222222222222222222222222222";

    let intent = ZamaApprovalIntent {
        network: ZamaNetwork::Sepolia,
        kind: ZamaOperationKind::ConvertToPublic,
        stage: ApprovalStage::ClaimOrFund,
        wrapper_address: wrapper.into(),
        recipient_or_target: recipient.into(),
        plaintext_amount_atomic: "40000000".into(),
        max_fee_wei: "500000000000000".into(),
        max_cost_micro_usd: 40_000_000,
        currency: "CUSDC".into(),
        prepared_tx_digest:
            "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
    };

    // 1. Fails closed when wrapper is unverified OR PolicyEpochStore is uninitialized.
    assert!(
        prepare_zama_approval_review(
            dir.path(),
            SecurityProfile::PrivateCloud,
            false,
            true,
            tor,
            false,
            &intent,
            None,
            principal,
            "mac-touchid",
            300,
            now
        )
        .is_err()
    );
    persist_verified_wrapper(
        dir.path(),
        ZamaNetwork::Sepolia,
        SEPOLIA_USDC_ADDRESS,
        true,
        Some(wrapper),
        None,
        now,
    )
    .unwrap();
    let no_epoch_err = prepare_zama_approval_review(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        &intent,
        None,
        principal,
        "mac-touchid",
        300,
        now,
    )
    .unwrap_err();
    assert!(
        no_epoch_err
            .to_string()
            .contains("policy_epoch_uninitialized")
    );

    // 2. Sync live policy, reject non-hex preparedTxDigest & Uuid::nil() principal.
    let _epoch1 = sync_live_policy(dir.path(), false);
    let mut non_hex_intent = intent.clone();
    non_hex_intent.prepared_tx_digest = format!("sha256:{}", "z".repeat(64));
    assert!(
        prepare_zama_approval_review(
            dir.path(),
            SecurityProfile::PrivateCloud,
            false,
            true,
            tor,
            false,
            &non_hex_intent,
            None,
            principal,
            "mac-touchid",
            300,
            now
        )
        .is_err()
    );
    assert!(
        prepare_zama_approval_review(
            dir.path(),
            SecurityProfile::PrivateCloud,
            false,
            true,
            tor,
            false,
            &intent,
            None,
            Uuid::nil(),
            "mac-touchid",
            300,
            now
        )
        .is_err()
    );

    // 3. Phase 1 mints ApprovalBindingV3 bound to live PolicyEpoch.
    let binding = prepare_zama_approval_review(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        &intent,
        None,
        principal,
        "mac-touchid",
        300,
        now,
    )
    .unwrap();

    // 4. Phase 2 fails closed if broadcastTxHash is missing/invalid (4-state honesty!).
    assert!(
        execute_verified_zama_action(
            dir.path(),
            SecurityProfile::PrivateCloud,
            false,
            true,
            tor,
            false,
            ZamaExecuteRequest {
                binding: binding.clone(),
                intent: intent.clone(),
                asset_symbol: "cUSDC".into(),
                underlying_token: Some(SEPOLIA_USDC_ADDRESS.into()),
                unwrap_request_id: Some("unwrap-req-1".into()),
                burnt_amount_handle: Some("0xhandle-1".into()),
                existing_op_id: None,
                source_proposal_id: None,
                broadcast_tx_hash: "".into(),
                actual_cost_micro_usd: 40_000_000,
            },
            now
        )
        .is_err()
    );

    // 5. Phase 2 succeeds with real broadcastTxHash & persists tx_hash + digest.
    let step1 = execute_verified_zama_action(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaExecuteRequest {
            binding: binding.clone(),
            intent: intent.clone(),
            asset_symbol: "cUSDC".into(),
            underlying_token: Some(SEPOLIA_USDC_ADDRESS.into()),
            unwrap_request_id: Some("unwrap-req-1".into()),
            burnt_amount_handle: Some("0xhandle-1".into()),
            existing_op_id: None,
            source_proposal_id: None,
            broadcast_tx_hash: tx_hash_1.into(),
            actual_cost_micro_usd: 40_000_000,
        },
        now,
    )
    .unwrap();
    assert_eq!(
        step1.operation.phase,
        ZamaOperationPhase::WaitingForFinalization
    );
    assert_eq!(step1.operation.tx_hash.as_deref(), Some(tx_hash_1));

    // 6. Duplicate in-flight unwrap_request_id fails closed; reopen marks reconcile.
    let mut dup = step1.operation.clone();
    dup.op_id = "zop-dup".into();
    assert!(record_zama_operation(dir.path(), dup).is_err());
    let mut loaded = load_zama_journal_read_only(dir.path()).unwrap();
    assert_eq!(mark_interrupted_ops_for_reconcile(&mut loaded, now), 1);

    // 7. Policy epoch drift between Phase 1 review and Phase 2 execution fails closed!
    let _epoch2 = sync_live_policy(dir.path(), true);
    let _epoch3 = sync_live_policy(dir.path(), false);
    let drift_err = execute_verified_zama_action(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaExecuteRequest {
            binding,
            intent: intent.clone(),
            asset_symbol: "cUSDC".into(),
            underlying_token: Some(SEPOLIA_USDC_ADDRESS.into()),
            unwrap_request_id: Some("unwrap-req-2".into()),
            burnt_amount_handle: None,
            existing_op_id: None,
            source_proposal_id: None,
            broadcast_tx_hash: tx_hash_2.into(),
            actual_cost_micro_usd: 40_000_000,
        },
        now,
    )
    .unwrap_err();
    assert!(drift_err.to_string().contains("policy_epoch_drift"));

    // 8. Step 2 FinalPublish requires fresh Phase 1 binding & valid finalize tx_hash.
    let ready =
        advance_unwrap_to_ready_to_finish(dir.path(), &step1.operation.op_id, "0xhandle-1", now)
            .unwrap();
    assert_eq!(ready.phase, ZamaOperationPhase::ReadyToFinish);
    assert!(
        complete_unwrap_finalization(dir.path(), &step1.operation.op_id, None, false, None, now)
            .is_err()
    );
    let done = complete_unwrap_finalization(
        dir.path(),
        &step1.operation.op_id,
        Some(tx_hash_2),
        false,
        None,
        now,
    )
    .unwrap();
    assert_eq!(done.phase, ZamaOperationPhase::Complete);
    assert_eq!(done.finalize_tx_hash.as_deref(), Some(tx_hash_2));
}

#[test]
fn zama_mcp_and_access_grants_enforce_verified_wrappers_and_onchain_tx_honesty() {
    let dir = tempdir().unwrap();
    let home = tempdir().unwrap();
    let now = Utc::now();
    let wrapper = "0x4444444444444444444444444444444444444444";
    let recipient = "0x5555555555555555555555555555555555555555";
    let _epoch = sync_live_policy(dir.path(), false);

    let desc = domain_mcp_registry()
        .iter()
        .find(|d| d.domain_id == "zama")
        .expect("dev-private-funds registers zama domain");
    assert!(!desc.remote_safe);
    assert!(!is_registered_remote_safe_tool("cloak_zama_status"));
    assert!(
        all_domain_mcp_tool_definitions()
            .iter()
            .any(|v| v["name"] == "cloak_zama_propose_payment")
    );

    let local_ctx = DomainMcpCallContext {
        caller_label: Some("Claude Code".into()),
        is_remote: false,
        security_profile: Some(SecurityProfile::PrivateCloud),
        offline_session_enforced: false,
        tor_socks_port: Some(9050),
        tor_socks_unix_path: None,
        private_corpus: Vec::new(),
    };

    // Remote MCP forbidden.
    let mut remote_ctx = local_ctx.clone();
    remote_ctx.is_remote = true;
    assert_eq!(
        dispatch_domain_mcp_tool_sync(
            dir.path(),
            home.path(),
            "cloak_zama_status",
            &json!({}),
            &remote_ctx
        )
        .unwrap_err()
        .1,
        "remote_mcp_tool_forbidden"
    );

    // Unverified wrapper blocks cloak_zama_propose_payment fail-closed!
    assert_eq!(
        dispatch_domain_mcp_tool_sync(
            dir.path(),
            home.path(),
            "cloak_zama_propose_payment",
            &json!({
                "assetSymbol": "cUSDC",
                "wrapperAddress": wrapper,
                "recipient": recipient,
                "amountAtomic": "40000000",
                "maxFeeWei": "500000000000000"
            }),
            &local_ctx
        )
        .unwrap_err()
        .1,
        "wrapper_revoked_or_invalid"
    );

    // Balance disclosure fails closed without explicit owner grant; local grant unlocks it.
    assert_eq!(
        dispatch_domain_mcp_tool_sync(
            dir.path(),
            home.path(),
            "cloak_zama_read_balance_status",
            &json!({ "wrapperAddress": wrapper }),
            &local_ctx
        )
        .unwrap_err()
        .1,
        "balance_disclosure_grant_required"
    );
    let grant_res = manage_zama_access_grant(
        dir.path(),
        ZamaAccessGrantRequest {
            action: "grant_agent_balance".into(),
            network: Some("sepolia".into()),
            target_address: None,
            wrapper_address: Some(wrapper.into()),
            label: Some("Claude Code".into()),
            grant_id: None,
            expires_at_unix: Some((now + Duration::minutes(15)).timestamp()),
            allow_wildcard: false,
            allow_unbounded_expiry: false,
            broadcast_tx_hash: None,
        },
        now,
    )
    .unwrap();
    assert!(grant_res["grantId"].as_str().unwrap().starts_with("zbal_"));
    assert_eq!(
        dispatch_domain_mcp_tool_sync(
            dir.path(),
            home.path(),
            "cloak_zama_read_balance_status",
            &json!({ "wrapperAddress": wrapper }),
            &local_ctx
        )
        .unwrap()["disclosureAuthorized"],
        true
    );

    // Onchain operator revoke WITHOUT broadcastTxHash fails closed (never fakes onchain revocation).
    assert_eq!(
        manage_zama_access_grant(
            dir.path(),
            ZamaAccessGrantRequest {
                action: "revoke_operator".into(),
                network: None,
                target_address: None,
                wrapper_address: None,
                label: None,
                grant_id: Some("zop_1".into()),
                expires_at_unix: None,
                allow_wildcard: false,
                allow_unbounded_expiry: false,
                broadcast_tx_hash: None,
            },
            now
        )
        .unwrap_err()
        .code(),
        "onchain_tx_hash_required"
    );

    // Once wrapper is VerifiedValid, agent proposal succeeds and flips Stale under AnonCloud.
    persist_verified_wrapper(
        dir.path(),
        ZamaNetwork::Sepolia,
        SEPOLIA_USDC_ADDRESS,
        true,
        Some(wrapper),
        None,
        now,
    )
    .unwrap();
    let prop_res = dispatch_domain_mcp_tool_sync(
        dir.path(),
        home.path(),
        "cloak_zama_propose_payment",
        &json!({
            "assetSymbol": "cUSDC",
            "wrapperAddress": wrapper,
            "recipient": recipient,
            "amountAtomic": "40000000",
            "maxFeeWei": "500000000000000",
            "rationale": "Pay contractor 40 cUSDC"
        }),
        &local_ctx,
    )
    .unwrap();
    assert_eq!(prop_res["signedOrBroadcast"], false);

    let snap_cloud = collect_pending_proposals(dir.path(), SecurityProfile::PrivateCloud, false, 1);
    assert_eq!(
        snap_cloud
            .items
            .iter()
            .find(|i| i.domain_id == "zama")
            .unwrap()
            .status,
        PendingProposalStatus::Pending
    );
    let snap_anon = collect_pending_proposals(dir.path(), SecurityProfile::AnonCloud, false, 1);
    assert_eq!(
        snap_anon
            .items
            .iter()
            .find(|i| i.domain_id == "zama")
            .unwrap()
            .status,
        PendingProposalStatus::Stale
    );

    // Unused helper check to ensure ZamaVerifiedWrapperCache & ZamaOperationRecord stay cleanly typed.
    let _ = (
        ZamaProposalStatus::PendingOwnerApproval,
        std::any::type_name::<ZamaVerifiedWrapperCache>(),
        std::any::type_name::<ZamaOperationRecord>(),
        std::any::type_name::<ZamaAgentBalanceGrant>(),
        std::any::type_name::<OwnerOnlyJournal<ZamaJournal>>(),
    );
}

#[test]
fn zama_host_signer_enforces_approval_binding_fee_cap_target_eip712_and_receipt_reconcile() {
    let dir = tempdir().unwrap();
    let now = Utc::now();
    let wrapper = "0x2222222222222222222222222222222222222222";
    let recipient = "0x3333333333333333333333333333333333333333";
    let tor = Some("socks5h://127.0.0.1:9050");
    let principal = Uuid::new_v4();
    // Deterministic test-only private key (never holds real funds).
    let test_pk = "0x0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    let _epoch = sync_live_policy(dir.path(), false);
    persist_verified_wrapper(
        dir.path(),
        ZamaNetwork::Sepolia,
        SEPOLIA_USDC_ADDRESS,
        true,
        Some(wrapper),
        None,
        now,
    )
    .unwrap();

    let wrap_intent = ZamaApprovalIntent {
        network: ZamaNetwork::Sepolia,
        kind: ZamaOperationKind::MakeConfidential,
        stage: ApprovalStage::Execute,
        wrapper_address: wrapper.into(),
        recipient_or_target: recipient.into(),
        plaintext_amount_atomic: "40000000".into(),
        max_fee_wei: "5000000000000000".into(),
        max_cost_micro_usd: 0,
        currency: "CUSDC".into(),
        prepared_tx_digest:
            "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
    };
    let binding = prepare_zama_approval_review(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        &wrap_intent,
        None,
        principal,
        "mac-touchid",
        300,
        now,
    )
    .unwrap();

    // 1. Exact-amount ERC-20 approve(wrapper, 40_000_000) succeeds; unlimited MaxUint256 fails closed!
    let exact_approve_data = format!("0x095ea7b3{:0>64}{:064x}", &wrapper[2..], 40_000_000u128);
    let unlimited_approve_data = format!("0x095ea7b3{:0>64}{}", &wrapper[2..], "f".repeat(64));
    let approve_signed = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: binding.clone(),
            intent: wrap_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: SEPOLIA_USDC_ADDRESS.into(),
            data_hex: exact_approve_data,
            value_wei: "0".into(),
            nonce: 0,
            gas_limit: 80_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: Some(SEPOLIA_USDC_ADDRESS.into()),
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap();
    assert!(approve_signed.signed_raw_tx_hex.starts_with("0x02"));
    assert_eq!(approve_signed.tx_hash.len(), 66);

    let unlimited_err = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: binding.clone(),
            intent: wrap_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: SEPOLIA_USDC_ADDRESS.into(),
            data_hex: unlimited_approve_data,
            value_wei: "0".into(),
            nonce: 0,
            gas_limit: 80_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: Some(SEPOLIA_USDC_ADDRESS.into()),
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(
        unlimited_err
            .to_string()
            .contains("approve_amount_mismatch")
    );

    // 2. Exceeding maxFeeWei ceiling, nonzero ETH value, or mismatched target all fail closed!
    let over_cap = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: binding.clone(),
            intent: wrap_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: wrapper.into(),
            data_hex: "0xbf376c7a0000000000000000000000003333333333333333333333333333333333333333"
                .into(),
            value_wei: "0".into(),
            nonce: 1,
            gas_limit: 1_000_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "10000000000".into(), // 1e6 * 1e10 = 1e16 > 5e15 cap
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(over_cap.to_string().contains("tx_fee_exceeds_approval_cap"));

    let bad_target = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: binding.clone(),
            intent: wrap_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: "0x9999999999999999999999999999999999999999".into(),
            data_hex: "0xbf376c7a".into(),
            value_wei: "0".into(),
            nonce: 1,
            gas_limit: 100_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "10000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(bad_target.to_string().contains("tx_target_mismatch"));

    // 2b. Cumulative multi-tx fee ceiling: step 2 alone (3e15) <= 5e15, but prior (3e15) + step 2 (3e15) > 5e15 fails closed!
    let cumulative_over_cap = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: binding.clone(),
            intent: wrap_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: wrapper.into(),
            data_hex: "0xbf376c7a0000000000000000000000003333333333333333333333333333333333333333"
                .into(),
            value_wei: "0".into(),
            nonce: 1,
            gas_limit: 150_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(), // 3e15 wei
            prior_step_max_fee_wei: "3000000000000000".into(), // + 3e15 = 6e15 > 5e15 cap
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(
        cumulative_over_cap
            .to_string()
            .contains("tx_fee_exceeds_approval_cap")
    );

    // 3. EIP-712 UserDecrypt signing enforces live posture & bounded 1..=30 day window.
    let decrypt_sig = sign_zama_user_decrypt_eip712(
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaUserDecryptSignRequest {
            network: ZamaNetwork::Sepolia,
            private_key_hex: Zeroizing::new(test_pk.into()),
            verifying_contract: wrapper.into(),
            public_key_hex: format!("0x{}", "ab".repeat(32)),
            contract_addresses: vec![wrapper.into()],
            start_timestamp: 1_734_000_000,
            duration_days: 1,
        },
    )
    .unwrap();
    assert_eq!(decrypt_sig.signature.len(), 132);
    assert_eq!(decrypt_sig.digest.len(), 66);
    assert!(
        sign_zama_user_decrypt_eip712(
            SecurityProfile::AnonCloud,
            false,
            true,
            tor,
            false,
            ZamaUserDecryptSignRequest {
                network: ZamaNetwork::Sepolia,
                private_key_hex: Zeroizing::new(test_pk.into()),
                verifying_contract: wrapper.into(),
                public_key_hex: format!("0x{}", "ab".repeat(32)),
                contract_addresses: vec![wrapper.into()],
                start_timestamp: 1_734_000_000,
                duration_days: 1,
            },
        )
        .is_err()
    );
    assert!(
        sign_zama_user_decrypt_eip712(
            SecurityProfile::PrivateCloud,
            false,
            true,
            tor,
            false,
            ZamaUserDecryptSignRequest {
                network: ZamaNetwork::Sepolia,
                private_key_hex: Zeroizing::new(test_pk.into()),
                verifying_contract: wrapper.into(),
                public_key_hex: format!("0x{}", "ab".repeat(32)),
                contract_addresses: vec![wrapper.into()],
                start_timestamp: 1_734_000_000,
                duration_days: 31,
            },
        )
        .is_err()
    );

    // 4. Receipt reconciliation advances Submitted -> Confirming -> Complete and fails closed on hash mismatch.
    let exec = execute_verified_zama_action(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaExecuteRequest {
            binding,
            intent: wrap_intent,
            asset_symbol: "cUSDC".into(),
            underlying_token: Some(SEPOLIA_USDC_ADDRESS.into()),
            unwrap_request_id: None,
            burnt_amount_handle: None,
            existing_op_id: None,
            source_proposal_id: None,
            broadcast_tx_hash: approve_signed.tx_hash.clone(),
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap();
    let confirming = reconcile_zama_operation_receipt(
        dir.path(),
        &exec.operation.op_id,
        &approve_signed.tx_hash,
        None,
        None,
        now,
    )
    .unwrap();
    assert_eq!(confirming.phase, ZamaOperationPhase::Confirming);
    assert!(
        reconcile_zama_operation_receipt(
            dir.path(),
            &exec.operation.op_id,
            &format!("0x{}", "99".repeat(32)),
            Some(true),
            Some(123),
            now,
        )
        .is_err()
    );
    let completed = reconcile_zama_operation_receipt(
        dir.path(),
        &exec.operation.op_id,
        &approve_signed.tx_hash,
        Some(true),
        Some(7_123_456),
        now,
    )
    .unwrap();
    assert_eq!(completed.phase, ZamaOperationPhase::Complete);
    assert!(!completed.needs_reconcile_on_reopen);

    // 5. Terminal Complete phase is immutable: late None / Some(false) polls NEVER regress it!
    let late_none = reconcile_zama_operation_receipt(
        dir.path(),
        &exec.operation.op_id,
        &approve_signed.tx_hash,
        None,
        None,
        now,
    )
    .unwrap();
    assert_eq!(late_none.phase, ZamaOperationPhase::Complete);
    assert!(!late_none.needs_reconcile_on_reopen);
    let late_fail = reconcile_zama_operation_receipt(
        dir.path(),
        &exec.operation.op_id,
        &approve_signed.tx_hash,
        Some(false),
        Some(7_123_457),
        now,
    )
    .unwrap();
    assert_eq!(late_fail.phase, ZamaOperationPhase::Complete);
    assert!(late_fail.error_message.is_none());

    // 6. Stale step-1 polls NEVER regress a two-step ConvertToPublic op in WaitingForFinalization / ReadyToFinish!
    let unwrap_hash = format!("0x{}", "77".repeat(32));
    let unwrap_rec = record_zama_operation(
        dir.path(),
        ZamaOperationRecord {
            op_id: "zop_unwrap_guard".into(),
            network: ZamaNetwork::Sepolia,
            kind: ZamaOperationKind::ConvertToPublic,
            phase: ZamaOperationPhase::WaitingForFinalization,
            asset_symbol: "cUSDC".into(),
            wrapper_address: wrapper.into(),
            underlying_token: Some(SEPOLIA_USDC_ADDRESS.into()),
            recipient: Some(recipient.into()),
            public_transition_amount_atomic: Some("25000000".into()),
            tx_hash: Some(unwrap_hash.clone()),
            unwrap_request_id: Some("unwrap_guard_1".into()),
            burnt_amount_handle: Some(format!("0x{}", "88".repeat(32))),
            finalize_tx_hash: None,
            approval_binding_digest: None,
            needs_reconcile_on_reopen: true,
            note: None,
            error_message: None,
            created_at: now.to_rfc3339(),
            updated_at: now.to_rfc3339(),
        },
    )
    .unwrap();
    let stale_wait_false = reconcile_zama_operation_receipt(
        dir.path(),
        &unwrap_rec.op_id,
        &unwrap_hash,
        Some(false),
        Some(7_123_500),
        now,
    )
    .unwrap();
    assert_eq!(
        stale_wait_false.phase,
        ZamaOperationPhase::WaitingForFinalization
    );

    let ready_op = advance_unwrap_to_ready_to_finish(
        dir.path(),
        &unwrap_rec.op_id,
        &format!("0x{}", "88".repeat(32)),
        now,
    )
    .unwrap();
    assert_eq!(ready_op.phase, ZamaOperationPhase::ReadyToFinish);
    let stale_ready_true = reconcile_zama_operation_receipt(
        dir.path(),
        &unwrap_rec.op_id,
        &unwrap_hash,
        Some(true),
        Some(7_123_501),
        now,
    )
    .unwrap();
    assert_eq!(stale_ready_true.phase, ZamaOperationPhase::ReadyToFinish);
}

#[test]
fn zama_phase3_acl_signer_and_batch_proposals_enforce_invariants() {
    let dir = tempdir().unwrap();
    let home = tempdir().unwrap();
    let now = Utc::now();
    let wrapper = "0x2222222222222222222222222222222222222222";
    let delegate = "0x6666666666666666666666666666666666666666";
    let tor = Some("socks5h://127.0.0.1:9050");
    let principal = Uuid::new_v4();
    let test_pk = "0x0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    let dep = reviewed_zama_deployment(ZamaNetwork::Sepolia);
    assert_eq!(
        dep.acl_contract_address.as_deref(),
        Some(SEPOLIA_ACL_CONTRACT_ADDRESS)
    );

    let _epoch = sync_live_policy(dir.path(), false);
    persist_verified_wrapper(
        dir.path(),
        ZamaNetwork::Sepolia,
        SEPOLIA_USDC_ADDRESS,
        true,
        Some(wrapper),
        None,
        now,
    )
    .unwrap();

    // 1. GrantDecryption targets SEPOLIA_ACL_CONTRACT_ADDRESS with exact 100-byte calldata.
    let grant_intent = ZamaApprovalIntent {
        network: ZamaNetwork::Sepolia,
        kind: ZamaOperationKind::GrantDecryption,
        stage: ApprovalStage::Execute,
        wrapper_address: wrapper.into(),
        recipient_or_target: delegate.into(),
        plaintext_amount_atomic: "0".into(),
        max_fee_wei: "5000000000000000".into(),
        max_cost_micro_usd: 0,
        currency: "CUSDC".into(),
        prepared_tx_digest:
            "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
    };
    let grant_binding = prepare_zama_approval_review(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        &grant_intent,
        None,
        principal,
        "mac-touchid",
        300,
        now,
    )
    .unwrap();
    let future_exp = (now + Duration::days(7)).timestamp() as u64;
    let valid_acl_grant = format!(
        "0x04f61a95{:0>64}{:0>64}{:064x}",
        &delegate[2..],
        &wrapper[2..],
        future_exp
    );
    let signed_acl = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: grant_binding.clone(),
            intent: grant_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: SEPOLIA_ACL_CONTRACT_ADDRESS.into(),
            data_hex: valid_acl_grant.clone(),
            value_wei: "0".into(),
            nonce: 10,
            gas_limit: 120_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap();
    assert!(signed_acl.signed_raw_tx_hex.starts_with("0x02"));

    // 1b. Non-ACL target or past expiry fails closed!
    let wrong_target = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: grant_binding.clone(),
            intent: grant_intent.clone(),
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: wrapper.into(),
            data_hex: valid_acl_grant,
            value_wei: "0".into(),
            nonce: 10,
            gas_limit: 120_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(wrong_target.to_string().contains("tx_target_mismatch"));

    let past_acl_grant = format!(
        "0x04f61a95{:0>64}{:0>64}{:064x}",
        &delegate[2..],
        &wrapper[2..],
        1_000u64
    );
    let past_err = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: grant_binding,
            intent: grant_intent,
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: SEPOLIA_ACL_CONTRACT_ADDRESS.into(),
            data_hex: past_acl_grant,
            value_wei: "0".into(),
            nonce: 10,
            gas_limit: 120_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(past_err.to_string().contains("expiration_in_the_past"));

    // 1c. RevokeOperator refuses substituted selector or nonzero expiry!
    let revoke_op_intent = ZamaApprovalIntent {
        network: ZamaNetwork::Sepolia,
        kind: ZamaOperationKind::RevokeOperator,
        stage: ApprovalStage::Execute,
        wrapper_address: wrapper.into(),
        recipient_or_target: delegate.into(),
        plaintext_amount_atomic: "0".into(),
        max_fee_wei: "5000000000000000".into(),
        max_cost_micro_usd: 0,
        currency: "CUSDC".into(),
        prepared_tx_digest:
            "sha256:abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".into(),
    };
    let revoke_op_binding = prepare_zama_approval_review(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        &revoke_op_intent,
        None,
        principal,
        "mac-touchid",
        300,
        now,
    )
    .unwrap();
    let bad_revoke_data = format!("0xd4febb96{:0>64}{:064x}", &delegate[2..], future_exp);
    let revoke_err = sign_zama_eip1559_tx(
        dir.path(),
        SecurityProfile::PrivateCloud,
        false,
        true,
        tor,
        false,
        ZamaSignEip1559Request {
            binding: revoke_op_binding,
            intent: revoke_op_intent,
            source_proposal_id: None,
            private_key_hex: Zeroizing::new(test_pk.into()),
            to: wrapper.into(),
            data_hex: bad_revoke_data,
            value_wei: "0".into(),
            nonce: 11,
            gas_limit: 100_000,
            max_priority_fee_per_gas_wei: "1000000000".into(),
            max_fee_per_gas_wei: "20000000000".into(),
            prior_step_max_fee_wei: "0".into(),
            allowed_approve_token: None,
            actual_cost_micro_usd: 0,
        },
        now,
    )
    .unwrap_err();
    assert!(
        revoke_err
            .to_string()
            .contains("revoke_operator_nonzero_expiry")
    );

    // 2. Batch contractor payment proposals via cloak_zama_propose_payment + atomic batch dismiss.
    let local_ctx = DomainMcpCallContext {
        caller_label: Some("Payroll Agent".into()),
        is_remote: false,
        security_profile: Some(SecurityProfile::PrivateCloud),
        offline_session_enforced: false,
        tor_socks_port: Some(9050),
        tor_socks_unix_path: None,
        private_corpus: Vec::new(),
    };
    let batch_res = dispatch_domain_mcp_tool_sync(
        dir.path(),
        home.path(),
        "cloak_zama_propose_payment",
        &json!({
            "assetSymbol": "cUSDC",
            "wrapperAddress": wrapper,
            "maxFeeWei": "5000000000000000",
            "batchLabel": "April Contractor Payouts",
            "payments": [
                { "recipient": "0x3333333333333333333333333333333333333333", "amountAtomic": "40000000", "rationale": "Alice invoice #1" },
                { "recipient": "0x4444444444444444444444444444444444444444", "amountAtomic": "25000000", "rationale": "Bob invoice #2" }
            ]
        }),
        &local_ctx,
    )
    .unwrap();
    assert_eq!(batch_res["count"], 2);
    assert_eq!(batch_res["signedOrBroadcast"], false);
    assert_eq!(batch_res["individualSigningRequired"], true);
    let batch_id = batch_res["batchId"].as_str().unwrap();
    assert!(batch_id.starts_with("zbatch_"));

    let activity = dispatch_domain_mcp_tool_sync(
        dir.path(),
        home.path(),
        "cloak_zama_list_activity",
        &json!({}),
        &local_ctx,
    )
    .unwrap();
    assert_eq!(activity["pendingProposals"].as_array().unwrap().len(), 2);
    assert_eq!(activity["pendingProposals"][0]["batchId"], batch_id);

    // Mixed single + batch fails closed!
    assert_eq!(
        dispatch_domain_mcp_tool_sync(
            dir.path(),
            home.path(),
            "cloak_zama_propose_payment",
            &json!({
                "assetSymbol": "cUSDC",
                "wrapperAddress": wrapper,
                "recipient": delegate,
                "amountAtomic": "100",
                "maxFeeWei": "5000000000000000",
                "payments": [{ "recipient": delegate, "amountAtomic": "100" }]
            }),
            &local_ctx,
        )
        .unwrap_err()
        .1,
        "invalid_params"
    );

    assert_eq!(
        dismiss_zama_proposal_batch(dir.path(), batch_id).unwrap(),
        2
    );
    assert_eq!(
        dismiss_zama_proposal_batch(dir.path(), batch_id).unwrap(),
        0
    );
}
