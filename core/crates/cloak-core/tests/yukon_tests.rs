use axum::{Router, http::{HeaderMap, StatusCode}, routing::get};
use cloak_core::{
    DomainMcpCallContext, SecurityProfile, all_domain_mcp_tool_definitions,
    dispatch_domain_mcp_tool_sync, domain_mcp_registry,
    yukon::{
        LABINIUS_ARM_ID, LABINIUS_X86_ID, PREFLIGHT_MAX_BYTES, YukonCheckoutInspectRequest,
        YukonPreflightFile, YukonPreflightRequest, YukonReceipt, YukonReply, YukonRequest,
        cancel_request, decode_catalog_bytes, decode_history_bytes, inspect_checkout,
        parse_retry_after_seconds, preflight_scan, rank_leaderboard, run_with_base,
        valid_external_url,
    },
};
use serde_json::json;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_server(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[test]
fn catalog_filters_hidden_and_missing_hidden_fail_closed_and_sorts_labinius_first() {
    let arm = Uuid::parse_str(LABINIUS_ARM_ID).unwrap();
    let x86 = Uuid::parse_str(LABINIUS_X86_ID).unwrap();
    let other = Uuid::new_v4();
    let hidden_null = Uuid::new_v4();
    let deleted = Uuid::new_v4();
    // Use raw JSON bytes (not json! macro) so trailing zeros survive into decode_catalog_bytes.
    let body = format!(
        r#"{{"benchmarks":[
            {{"id":"{other}","name":"alpha-bench","status":"open","hidden":false,"currentBestScore":12.3400}},
            {{"id":"{hidden_null}","name":"missing-hidden","status":"open"}},
            {{"id":"{deleted}","name":"deleted-bench","status":"open","hidden":false,"deletedAt":"2026-12-01T00:00:00Z"}},
            {{"id":"{x86}","name":"Holindauer/labinius-fast","status":"open","hidden":false,"currentBestScore":224.805543199182}},
            {{"id":"{arm}","name":"Holindauer/labinius-fast/arm","status":"open","hidden":false,"currentBestScoreExact":"224.390731658787"}}
        ]}}"#
    );
    let tracks = decode_catalog_bytes(body.as_bytes()).unwrap();
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[0].id, arm);
    assert_eq!(tracks[1].id, x86);
    assert_eq!(tracks[2].id, other);
    assert_eq!(tracks[1].current_best_score.as_deref(), Some("224.805543199182"));
    assert_eq!(tracks[2].current_best_score.as_deref(), Some("12.3400"));
}

#[test]
fn history_rejects_wrong_track_duplicates_and_non_numeric_scores() {
    let track = Uuid::new_v4();
    let other = Uuid::new_v4();
    let s1 = Uuid::new_v4();
    let wrong_track = json!({ "submissions": [{ "id": s1, "benchmarkId": other, "status": "accepted" }] });
    assert_eq!(decode_history_bytes(wrong_track.to_string().as_bytes(), track).unwrap_err().code(), "yukon_invalid_data");

    let dup = json!({ "submissions": [
        { "id": s1, "benchmarkId": track, "status": "accepted" },
        { "id": s1, "benchmarkId": track, "status": "accepted" }
    ]});
    assert_eq!(decode_history_bytes(dup.to_string().as_bytes(), track).unwrap_err().code(), "yukon_invalid_data");

    let quoted_num = json!({ "submissions": [{ "id": s1, "benchmarkId": track, "officialScore": "12.5" }] });
    assert_eq!(decode_history_bytes(quoted_num.to_string().as_bytes(), track).unwrap_err().code(), "yukon_invalid_data");
}

#[test]
fn rank_leaders_handles_301_digit_scores_exact_mismatch_and_direction() {
    let track_id = Uuid::new_v4();
    let eval_id = Uuid::new_v4();
    let solver_a = Uuid::new_v4();
    let solver_b = Uuid::new_v4();
    let big_fast = format!("1.{}1", "0".repeat(298));
    let big_slow = format!("1.{}2", "0".repeat(298));
    assert_eq!(big_fast.len(), 301);

    let eval_key = format!("{eval_id}:scalar:-");
    let mk = |solver: Uuid, exact: Option<&str>, num: Option<&str>, status: &str| YukonReceipt {
        id: Uuid::new_v4(), benchmark_id: track_id, solver_account_id: Some(solver),
        evaluation_id: Some(eval_id), status: Some(status.into()),
        official_score_exact: exact.map(Into::into), official_score: num.map(Into::into),
        ..YukonReceipt::default()
    };

    let rows = vec![
        mk(solver_b, Some(&big_slow), None, "accepted"),
        mk(solver_a, Some(&big_fast), None, "accepted"),
        mk(solver_b, Some("0.5"), None, "rejected"),
    ];
    let board = rank_leaderboard(track_id, &eval_key, &rows);
    assert_eq!(board.unranked_reason, None);
    assert_eq!(board.leader_ids, vec![rows[1].id, rows[0].id]);

    let conflict = vec![mk(solver_a, Some("10.00"), Some("10.01"), "accepted")];
    assert!(rank_leaderboard(track_id, &eval_key, &conflict).unranked_reason.is_some());

    // Signed decimals: -5.5 < -2.0 < -0.0 == 0.00
    let signed_rows = vec![
        mk(solver_a, Some("-5.5"), Some("-5.50"), "accepted"),
        mk(solver_b, Some("-0.0"), Some("0.00"), "accepted"),
    ];
    let signed_board = rank_leaderboard(track_id, &format!("{eval_id}:scalar:+"), &signed_rows);
    assert_eq!(signed_board.unranked_reason, None);
    assert_eq!(signed_board.leader_ids, vec![signed_rows[1].id, signed_rows[0].id]);
}

#[test]
fn retry_after_clamps_extreme_values() {
    assert_eq!(parse_retry_after_seconds("0"), Some(1));
    assert_eq!(parse_retry_after_seconds("45"), Some(45));
    assert_eq!(parse_retry_after_seconds("999999999"), Some(3600));
    assert_eq!(parse_retry_after_seconds("not-a-date"), None);
}

#[tokio::test]
async fn policy_rate_limit_503_and_early_cancel_tombstone_work() {
    let blocked = run_with_base(
        "http://127.0.0.1:1",
        "http://127.0.0.1:1/SKILL.md",
        SecurityProfile::LocalOnly,
        false,
        false,
        None,
        YukonRequest::Catalog { request_id: None },
    )
    .await;
    assert_eq!(blocked.unwrap_err().code(), "yukon_policy_blocked");

    let needs_tor = run_with_base(
        "http://127.0.0.1:1",
        "http://127.0.0.1:1/SKILL.md",
        SecurityProfile::PrivateCloud,
        false,
        true,
        None,
        YukonRequest::Catalog { request_id: None },
    )
    .await;
    assert_eq!(needs_tor.unwrap_err().code(), "yukon_needs_tor");

    // Pre-arrival cancel tombstone must immediately cancel a subsequent request with the same ID.
    cancel_request("yukon-pre-cancel-1");
    let cancelled = run_with_base(
        "http://127.0.0.1:1",
        "http://127.0.0.1:1/SKILL.md",
        SecurityProfile::PrivateCloud,
        false,
        false,
        None,
        YukonRequest::Catalog { request_id: Some("yukon-pre-cancel-1".into()) },
    )
    .await;
    assert_eq!(cancelled, Ok(YukonReply::Cancelled));

    // HTTP 503 without Retry-After must NOT impose a 60s lockout; HTTP 429 with huge Retry-After clamps to 3600s.
    let app = Router::new()
        .route("/api/benchmarks", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .route("/SKILL.md", get(|| async { (StatusCode::OK, "tampered guidance") }))
        .route(
            "/api/benchmarks/{id}/submissions",
            get(|| async {
                let mut h = HeaderMap::new();
                h.insert("retry-after", "99999999".parse().unwrap());
                (StatusCode::TOO_MANY_REQUESTS, h, "")
            }),
        );
    let base = spawn_server(app).await;
    let guidance_url = format!("{base}/SKILL.md");
    let r503 = run_with_base(
        &base,
        &guidance_url,
        SecurityProfile::PrivateCloud,
        false,
        false,
        None,
        YukonRequest::Catalog { request_id: Some("req-503".into()) },
    )
    .await;
    assert_eq!(r503.unwrap_err().code(), "yukon_http_status");

    let r429 = run_with_base(
        &base,
        &guidance_url,
        SecurityProfile::PrivateCloud,
        false,
        false,
        None,
        YukonRequest::History {
            track_id: Uuid::new_v4(),
            eval_key: String::new(),
            request_id: Some("req-429".into()),
        },
    )
    .await;
    assert!(matches!(r429, Ok(YukonReply::RateLimited { retry_after_secs: 3600, .. })));

    let tampered = run_with_base(
        &base,
        &guidance_url,
        SecurityProfile::PrivateCloud,
        false,
        false,
        None,
        YukonRequest::Guidance { request_id: Some("req-guidance".into()) },
    )
    .await;
    assert_eq!(tampered.unwrap_err().code(), "yukon_checksum_mismatch");
}

#[test]
fn frontier_progression_steps_records_both_directions_and_downsamples_losslessly() {
    let track_id = Uuid::new_v4();
    let eval_id = Uuid::new_v4();
    let solver = Uuid::new_v4();
    let mk = |sec: u32, score: &str, status: &str, promo: Option<&str>| YukonReceipt {
        id: Uuid::new_v4(),
        benchmark_id: track_id,
        solver_account_id: Some(solver),
        evaluation_id: Some(eval_id),
        status: Some(status.into()),
        created_at: Some(format!("2026-12-13T00:{:02}:{:02}Z", sec / 60, sec % 60)),
        promotion_status: promo.map(Into::into),
        official_score_exact: Some(score.into()),
        solver: "alice".into(),
        ..YukonReceipt::default()
    };

    // Lower wins: 300 (record) -> 250 (record) -> 255 (not record) -> 210 (record + promoted); rejected 100 ignored.
    let rows = vec![
        mk(3, "255.0", "accepted", None),
        mk(1, "300.0", "accepted", None),
        mk(4, "210.0", "accepted", Some("promoted")),
        mk(2, "250.0", "accepted", None),
        mk(5, "100.0", "rejected", None),
    ];
    let board = rank_leaderboard(track_id, &format!("{eval_id}:scalar:-"), &rows);
    assert_eq!(board.frontier.len(), 4);
    assert_eq!(
        board.frontier.iter().map(|p| (p.score_text.as_str(), p.is_record, p.promoted)).collect::<Vec<_>>(),
        vec![
            ("300.0", true, false),
            ("250.0", true, false),
            ("255.0", false, false),
            ("210.0", true, true),
        ]
    );

    // Higher wins: 10 (record) -> 15 (record) -> 12 (not record) -> 20 (record).
    let up_rows = vec![
        mk(1, "10.0", "accepted", None),
        mk(2, "15.0", "accepted", None),
        mk(3, "12.0", "accepted", None),
        mk(4, "20.0", "accepted", None),
    ];
    let up_board = rank_leaderboard(track_id, &format!("{eval_id}:scalar:+"), &up_rows);
    assert_eq!(up_board.frontier.iter().map(|p| p.is_record).collect::<Vec<_>>(), vec![true, true, false, true]);

    // 250 submissions downsample to <= 200 while preserving every record and promoted point.
    let many: Vec<_> = (0..250u32)
        .map(|i| {
            let is_best = i == 0 || i == 75 || i == 200;
            let score = if i == 0 { "500.0" } else if i == 75 { "300.0" } else if i == 200 { "180.0" } else { "600.0" };
            let promo = if i == 123 || is_best { Some("promoted") } else { None };
            mk(i, score, "accepted", promo)
        })
        .collect();
    let sampled = rank_leaderboard(track_id, &format!("{eval_id}:scalar:-"), &many);
    assert!(sampled.frontier.len() <= 200);
    assert_eq!(sampled.frontier.iter().filter(|p| p.is_record).count(), 3);
    assert!(sampled.frontier.iter().filter(|p| p.promoted).count() >= 4);
}

#[test]
fn pareto_frontier_ranks_nondominated_points_and_rejects_unknown_direction() {
    let track_id = Uuid::new_v4();
    let eval_id = Uuid::new_v4();
    let mk = |name: &str, x: f64, y: f64, promo: Option<&str>| YukonReceipt {
        id: Uuid::new_v4(),
        benchmark_id: track_id,
        evaluation_id: Some(eval_id),
        status: Some("accepted".into()),
        solver: name.into(),
        promotion_status: promo.map(Into::into),
        objective_values: vec![x, y],
        ..YukonReceipt::default()
    };
    let rows = vec![
        mk("fast-heavy", 1.0, 10.0, Some("promoted")),
        mk("balanced", 3.0, 4.0, None),
        mk("dominated", 5.0, 6.0, None),
        mk("slow-tiny", 8.0, 1.0, None),
    ];

    // Minimize both (--): fast-heavy, balanced, slow-tiny are non-dominated; dominated is not.
    let min_min = rank_leaderboard(track_id, &format!("{eval_id}:pareto:--"), &rows);
    assert!(min_min.unranked_reason.is_some());
    let front_names: Vec<_> = min_min.pareto_points.iter().filter(|p| p.on_frontier).map(|p| p.solver.as_str()).collect();
    assert_eq!(front_names, vec!["fast-heavy", "balanced", "slow-tiny"]);
    assert!(!min_min.pareto_points.iter().find(|p| p.solver == "dominated").unwrap().on_frontier);

    // Minimize X, maximize Y (-+): only fast-heavy (1.0, 10.0) dominates every other point!
    let min_max = rank_leaderboard(track_id, &format!("{eval_id}:pareto:-+"), &rows);
    let front_mp: Vec<_> = min_max.pareto_points.iter().filter(|p| p.on_frontier).map(|p| p.solver.as_str()).collect();
    assert_eq!(front_mp, vec!["fast-heavy"]);

    // Unknown direction fails closed to empty Pareto array.
    let unknown_dir = rank_leaderboard(track_id, &format!("{eval_id}:pareto:-?"), &rows);
    assert!(unknown_dir.pareto_points.is_empty());
}

#[test]
fn preflight_scan_detects_single_and_multiline_secrets_scrubs_notes_and_enforces_cap() {
    let fake_gh = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    let fake_pem = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCtest\n-----END PRIVATE KEY-----";
    let reply = preflight_scan(YukonPreflightRequest {
        files: vec![
            YukonPreflightFile {
                path: "solution-arm/lib.rs".into(),
                content: format!("// ok line 1\nconst TOKEN: &str = \"{fake_gh}\";\n"),
            },
            YukonPreflightFile {
                path: "solution-arm/key.pem".into(),
                content: format!("# header\n{fake_pem}\n"),
            },
        ],
        notes: Some(format!(
            "Tested on /Users/alice/dev with {fake_gh}, contact alice@example.com about ProjectOrion"
        )),
        private_terms: vec!["ProjectOrion".into()],
    })
    .unwrap();

    assert!(reply.findings.iter().any(|f| f.path == "solution-arm/lib.rs" && f.line == 2));
    assert!(reply.findings.iter().any(|f| f.path == "solution-arm/key.pem" && f.line == 2));
    // Findings must NEVER retain raw secret bytes.
    let serialized = serde_json::to_string(&reply.findings).unwrap();
    assert!(!serialized.contains(&fake_gh));
    assert!(!serialized.contains("MIIEvQIBADAN"));

    let clean = reply.scrubbed_notes.expect("scrubbed notes present");
    assert!(!clean.contains(&fake_gh));
    assert!(!clean.contains("alice@example.com"));
    assert!(!clean.contains("/Users/alice/dev"));
    assert!(!clean.contains("ProjectOrion"));
    assert!(reply.scrubbed_count >= 4);

    // Oversized > 16 MiB fails closed with yukon_oversized.
    let oversized = preflight_scan(YukonPreflightRequest {
        files: vec![YukonPreflightFile {
            path: "solution-arm/huge.txt".into(),
            content: "a".repeat(PREFLIGHT_MAX_BYTES + 1),
        }],
        notes: None,
        private_terms: vec![],
    });
    assert_eq!(oversized.unwrap_err().code(), "yukon_oversized");
}

#[tokio::test]
async fn tor_socks_proxy_validation_rejects_non_loopback_and_traversal() {
    for bad_proxy in ["socks5h://evil.example:9050", "unix:/tmp/../escape.sock", "http://127.0.0.1:9050"] {
        let res = run_with_base(
            "http://127.0.0.1:1",
            "http://127.0.0.1:1/SKILL.md",
            SecurityProfile::PrivateCloud,
            false,
            true,
            Some(bad_proxy),
            YukonRequest::Catalog { request_id: None },
        )
        .await;
        assert_eq!(res.unwrap_err().code(), "yukon_needs_tor", "expected rejection for {bad_proxy}");
    }
}

#[test]
fn valid_external_url_enforces_strict_https_allowlist() {
    assert!(valid_external_url("https://www.yukon.org/labinius"));
    assert!(valid_external_url("https://yukon.org/leaderboard"));
    assert!(valid_external_url("https://regents.sh/keyfleet/skills/yukon/SKILL.md"));
    assert!(valid_external_url("https://github.com/Layr-Labs/labinius-fast-challenge"));

    for bad in [
        "",
        "http://www.yukon.org/labinius",
        "https://evil.example/labinius",
        "https://user:pass@www.yukon.org/labinius",
        "https://www.yukon.org:8443/labinius",
        "https://www.yukon.org/labinius?x=1",
        "https://www.yukon.org/labinius#frag",
        "https://github.com/only-owner",
        "https://regents.sh/other/path",
        "https://www.yukon.org/labinius\n",
    ] {
        assert!(!valid_external_url(bad), "expected rejection for {bad:?}");
    }
}

#[test]
fn inspect_checkout_supports_unpinned_editable_paths_blocks_traversal_env_symlinks_and_detects_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let fake_gh = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    std::fs::write(root.join("src/kernel.rs"), format!("// line 1\nconst K: &str = \"{fake_gh}\";\n")).unwrap();
    std::fs::write(root.join("benchmark.json"), "{}").unwrap();

    // Unpinned editablePaths pre-flight succeeds, deduplicates repeated entries, marks manifest_verified=false, and flags secrets without echoing raw values.
    let reply = inspect_checkout(YukonCheckoutInspectRequest {
        root_dir: root.to_path_buf(),
        arm: None,
        editable_paths: vec!["src".into(), "src/kernel.rs".into()],
    })
    .unwrap();
    assert!(!reply.manifest_verified);
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].id, "src/kernel.rs");
    assert_eq!(reply.preflight_findings.len(), 1);
    assert_eq!(reply.preflight_findings[0].line, 2);
    assert!(!serde_json::to_string(&reply).unwrap().contains(&fake_gh));

    // Pinned labinius mode rejects unpinned benchmark.json.
    let bad_manifest = inspect_checkout(YukonCheckoutInspectRequest {
        root_dir: root.to_path_buf(),
        arm: Some(true),
        editable_paths: vec![],
    });
    assert_eq!(bad_manifest.unwrap_err().code(), "yukon_manifest_mismatch");

    // Traversal and .env / .git scopes fail closed.
    for bad_scope in ["../outside", "/etc/passwd", ".env", ".env.local", ".git/config"] {
        let err = inspect_checkout(YukonCheckoutInspectRequest {
            root_dir: root.to_path_buf(),
            arm: None,
            editable_paths: vec![bad_scope.into()],
        })
        .unwrap_err();
        assert_eq!(err.code(), "yukon_invalid_scope", "expected rejection for {bad_scope}");
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("benchmark.json"), root.join("src/link.rs")).unwrap();
        let sym_err = inspect_checkout(YukonCheckoutInspectRequest {
            root_dir: root.to_path_buf(),
            arm: None,
            editable_paths: vec!["src".into()],
        })
        .unwrap_err();
        assert_eq!(sym_err.code(), "yukon_inspect_failed");
    }
}

#[test]
fn yukon_app_platform_mcp_tools_enforce_remote_denial_secret_guard_and_ledger_roundtrip() {
    assert!(domain_mcp_registry().iter().any(|d| d.domain_id == "yukon" && !d.remote_safe));
    let defs = all_domain_mcp_tool_definitions();
    for tool in [
        "cloak_yukon_describe",
        "cloak_yukon_preflight_scan",
        "cloak_yukon_inspect_checkout",
        "cloak_yukon_ledger",
    ] {
        assert!(defs.iter().any(|d| d["name"] == tool), "missing MCP tool {tool}");
    }

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    // Remote MCP call MUST be denied fail-closed.
    let remote_ctx = DomainMcpCallContext {
        caller_label: Some("remote-agent".into()),
        is_remote: true,
        security_profile: Some(SecurityProfile::PrivateCloud),
        offline_session_enforced: false,
        require_tor: None,
        tor_socks_port: None,
        tor_socks_unix_path: None,
        private_corpus: vec![],
    };
    let remote_err = dispatch_domain_mcp_tool_sync(&data, &home, "cloak_yukon_describe", &json!({}), &remote_ctx).unwrap_err();
    assert_eq!(remote_err.1, "remote_mcp_tool_forbidden");

    let local_ctx = DomainMcpCallContext {
        caller_label: Some("Claude Code".into()),
        is_remote: false,
        security_profile: Some(SecurityProfile::LocalOnly),
        offline_session_enforced: false,
        require_tor: None,
        tor_socks_port: None,
        tor_socks_unix_path: None,
        private_corpus: vec![],
    };
    let desc = dispatch_domain_mcp_tool_sync(&data, &home, "cloak_yukon_describe", &json!({}), &local_ctx).unwrap();
    assert_eq!(desc["domain"], "yukon");
    assert_eq!(desc["egress"]["allowed"], false);
    assert_eq!(desc["disclosures"]["traceCapture"], "Unknown");
    assert_eq!(desc["disclosures"]["actualSolverModel"], "Unknown");

    // Secret in hypothesis is rejected by disclosure guard.
    let fake_gh = format!("ghp_{}", "Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4J3i2");
    let secret_err = dispatch_domain_mcp_tool_sync(
        &data,
        &home,
        "cloak_yukon_ledger",
        &json!({ "action": "add_hypothesis", "trackId": LABINIUS_ARM_ID, "hypothesis": format!("Use token {fake_gh}") }),
        &local_ctx,
    )
    .unwrap_err();
    assert_eq!(secret_err.1, "disclosure_guard_blocked");

    // Ledger add -> record 3 trials -> set_status -> list round-trip.
    let added = dispatch_domain_mcp_tool_sync(
        &data,
        &home,
        "cloak_yukon_ledger",
        &json!({ "action": "add_hypothesis", "trackId": LABINIUS_ARM_ID, "lens": "systems", "hypothesis": "Eliminate KV copy in hot loop", "targetFile": "solution-arm/lib.rs" }),
        &local_ctx,
    )
    .unwrap();
    let entry_id = added["entry"]["id"].as_str().unwrap().to_owned();
    for ms in [230.0, 210.0, 220.0] {
        let rec = dispatch_domain_mcp_tool_sync(
            &data,
            &home,
            "cloak_yukon_ledger",
            &json!({ "action": "record_trial", "entryId": entry_id, "trialMs": ms }),
            &local_ctx,
        )
        .unwrap();
        if ms == 220.0 {
            assert_eq!(rec["medianMs"], 220.0);
        }
    }
    let updated = dispatch_domain_mcp_tool_sync(
        &data,
        &home,
        "cloak_yukon_ledger",
        &json!({ "action": "set_status", "entryId": entry_id, "status": "win", "notes": "Verified local 5-trial delta" }),
        &local_ctx,
    )
    .unwrap();
    assert_eq!(updated["entry"]["status"], "win");

    let listed = dispatch_domain_mcp_tool_sync(
        &data,
        &home,
        "cloak_yukon_ledger",
        &json!({ "action": "list", "trackId": LABINIUS_ARM_ID, "status": "win" }),
        &local_ctx,
    )
    .unwrap();
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["entries"][0]["medianMs"], 220.0);
    assert_eq!(listed["entries"][0]["recordedBy"], "Claude Code");

    // MCP checkout inspection MUST confine rootDir inside a user workspace below home_dir,
    // blocking Cloak data_dir, ~/.ssh, Keychains, home root itself, and system paths.
    let ssh_dir = home.join(".ssh");
    let keychain_dir = home.join("Library/Keychains");
    let nested_data = home.join("Library/Application Support/RegentsCloak");
    let in_home_data = home.join("cloak-data");
    let workspace = home.join("projects/mlx-fast");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    std::fs::create_dir_all(&keychain_dir).unwrap();
    std::fs::create_dir_all(&nested_data).unwrap();
    std::fs::create_dir_all(&in_home_data).unwrap();
    std::fs::create_dir_all(workspace.join("Sources")).unwrap();
    std::fs::write(ssh_dir.join("id_ed25519"), "fake").unwrap();
    std::fs::write(data.join("vault.json"), "{}").unwrap();
    std::fs::write(in_home_data.join("vault.json"), "{}").unwrap();
    std::fs::write(workspace.join("Sources/kernel.swift"), "// ok\n").unwrap();

    for (label, cur_data, bad_root, eps) in [
        ("data_dir_outside_home", data.as_path(), data.as_path(), vec!["vault.json"]),
        ("data_dir_inside_home", in_home_data.as_path(), in_home_data.as_path(), vec!["vault.json"]),
        ("ssh_dir", data.as_path(), ssh_dir.as_path(), vec!["id_ed25519"]),
        ("keychain_dir", data.as_path(), keychain_dir.as_path(), vec!["login.keychain-db"]),
        ("app_support", data.as_path(), nested_data.as_path(), vec!["vault.json"]),
        ("home_root", data.as_path(), home.as_path(), vec!["projects"]),
        ("outside_home", data.as_path(), tmp.path(), vec!["data"]),
    ] {
        let err = dispatch_domain_mcp_tool_sync(
            cur_data,
            &home,
            "cloak_yukon_inspect_checkout",
            &json!({ "rootDir": bad_root, "editablePaths": eps }),
            &local_ctx,
        )
        .unwrap_err();
        assert_eq!(err.1, "yukon_path_forbidden", "expected confinement block for {label}");
    }

    // Legitimate workspace subdirectory inside home_dir succeeds.
    let ok = dispatch_domain_mcp_tool_sync(
        &data,
        &home,
        "cloak_yukon_inspect_checkout",
        &json!({ "rootDir": workspace, "editablePaths": ["Sources"] }),
        &local_ctx,
    )
    .unwrap();
    assert_eq!(ok["manifestVerified"], false);
    assert_eq!(ok["files"][0]["id"], "Sources/kernel.swift");
}

#[test]
fn catalog_formats_upload_limit_bytes_with_singular_and_thousands_grouping() {
    let one_id = Uuid::new_v4();
    let big_id = Uuid::new_v4();
    let body = format!(
        r#"{{"benchmarks":[
            {{"id":"{one_id}","name":"one-byte-bench","status":"open","hidden":false,"maxSubmissionBytes":1}},
            {{"id":"{big_id}","name":"sixteen-mb-bench","status":"open","hidden":false,"maxSubmissionBytes":16777216}}
        ]}}"#
    );
    let tracks = decode_catalog_bytes(body.as_bytes()).unwrap();
    let one = tracks.iter().find(|t| t.id == one_id).unwrap();
    let big = tracks.iter().find(|t| t.id == big_id).unwrap();
    assert!(
        one.rule_lines
            .iter()
            .any(|l| l.text == "Upload limit · 1 byte"),
        "expected singular byte limit, got: {:?}",
        one.rule_lines
    );
    assert!(
        big.rule_lines
            .iter()
            .any(|l| l.text == "Upload limit · 16,777,216 bytes"),
        "expected comma-grouped byte limit, got: {:?}",
        big.rule_lines
    );
}
