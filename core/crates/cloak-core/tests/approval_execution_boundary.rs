//! Milestone A Execution-Boundary Acceptance Tests for `ApprovalBindingV3`.
//!
//! Proves all five execution-boundary acceptance criteria against durable disk-backed state:
//! 1. Changed policy (`policyEpoch` / `postureHash` drift)
//! 2. Expired approval (`expiresAtRfc3339`)
//! 3. Changed destination, arguments digest, stage, cost, or currency
//! 4. Restart after approval (fresh store/ledger instances reopened from disk; single-use replay blocked)
//! 5. Queued action executing later (revalidated against live `PolicyEpochStore` & staged bytes at actual execution time)

use std::fs;

use chrono::{Duration, Utc};
use cloak_core::{
    ApprovalBindingLedger, ApprovalBindingState, ApprovalExecutionEffect, ApprovalStage,
    PolicyDimensions, PolicyEpochStore, Principal, PrincipalKind, ProjectContextPack,
    ProjectContextPackStore, SecurityProfile, build_approval_binding_v3,
};
use uuid::Uuid;

fn owner_principal() -> Principal {
    Principal {
        principal_id: Uuid::nil(),
        kind: PrincipalKind::Owner,
        label: "mac-local-touchid".into(),
        parent_principal_id: None,
        harness_id: None,
    }
}

fn local_agent() -> Principal {
    Principal {
        principal_id: Uuid::new_v4(),
        kind: PrincipalKind::LocalApp,
        label: "Claude Code".into(),
        parent_principal_id: None,
        harness_id: Some("claude-code".into()),
    }
}

fn sample_effect() -> ApprovalExecutionEffect {
    ApprovalExecutionEffect {
        operation_kind: "siwa.action.regents_check_in".into(),
        stage: ApprovalStage::ClaimOrFund,
        destination: "eip155:8453/contract:0x1111111111111111111111111111111111111111".into(),
        artifact_or_args_sha256:
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
        actual_cost_micro_usd: 1_500_000,
        currency: "USDC".into(),
    }
}

#[test]
fn criterion_1_changed_policy_fails_closed_at_execution_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = Utc::now();
    let policy_v1 = PolicyEpochStore::open(dir.path())
        .observe(
            PolicyDimensions {
                security_profile: SecurityProfile::PrivateCloud,
                offline_session_enforced: false,
                ..Default::default()
            },
            t0,
        )
        .unwrap();
    let effect = sample_effect();
    let approval_id = Uuid::new_v4();
    let binding = build_approval_binding_v3(
        approval_id,
        &effect,
        &policy_v1,
        t0 + Duration::minutes(10),
        "nonce-policy-1",
        Uuid::nil(),
        "mac-touchid",
    );
    let ledger = ApprovalBindingLedger::open(dir.path());
    ledger.record_approved_binding(binding, &policy_v1, t0).unwrap();

    // User flips to LocalOnly -> PolicyEpoch advances from 1 to 2.
    let policy_v2 = PolicyEpochStore::open(dir.path())
        .observe(
            PolicyDimensions {
                security_profile: SecurityProfile::LocalOnly,
                offline_session_enforced: true,
                ..Default::default()
            },
            t0 + Duration::seconds(5),
        )
        .unwrap();
    assert_eq!(policy_v2.policy_epoch, 2);

    // Executing with the old stale PolicySnapshot MUST fail closed against persisted PolicyEpochStore.
    let stale_err = ledger
        .revalidate_and_consume_for_execution(approval_id, &policy_v1, &effect, None, t0 + Duration::seconds(6))
        .unwrap_err();
    assert_eq!(stale_err.code(), "policy_epoch_drift");

    // Executing with the new live PolicySnapshot MUST also fail closed because the approval was permanently invalidated.
    let new_err = ledger
        .revalidate_and_consume_for_execution(approval_id, &policy_v2, &effect, None, t0 + Duration::seconds(7))
        .unwrap_err();
    assert_eq!(new_err.code(), "approval_rejected_stale");
    assert_eq!(
        ledger.inspect(approval_id).unwrap().unwrap().state,
        ApprovalBindingState::RejectedStale
    );
}

#[test]
fn criterion_2_expired_approval_fails_closed_at_execution_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = Utc::now();
    let policy = PolicyEpochStore::open(dir.path())
        .observe(PolicyDimensions::default(), t0)
        .unwrap();
    let effect = sample_effect();
    let approval_id = Uuid::new_v4();
    let binding = build_approval_binding_v3(
        approval_id,
        &effect,
        &policy,
        t0 + Duration::seconds(30),
        "nonce-expiry-1",
        Uuid::nil(),
        "windows-hello",
    );
    let ledger = ApprovalBindingLedger::open(dir.path());
    ledger.record_approved_binding(binding, &policy, t0).unwrap();

    // Execution at exact expiry boundary (>= expires_at) MUST fail closed.
    let err = ledger
        .revalidate_and_consume_for_execution(approval_id, &policy, &effect, None, t0 + Duration::seconds(30))
        .unwrap_err();
    assert_eq!(err.code(), "approval_expired");
    let stored = ledger.inspect(approval_id).unwrap().unwrap();
    assert_eq!(stored.state, ApprovalBindingState::RejectedStale);
    assert_eq!(stored.last_rejection_code.as_deref(), Some("approval_expired"));
}

#[test]
fn criterion_3_changed_destination_arguments_stage_cost_or_currency_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = Utc::now();
    let policy = PolicyEpochStore::open(dir.path())
        .observe(PolicyDimensions::default(), t0)
        .unwrap();
    let effect = sample_effect();
    let approval_id = Uuid::new_v4();
    let binding = build_approval_binding_v3(
        approval_id,
        &effect,
        &policy,
        t0 + Duration::minutes(10),
        "nonce-effect-1",
        Uuid::nil(),
        "linux-polkit",
    );
    let ledger = ApprovalBindingLedger::open(dir.path());
    ledger.record_approved_binding(binding, &policy, t0).unwrap();

    // 1. Changed destination
    let mut bad_dest = effect.clone();
    bad_dest.destination = "eip155:8453/contract:0x2222222222222222222222222222222222222222".into();
    assert_eq!(
        ledger.revalidate_and_consume_for_execution(approval_id, &policy, &bad_dest, None, t0 + Duration::seconds(1)).unwrap_err().code(),
        "approval_destination_mismatch"
    );

    // 2. Changed arguments / artifact digest
    let mut bad_args = effect.clone();
    bad_args.artifact_or_args_sha256 =
        "sha256:0000000000000000000000000000000000000000000000000000000000000000".into();
    assert_eq!(
        ledger.revalidate_and_consume_for_execution(approval_id, &policy, &bad_args, None, t0 + Duration::seconds(2)).unwrap_err().code(),
        "artifact_digest_mismatch"
    );

    // 3. Stage escalation (ClaimOrFund -> FinalPublish)
    let mut bad_stage = effect.clone();
    bad_stage.stage = ApprovalStage::FinalPublish;
    assert_eq!(
        ledger.revalidate_and_consume_for_execution(approval_id, &policy, &bad_stage, None, t0 + Duration::seconds(3)).unwrap_err().code(),
        "approval_stage_mismatch"
    );

    // 4. Cost overrun (+1 micro-USD)
    let mut bad_cost = effect.clone();
    bad_cost.actual_cost_micro_usd += 1;
    assert_eq!(
        ledger.revalidate_and_consume_for_execution(approval_id, &policy, &bad_cost, None, t0 + Duration::seconds(4)).unwrap_err().code(),
        "approval_cost_exceeded"
    );

    // 5. Currency swap
    let mut bad_ccy = effect.clone();
    bad_ccy.currency = "ETH".into();
    assert_eq!(
        ledger.revalidate_and_consume_for_execution(approval_id, &policy, &bad_ccy, None, t0 + Duration::seconds(5)).unwrap_err().code(),
        "approval_currency_mismatch"
    );

    // None of the rejected probes consumed the binding; exact approved effect still executes cleanly once.
    let proof = ledger
        .revalidate_and_consume_for_execution(approval_id, &policy, &effect, Some("rcpt-exact-1".into()), t0 + Duration::seconds(6))
        .unwrap();
    assert_eq!(proof.approval_id, approval_id);
    assert_eq!(proof.execution_receipt_id.as_deref(), Some("rcpt-exact-1"));
}

#[test]
fn criterion_4_restart_after_approval_persists_revalidates_and_blocks_replay() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = Utc::now();
    let policy = PolicyEpochStore::open(dir.path())
        .observe(PolicyDimensions::default(), t0)
        .unwrap();
    let effect = sample_effect();
    let approval_id = Uuid::new_v4();

    // Process 1: approve & persist binding, then drop ledger completely (simulating app restart).
    let expected_digest = {
        let ledger1 = ApprovalBindingLedger::open(dir.path());
        let binding = build_approval_binding_v3(
            approval_id,
            &effect,
            &policy,
            t0 + Duration::minutes(5),
            "nonce-restart-1",
            Uuid::nil(),
            "mac-touchid",
        );
        let stored = ledger1.record_approved_binding(binding, &policy, t0).unwrap();
        assert_eq!(stored.state, ApprovalBindingState::ApprovedUnused);
        stored.approval_digest
    };

    // Process 2: reopen fresh ledger & policy store from disk after restart.
    let reopened_policy = PolicyEpochStore::open(dir.path()).current(t0 + Duration::seconds(15)).unwrap().unwrap();
    let ledger2 = ApprovalBindingLedger::open(dir.path());
    let proof = ledger2
        .revalidate_and_consume_for_execution(
            approval_id,
            &reopened_policy,
            &effect,
            Some("rcpt-after-restart".into()),
            t0 + Duration::seconds(15),
        )
        .unwrap();
    assert_eq!(proof.approval_digest, expected_digest);

    // Process 3: replay attempt after another restart MUST fail closed (single-use).
    let ledger3 = ApprovalBindingLedger::open(dir.path());
    let replay_err = ledger3
        .revalidate_and_consume_for_execution(
            approval_id,
            &reopened_policy,
            &effect,
            Some("rcpt-replay".into()),
            t0 + Duration::seconds(20),
        )
        .unwrap_err();
    assert_eq!(replay_err.code(), "approval_already_consumed");
}

#[test]
fn criterion_5_queued_handoff_action_revalidates_policy_ttl_and_disk_bytes_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let t0 = Utc::now();
    let policy_v1 = PolicyEpochStore::open(dir.path())
        .observe(
            PolicyDimensions {
                security_profile: SecurityProfile::LocalOnly,
                offline_session_enforced: true,
                ..Default::default()
            },
            t0,
        )
        .unwrap();

    let project_id = Uuid::new_v4();
    let project_id_drift = Uuid::new_v4();
    let owner = owner_principal();
    let agent = local_agent();

    // Create two packs so prop_ok committing does not mutate prop_drift's pack digest,
    // cleanly isolating policy_epoch_drift at queued execution time.
    let (prop_ok, prop_drift, prop_tamper) = {
        let mut store = ProjectContextPackStore::open(dir.path()).unwrap();
        for (pid, name) in [(project_id, "Milestone A Pack"), (project_id_drift, "Milestone A Drift Pack")] {
            store
                .upsert_pack(
                    ProjectContextPack {
                        project_id: pid,
                        name: name.into(),
                        pack_version: 1,
                        pack_sha256: String::new(),
                        approved_folders: Vec::new(),
                        output_folder: None,
                        private_terms: Vec::new(),
                        local_notes: String::new(),
                        allowed_providers: Vec::new(),
                        max_task_cost_micro_usd: None,
                        handoff_artifacts: Vec::new(),
                        updated_at: t0,
                    },
                    t0,
                )
                .unwrap();
        }
        let p1 = store
            .rehearse_handoff(&agent, &policy_v1, project_id, "Queued Restart OK", "# Handoff 1\nClean.", t0)
            .unwrap();
        let p2 = store
            .rehearse_handoff(&agent, &policy_v1, project_id_drift, "Queued Policy Drift", "# Handoff 2\nClean.", t0)
            .unwrap();
        let p3 = store
            .rehearse_handoff(&agent, &policy_v1, project_id, "Queued Tampered", "# Handoff 3\nClean.", t0)
            .unwrap();
        store.approve_staged_handoff_for_queued_execution(p1.proposal_id, &p1.proposal_hash, &owner, &policy_v1, t0).unwrap();
        store.approve_staged_handoff_for_queued_execution(p2.proposal_id, &p2.proposal_hash, &owner, &policy_v1, t0).unwrap();
        store.approve_staged_handoff_for_queued_execution(p3.proposal_id, &p3.proposal_hash, &owner, &policy_v1, t0).unwrap();
        (p1, p2, p3)
    };

    // Simulate restart + tampering of prop_tamper's staged draft on disk before execution.
    let tampered_path = dir
        .path()
        .join("agent-home")
        .join("staged-proposals")
        .join(format!("{}.json", prop_tamper.proposal_id));
    let tampered_raw = fs::read_to_string(&tampered_path).unwrap().replace("# Handoff 3", "# Handoff 3 TAMPERED");
    fs::write(&tampered_path, tampered_raw).unwrap();

    // Fresh store after restart: prop_tamper fails closed BEFORE writing anything.
    {
        let mut store = ProjectContextPackStore::open(dir.path()).unwrap();
        let tamper_err = store
            .execute_queued_handoff(prop_tamper.proposal_id, &policy_v1, t0 + Duration::seconds(10))
            .unwrap_err();
        assert_eq!(tamper_err.code(), "staged_draft_tampered");
    }

    // Fresh store after restart: prop_ok executes cleanly once, persists consumed binding + Ed25519 receipt.
    {
        let mut store = ProjectContextPackStore::open(dir.path()).unwrap();
        let outcome = store
            .execute_queued_handoff(prop_ok.proposal_id, &policy_v1, t0 + Duration::seconds(12))
            .unwrap();
        assert_eq!(outcome.artifact.title, "Queued Restart OK");
        assert_eq!(
            ApprovalBindingLedger::open(dir.path()).inspect(prop_ok.proposal_id).unwrap().unwrap().state,
            ApprovalBindingState::Consumed
        );
    }

    // Policy changes before prop_drift runs later in the queue -> prop_drift MUST fail closed!
    let policy_v2 = PolicyEpochStore::open(dir.path())
        .observe(
            PolicyDimensions {
                security_profile: SecurityProfile::PrivateCloud,
                offline_session_enforced: false,
                ..Default::default()
            },
            t0 + Duration::seconds(20),
        )
        .unwrap();
    {
        let mut store = ProjectContextPackStore::open(dir.path()).unwrap();
        let drift_err = store
            .execute_queued_handoff(prop_drift.proposal_id, &policy_v2, t0 + Duration::seconds(25))
            .unwrap_err();
        assert_eq!(drift_err.code(), "policy_epoch_drift");
        assert_eq!(
            ApprovalBindingLedger::open(dir.path()).inspect(prop_drift.proposal_id).unwrap().unwrap().state,
            ApprovalBindingState::RejectedStale
        );
    }
}
