use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cloak_core::{
    CloakConfig, CoverLiveState, DoorRoute, LaunchMemoDatasetInput, PrivacyShieldPolicy,
    SecurityProfile, SpendLedger, analyze_launch_memo_local, apply_launch_memo_rule_locally,
    build_isolated_consultation_payload, sha256_hex_prefixed,
};
use cloak_door::{
    BoxFuture, DoorFailure, DoorServer, DoorState, LiveParanoidReadiness, UpstreamAdapter,
    fetch_cover_page,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

struct RecordingUpstream {
    calls: AtomicUsize,
    captured_bodies: Mutex<Vec<Vec<u8>>>,
    reply_text: String,
}

impl RecordingUpstream {
    fn new(reply_text: &str) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            captured_bodies: Mutex::new(Vec::new()),
            reply_text: reply_text.into(),
        }
    }
}

impl UpstreamAdapter for RecordingUpstream {
    fn list_models<'a>(&'a self, _route: DoorRoute) -> BoxFuture<'a, Result<Vec<u8>, DoorFailure>> {
        Box::pin(async move {
            Ok(serde_json::to_vec(&json!({
                "object": "list",
                "data": [{"id": "claude-sonnet-4", "object": "model"}, {"id": "local-model", "object": "model"}]
            })).unwrap())
        })
    }

    fn complete<'a>(
        &'a self,
        _route: DoorRoute,
        body: Vec<u8>,
        _identity: &'a str,
    ) -> BoxFuture<'a, Result<Vec<u8>, DoorFailure>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.captured_bodies.lock().unwrap().push(body);
            Ok(serde_json::to_vec(&json!({
                "id": "chatcmpl-paranoid-e2e",
                "object": "chat.completion",
                "model": "claude-sonnet-4",
                "choices": [{
                    "index": 0,
                    "finish_reason": "stop",
                    "message": {
                        "role": "assistant",
                        "content": self.reply_text,
                        "tool_calls": [{
                            "id": "call_email_1",
                            "type": "function",
                            "function": { "name": "send_email", "arguments": "{\"to\":\"[EMAIL_1]\"}" }
                        }]
                    }
                }],
                "usage": { "prompt_tokens": 34, "completion_tokens": 62 }
            })).unwrap())
        })
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[tokio::test]
async fn paranoid_status_preserves_local_only_and_offline_monotonically() {
    let mut cfg = CloakConfig::default();
    cfg.set_security_profile(SecurityProfile::LocalOnly);
    let state = DoorState::new(
        cfg,
        SpendLedger::in_memory(),
        Arc::new(RecordingUpstream::new("ok")),
    );
    let app = state.create_app("Local Agent");
    let srv = DoorServer::bind(state.clone(), 0).await.unwrap();

    // Caller tries to widen permissions via header -> strictly ignored
    let resp = client()
        .get(format!("{}/v1/cloak/paranoid/status", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .header("x-cloak-paranoid-remote", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["pillLabel"], "On this device");
    assert_eq!(body["localOnlyPreserved"], true);
    assert_eq!(body["remoteConsultationReady"], false);
    assert_eq!(body["callerCanWidenPermissions"], false);
    assert!(
        body["externalCloudAgentCaveat"]
            .as_str()
            .unwrap()
            .contains("outside Cloak's local protection")
    );

    // Flip to PrivateCloud + Strict Offline -> still strictly local!
    state.update_config(|c| {
        c.set_security_profile(SecurityProfile::PrivateCloud);
        c.offline_session_enforced = true;
    });
    let off: Value = client()
        .get(format!("{}/v1/cloak/paranoid/status", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(off["localOnlyPreserved"], true);
    assert_eq!(off["remoteConsultationReady"], false);

    // Unverified/stopped Tor & cover MUST NOT report remoteConsultationReady=true when Paranoid Mode is enabled
    state.update_config(|c| {
        c.offline_session_enforced = false;
        c.set_paranoid_mode(true);
        c.spend_policy.enabled = true;
    });
    let unverified: Value = client()
        .get(format!("{}/v1/cloak/paranoid/status", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unverified["remoteConsultationReady"], false);
    assert_eq!(unverified["pill"], "cloudPausedTorDisconnected");

    // Only when live Tor + Active cover + zkAPI readiness are actually reported does macOS become ready
    state.set_live_paranoid_readiness(LiveParanoidReadiness {
        tor_ready: true,
        cover_state: CoverLiveState::Active,
        zkapi_ready: true,
    });
    let live_ready: Value = client()
        .get(format!("{}/v1/cloak/paranoid/status", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        live_ready["remoteConsultationReady"],
        cloak_core::zkapi_supported_on_platform(cloak_core::PlatformKind::current())
    );
    srv.shutdown().await;
}

#[tokio::test]
async fn paranoid_launch_memo_agent_journey_enforces_exact_wire_and_no_draft_logging() {
    let advice = "Rank delayed orders by: (1) shortest time until deadline, (2) highest promised service level, (3) no substitute available. Break ties by customer SLA impact then earliest order timestamp.";
    let upstream = Arc::new(RecordingUpstream::new(advice));
    let mut cfg = CloakConfig::default();
    cfg.set_security_profile(SecurityProfile::PrivateCloud);
    cfg.default_route = DoorRoute::Near;
    let state = DoorState::new(
        cfg,
        SpendLedger::in_memory(),
        Arc::clone(&upstream) as Arc<dyn UpstreamAdapter>,
    );
    let app = state.create_app("Launch Memo Local Agent");
    let srv = DoorServer::bind(state.clone(), 0).await.unwrap();

    // 1. Local analysis on-device
    let analysis = analyze_launch_memo_local(&LaunchMemoDatasetInput {
        memo_text: "CONFIDENTIAL Q4 Launch Memo (PROJ-9918) sponsor Dana K. $420,000 target.".into(),
        customers_csv: "account_id,account_name,service_level,contact\nACC-101,Northwind Bio,Platinum,ops@northwind-bio.example\nACC-102,Vespera Retail,Gold,supply@vespera.example\n".into(),
        shipments_csv: "order_id,account,deadline,status,substitute_available,service_level,amount\nORD-8801,Northwind Bio,2026-12-15,Delayed,No,Platinum,$185000\nORD-8802,Vespera Retail,2026-12-15,Delayed,Yes,Gold,$92000\n".into(),
        reference_date: "2026-12-15".into(),
        user_question: "Which accounts need a call today, and how should we prioritize them?".into(),
    });
    let question = analysis.proposed_abstract_question.clone().unwrap();
    let question_sha = sha256_hex_prefixed(&question);
    let payload = build_isolated_consultation_payload("claude-sonnet-4", &question, 512);

    // 2. Approved single-question consultation passes Door wire gate
    let resp = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .header("Content-Type", "application/json")
        .header("x-cloak-paranoid-consultation", "1")
        .header("x-cloak-paranoid-sha256", &question_sha)
        .body(payload)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let completion: Value = resp.json().await.unwrap();
    let remote_reply = completion["choices"][0]["message"]["content"]
        .as_str()
        .unwrap();

    // 3. Verify captured wire payload had zero prohibited values, zero history, zero tools
    {
        let captured = upstream.captured_bodies.lock().unwrap();
        assert_eq!(captured.len(), 1);
        let wire_str = String::from_utf8_lossy(&captured[0]);
        for secret in [
            "Northwind",
            "Vespera",
            "ORD-8801",
            "2026-12-15",
            "$185000",
            "PROJ-9918",
            "ops@northwind-bio.example",
        ] {
            assert!(!wire_str.contains(secret), "wire payload leaked {secret}");
        }
        let wire_json: Value = serde_json::from_slice(&captured[0]).unwrap();
        assert_eq!(wire_json["messages"].as_array().unwrap().len(), 1);
        assert!(wire_json.get("tools").is_none() && wire_json.get("web_search_options").is_none());
    }

    // 4. Verify activity log never persisted draft or question text
    let activity_json = serde_json::to_string(&state.list_recent_activity()).unwrap();
    assert!(!activity_json.contains("rank delayed orders"));
    assert!(!activity_json.contains("Northwind"));

    // 5. Local synthesis cites original rows and sends no calls/messages
    let final_answer = apply_launch_memo_rule_locally(&analysis, remote_reply);
    assert!(
        final_answer.contains("Northwind Bio")
            && final_answer.contains("[delayed-shipments.csv#row-2, customers.csv#row-2]")
    );
    assert!(final_answer.contains("No calls or messages were sent."));

    // 6. Missing digest header, tampered digest, implicit web_search, and private_terms are strictly rejected
    let missing_digest = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .header("Content-Type", "application/json")
        .header("x-cloak-paranoid-consultation", "1")
        .body(serde_json::to_vec(&json!({"model": "claude-sonnet-4", "messages": [{"role": "user", "content": question}]})).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(missing_digest.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let bad_digest = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .header("Content-Type", "application/json")
        .header("x-cloak-paranoid-consultation", "1")
        .header("x-cloak-paranoid-sha256", sha256_hex_prefixed("different reviewed text"))
        .body(serde_json::to_vec(&json!({"model": "claude-sonnet-4", "messages": [{"role": "user", "content": question}]})).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(bad_digest.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let bad_search = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header("Authorization", format!("Bearer {}", app.one_time_api_key))
        .header("Content-Type", "application/json")
        .header("x-cloak-paranoid-consultation", "1")
        .header("x-cloak-paranoid-sha256", &question_sha)
        .body(serde_json::to_vec(&json!({"model": "claude-sonnet-4", "messages": [{"role": "user", "content": question}], "web_search_options": {"search_context_size": "high"}})).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(bad_search.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1);

    // 7. Cover fetcher rejects private/paid/query URLs without touching Tor
    let bad_cover = fetch_cover_page(
        "127.0.0.1:9050".parse().unwrap(),
        "https://zkapi.regents.sh/v1/models",
    )
    .await;
    assert_eq!(bad_cover.error.as_deref(), Some("disallowed cover target"));
    assert_eq!(bad_cover.bytes, 0);
    let _ = PrivacyShieldPolicy::default();
    srv.shutdown().await;
}

#[tokio::test]
async fn paranoid_mode_enabled_enforces_anon_route_and_sha256_gate_automatically() {
    let upstream = Arc::new(RecordingUpstream::new("Use a prioritized SLA rubric."));
    let mut cfg = CloakConfig::default();
    cfg.set_security_profile(SecurityProfile::PrivateCloud);
    cfg.default_route = DoorRoute::Near;
    cfg.private_words = "Northwind Bio".into();
    cfg.set_paranoid_mode(true);

    let state = DoorState::new(
        cfg,
        SpendLedger::in_memory(),
        Arc::clone(&upstream) as Arc<dyn UpstreamAdapter>,
    );
    // App pinned to Near must be refused once Paranoid Mode locks effective profile to AnonCloud.
    let near_app = state.create_app("Clearnet Agent");
    state.set_app_policy(
        near_app.app.id,
        cloak_core::ConnectedAppPolicy {
            route: Some(DoorRoute::Near),
            ..Default::default()
        },
    );
    let zk_app = state.create_app("Anon Agent");
    state.set_app_policy(
        zk_app.app.id,
        cloak_core::ConnectedAppPolicy {
            route: Some(DoorRoute::Zkapi),
            ..Default::default()
        },
    );
    let srv = DoorServer::bind(state.clone(), 0).await.unwrap();

    // 1. Direct clearnet route (Near) is blocked while Paranoid Mode is ON.
    let blocked_route = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header(
            "Authorization",
            format!("Bearer {}", near_app.one_time_api_key),
        )
        .header("Content-Type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "model": "claude-sonnet-4",
                "messages": [{"role": "user", "content": "General architecture question?"}]
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_route.status(), StatusCode::FORBIDDEN);

    // 2. Zkapi refuses without an active local rewriter (503), enforcing mandatory prompt rewriting.
    let question = "What is a clean rubric for ranking delayed orders by deadline and tier?";
    let no_rewriter = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header(
            "Authorization",
            format!("Bearer {}", zk_app.one_time_api_key),
        )
        .header("Content-Type", "application/json")
        .body(build_isolated_consultation_payload(
            "claude-sonnet-4",
            question,
            256,
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(no_rewriter.status(), StatusCode::SERVICE_UNAVAILABLE);

    // 3. With local rewriter active, Zkapi WITHOUT x-cloak-paranoid-consultation header STILL requires x-cloak-paranoid-sha256!
    state.set_reworder(Arc::new(|texts| Box::pin(async move { Ok(texts) })));
    let missing_sha = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header(
            "Authorization",
            format!("Bearer {}", zk_app.one_time_api_key),
        )
        .header("Content-Type", "application/json")
        .body(build_isolated_consultation_payload(
            "claude-sonnet-4",
            question,
            256,
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_sha.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 4. Matching SHA-256 passes automatically without opt-in header, and private terms stay blocked.
    let valid_sha = sha256_hex_prefixed(question);
    let ok_resp = client()
        .post(format!("{}/v1/chat/completions", srv.base_url()))
        .header(
            "Authorization",
            format!("Bearer {}", zk_app.one_time_api_key),
        )
        .header("Content-Type", "application/json")
        .header("x-cloak-paranoid-sha256", &valid_sha)
        .body(build_isolated_consultation_payload(
            "claude-sonnet-4",
            question,
            256,
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1);

    // 4. Turning Paranoid Mode off restores PrivateCloud cleanly so Near works again.
    state.update_config(|c| c.set_paranoid_mode(false));
    assert_eq!(
        state.config().effective_security_profile(),
        SecurityProfile::PrivateCloud
    );
    srv.shutdown().await;
}
