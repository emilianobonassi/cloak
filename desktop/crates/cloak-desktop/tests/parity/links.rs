//! GPUI's test platform records open_url without handing anything to the OS.
use super::*;
use cloak_desktop_service::domains::yukon::{YukonOfflineCache, YukonTrack};
use gpui_kit as gpui;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{InputEvent as _, MouseButton, MouseDownEvent, MouseUpEvent, px, size};

fn online_service(dir: &TempDir) -> DesktopService {
    let service = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    for event in [
        LifecycleEvent::UnlockWithFreshPresence,
        LifecycleEvent::SecurityProfileChanged(SecurityProfile::PrivateCloud),
        LifecycleEvent::UnlockWithFreshPresence,
    ] {
        service.handle_lifecycle_event(event).unwrap();
    }
    service
}

fn navigate(
    cx: &mut TestAppContext,
    service: &DesktopService,
    route: &str,
) -> (VisualTestContext, Entity<WorkspaceWindow>) {
    let (mut window, view) = open_test_workspace(cx, service.clone());
    window.simulate_resize(size(px(1440.), px(1440.)));
    window.update(|w, cx| {
        assert!(view.update(cx, |v, cx| v.apply_deep_link(route, w, cx)));
        w.render_frame(cx);
    });
    window.run_until_parked();
    assert_eq!(cx.opened_url(), None);
    (window, view)
}

fn change_session(service: &DesktopService, event: LifecycleEvent) {
    service.handle_lifecycle_event(event).unwrap();
    if service.snapshot().unwrap().locked {
        service
            .handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence)
            .unwrap();
    }
    assert!(!service.snapshot().unwrap().locked);
}

#[gpui_kit::test]
fn regents_browser(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let service = online_service(&dir);
    let (mut window, view) = navigate(cx, &service, "cloak://regents/patchbay");
    let confirm = "regents-ext-confirm";
    window.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.stage_regents_fixture_url("https://regents.sh.invalid/patchbay/app", cx);
        });
        w.render_frame(cx);
        assert_eq!(w.find(confirm).disabled(), Some(true));
        w.click(confirm, cx);
        w.click("regents-ext-cancel", cx);
        assert!(w.try_find(confirm).is_none());
        w.click("regents-open-web", cx);
        assert_ne!(w.find(confirm).disabled(), Some(true));
        w.click("regents-ext-cancel", cx);
        assert!(w.try_find(confirm).is_none());
    });
    assert_eq!(cx.opened_url(), None);

    window.update(|w, cx| {
        w.click("regents-open-web", cx);
        assert_ne!(w.find(confirm).disabled(), Some(true));
        change_session(&service, LifecycleEvent::OfflineEnforced(true));
        assert!(service.snapshot().unwrap().offline_session_enforced);
        // The confirmation was rendered before the workspace observed Offline Session.
        w.click(confirm, cx);
        assert!(w.try_find(confirm).is_none());
        view.update(cx, |v, cx| v.poll_service_and_chat(cx));
        w.render_frame(cx);
        assert_eq!(w.find("regents-open-web").disabled(), Some(true));
    });
    assert_eq!(cx.opened_url(), None);
    change_session(&service, LifecycleEvent::OfflineEnforced(false));
    window.update(|w, cx| {
        view.update(cx, |v, cx| v.poll_service_and_chat(cx));
        w.click("regents-open-web", cx);
        assert_ne!(w.find(confirm).disabled(), Some(true));
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| {
        w.click(confirm, cx);
        assert!(w.try_find(confirm).is_none());
    });
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://regents.sh/patchbay/app")
    );
    let id = "tauri.command.open_regents_url";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::links::regents_browser");
}

#[gpui_kit::test]
fn yukon_browser(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let service = online_service(&dir);
    let approved = "https://www.yukon.org/leaderboard";
    let track = |id, title: &str, url: &str| YukonTrack {
        id: uuid::Uuid::from_u128(id),
        title: title.into(),
        name: title.into(),
        status: "open".into(),
        source_url: Some(url.into()),
        ..Default::default()
    };
    service
        .yukon_save_offline_cache(&YukonOfflineCache {
            tracks: vec![
                track(1, "Unrelated", "https://www.yukon.org.invalid/leaderboard"),
                track(2, "Public", approved),
            ],
            ..Default::default()
        })
        .unwrap();
    let (mut window, view) = navigate(cx, &service, "cloak://work/yukon");
    let source = "yukon-open-source";
    window.update(|w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find(source).disabled(), Some(true));
        w.click(source, cx);
        w.click("yukon-select-track-1", cx);
        assert_ne!(w.find(source).disabled(), Some(true));
    });
    assert_eq!(cx.opened_url(), None);

    for profile in [SecurityProfile::LocalOnly, SecurityProfile::AnonCloud] {
        window.update(|w, cx| {
            change_session(&service, LifecycleEvent::SecurityProfileChanged(profile));
            assert_eq!(service.snapshot().unwrap().security_profile, profile);
            w.click(source, cx);
            view.update(cx, |v, cx| v.poll_service_and_chat(cx));
            w.render_frame(cx);
            assert_eq!(w.find(source).disabled(), Some(true));
            assert_eq!(w.find("yukon-open-web").disabled(), Some(true));
            change_session(
                &service,
                LifecycleEvent::SecurityProfileChanged(SecurityProfile::PrivateCloud),
            );
            view.update(cx, |v, cx| v.poll_service_and_chat(cx));
            w.render_frame(cx);
            assert_ne!(w.find(source).disabled(), Some(true));
        });
        assert_eq!(cx.opened_url(), None);
    }
    window.update(|w, cx| {
        change_session(&service, LifecycleEvent::OfflineEnforced(true));
        assert!(service.snapshot().unwrap().offline_session_enforced);
        w.click(source, cx);
        change_session(&service, LifecycleEvent::OfflineEnforced(false));
        view.update(cx, |v, cx| v.poll_service_and_chat(cx));
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| {
        service
            .handle_lifecycle_event(LifecycleEvent::SessionLock)
            .unwrap();
        assert!(service.snapshot().unwrap().locked);
        w.click("yukon-open-web", cx);
        change_session(&service, LifecycleEvent::UnlockWithFreshPresence);
        view.update(cx, |v, cx| v.poll_service_and_chat(cx));
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| w.click(source, cx));
    assert_eq!(cx.opened_url().as_deref(), Some(approved));
    window.update(|w, cx| w.click("yukon-open-web", cx));
    assert_eq!(cx.opened_url().as_deref(), Some("https://www.yukon.org/"));
    let id = "tauri.command.open_yukon_url";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::links::yukon_browser");
}

const OPEN_DEVICE: &str = "regents-open-pkce-url";

// Keep the painted button's listener until release, even if its challenge changes.
fn press_device_link(
    w: &mut Window,
    cx: &mut gpui::App,
    before_release: impl FnOnce(&mut gpui::App),
) {
    w.hover(OPEN_DEVICE, cx);
    let button = w.find(OPEN_DEVICE);
    assert!(button.visible());
    assert_ne!(button.disabled(), Some(true));
    let position = button.bounds().center();
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..Default::default()
    };
    w.dispatch_event(down.to_platform_input(), cx);
    w.render_frame(cx);
    before_release(cx);
    let up = MouseUpEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..Default::default()
    };
    w.dispatch_event(up.to_platform_input(), cx);
    w.render_frame(cx);
}

#[gpui_kit::test]
fn device_link_browser(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let service = online_service(&dir);
    let (mut window, view) = navigate(cx, &service, "cloak://regents/techtree");
    let now = chrono::Utc::now().timestamp();
    let original = "https://regents.sh/link?id=first&c=ABC";
    let current = "https://regents.sh/link?id=second&c=XYZ";
    let pending = |cx: &mut gpui::App, id: &str, url: &str, expires| {
        view.update(cx, |v, cx| {
            v.install_regents_device_link_fixture(id, url, expires, cx);
        });
    };
    window.update(|w, cx| {
        pending(cx, "first", original, now + 120);
        w.render_frame(cx);
        assert_ne!(w.find(OPEN_DEVICE).disabled(), Some(true));
        w.click("regents-cancel-pkce", cx);
        assert!(w.try_find(OPEN_DEVICE).is_none());
        assert!(w.find("regents-start-pkce").visible());
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| {
        pending(cx, "first", original, now + 120);
        press_device_link(w, cx, |cx| pending(cx, "first", original, now));
        assert_eq!(w.find(OPEN_DEVICE).disabled(), Some(true));
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| {
        pending(cx, "first", original, now + 120);
        press_device_link(w, cx, |cx| pending(cx, "first", current, now + 120));
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| {
        pending(cx, "first", original, now + 120);
        press_device_link(w, cx, |cx| pending(cx, "second", current, now + 120));
    });
    assert_eq!(cx.opened_url(), None);
    window.update(|w, cx| press_device_link(w, cx, |_| {}));
    assert_eq!(cx.opened_url().as_deref(), Some(current));
    let id = "tauri.command.regents_account::open_regents_device_link_browser";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::links::device_link_browser");
}
