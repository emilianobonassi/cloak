use super::*;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::atomic::Ordering;

#[gpui_kit::test]
fn update_stops_import_and_session_before_handoff(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let service = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    let (mut ui, view) = open_test_workspace(cx, service.clone());
    unlock_if_locked(&service, &mut ui, &view);
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = occupied.local_addr().unwrap().port();
    let start = |port| {
        service.door_gateway_apply_config(DoorGatewayConfig {
            enabled: Some(true),
            paused: Some(false),
            port,
            ..Default::default()
        })
    };
    let failed = start(Some(port));
    assert!(!failed.running && failed.last_error.is_some() && failed.bound_port.is_none());
    drop(occupied);
    let running = start(None);
    assert_eq!(running.bound_port, Some(port));
    assert!(running.running);
    let before = service.snapshot().unwrap();
    assert!(service.open_owner_review("p1").is_ok());
    let (cancel, done) =
        ui.update(|_, cx| view.update(cx, |v, cx| v.stage_active_import_fixture(cx)));
    assert!(!cancel.load(Ordering::Acquire));
    let worker = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !cancel.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline, "import still active");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(done);
    });
    let drain = ui.update(|_, cx| cloak_desktop::updater::stop_workspace_imports(cx));
    smol::block_on(drain);
    worker.join().unwrap();
    service
        .handle_lifecycle_event(LifecycleEvent::PreparingForExit)
        .unwrap();
    let after = service.snapshot().unwrap();
    assert!(after.locked && after.service_generation > before.service_generation);
    assert!(service.open_owner_review("p1").is_err());
    assert!(!service.publish_progress("p3", 50, before.service_generation));
    assert_eq!(service.worker_broadcast_count(), 0);
    let stopped = service.door_gateway_snapshot();
    assert!(!stopped.running && stopped.bound_port.is_none());
    let _released = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    emit_pass(
        "tauri.command.prepare_for_update",
        "parity_ui_contracts::exit::update_stops_import_and_session_before_handoff",
    );
}
