use super::*;
use cloak_desktop_service::fake_worker::WorkerError;
use cloak_desktop_service::{FakeCustodyWorker, HostLedger, ServiceError, WorkerPrepBehavior};
use gpui_kit::test::TestWindowExt as _;

fn assert_no_wallet_dev_switch(window: &mut Window, scope: &'static str) {
    let controls = window.within(scope).elements();
    assert!(!controls.is_empty(), "No controls rendered in {scope}");
    for control in controls {
        let id = control.path().last().unwrap().to_string();
        if matches!(
            control.role(),
            Some(gpui::Role::Switch | gpui::Role::CheckBox)
        ) {
            assert!(
                scope == "settings-pane-developer"
                    && matches!(id.as_str(), "mig-sim-locked" | "dev-narrow-320"),
                "Unexpected switch in {scope}: {id}"
            );
        }
        // A button can also act as a toggle. Check its accessible name and identifier.
        let name = format!("{id} {}", control.label().unwrap_or_default())
            .to_ascii_lowercase()
            .replace(['-', '_'], " ");
        let dev = name
            .split_whitespace()
            .any(|s| matches!(s, "dev" | "developer"));
        let wallet = scope == "private-funds-surface"
            || name.contains("wallet")
            || name.contains("private funds");
        assert!(!(dev && wallet), "Developer control in {scope}: {id}");
    }
}

// Reopen the service's own mock worker to observe its persisted session boundary. The
// injected failure occurs after the session check and before even a simulated preparation.
fn probe_session(path: &Path, generation: u64) -> WorkerError {
    assert!(path.is_file());
    let mut worker = FakeCustodyWorker::open(path).unwrap();
    let id = "shielded-session-probe";
    let refusal = worker
        .prepare_in_custody(
            id,
            generation,
            "",
            "",
            0,
            &WorkerPrepBehavior::FailBeforePersist,
        )
        .unwrap_err();
    assert!(worker.query_by_attempt_id(id).unwrap().is_none());
    assert_eq!(worker.broadcast_count(), 0);
    refusal
}

#[gpui_kit::test]
fn shielded_wallet_dev_switch_retirement(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    // An existing empty ledger skips the pilot's sample positions and proposals.
    HostLedger::open(&dir.path().join("host_ledger.sqlite")).unwrap();
    let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    assert!(svc.is_fixture_mode());
    let worker = dir.path().join("fake_custody_worker.sqlite");
    let (mut vcx, view) = open_test_workspace(cx, svc.clone());
    let wallet_url = "cloak://shieldedwallet";
    let legacy_enable = "cloak://wheel/shielded_wallet_set_dev_enabled?enabled=true";
    vcx.update(|window, cx| {
        let settings = "cloak://settings/developer";
        assert!(view.update(cx, |v, cx| v.apply_deep_link(settings, window, cx)));
        window.render_frame(cx);
        assert!(window.find("settings-tab-developer").visible());
        assert_no_wallet_dev_switch(window, "settings-pane-developer");
        if !cloak_ui_kit::SHOW_BREAK_UI {
            assert!(window.try_find("dev-narrow-320").is_none());
        }

        assert!(view.update(cx, |v, cx| v.apply_deep_link(wallet_url, window, cx)));
        window.render_frame(cx);
        assert!(window.find("private-terms-accept").visible());
        assert_no_wallet_dev_switch(window, "private-funds-surface");
        window.click("private-terms-accept", cx);
        assert!(window.find("private-lock-wipe").visible());
        assert_no_wallet_dev_switch(window, "private-funds-surface");
    });

    assert!(ShellCommand::from_wheel_action("shielded_wallet_set_dev_enabled").is_none());
    for offline in [false, true] {
        let before = svc.snapshot().unwrap();
        assert!(!before.locked && !before.offline_session_enforced);
        assert!(before.positions.is_empty() && before.inbox.is_empty());
        assert_eq!(before.security_profile, SecurityProfile::LocalOnly);
        let generation = before.service_generation;
        let presence = svc
            .request_owner_presence("Fixture session", generation)
            .unwrap();
        assert!(matches!(
            probe_session(&worker, generation),
            WorkerError::PrepFailed(_)
        ));

        vcx.update(|window, cx| {
            if offline {
                svc.handle_lifecycle_event(LifecycleEvent::OfflineEnforced(true))
                    .unwrap();
                view.update(cx, |v, cx| v.poll_service_and_chat(cx));
            } else {
                window.click("private-lock-wipe", cx);
            }
            window.render_frame(cx);
            assert!(window.find("wallet-unlock-btn").visible());
            assert!(window.try_find("private-lock-wipe").is_none());
            assert!(!view.update(cx, |v, cx| v.apply_deep_link(wallet_url, window, cx)));
        });
        let locked = svc.snapshot().unwrap();
        assert!(locked.locked && locked.service_generation > generation);
        assert_eq!(locked.offline_session_enforced, offline);
        assert!(matches!(
            probe_session(&worker, generation),
            WorkerError::SessionFenced { provided, min_valid }
                if provided == generation && min_valid == locked.service_generation
        ));
        assert!(matches!(
            svc.handle_lifecycle_event(LifecycleEvent::UnlockWithVerifiedPresence(presence)),
            Err(ServiceError::PresenceFailed(_))
        ));
        let widen = LifecycleEvent::SecurityProfileChanged(SecurityProfile::PrivateCloud);
        assert!(matches!(
            svc.handle_lifecycle_event(widen),
            Err(ServiceError::ExecutionBlocked(_))
        ));
        assert!(svc.snapshot().unwrap().locked);

        let fresh = svc
            .request_owner_presence("Fixture recovery", locked.service_generation)
            .unwrap();
        svc.handle_lifecycle_event(LifecycleEvent::UnlockWithVerifiedPresence(fresh))
            .unwrap();
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| v.poll_service_and_chat(cx));
            assert!(view.update(cx, |v, cx| v.apply_deep_link(wallet_url, window, cx)));
            assert!(!view.update(cx, |v, cx| v.apply_deep_link(legacy_enable, window, cx)));
            if offline {
                let enable = ShellCommand::SetSecurityProfile(ShellSecurityProfile::PrivateCloud);
                assert!(!view.update(cx, |v, cx| v.dispatch_shell_command(enable, window, cx)));
            }
            window.render_frame(cx);
            assert!(window.find("private-lock-wipe").visible());
            window.click("private-open-audit", cx);
            assert_eq!(window.find("pf-audit-refresh").disabled(), Some(true));
            assert_no_wallet_dev_switch(window, "private-funds-surface");
            window.click("private-audit-modal-close", cx);
        });
        let current = svc.snapshot().unwrap();
        assert!(!current.locked && current.service_generation > locked.service_generation);
        assert_eq!(current.security_profile, SecurityProfile::LocalOnly);
        assert_eq!(current.offline_session_enforced, offline);
        let posture =
            svc.evaluate_rail_posture(PrivateFundsRailId::PrivacyPoolsV2, false, false, false);
        assert!(!posture.network_allowed && !posture.writes_allowed);
        assert_eq!(
            posture.status_code,
            if offline {
                "offline_session_enforced"
            } else {
                "local_only_profile"
            }
        );
        assert!(matches!(
            probe_session(&worker, generation),
            WorkerError::SessionFenced { .. }
        ));
    }
    assert_eq!(svc.worker_broadcast_count(), 0);

    // The integration test links a fixture service even when the desktop UI uses public flags.
    if !cloak_ui_kit::SHOW_BREAK_UI && !cfg!(feature = "fixture-pilot") {
        let row = "tauri.command.shielded_wallet::shielded_wallet_set_dev_enabled";
        assert!(matrix_ids_for_category("tauri.command").contains(row));
        emit_pass(
            row,
            "parity_ui_contracts::shielded::shielded_wallet_dev_switch_retirement",
        );
    }
}
