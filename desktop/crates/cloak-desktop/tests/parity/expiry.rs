use super::*;
use gpui_kit::test::TestWindowExt as _;

#[gpui_kit::test]
fn test_alert_respects_notification_permission(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let service = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let (mut ui, view) = open_test_workspace(cx, service.clone());
    unlock_if_locked(&service, &mut ui, &view);
    ui.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(3400.)));
    ui.update(|w, cx| {
        let navigate = |url: &str, w: &mut Window, cx: &mut gpui::App| {
            assert!(view.update(cx, |v, cx| v.apply_deep_link(url, w, cx)));
            w.render_frame(cx);
        };
        navigate("cloak://settings/notifications", w, cx);
        w.click("notif-master", cx);
        assert_eq!(w.find("notif-send-test").disabled(), Some(true));
        navigate("cloak://settings/status-proofs", w, cx);
        w.click("settings-open-proofs", cx);
        let before = service.snapshot().unwrap();
        let proof_button = "settings-verify-trust-bundle";
        assert!(w.find(proof_button).visible());
        w.click(proof_button, cx);
        w.render_frame(cx);
        let bundle = rendered_preview(w, "trust-bundle-preview");
        assert!(!bundle.is_empty());
        w.click("settings-expiry-test", cx);
        w.render_frame(cx);
        assert!(
            w.find("settings-expiry-test")
                .label()
                .unwrap()
                .contains("Notifications are off")
        );
        let note = view
            .read(cx)
            .host_readonly_state(cx)
            .last_notification
            .unwrap();
        assert_eq!(note.id, "sh.regents.cloak.expiry.test");
        assert!(note.suppressed && note.title.contains("Test"));
        assert_eq!(note.category, "security");
        assert!(note.body.contains("No proofs have changed"));
        assert!(w.find(proof_button).visible());
        assert_eq!(rendered_preview(w, "trust-bundle-preview"), bundle);
        let after = service.snapshot().unwrap();
        assert_eq!(before.service_generation, after.service_generation);
        assert_eq!(before.policy_epoch, after.policy_epoch);
        assert_eq!(before.cursor_seq, after.cursor_seq);
    });
    emit_pass(
        "tauri.command.trust_proofs::send_expiry_test_alert",
        "parity_ui_contracts::expiry::test_alert_respects_notification_permission",
    );
}
