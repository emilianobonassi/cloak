use super::*;
use chrono::Utc;
use cloak_core::permissions::{
    ContextPermissionScope, PermissionCenter, PermissionCheckOutcome, PermissionDuration,
};
use cloak_desktop_service::domains::door_gateway::ConnectedActivity;

#[test]
fn allowed_and_denied_activity() {
    let dir = TempDir::new().unwrap();
    let service = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    let generation = service
        .handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence)
        .unwrap()
        .service_generation;
    assert!(
        service
            .list_unified_activity(generation)
            .unwrap()
            .is_empty()
    );

    let mut center = PermissionCenter::open(dir.path());
    let app = uuid::Uuid::new_v4();
    let name = "Notes reader@example.invalid";
    let read = ContextPermissionScope::ReadProjects;
    let publish = ContextPermissionScope::ExternalPublication;
    let grant = center
        .grant(
            app,
            name,
            read,
            PermissionDuration::Once,
            vec![],
            Utc::now(),
        )
        .unwrap();
    let setup = center.list_audit();
    assert_eq!(setup.len(), 1);
    let allowed = center.check_and_consume(app, name, read, Utc::now());
    assert_eq!(allowed, PermissionCheckOutcome::Allowed { grant });
    assert!(matches!(
        center.check_and_consume(app, name, publish, Utc::now()),
        PermissionCheckOutcome::HardBlocked { .. }
    ));
    assert_eq!(center.last_persistence_error(), None);

    let audit = center.list_audit();
    let [denied, permitted, granted] = audit.as_slice() else {
        panic!("expected a grant, one allowed check and one blocked check");
    };
    assert_eq!(granted.id, setup[0].id);
    assert_eq!(denied.scope, publish);
    assert_eq!(denied.decision, "hard_blocked");
    assert_eq!(permitted.scope, read);
    assert_eq!(permitted.decision, "allowed");
    assert_ne!(denied.id, permitted.id);
    assert!(denied.timestamp >= permitted.timestamp && permitted.timestamp >= granted.timestamp);

    let check = |generation, denial_detail: &str| {
        let rows = service.list_unified_activity(generation).unwrap();
        assert_eq!(rows.len(), 3);
        for (row, expected) in rows.iter().zip([denied, permitted, granted]) {
            let ConnectedActivity::Permission(event) = row else {
                panic!("unexpected gateway request");
            };
            assert_eq!(event.id, expected.id);
            assert_eq!(event.timestamp, expected.timestamp);
            assert_eq!(event.app_id, app);
            assert_eq!(event.scope, expected.scope);
            assert_eq!(event.decision, expected.decision);
            assert_eq!(event.app_name, "Notes <redacted-email>");
            if event.id == denied.id {
                assert_eq!(event.detail, denial_detail);
            } else {
                assert_eq!(event.detail, expected.detail);
            }
        }
    };
    check(generation, &denied.detail);

    // Replay the actual decisions out of order, with a duplicate and a private detail.
    let path = dir.path().join("permissions/audit.json");
    let mut replay = audit.clone();
    replay[0].detail.push_str(" reader@example.invalid");
    let redacted = format!("{} <redacted-email>", denied.detail);
    replay.push(replay[0].clone());
    replay.sort_by_key(|event| event.timestamp);
    fs::write(&path, serde_json::to_vec(&replay).unwrap()).unwrap();
    check(generation, &redacted);

    service
        .handle_lifecycle_event(LifecycleEvent::SessionLock)
        .unwrap();
    assert!(service.list_unified_activity(generation).is_err());
    let unlocked = service
        .handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence)
        .unwrap();
    assert!(service.list_unified_activity(generation).is_err());
    check(unlocked.service_generation, &redacted);

    emit_pass(
        "tauri.command.parity_070::list_unified_activity",
        "parity_ui_contracts::activity::allowed_and_denied_activity",
    );
}
