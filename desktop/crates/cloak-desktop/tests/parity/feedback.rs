use super::*;
use gpui_kit::http_client::{FakeHttpClient, Method, Response};
use smol::io::AsyncReadExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

fn open_feedback(
    cx: &mut TestAppContext,
    svc: &DesktopService,
) -> (VisualTestContext, Entity<WorkspaceWindow>) {
    let (mut vcx, view) = open_test_workspace(cx, svc.clone());
    vcx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(1200.)));
    unlock_if_locked(svc, &mut vcx, &view);
    vcx.update(|window, cx| {
        assert!(view.update(cx, |v, cx| v.apply_deep_link(
            "cloak://settings/feedback",
            window,
            cx
        )));
        window.render_frame(cx);
        assert!(window.find("settings-feedback-open").visible());
    });
    vcx.run_until_parked();
    (vcx, view)
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.update(|window, cx| window.click(id, cx));
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
}

fn notice(vcx: &mut VisualTestContext) -> String {
    vcx.update(|window, cx| {
        assert!(!window.has_active_dialog(cx));
        window
            .find("diagnostic-actions")
            .description()
            .unwrap_or_default()
            .to_owned()
    })
}

#[gpui_kit::test]
fn latest_crash(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let svc = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let reports = svc
        .disposable_apps_home()
        .join("Library/Logs/DiagnosticReports");
    assert!(reports.starts_with(root.path()));
    let (mut vcx, _view) = open_feedback(cx, &svc);
    let inspect = |vcx: &mut VisualTestContext| {
        click(vcx, "settings-check-crash");
        let result = notice(vcx);
        for private in [
            "private-name",
            "person@example.com",
            "private-stack",
            "DiagnosticReports",
        ] {
            assert!(!result.contains(private));
        }
        result
    };
    assert!(inspect(&mut vcx).contains("No recent Cloak crash report"));
    fs::create_dir_all(&reports).unwrap();
    fs::write(reports.join("Unrelated.ips"), b"other app").unwrap();
    let older = reports.join("Cloak-older.crash");
    fs::write(&older, b"older sample").unwrap();
    let set_age = |seconds| {
        OpenOptions::new()
            .write(true)
            .open(&older)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(seconds))
            .unwrap();
    };
    set_age(8 * 86_400);
    assert!(inspect(&mut vcx).contains("No recent Cloak crash report"));
    set_age(60);
    assert!(inspect(&mut vcx).contains("Latest Cloak crash report · 12 bytes"));

    let sample = reports.join("RegentsCloak-private-name.ips");
    fs::create_dir(&sample).unwrap();
    let failure = inspect(&mut vcx);
    assert!(failure.contains("Couldn’t read the crash report"));
    assert!(!failure.contains("No recent"));
    fs::remove_dir(&sample).unwrap();
    let raw = br#"{"app_name":"RegentsCloak"}
{"procName":"RegentsCloak","threads":[{"name":"private-stack"}],"user":"person@example.com"}"#;
    fs::write(&sample, raw).unwrap();
    let summary = inspect(&mut vcx);
    assert!(summary.contains(&format!("Latest Cloak crash report · {} bytes", raw.len())));
    assert!(!summary.contains("Couldn’t read"));
    assert_eq!(fs::read(&sample).unwrap(), raw);
    #[cfg(unix)]
    {
        let elsewhere = root.path().join("elsewhere");
        fs::rename(&reports, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &reports).unwrap();
        assert!(inspect(&mut vcx).contains("Couldn’t read the crash report"));
    }
    assert!(vcx.opened_url().is_none());
    emit_pass(
        "tauri.command.diagnostics::check_latest_crash",
        "parity_ui_contracts::feedback::latest_crash",
    );
}

#[gpui_kit::test]
fn simulated_submit(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let svc = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = requests.clone();
    cx.update(|cx| {
        cx.set_http_client(FakeHttpClient::create(move |mut request| {
            let captured = captured.clone();
            async move {
                assert_eq!(request.method(), Method::POST);
                assert_eq!(request.uri(), "/api/feedback");
                let mut bytes = Vec::new();
                request.body_mut().read_to_end(&mut bytes).await?;
                let mut log = captured.lock().unwrap();
                log.push(serde_json::from_slice::<Value>(&bytes)?);
                let (status, ok) = match log.len() {
                    1 => (429, true),
                    2 => (200, false),
                    3 => (200, true),
                    _ => panic!("unexpected submission"),
                };
                let reply = json!({"ok": ok, "message": "private-reply", "id": "private-id"});
                Ok(Response::builder()
                    .status(status)
                    .body(reply.to_string().into())?)
            }
        }));
    });
    let (mut vcx, _view) = open_feedback(cx, &svc);
    let before = notice(&mut vcx);
    click(&mut vcx, "settings-feedback-open");
    vcx.update(|window, cx| {
        assert!(window.has_active_dialog(cx));
        assert_eq!(
            window.find("settings-feedback-simulate").disabled(),
            Some(true)
        );
        window.input("Review failed for person@example.com at 192.0.2.45", cx);
    });
    vcx.run_until_parked();
    let preview = vcx.update(|window, cx| {
        window.render_frame(cx);
        let text = window
            .find("feedback-scrubbed-preview")
            .description()
            .unwrap()
            .to_owned();
        assert!(text.contains("Review failed"), "{text}");
        assert!(!text.contains("person@example.com") && !text.contains("192.0.2.45"));
        assert_eq!(
            window.find("settings-feedback-done").label(),
            Some("Cancel")
        );
        text
    });
    click(&mut vcx, "settings-feedback-done");
    assert_eq!(notice(&mut vcx), before);
    assert!(requests.lock().unwrap().is_empty());
    assert!(vcx.opened_url().is_none());

    for attempt in 1..=3 {
        click(&mut vcx, "settings-feedback-open");
        vcx.update(|window, _| {
            assert_eq!(
                window
                    .find("feedback-scrubbed-preview")
                    .description()
                    .unwrap()
                    .to_owned(),
                preview
            );
            assert_ne!(
                window.find("settings-feedback-simulate").disabled(),
                Some(true)
            );
        });
        assert_eq!(requests.lock().unwrap().len(), attempt - 1);
        click(&mut vcx, "settings-feedback-simulate");
        let result = notice(&mut vcx);
        assert_eq!(result.contains("Simulation succeeded"), attempt == 3);
        assert_eq!(result.contains("Try again"), attempt != 3);
        for private in [
            "private-reply",
            "private-id",
            "Review failed",
            "person@example.com",
            "192.0.2.45",
        ] {
            assert!(!result.contains(private));
        }
        let log = requests.lock().unwrap();
        assert_eq!(log.len(), attempt);
        assert_eq!(log[attempt - 1], json!({"message": preview}));
    }
    assert!(vcx.opened_url().is_none());
    emit_pass(
        "tauri.command.feedback::submit_cloak_feedback",
        "parity_ui_contracts::feedback::simulated_submit",
    );
}
