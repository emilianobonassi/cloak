//! Milestone B Shared Financial Query Conformance & MCP Boundary Tests.
//!
//! Verifies:
//! 1. All canonical scenarios in `reference/fixtures/financial-query-fixtures.v1.json` produce
//!    identical facts across direct Rust evaluation and local MCP dispatch (`cloak_funds_overview`,
//!    `cloak_funds_explain_balance`).
//! 2. Remote MCP Bridge leases are hard-blocked (`403 remote_mcp_tool_forbidden`) and cannot
//!    register `cloak_funds_*` tools even if requested in `domain_grants`.
//! 3. Live local journal ingestion (`collect_local_journal_financial_input`) reads persisted
//!    `ArcBridgeJournal` & `BridgeTransferJournal` read-only and surfaces corrupt journals as
//!    `ReconciliationRequired` rather than `$0`.

use std::collections::BTreeMap;
use std::fs;

use chrono::{DateTime, Utc};
use cloak_core::{
    ArcBridgeJournal, BridgeAsset, BridgeTransferJournal, BridgeTransferRecord, DomainGrant,
    DomainMcpCallContext, ExplainBalanceRequest, FinancialQueryInput, FreshnessState,
    PendingCctpBurn, RemoteMcpLeaseOptions, SecurityProfile, all_domain_mcp_tool_definitions,
    build_financial_overview, collect_local_journal_financial_input, create_remote_mcp_lease,
    dispatch_domain_mcp_tool_sync, domain_mcp_registry, explain_balance, is_remote_mcp_safe_tool,
    validate_remote_mcp_token,
};
use serde_json::{Value, json};

const SHARED_FIXTURES: &str =
    include_str!("../../../../reference/fixtures/financial-query-fixtures.v1.json");

#[test]
fn shared_financial_query_fixtures_match_direct_and_local_mcp_identically() {
    let doc: Value = serde_json::from_str(SHARED_FIXTURES).expect("valid fixtures JSON");
    let now = DateTime::parse_from_rfc3339(doc["nowRfc3339"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    let scenarios = doc["scenarios"].as_array().expect("scenarios array");
    assert_eq!(scenarios.len(), 4);

    let tmp = tempfile::tempdir().unwrap();
    for sc in scenarios {
        let name = sc["name"].as_str().unwrap();
        let input: FinancialQueryInput = serde_json::from_value(sc["input"].clone()).unwrap();
        let explain_req: ExplainBalanceRequest =
            serde_json::from_value(sc["explainRequest"].clone()).unwrap();
        let exp = &sc["expected"];

        let snap = build_financial_overview(&input, now);
        let explanation = explain_balance(&snap, &explain_req);

        let snap_val = serde_json::to_value(&snap).unwrap();
        assert_eq!(snap_val["overallFreshness"], exp["overallFreshness"], "freshness mismatch on {name}");
        assert_eq!(snap.has_uncertain_or_missing_sources, exp["hasUncertainOrMissingSources"].as_bool().unwrap(), "uncertain flag mismatch on {name}");
        assert_eq!(snap.usd_totals.available_micro_usd, exp["availableMicroUsd"].as_u64().unwrap(), "available mismatch on {name}");
        assert_eq!(snap.usd_totals.reserved_micro_usd, exp["reservedMicroUsd"].as_u64().unwrap(), "reserved mismatch on {name}");
        assert_eq!(snap.usd_totals.channel_locked_micro_usd, exp["channelLockedMicroUsd"].as_u64().unwrap(), "channelLocked mismatch on {name}");
        assert_eq!(snap.usd_totals.awaiting_settlement_micro_usd, exp["awaitingSettlementMicroUsd"].as_u64().unwrap(), "awaitingSettlement mismatch on {name}");
        assert_eq!(snap.usd_totals.shielded_pending_conditions_micro_usd, exp["shieldedPendingConditionsMicroUsd"].as_u64().unwrap(), "shieldedPending mismatch on {name}");
        assert_eq!(snap.usd_totals.refundable_after_delay_micro_usd, exp["refundableAfterDelayMicroUsd"].as_u64().unwrap(), "refundable mismatch on {name}");
        assert_eq!(snap.usd_totals.provider_credit_micro_usd, exp["providerCreditMicroUsd"].as_u64().unwrap(), "providerCredit mismatch on {name}");
        assert_eq!(snap.usd_totals.estimated_stale_micro_usd, exp["estimatedStaleMicroUsd"].as_u64().unwrap(), "estimatedStale mismatch on {name}");
        assert_eq!(snap.usd_totals.total_spendable_now_micro_usd, exp["totalSpendableNowMicroUsd"].as_u64().unwrap(), "totalSpendableNow mismatch on {name}");
        assert_eq!(explanation.can_fund_now, exp["explainCanFundNow"].as_bool().unwrap(), "canFundNow mismatch on {name}");
        assert_eq!(explanation.spendable_now_micro_usd, exp["explainSpendableMicroUsd"].as_u64().unwrap(), "explainSpendable mismatch on {name}");

        // Verify permitted local MCP returns byte-for-byte identical canonical JSON facts!
        let local_ctx = DomainMcpCallContext {
            caller_label: Some("Local Permitted Agent".into()),
            is_remote: false,
            security_profile: Some(input.security_profile),
            offline_session_enforced: input.offline_session_enforced,
            tor_socks_port: None,
            tor_socks_unix_path: None,
            private_corpus: Vec::new(),
        };
        let mcp_overview = dispatch_domain_mcp_tool_sync(
            tmp.path(),
            tmp.path(),
            "cloak_funds_overview",
            &json!({ "input": sc["input"], "nowRfc3339": doc["nowRfc3339"] }),
            &local_ctx,
        )
        .unwrap();
        assert_eq!(mcp_overview, snap_val, "local MCP overview diverged from Rust core on {name}");

        let mut explain_args = sc["explainRequest"].clone();
        explain_args.as_object_mut().unwrap().insert("input".into(), sc["input"].clone());
        explain_args.as_object_mut().unwrap().insert("nowRfc3339".into(), doc["nowRfc3339"].clone());
        let mcp_explain = dispatch_domain_mcp_tool_sync(
            tmp.path(),
            tmp.path(),
            "cloak_funds_explain_balance",
            &explain_args,
            &local_ctx,
        )
        .unwrap();
        assert_eq!(
            mcp_explain,
            serde_json::to_value(&explanation).unwrap(),
            "local MCP explain diverged from Rust core on {name}"
        );
    }
}

#[test]
fn financial_query_mcp_tools_are_hard_blocked_on_remote_mcp_bridge_leases() {
    assert!(domain_mcp_registry().iter().any(|d| d.domain_id == "financial_query" && !d.remote_safe));
    let defs = all_domain_mcp_tool_definitions();
    for tool in ["cloak_funds_overview", "cloak_funds_explain_balance"] {
        assert!(defs.iter().any(|d| d["name"].as_str() == Some(tool)), "missing tool def {tool}");
        assert!(!is_remote_mcp_safe_tool(tool), "{tool} must NEVER be remote-safe");
    }

    let tmp = tempfile::tempdir().unwrap();
    // Requesting ONLY `financial_query` fails closed at lease creation (zero remote-safe tools).
    let mut only_fin = BTreeMap::new();
    only_fin.insert("financial_query".into(), DomainGrant { read: true, propose: true });
    assert!(
        create_remote_mcp_lease(
            tmp.path(),
            8742,
            &RemoteMcpLeaseOptions {
                label: "Financial-Only Probe".into(),
                allow_context_read: false,
                domain_grants: only_fin,
                ..Default::default()
            },
            SecurityProfile::PrivateCloud,
            false,
        )
        .is_err()
    );

    // Even when paired with a remote-safe domain (`science`), `financial_query` tools are NEVER granted.
    let mut grants = BTreeMap::new();
    grants.insert("science".into(), DomainGrant { read: true, propose: false });
    grants.insert("financial_query".into(), DomainGrant { read: true, propose: true });
    let created = create_remote_mcp_lease(
        tmp.path(),
        8742,
        &RemoteMcpLeaseOptions {
            label: "Remote Financial Probe".into(),
            allow_context_read: false,
            domain_grants: grants,
            ..Default::default()
        },
        SecurityProfile::PrivateCloud,
        false,
    )
    .unwrap();
    let valid = validate_remote_mcp_token(tmp.path(), &created.one_time_token, SecurityProfile::PrivateCloud, false).unwrap();
    assert!(!valid.allowed_tools.iter().any(|t| t.starts_with("cloak_funds_")));

    // Direct remote dispatch MUST fail closed with 403 remote_mcp_tool_forbidden.
    let remote_ctx = DomainMcpCallContext {
        caller_label: Some("Remote Agent".into()),
        is_remote: true,
        security_profile: Some(SecurityProfile::PrivateCloud),
        offline_session_enforced: false,
        tor_socks_port: None,
        tor_socks_unix_path: None,
        private_corpus: Vec::new(),
    };
    for tool in ["cloak_funds_overview", "cloak_funds_explain_balance"] {
        let err = dispatch_domain_mcp_tool_sync(tmp.path(), tmp.path(), tool, &json!({}), &remote_ctx).unwrap_err();
        assert_eq!(err.0, 403);
        assert_eq!(err.1, "remote_mcp_tool_forbidden");
    }
}

#[test]
fn local_journal_collector_reads_real_bridge_journals_and_flags_corruption_not_zero() {
    let tmp = tempfile::tempdir().unwrap();
    let now = Utc::now();

    let mut arc = ArcBridgeJournal::in_data_dir(tmp.path());
    arc.record_cctp_burn(PendingCctpBurn {
        burn_tx_hash: format!("0x{}", "cc".repeat(32)),
        recipient: "0x1111111111111111111111111111111111111111".into(),
        amount_micro_units: 7_500_000,
        created_at: now,
    })
    .unwrap();

    let mut relay = BridgeTransferJournal::in_data_dir(tmp.path());
    relay
        .record(BridgeTransferRecord {
            request_id: "relay-live-1".into(),
            origin: BridgeAsset::BaseUsdc,
            destination: BridgeAsset::ArcUsdc,
            amount_in_formatted: "4.00".into(),
            amount_in_symbol: "USDC".into(),
            amount_out_formatted: "3.95".into(),
            amount_out_symbol: "USDC".into(),
            recipient: "0x1111111111111111111111111111111111111111".into(),
            deposit_address: None,
            origin_tx_hash: Some(format!("0x{}", "dd".repeat(32))),
            destination_tx_hash: None,
            status: "pending".into(),
            created_at: now,
            updated_at: now,
            gasless_permit: false,
        })
        .unwrap();

    let input = collect_local_journal_financial_input(tmp.path(), SecurityProfile::PrivateCloud, false, 3, 1);
    let snap = build_financial_overview(&input, now);
    assert_eq!(snap.overall_freshness, FreshnessState::Current);
    // $7.50 CCTP + $3.95 Relay (18-dec Arc USDC converted cleanly to exact micro-USD) = $11.45 awaiting settlement!
    assert_eq!(snap.usd_totals.awaiting_settlement_micro_usd, 11_450_000);
    assert_eq!(snap.usd_totals.total_spendable_now_micro_usd, 0);

    // Corrupting the Arc bridge journal MUST surface ReconciliationRequired, NEVER silent $0.
    fs::write(tmp.path().join("wallet").join("arc-bridge-journal.json"), b"{corrupt-json").unwrap();
    let corrupt_input = collect_local_journal_financial_input(tmp.path(), SecurityProfile::PrivateCloud, false, 3, 1);
    let corrupt_snap = build_financial_overview(&corrupt_input, now);
    assert_eq!(corrupt_snap.overall_freshness, FreshnessState::ReconciliationRequired);
    assert!(corrupt_snap.attention_items.iter().any(|i| i.code == "bridge_reconciliation_required"));
}
