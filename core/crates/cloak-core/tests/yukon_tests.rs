use axum::{Router, http::{HeaderMap, StatusCode}, routing::get};
use cloak_core::{
    SecurityProfile,
    yukon::{
        LABINIUS_ARM_ID, LABINIUS_X86_ID, YukonReceipt, YukonReply, YukonRequest,
        cancel_request, decode_catalog_bytes, decode_history_bytes,
        parse_retry_after_seconds, rank_leaderboard, run_with_base,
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
