#[cfg(unix)]
use std::fs;
use std::sync::Arc;

use chrono::{Duration, Utc};
use cloak_core::{
    BioAdapter, BioResearchRequest, COMPILED_SCIENCE_CONTRACTS, EvidenceState, FileVisibility,
    MOLECULE_LOCAL_CONFIDENTIAL_LABEL, MOLECULE_PRIVATE_ENCRYPTED_LABEL,
    MOLECULE_PRIVATE_UNENCRYPTED_LABEL, MoleculeEnvelope, MoleculeRole, OpenLabsProject,
    RIGHTS_INTERPRETATION_NOT_COMPUTED, RemoteMcpLeaseOptions, ScienceController, ScienceError,
    ScienceIdentityKind, ScienceMcpContext, ScienceNetworkGate, ScienceOpJournal, ScienceOpKind,
    ScienceOpPhase, ScienceOperation, ScienceOutcomeTrack, SciencePaymentBinding,
    SciencePrivacyProfile, SecurityProfile, UnverifiedProtocolEnvelope, baseline_molecule_labs,
    build_research_disclosure_preview, create_remote_mcp_lease,
    dispatch_science_mcp_tool_with_context, science_eip55_checksum,
    science_mcp_tool_definitions, validate_scientific_safety_request,
    verify_manifest_contract,
};
#[cfg(unix)]
use cloak_core::{reject_any_symlink_in_path, stage_science_payload};
use serde_json::json;
use tempfile::tempdir;
use uuid::Uuid;

struct PanicNetworkAdapter;
impl BioAdapter for PanicNetworkAdapter {
    fn fetch_openlabs(&self, _: &str) -> Result<Vec<OpenLabsProject>, ScienceError> {
        panic!("outbound fetch_openlabs MUST NOT be called in LocalOnly or Offline mode");
    }
}

#[test]
fn prd_01_local_only_and_offline_guarantee_zero_outbound_calls() {
    let dir = tempdir().unwrap();
    let mut ctrl = ScienceController::open(dir.path()).unwrap().with_adapter(Arc::new(PanicNetworkAdapter));
    assert!(!ctrl.network_gate().allowed);
    assert!(!ctrl.search_research("senolytic", 10).unwrap().is_empty());

    let req = BioResearchRequest { question: "Summarize published senolytic trials".into(), query_kind: "papers".into(), raw_capability_override: None };
    assert!(matches!(ctrl.preview_literature_research(&req), Err(ScienceError::NetworkGateBlocked(_))));

    ctrl.config.privacy_profile = SciencePrivacyProfile::ResearchNetwork;
    ctrl.sync_runtime_gate(SecurityProfile::PrivateCloud, true, Some(9050), None);
    assert!(!ctrl.network_gate().allowed);
    assert!(!ctrl.search_research("proteomics", 5).unwrap().is_empty());
}

#[test]
fn prd_02_scientific_safety_boundary_blocks_design_wetlab_and_generic_bios() {
    for safe_kind in ["papers", "patents", "clinicalTrials", "publicDatabase", "evidenceSynthesis"] {
        let ok_req = BioResearchRequest { question: "Compare published biomarker sensitivity across cohorts".into(), query_kind: safe_kind.into(), raw_capability_override: None };
        assert!(validate_scientific_safety_request(&ok_req).is_ok());
    }
    for unsafe_q in [
        "Run binder design for target X",
        "Perform de novo protein design and sequence optimization",
        "Generate a wet-lab protocol execution checklist",
        "Order DNA synthesis for viral virulence factor",
        "Evaluate gain of function pathogen design",
    ] {
        let req = BioResearchRequest { question: unsafe_q.into(), query_kind: "papers".into(), raw_capability_override: None };
        assert!(matches!(validate_scientific_safety_request(&req), Err(ScienceError::ScientificSafetyBoundaryViolation(_))), "must block: {unsafe_q}");
    }
    let override_req = BioResearchRequest { question: "Summarize papers".into(), query_kind: "papers".into(), raw_capability_override: Some("run_bios_tool".into()) };
    assert!(matches!(validate_scientific_safety_request(&override_req), Err(ScienceError::ScientificSafetyBoundaryViolation(_))));
}

#[test]
fn prd_03_04_disclosure_preview_and_separated_provenance_fields() {
    let dir = tempdir().unwrap();
    let req = BioResearchRequest {
        question: "Check published papers mentioning ProjectHelios sk-ant-api03-1234567890abcdef1234567890abcdef".into(),
        query_kind: "papers".into(),
        raw_capability_override: None,
    };
    let preview = build_research_disclosure_preview(&req, &["ProjectHelios".into()]).unwrap();
    assert!(!preview.reversible);
    assert!(preview.leak_scan.secret_count > 0);

    let ctrl = ScienceController::open(dir.path()).unwrap();
    let cached = ctrl.get_research_result("bio-res-sample-001").unwrap();
    assert_eq!(cached.author_identity, "Cloak User (Local Notebook)");
    assert_ne!(cached.peer_review_status, cached.correctness_assessment);
}

#[test]
fn prd_05_06_molecule_honest_non_zk_encryption_and_fail_closed_envelope() {
    let (v_unknown, lbl_unknown, enc_unknown) = FileVisibility::from_remote_metadata(None, false, None);
    assert_eq!(v_unknown, FileVisibility::LocalConfidential);
    assert_eq!(lbl_unknown, MOLECULE_LOCAL_CONFIDENTIAL_LABEL);
    assert!(!enc_unknown);

    let (v_unver, lbl_unver, enc_unver) = FileVisibility::from_remote_metadata(Some("private"), false, None);
    assert_eq!(v_unver, FileVisibility::LocalConfidential);
    assert_eq!(lbl_unver, MOLECULE_PRIVATE_UNENCRYPTED_LABEL);
    assert!(!enc_unver);

    let (v_ver, lbl_ver, enc_ver) = FileVisibility::from_remote_metadata(Some("private"), true, Some("molecule-v1"));
    assert_eq!(v_ver, FileVisibility::PrivateEncryptedLocally);
    assert_eq!(lbl_ver, MOLECULE_PRIVATE_ENCRYPTED_LABEL);
    assert!(enc_ver);
    assert!(!lbl_ver.to_ascii_lowercase().contains("zero-knowledge"));

    let env = UnverifiedProtocolEnvelope;
    assert!(!env.is_upstream_verified());
    assert!(matches!(env.seal_for_lab(b"data", "lab-1", &[]), Err(ScienceError::UpstreamCryptoSpecRequired(_))));

    let dir = tempdir().unwrap();
    let ctrl = ScienceController::open(dir.path()).unwrap();
    let staged = ctrl.stage_upload("mol-local-draft-lab", "bib.md", "text/markdown", None, Some(b"clean bibliography"), true, &[]).unwrap();
    assert!(matches!(
        ctrl.propose_upload("mol-local-draft-lab", &staged.stage_id, "privateEncryptedLocally"),
        Err(ScienceError::UpstreamCryptoSpecRequired(_))
    ));
}

#[test]
fn prd_07_08_identities_agent_attribution_and_legal_rights_separation() {
    let dir = tempdir().unwrap();
    let ctrl = ScienceController::open(dir.path()).unwrap();
    let snap = ctrl.snapshot().unwrap();
    assert_eq!(snap.identities.len(), 5);
    assert!(snap.identities.iter().all(|i| i.isolated && !i.agent_accessible));
    assert_eq!(snap.rights_interpretation, RIGHTS_INTERPRETATION_NOT_COMPUTED);
    assert!(!snap.computes_patent_ownership_pct);
    assert!(matches!(MoleculeRole::parse_delegable_target("owner"), Err(ScienceError::LegalNonDelegable(_))));

    let files = ctrl.list_files("mol-local-draft-lab").unwrap();
    assert!(files.iter().any(|f| f.agent_contribution_badge.as_deref().is_some_and(|b| b.contains("Agent Contribution"))));
    assert!(files.iter().all(|f| !f.is_zero_knowledge));
}

#[test]
fn prd_09_compiled_contract_manifest_eip55_and_fail_closed_writes() {
    assert_eq!(COMPILED_SCIENCE_CONTRACTS.len(), 10);
    assert_eq!(
        science_eip55_checksum("0xecdf4f05384056507485c90aeab0a83268760d6e").as_deref(),
        Some("0xECdF4f05384056507485C90aeAb0a83268760D6E")
    );
    let base_factory = verify_manifest_contract(8453, "0xECdF4f05384056507485C90aeAb0a83268760D6E", false).unwrap();
    assert_eq!(base_factory.evidence_state, EvidenceState::SourceObserved);
    assert!(matches!(verify_manifest_contract(8453, "0xECdF4f05384056507485C90aeAb0a83268760D6E", true), Err(ScienceError::UnverifiedContract(_))));
    assert!(matches!(verify_manifest_contract(8453, "0x1111111111111111111111111111111111111111", false), Err(ScienceError::UnverifiedContract(_))));
}

#[test]
fn prd_10_11_12_exact_hash_approval_payment_binding_and_crash_recovery() {
    let dir = tempdir().unwrap();
    let mut journal = ScienceOpJournal::open(dir.path()).unwrap();
    let mut op = ScienceOperation::new_prepared(
        ScienceOpKind::MoleculeStageUpload, SciencePrivacyProfile::Publish, ScienceIdentityKind::CloakUser,
        "idem-1".into(), "deadbeef".into(), "Upload draft".into(), "Stage".into(), None,
    );
    journal.upsert(op.clone()).unwrap();

    assert!(matches!(journal.approve_op(op.op_id, "deadbeef", true, true), Err(ScienceError::ApprovalRequired(_))));
    assert!(matches!(journal.approve_op(op.op_id, "wronghash", true, false), Err(ScienceError::ApprovalRequired(_))));
    assert_eq!(journal.approve_op(op.op_id, "deadbeef", true, false).unwrap().phase, ScienceOpPhase::Approved);

    let legal_op = ScienceOperation::new_prepared(
        ScienceOpKind::MoleculeRoleChange, SciencePrivacyProfile::Legal, ScienceIdentityKind::CloakUser,
        "idem-legal".into(), "cafe".into(), "Legal".into(), "Browser".into(), None,
    );
    journal.upsert(legal_op.clone()).unwrap();
    assert!(matches!(journal.approve_op(legal_op.op_id, "cafe", true, false), Err(ScienceError::LegalNonDelegable(_))));

    let now = Utc::now();
    let binding = SciencePaymentBinding {
        protocol: "x402".into(), chain_id: 8453, asset: "USDC".into(), atomic_amount: "500000".into(),
        payee: "0xb016Eb733479874b67c6BeC2470e86a64b33AD76".into(), request_digest: "abc123".into(),
        max_cost_micro_usd: 500_000, expires_at: now + Duration::minutes(10),
    };
    assert!(binding.verify_against_challenge("x402", 8453, "USDC", "500000", "0xb016Eb733479874b67c6BeC2470e86a64b33AD76", "abc123", now).is_ok());
    assert!(matches!(binding.verify_against_challenge("x402", 8453, "USDC", "999999", "0xb016Eb733479874b67c6BeC2470e86a64b33AD76", "abc123", now), Err(ScienceError::PaymentBindingMismatch(_))));

    op.phase = ScienceOpPhase::PaymentSigned;
    op.payment_binding = Some(binding);
    op.spend_reservation_id = Some(Uuid::new_v4());
    journal.upsert(op.clone()).unwrap();
    drop(journal);

    let mut reopened = ScienceOpJournal::open(dir.path()).unwrap();
    let recovered = reopened.get(op.op_id).unwrap();
    assert_eq!(recovered.phase, ScienceOpPhase::Reconciling);
    assert_eq!(recovered.payment_outcome, ScienceOutcomeTrack::Uncertain);

    let resolved = reopened.reconcile_op(op.op_id, Some(true), Some("0xtxhash".into()), true, None).unwrap();
    assert_eq!(resolved.phase, ScienceOpPhase::Completed);
}

#[cfg(unix)]
#[test]
fn prd_13_watchdog_caveat_1_full_ancestor_symlink_and_remote_path_block() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let real_dir = dir.path().join("real");
    fs::create_dir_all(&real_dir).unwrap();
    let real_file = real_dir.join("paper.md");
    fs::write(&real_file, "Clean open-access study").unwrap();

    let link_dir = dir.path().join("link_dir");
    symlink(&real_dir, &link_dir).unwrap();
    assert!(matches!(reject_any_symlink_in_path(&link_dir.join("paper.md")), Err(ScienceError::UnsafePath(_))));

    let leaf_link = dir.path().join("leaf_link.md");
    symlink(&real_file, &leaf_link).unwrap();
    assert!(matches!(reject_any_symlink_in_path(&leaf_link), Err(ScienceError::UnsafePath(_))));
    assert!(matches!(reject_any_symlink_in_path(&real_dir.join("..").join("real").join("paper.md")), Err(ScienceError::UnsafePath(_))));

    assert!(matches!(
        stage_science_payload(dir.path(), "Molecule Lab", SciencePrivacyProfile::Publish, Some(&real_file), None, "paper.md", "text/markdown", true, &[], &[], false),
        Err(ScienceError::RemoteHostPathForbidden(_))
    ));
    assert!(stage_science_payload(dir.path(), "Molecule Lab", SciencePrivacyProfile::Publish, Some(&real_file), None, "paper.md", "text/markdown", false, &[], &[], false).unwrap().ready_for_review);
}

#[test]
fn prd_14_watchdog_caveat_2_tor_fail_closed_and_remote_mcp_defaults() {
    let no_tor = ScienceNetworkGate::evaluate(SecurityProfile::AnonCloud, false, SciencePrivacyProfile::ResearchNetwork, false, None, None, true);
    assert!(!no_tor.allowed);
    assert!(matches!(no_tor.ensure_allowed(), Err(ScienceError::TorRequired(_))));

    let with_tor = ScienceNetworkGate::evaluate(SecurityProfile::AnonCloud, false, SciencePrivacyProfile::ResearchNetwork, false, Some(9050), None, true);
    assert!(with_tor.allowed && with_tor.via_tor);

    let opts = RemoteMcpLeaseOptions::default();
    assert!(!opts.allow_bio_read && !opts.allow_bio_propose && !opts.allow_notebook_read && !opts.allow_notebook_propose);

    let dir = tempdir().unwrap();
    let default_lease = create_remote_mcp_lease(dir.path(), 8742, &opts, SecurityProfile::PrivateCloud, false).unwrap();
    assert!(!default_lease.lease.allowed_tools.iter().any(|t| t.starts_with("cloak_bio_") || t.starts_with("cloak_mol_") || t.starts_with("cloak_notebook_")));

    assert_eq!(science_mcp_tool_definitions().len(), 12);
    let ctx = ScienceMcpContext { caller_label: Some("test-agent".into()), is_remote: true, ..Default::default() };
    let res = dispatch_science_mcp_tool_with_context(dir.path(), "cloak_mol_stage_upload", &json!({
        "labId": "mol-local-draft-lab", "fileName": "leak.md",
        "inlineContent": "Leak sk-ant-api03-1234567890abcdef1234567890abcdef here"
    }), &ctx).unwrap();
    assert!(!res.to_string().contains("sk-ant-api03-1234567890abcdef1234567890abcdef"));
}

#[test]
fn state_machine_sm1_sm2_sm3_cancel_idempotency_and_prepared_reconcile_guard() {
    let dir = tempdir().unwrap();
    let mut journal = ScienceOpJournal::open(dir.path()).unwrap();
    let op1 = ScienceOperation::new_prepared(
        ScienceOpKind::MoleculeStageUpload, SciencePrivacyProfile::Publish, ScienceIdentityKind::CloakUser,
        "idem-dedup-key".into(), "aabbcc".into(), "Draft 1".into(), "Effect".into(), None,
    );
    let saved1 = journal.upsert(op1).unwrap();
    let op2 = ScienceOperation::new_prepared(
        ScienceOpKind::MoleculeStageUpload, SciencePrivacyProfile::Publish, ScienceIdentityKind::CloakUser,
        "idem-dedup-key".into(), "aabbcc".into(), "Draft 1 dup".into(), "Effect".into(), None,
    );
    assert_eq!(journal.upsert(op2).unwrap().op_id, saved1.op_id);
    assert_eq!(journal.list().len(), 1);
    assert!(matches!(journal.reconcile_op(saved1.op_id, Some(true), None, false, None), Err(ScienceError::ApprovalRequired(_))));
    assert_eq!(journal.cancel_op(saved1.op_id, None).unwrap().phase, ScienceOpPhase::Cancelled);
}

#[test]
fn molecule_lab_binding_private_terms_mcp_and_human_op_approval() {
    let dir = tempdir().unwrap();
    let ctrl = ScienceController::open(dir.path()).unwrap();
    let labs = baseline_molecule_labs();
    assert!(labs.len() >= 2);
    let lab_a = &labs[0].lab_id;
    let lab_b = &labs[1].lab_id;

    let staged = ctrl
        .stage_upload(lab_a, "report.md", "text/markdown", None, Some(b"Clean literature synthesis"), false, &[])
        .unwrap();
    assert_eq!(staged.lab_id.as_deref(), Some(lab_a.as_str()));
    assert!(staged.ready_for_review);

    // Cross-lab proposal must fail closed.
    assert!(matches!(
        ctrl.propose_upload(lab_b, &staged.stage_id, "localConfidential"),
        Err(ScienceError::InvalidState(_))
    ));

    // Same-lab proposal succeeds and human-only approval binds exact payload SHA-256.
    let op = ctrl.propose_upload(lab_a, &staged.stage_id, "localConfidential").unwrap();
    let mut journal = ScienceOpJournal::open(dir.path()).unwrap();
    assert!(matches!(
        journal.approve_op(op.op_id, &op.payload_sha256, true, true),
        Err(ScienceError::ApprovalRequired(_))
    ));
    assert!(matches!(
        journal.approve_op(op.op_id, "deadbeef", true, false),
        Err(ScienceError::ApprovalRequired(ref msg)) if msg.contains("hash changed")
    ));
    let approved = journal.approve_op(op.op_id, &op.payload_sha256, true, false).unwrap();
    assert_eq!(approved.phase, ScienceOpPhase::Approved);

    // MCP cloak_mol_stage_upload enforces optional privateTerms tripwire while preserving 12-tool count.
    assert_eq!(science_mcp_tool_definitions().len(), 12);
    let ctx = ScienceMcpContext { caller_label: Some("claude-code".into()), is_remote: false, ..Default::default() };
    let res = dispatch_science_mcp_tool_with_context(dir.path(), "cloak_mol_stage_upload", &json!({
        "labId": lab_a,
        "fileName": "draft.md",
        "inlineContent": "Preliminary biomarker notes for TARGET-901",
        "privateTerms": ["TARGET-901"]
    }), &ctx).unwrap();
    assert_eq!(res["staged"]["readyForReview"], json!(false));

    // Non-regular file (directory) rejected safely via bounded regular-file staging.
    assert!(matches!(
        ctrl.stage_upload(lab_a, "dir", "text/plain", Some(dir.path()), None, false, &[]),
        Err(ScienceError::UnsafePath(_))
    ));

    #[cfg(unix)]
    {
        use std::ffi::CString;
        let fifo_path = dir.path().join("hang.fifo");
        let c_path = CString::new(fifo_path.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        assert!(matches!(
            ctrl.stage_upload(lab_a, "hang.fifo", "text/plain", Some(&fifo_path), None, false, &[]),
            Err(ScienceError::UnsafePath(_))
        ));
    }
}
