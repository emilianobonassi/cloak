use super::*;
use gpui_kit::http_client::{AsyncBody, FakeHttpClient, Response};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn refresh(ui: &mut VisualTestContext, result_id: &'static str) {
    ui.update(|window, cx| {
        assert_ne!(window.find("antseed-refresh").disabled(), Some(true));
        window.click("antseed-refresh", cx);
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ui.run_until_parked();
        if ui.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(result_id).is_some_and(|row| row.visible())
                && window.find("antseed-refresh").disabled() != Some(true)
        }) {
            return;
        }
        assert!(Instant::now() < deadline, "waiting for {result_id}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn refresh_antscan_marketplace(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let service = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let cache = root.path().join("antseed/market-cache.json");
    let known = json!({
        "status": "live",
        "updatedAt": 1_700_000_000_000_i64,
        "offerings": [
            {
                "offerId": "oak",
                "service": "oak-7b",
                "serviceDisplayName": "Oak",
                "sellerName": "North",
                "inputUsdPerMillion": 1,
                "outputUsdPerMillion": 2
            },
            {
                "offerId": "pine",
                "service": "pine-9b",
                "serviceDisplayName": "Pine",
                "sellerName": "South",
                "inputUsdPerMillion": 3,
                "outputUsdPerMillion": 4
            }
        ]
    });
    let empty = json!({"status": "live", "updatedAt": 1_700_000_060_000_i64, "offerings": []});
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let client = FakeHttpClient::create(move |request| {
        let mut calls = recorded.lock().unwrap();
        calls.push(format!("{} {}", request.method(), request.uri()));
        let feed = if calls.len() == 1 { &known } else { &empty };
        let bytes = serde_json::to_vec(feed).unwrap();
        async move { Ok(Response::new(AsyncBody::from(bytes))) }
    });
    let (mut ui, view) = open_test_workspace(cx, service.clone());
    ui.simulate_resize(size(px(1600.), px(2400.)));
    switch_to_unlocked_private_cloud(&service, &mut ui, &view);
    ui.update(|window, cx| {
        cx.set_http_client(client);
        let session = view.read(cx).session_state(cx);
        assert_eq!(session.security_profile, SecurityProfile::PrivateCloud);
        assert!(!session.locked && !session.offline_session_enforced);
        let url = "cloak://work/antseed";
        assert!(view.update(cx, |v, cx| v.apply_deep_link(url, window, cx)));
        window.render_frame(cx);
    });
    ui.run_until_parked();
    ui.update(|window, cx| {
        window.click("antseed-tab-1", cx);
        assert_eq!(
            window.find("antseed-market-empty").label(),
            Some("Select Refresh to load offers from Antscan.")
        );
        assert!(window.try_find("antseed-offer-use-0").is_none());
    });
    assert!(!cache.exists());
    assert!(requests.lock().unwrap().is_empty());

    let request = "GET https://antscan.co/api/marketplace?limit=5000";
    refresh(&mut ui, "antseed-offer-use-0");
    assert_eq!(*requests.lock().unwrap(), [request]);
    let saved: Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
    assert_eq!(saved["offers"][0]["id"], "oak");
    assert_eq!(saved["offers"][1]["id"], "pine");
    ui.update(|window, cx| {
        assert!(window.try_find("antseed-market-empty").is_none());
        let labels = [
            "Use offer · Oak · oak-7b · North",
            "Use offer · Pine · pine-9b · South",
        ];
        for (index, label) in labels.into_iter().enumerate() {
            let offer = window.find(format!("antseed-offer-use-{index}"));
            assert!(offer.visible());
            assert_eq!(offer.label(), Some(label));
        }
        window.click("antseed-net-filter-1", cx);
        assert_eq!(
            window.find("antseed-market-empty").label(),
            Some("No offers match the current filters.")
        );
        window.click("antseed-net-filter-0", cx);
        assert!(window.find("antseed-offer-use-0").visible());
    });

    refresh(&mut ui, "antseed-market-empty");
    assert_eq!(*requests.lock().unwrap(), [request, request]);
    let saved = fs::read(&cache).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&saved).unwrap(),
        json!({"status": "live", "updatedAt": 1_700_000_060_000_i64, "offers": []})
    );
    ui.update(|window, cx| {
        assert_eq!(
            window.find("antseed-market-empty").label(),
            Some("Antscan returned no offers. Try refreshing later.")
        );
        assert!(window.try_find("antseed-offer-use-0").is_none());
        assert!(window.try_find("antseed-offer-use-1").is_none());

        // Try the still-enabled button before the workspace learns the session went offline.
        service
            .handle_lifecycle_event(LifecycleEvent::OfflineEnforced(true))
            .unwrap();
        service
            .handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence)
            .unwrap();
        window.click("antseed-refresh", cx);
        assert_ne!(window.find("antseed-refresh").disabled(), Some(true));
        view.update(cx, |v, cx| v.poll_service_and_chat(cx));
    });
    ui.run_until_parked();
    ui.update(|window, cx| {
        window.render_frame(cx);
        let session = view.read(cx).session_state(cx);
        assert!(!session.locked && session.offline_session_enforced);
        assert_eq!(window.find("antseed-refresh").disabled(), Some(true));
        window.click("antseed-refresh", cx);
    });
    ui.run_until_parked();
    assert_eq!(*requests.lock().unwrap(), [request, request]);
    assert_eq!(fs::read(&cache).unwrap(), saved);
    emit_pass(
        "tauri.command.fetch_antscan_marketplace",
        "parity_ui_contracts::market::refresh_antscan_marketplace",
    );
}
