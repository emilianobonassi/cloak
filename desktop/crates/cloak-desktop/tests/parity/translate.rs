use super::*;

fn local_page(
    cx: &mut TestAppContext,
    svc: &DesktopService,
    sub: LocalSubRoute,
) -> (VisualTestContext, Entity<WorkspaceWindow>) {
    let (mut vcx, view) = open_test_workspace(cx, svc.clone());
    vcx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(3200.)));
    unlock_if_locked(svc, &mut vcx, &view);
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.navigate_destination(CloakDestination::Local { sub }, window, cx);
        });
        window.render_frame(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    (vcx, view)
}

#[gpui_kit::test]
fn offline_translation(cx: &mut TestAppContext) {
    use cloak_desktop_service::domains::voice::ManagedLlamaConfig;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    let (mut vcx, _view) = local_page(cx, &svc, LocalSubRoute::Voice);
    let source = "Guten Morgen!";
    vcx.update(|window, cx| {
        assert!(window.find("translate-input").visible());
        window.click("translate-input", cx);
        window.input(source, cx);
        assert_eq!(window.find("translate-run").disabled(), Some(true));
        let message = rendered_preview(window, "voice-section-translate");
        assert!(message.contains("Start a local model"));
    });

    // Only the worker process is a stand-in. Cloak owns its launch, port and health check.
    let worker = dir.path().join("local-worker.py");
    fs::write(
        &worker,
        r#"#!/usr/bin/env python3
import json, sys, pathlib
from http.server import BaseHTTPRequestHandler
from socketserver import TCPServer

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200 if self.path == "/health" else 404)
        self.end_headers()

    def do_POST(self):
        if self.path != "/v1/chat/completions":
            return self.send_error(404)
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        with open(pathlib.Path(__file__).parent / "requests.jsonl", "a") as log:
            print(json.dumps(body), file=log)
        answer = {"role": "assistant", "content": "Good morning!"}
        reply = {"model": "local-test", "choices": [{"message": answer, "finish_reason": "stop"}]}
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(reply).encode())

assert sys.argv[sys.argv.index("--host") + 1] == "127.0.0.1"
port = int(sys.argv[sys.argv.index("--port") + 1])
TCPServer(("127.0.0.1", port), Handler).serve_forever()
"#,
    )
    .unwrap();
    #[cfg(unix)]
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
    #[cfg(windows)]
    let worker = {
        let launcher = worker.with_extension("cmd");
        fs::write(&launcher, r#"@python -I -B -S "%~dp0local-worker.py" %*"#).unwrap();
        launcher
    };
    let weights = dir.path().join("fixture.gguf");
    fs::write(&weights, b"fixture").unwrap();
    let mut config = ManagedLlamaConfig::new("fixture", "local-test", weights);
    config.binary_override = Some(worker);
    let managed = svc.fixture_managed_model();
    svc.runtime_bridge()
        .block_on(managed.start(config))
        .unwrap();
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.click("translate-pair-2", cx);
        assert_eq!(window.find("translate-pair-2").selected(), Some(true));
        window.click("translate-run", cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.render_frame(cx);
        assert!(rendered_preview(window, "voice-section-translate").contains("Good morning!"));
        assert_eq!(window.find("translate-input").value(), Some(source));
        window.click("translate-pair-1", cx);
        let refusal = rendered_preview(window, "voice-section-translate");
        assert!(refusal.contains("unsupported") && refusal.contains("Japanese"));
        assert!(!refusal.contains("Good morning!"));
        assert_eq!(window.find("translate-run").disabled(), Some(true));
        assert_eq!(window.find("translate-input").value(), Some(source));
        window.click("translate-pair-2", cx);
        assert_ne!(window.find("translate-run").disabled(), Some(true));
        let cleared = rendered_preview(window, "voice-section-translate");
        assert!(!cleared.contains("unsupported") && !cleared.contains("Good morning!"));
    });
    managed.stop();
    vcx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("translate-run").disabled(), Some(true));
        assert_eq!(window.find("translate-input").value(), Some(source));
    });
    let requests = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    assert_eq!(requests.lines().count(), 1);
    let request: Value = serde_json::from_str(&requests).unwrap();
    assert_eq!(request["model"], "local-test");
    let messages = &request["messages"];
    assert_eq!(messages[0]["role"], "system");
    let direction = messages[0]["content"].as_str().unwrap();
    assert!(direction.contains("German into English"));
    assert_eq!(messages[1], json!({"role": "user", "content": source}));
    emit_pass(
        "tauri.command.attachments::translate_workspace_text",
        "parity_ui_contracts::translate::offline_translation",
    );
}

#[cfg(feature = "fixture-pilot")]
#[gpui_kit::test]
fn reveal_overrides(cx: &mut TestAppContext) {
    static CALLS: Mutex<Vec<Vec<PathBuf>>> = Mutex::new(Vec::new());
    CALLS.lock().unwrap().clear();
    let dir = TempDir::new().unwrap();
    let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    let path = svc
        .disposable_apps_home()
        .join(".config/regents-cloak/models.user.toml");
    assert!(path.starts_with(dir.path()));
    let (mut vcx, view) = local_page(cx, &svc, LocalSubRoute::Models);
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_fixture_model_revealer(
                |command| {
                    let mut calls = CALLS.lock().unwrap();
                    let invocation =
                        std::iter::once(command.get_program()).chain(command.get_args());
                    calls.push(invocation.map(PathBuf::from).collect());
                    calls.len() > 1
                },
                cx,
            );
        });
    });
    let reveal = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.click("models-reveal-overrides", cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert_ne!(
                window.find("models-reveal-overrides").disabled(),
                Some(true)
            );
            rendered_preview(window, "models-override-location")
        })
    };
    assert!(!path.exists());
    let failed = reveal(&mut vcx);
    assert!(failed.contains("Couldn’t show the file"));
    assert!(failed.contains("try again") && failed.contains(path.to_str().unwrap()));
    assert!(fs::read_to_string(&path).unwrap().contains("# [models."));
    let report = cloak_core::load_user_model_overrides(&path);
    assert!(report.diagnostics.is_empty() && report.overrides.is_empty());
    let original = b"[models.custom]\nctx_size = 8192\n";
    fs::write(&path, original).unwrap();
    let retry = reveal(&mut vcx);
    assert_eq!(retry, path.to_string_lossy());
    assert_eq!(fs::read(&path).unwrap(), original);
    #[cfg(target_os = "macos")]
    let expected = vec![PathBuf::from("/usr/bin/open"), PathBuf::from("-R"), path];
    #[cfg(windows)]
    let expected = vec![
        PathBuf::from("explorer.exe"),
        PathBuf::from("/select,"),
        path,
    ];
    #[cfg(target_os = "linux")]
    let expected = vec![PathBuf::from("xdg-open"), path.parent().unwrap().to_owned()];
    assert_eq!(*CALLS.lock().unwrap(), [expected.clone(), expected]);
    emit_pass(
        "tauri.command.open_user_model_overrides",
        "parity_ui_contracts::translate::reveal_overrides",
    );
}
