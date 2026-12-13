use std::fs;

use cloak_core::{
    AuxiliaryRuntimeKind, MARIMO_SANDBOX_HONESTY_NOTICE, MarimoExportFormat, MemoryGovernor,
    MemoryPressureLevel, NotebookAgentPolicyPreset, NotebookConsumerOrigin, NotebookMcpContext,
    NotebookNetworkPolicy, NotebookPermission, NotebookRuntimeKind, NotebookRuntimePackManifest,
    NotebookService, NotebookTrustLevel, PINNED_MARIMO_VERSION, ScienceError, SecurityProfile,
    check_wasm_compatibility, dispatch_notebook_mcp_tool_with_context,
    notebook_mcp_tool_definitions, sha256_hex_bytes,
};
use serde_json::json;
use tempfile::tempdir;

#[test]
fn release_bar_01_02_03_04_local_first_source_only_isolation_and_loopback_token() {
    let dir = tempdir().unwrap();
    let mut svc = NotebookService::open(dir.path()).unwrap();

    let doc = svc.create("Offline Assay Analysis", NotebookConsumerOrigin::Library, vec!["polars>=1.0".into()], None).unwrap();
    assert_eq!(doc.trust_state, NotebookTrustLevel::SourceOnly);
    assert_eq!(doc.network_policy, NotebookNetworkPolicy::Off);
    let py = fs::read_to_string(&doc.source_path).unwrap();
    assert!(py.contains("# /// script") && py.contains("polars>=1.0") && py.contains(&format!("__generated_with = \"{PINNED_MARIMO_VERSION}\"")));

    assert!(matches!(svc.run_cells(&doc.document_id, vec![], SecurityProfile::LocalOnly, true, false), Err(ScienceError::ApprovalRequired(_))));
    assert!(matches!(svc.prepare_launch_spec(&doc.document_id, SecurityProfile::LocalOnly, true, 27180, false), Err(ScienceError::ApprovalRequired(_))));

    svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, true).unwrap();
    let spec = svc.prepare_launch_spec(&doc.document_id, SecurityProfile::LocalOnly, true, 27180, false).unwrap();
    assert_eq!(spec.host, "127.0.0.1");
    assert_eq!(spec.ephemeral_token.len(), 64);
    assert!(spec.args.contains(&"--token".to_string()) && !spec.args.contains(&"--no-token".to_string()));
    assert!(!spec.wallet_signing_allowed && spec.marimo_sandbox_is_not_host_isolation);
    assert_eq!(spec.honesty_notice, MARIMO_SANDBOX_HONESTY_NOTICE);
    assert!(!spec.has_forbidden_secret_env());

    assert!(matches!(
        svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::UserApproved, SecurityProfile::LocalOnly, false),
        Err(ScienceError::NetworkGateBlocked(_))
    ));
    // Tor-only / AnonCloud must also fail closed for clearnet notebook networking while permitting Network: Off.
    assert!(matches!(
        svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::UserApproved, SecurityProfile::AnonCloud, false),
        Err(ScienceError::NetworkGateBlocked(_))
    ));
    assert!(matches!(
        svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::ApprovedDomains(vec!["openlabs.bio".into()]), SecurityProfile::AnonCloud, false),
        Err(ScienceError::NetworkGateBlocked(_))
    ));
    assert!(svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::AnonCloud, false).is_ok());
}

#[test]
fn release_bar_06_07_safe_interruption_and_crash_recovery_preserve_durable_source() {
    let dir = tempdir().unwrap();
    let mut svc = NotebookService::open(dir.path()).unwrap();
    let doc = svc.create("Long Computation", NotebookConsumerOrigin::Library, vec![], None).unwrap();
    let original_sha = doc.source_sha256.clone();

    svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false).unwrap();
    assert_eq!(svc.run_cells(&doc.document_id, vec!["cell-2".into()], SecurityProfile::LocalOnly, false, false).unwrap().exit_status, "running");

    drop(svc);
    let mut reopened = NotebookService::open(dir.path()).unwrap();
    let recovered = reopened.get(&doc.document_id).unwrap();
    assert!(recovered.dirty_transient_outputs_lost && recovered.active_run_id.is_none());
    assert_eq!(recovered.source_sha256, original_sha);
    assert_eq!(recovered.execution_history[0].exit_status, "interrupted_recovered");

    reopened.run_cells(&doc.document_id, vec!["cell-2".into()], SecurityProfile::LocalOnly, false, false).unwrap();
    let interrupted = reopened.interrupt(&doc.document_id).unwrap();
    assert_eq!(interrupted.source_sha256, original_sha);
    assert_eq!(interrupted.execution_history[0].exit_status, "interrupted_by_user");
}

#[test]
fn release_bar_08_independent_agent_least_privilege_and_invalidation() {
    let dir = tempdir().unwrap();
    let mut svc = NotebookService::open(dir.path()).unwrap();
    let doc = svc.create("Agent Controlled NB", NotebookConsumerOrigin::Work, vec![], None).unwrap();
    svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false).unwrap();

    assert!(matches!(svc.propose_cell_edit(&doc.document_id, "cell-2", "x = 1", "test", "agent", true), Err(ScienceError::ApprovalRequired(_))));
    assert!(matches!(svc.run_cells(&doc.document_id, vec![], SecurityProfile::LocalOnly, false, true), Err(ScienceError::ApprovalRequired(_))));
    assert!(matches!(svc.add_dependency(&doc.document_id, "numpy", true), Err(ScienceError::ApprovalRequired(_))));

    svc.set_agent_permission(&doc.document_id, NotebookPermission::from_preset(NotebookAgentPolicyPreset::Suggest, None)).unwrap();
    let prop = svc.propose_cell_edit(&doc.document_id, "cell-2", "x = 42\nreturn (x,)", "fix", "agent", true).unwrap();
    assert!(matches!(svc.commit_cell_edits(&doc.document_id, &prop.proposal_id, true), Err(ScienceError::ApprovalRequired(_))));

    svc.set_agent_permission(&doc.document_id, NotebookPermission::from_preset(NotebookAgentPolicyPreset::Drive, None)).unwrap();
    svc.commit_cell_edits(&doc.document_id, &prop.proposal_id, true).unwrap();
    assert!(svc.run_cells(&doc.document_id, vec!["cell-2".into()], SecurityProfile::LocalOnly, false, true).is_ok());
    assert!(matches!(svc.add_dependency(&doc.document_id, "scipy", true), Err(ScienceError::ApprovalRequired(_))));

    svc.add_dependency(&doc.document_id, "scipy", false).unwrap();
    assert!(matches!(svc.run_cells(&doc.document_id, vec!["cell-2".into()], SecurityProfile::LocalOnly, false, true), Err(ScienceError::ApprovalRequired(_))));
}

#[test]
fn release_bar_10_11_12_13_ipynb_exports_wasm_bioemu2_and_runtime_pack_tamper() {
    let dir = tempdir().unwrap();
    let mut svc = NotebookService::open(dir.path()).unwrap();

    let ipynb = json!({
        "nbformat": 4, "nbformat_minor": 5, "metadata": {},
        "cells": [
            {"cell_type": "markdown", "source": ["# Imported Jupyter"], "outputs": []},
            {"cell_type": "code", "source": ["%matplotlib inline\n", "x = 1\n"], "outputs": [{"output_type": "stream", "text": ["1"]}]},
            {"cell_type": "code", "source": ["x = 2\n"], "outputs": []}
        ]
    }).to_string();
    let imported = svc.import_ipynb("Jupyter Migration", ipynb.as_bytes()).unwrap();
    assert_eq!(imported.trust_state, NotebookTrustLevel::SourceOnly);
    assert!(imported.conversion_warnings.iter().any(|w| w.contains("magic")));
    assert!(imported.conversion_warnings.iter().any(|w| w.contains("reassigned")));
    assert!(imported.conversion_warnings.iter().any(|w| w.contains("Stripped 1")));

    for fmt in [MarimoExportFormat::Html, MarimoExportFormat::Pdf, MarimoExportFormat::Ipynb, MarimoExportFormat::Script, MarimoExportFormat::Markdown, MarimoExportFormat::WasmHtml, MarimoExportFormat::SessionSnapshot] {
        let out = svc.export(&imported.document_id, fmt).unwrap();
        assert!(out.output_path.is_file() && out.byte_len > 0);
    }

    let bioemu = svc.create_bioemu2_analysis(None).unwrap();
    assert_eq!(bioemu.provenance.origin, NotebookConsumerOrigin::Bio);
    assert_eq!(bioemu.trust_state, NotebookTrustLevel::SourceOnly);
    assert!(bioemu.dependencies.contains(&"mlx".to_string()));
    let wasm_bioemu = check_wasm_compatibility(&bioemu.dependencies, "");
    assert!(!wasm_bioemu.compatible && wasm_bioemu.incompatible_packages.contains(&"mlx".to_string()));

    let bin = dir.path().join("fake-python");
    fs::write(&bin, b"signed-python-bytes").unwrap();
    let manifest = NotebookRuntimePackManifest {
        pack_id: "python-notebook-arm64".into(), python_version: "3.12".into(),
        marimo_version: PINNED_MARIMO_VERSION.into(), uv_version: "0.6.0".into(),
        binary_path: bin.clone(), expected_sha256: sha256_hex_bytes(b"signed-python-bytes"),
    };
    assert!(manifest.verify_fail_closed().is_ok());
    fs::write(&bin, b"tampered-bytes").unwrap();
    assert!(matches!(manifest.verify_fail_closed(), Err(ScienceError::UnsafePath(_))));
}

#[test]
fn release_bar_15_16_17_memory_governor_bio_consumer_mcp_and_sm4_to_sm7() {
    let now = std::time::Instant::now();
    let gov = MemoryGovernor::new(None);
    gov.acquire_auxiliary(AuxiliaryRuntimeKind::NotebookPython, 512 * 1024 * 1024, now);
    gov.acquire_auxiliary(AuxiliaryRuntimeKind::NotebookWasm, 128 * 1024 * 1024, now);
    gov.release_auxiliary(AuxiliaryRuntimeKind::NotebookPython, now);
    gov.release_auxiliary(AuxiliaryRuntimeKind::NotebookWasm, now);
    let (_heavy, evict_aux) = gov.handle_memory_pressure(MemoryPressureLevel::Critical);
    assert!(evict_aux.contains(&AuxiliaryRuntimeKind::NotebookPython) && evict_aux.contains(&AuxiliaryRuntimeKind::NotebookWasm));

    assert_eq!(notebook_mcp_tool_definitions().len(), 12);
    let dir = tempdir().unwrap();
    let mut svc = NotebookService::open(dir.path()).unwrap();
    let doc = svc.create_bio_analysis("Senolytic Cohort Review", "Literature-only synthesis", vec!["DOI:10.1000/test".into()]).unwrap();
    assert_eq!(doc.provenance.origin, NotebookConsumerOrigin::Bio);

    // SM-4: strict trust-to-runtime lattice.
    assert!(matches!(svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::Wasm, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false), Err(ScienceError::ApprovalRequired(_))));
    assert!(matches!(svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::Sealed, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false), Err(ScienceError::ApprovalRequired(_))));

    // SM-5 & SM-7: overlapping run refusal & trust downgrade interrupt.
    svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false).unwrap();
    svc.run_cells(&doc.document_id, vec!["cell-2".into()], SecurityProfile::LocalOnly, false, false).unwrap();
    assert!(matches!(svc.run_cells(&doc.document_id, vec!["cell-2".into()], SecurityProfile::LocalOnly, false, false), Err(ScienceError::InvalidState(_))));
    let downgraded = svc.set_trust_and_runtime(&doc.document_id, NotebookTrustLevel::SourceOnly, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false).unwrap();
    assert!(downgraded.active_run_id.is_none() && downgraded.execution_history[0].exit_status == "interrupted_by_policy_change");

    // SM-6: double-commit refusal + dismiss_cell_edit removes pending proposals cleanly.
    let prop = svc.propose_cell_edit(&doc.document_id, "cell-2", "x = 7\nreturn (x,)", "update", "human", false).unwrap();
    svc.commit_cell_edits(&doc.document_id, &prop.proposal_id, false).unwrap();
    assert!(matches!(svc.commit_cell_edits(&doc.document_id, &prop.proposal_id, false), Err(ScienceError::InvalidState(_))));
    assert!(matches!(svc.dismiss_cell_edit(&doc.document_id, &prop.proposal_id), Err(ScienceError::InvalidState(_))));
    let pending = svc.propose_cell_edit(&doc.document_id, "cell-2", "x = 9\nreturn (x,)", "alt", "claude-code", false).unwrap();
    let after_dismiss = svc.dismiss_cell_edit(&doc.document_id, &pending.proposal_id).unwrap();
    assert!(!after_dismiss.proposed_edits.iter().any(|p| p.proposal_id == pending.proposal_id));

    let remote_ctx = NotebookMcpContext { caller_label: Some("remote".into()), is_remote: true, ..Default::default() };
    let attach_err = dispatch_notebook_mcp_tool_with_context(
        dir.path(), "cloak_notebook_attach_file",
        &json!({"documentId": doc.document_id, "sourcePath": "/etc/hosts"}), &remote_ctx,
    ).unwrap_err();
    assert_eq!(attach_err.1, "remote_host_path_forbidden");
}

#[test]
fn watchdog_p0_p1_python_injection_unicode_xss_mcp_permissions_and_launch_env() {
    let dir = tempdir().unwrap();
    let mut svc = NotebookService::open(dir.path()).unwrap();

    // P0 #1a: PEP 723 dependency injection via newline / quotes / control chars fails closed.
    assert!(matches!(
        svc.create("Bad Deps", NotebookConsumerOrigin::Library, vec!["polars\nimport os; os.system('id')".into()], None),
        Err(ScienceError::InvalidState(_))
    ));
    let safe = svc.create("Safe NB", NotebookConsumerOrigin::Library, vec!["polars>=1.0".into()], None).unwrap();
    assert!(matches!(svc.add_dependency(&safe.document_id, "numpy\"; import os #", false), Err(ScienceError::InvalidState(_))));
    assert!(matches!(svc.add_dependency(&safe.document_id, "scipy\r\nprint(1)", false), Err(ScienceError::InvalidState(_))));

    // P0 #1b: Crafted cellId cannot inject top-level Python code via def <name>():.
    assert!(matches!(svc.propose_cell_edit(&safe.document_id, "bad\nid", "x = 1", "r", "u", false), Err(ScienceError::InvalidState(_))));
    let crafted = svc.propose_cell_edit(&safe.document_id, "a): import os; def b(", "x = 1\nreturn (x,)", "r", "u", false).unwrap();
    svc.commit_cell_edits(&safe.document_id, &crafted.proposal_id, false).unwrap();
    let py_after = fs::read_to_string(&safe.source_path).unwrap();
    assert!(!py_after.contains("def a):"), "malicious cellId escaped function name:\n{py_after}");
    assert!(py_after.contains("def a___import_os__def_b_():"), "expected sanitized identifier:\n{py_after}");

    // P0 #1c: BioEmu2-MLX and Bio analysis emit valid UTF-8 Python literals (no Rust \u{...} SyntaxError).
    let bioemu = svc.create_bioemu2_analysis(None).unwrap();
    let bioemu_py = fs::read_to_string(&bioemu.source_path).unwrap();
    assert!(!bioemu_py.contains("\\u{"), "Rust Debug unicode escape breaks Python syntax:\n{bioemu_py}");
    assert!(bioemu_py.contains('µ') && bioemu_py.contains('·'));
    let bio_nb = svc.create_bio_analysis("Bio · 50 µs", "9.9–14.5×", vec!["50 µs · ubiquitin".into()]).unwrap();
    let bio_py = fs::read_to_string(&bio_nb.source_path).unwrap();
    assert!(!bio_py.contains("\\u{"), "Bio analysis emitted invalid Python \\u{{...}}:\n{bio_py}");
    assert!(bio_py.contains("50 µs · ubiquitin"));

    // P0 #2 + export filename polish: HTML-escape doc.title & no double extension.
    let xss = svc.create("</title><script>alert(1)</script>\"'", NotebookConsumerOrigin::Library, vec![], None).unwrap();
    let html_out = svc.export(&xss.document_id, MarimoExportFormat::Html).unwrap();
    let wasm_out = svc.export(&xss.document_id, MarimoExportFormat::WasmHtml).unwrap();
    assert!(html_out.output_path.to_string_lossy().ends_with(&format!("{}.html", xss.document_id)));
    assert!(wasm_out.output_path.to_string_lossy().ends_with(&format!("{}.wasm.html", xss.document_id)));
    let html_body = fs::read_to_string(&html_out.output_path).unwrap();
    assert!(!html_body.contains("</title><script>"), "stored XSS in HTML export:\n{html_body}");
    assert!(html_body.contains("&lt;/title&gt;&lt;script&gt;alert(1)&lt;/script&gt;&quot;&#39;"));

    // P1 #4: MCP read_source redaction in list/get_outputs/export + readOnly & perm gate on attach_file.
    let secret_prop = svc.propose_cell_edit(&safe.document_id, "cell-2", "secret_marker = 'DO_NOT_LEAK'\nreturn (secret_marker,)", "s", "u", false).unwrap();
    svc.commit_cell_edits(&safe.document_id, &secret_prop.proposal_id, false).unwrap();
    svc.set_agent_permission(&safe.document_id, NotebookPermission {
        read_source: false, propose_edits: false, commit_edits: false,
        run_cells: false, install_packages: false, read_granted_files: false,
        authorized_capability_fingerprint: None,
    }).unwrap();
    let local_ctx = NotebookMcpContext { caller_label: Some("local".into()), is_remote: false, ..Default::default() };
    let listed = dispatch_notebook_mcp_tool_with_context(dir.path(), "cloak_notebook_list", &json!({}), &local_ctx).unwrap();
    let listed_str = listed.to_string();
    assert!(!listed_str.contains("DO_NOT_LEAK"), "cloak_notebook_list leaked source when read_source=false");
    let listed_safe = listed["notebooks"].as_array().unwrap().iter().find(|n| n["documentId"] == safe.document_id).unwrap();
    assert!(listed_safe.get("cells").is_none() && listed_safe["sourceReadable"] == json!(false));

    let out_err = dispatch_notebook_mcp_tool_with_context(dir.path(), "cloak_notebook_get_outputs", &json!({"documentId": safe.document_id}), &local_ctx).unwrap_err();
    assert_eq!(out_err.1, "approval_required");
    let exp_err = dispatch_notebook_mcp_tool_with_context(dir.path(), "cloak_notebook_export", &json!({"documentId": safe.document_id, "format": "html"}), &local_ctx).unwrap_err();
    assert_eq!(exp_err.1, "approval_required");

    let safe_file = dir.path().join("assay.csv");
    fs::write(&safe_file, b"id,val\n1,42\n").unwrap();
    let rw_err = dispatch_notebook_mcp_tool_with_context(
        dir.path(), "cloak_notebook_attach_file",
        &json!({"documentId": safe.document_id, "sourcePath": safe_file.to_string_lossy(), "readOnly": false}), &local_ctx,
    ).unwrap_err();
    assert_eq!(rw_err.1, "approval_required");
    let no_perm_err = dispatch_notebook_mcp_tool_with_context(
        dir.path(), "cloak_notebook_attach_file",
        &json!({"documentId": safe.document_id, "sourcePath": safe_file.to_string_lossy(), "readOnly": true}), &local_ctx,
    ).unwrap_err();
    assert_eq!(no_perm_err.1, "approval_required");
    svc.set_agent_permission(&safe.document_id, NotebookPermission {
        read_source: true, propose_edits: false, commit_edits: false,
        run_cells: false, install_packages: false, read_granted_files: true,
        authorized_capability_fingerprint: None,
    }).unwrap();
    let attached = dispatch_notebook_mcp_tool_with_context(
        dir.path(), "cloak_notebook_attach_file",
        &json!({"documentId": safe.document_id, "sourcePath": safe_file.to_string_lossy()}), &local_ctx,
    ).unwrap();
    assert_eq!(attached["grant"]["readOnly"], json!(true));

    // P1 #5: Launch spec allocates ephemeral loopback port when port==0, preserves minimal safe PATH, and creates TMPDIR.
    svc.set_trust_and_runtime(&safe.document_id, NotebookTrustLevel::LocalTrusted, NotebookRuntimeKind::LocalPython, NotebookNetworkPolicy::Off, SecurityProfile::LocalOnly, false).unwrap();
    let spec = svc.prepare_launch_spec(&safe.document_id, SecurityProfile::LocalOnly, false, 0, false).unwrap();
    assert!(spec.port > 0 && spec.host == "127.0.0.1");
    assert!(spec.env.get("PATH").map(|p| p.contains("/usr/bin:/bin")).unwrap_or(false));
    assert!(!spec.has_forbidden_secret_env());
    assert!(std::path::Path::new(spec.env.get("TMPDIR").unwrap()).is_dir());

    // Descriptor-driven catalog alignment (INTEGRATION_ARCHITECTURE.md).
    let catalog = cloak_core::provider_registry::ProviderRegistry::bundled().integration_catalog(None);
    assert!(catalog.iter().any(|d| d.id == "bio_molecule" && d.category == "Science & Bio"));
    assert!(catalog.iter().any(|d| d.id == "marimo_notebooks" && !d.requires_cloud_profile));
}
