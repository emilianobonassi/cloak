use super::*;
use cloak_core::taskmarket::{DirectApiAdapter, TaskmarketAdapter, TaskmarketError};
use cloak_core::tor::{TorError, TorManager, TorState};
use cloak_door::{
    LlamaRuntimeError, LocalLoopbackClient, ManagedLlamaConfig, ManagedLlamaRuntime, NearRoute,
};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);

// Use the same Python standard library as the parity runner. The only listeners are
// on the ephemeral loopback ports chosen by the production managers.
fn sidecar(dir: &Path, name: &str, source: &str) -> PathBuf {
    let bin = dir.join(name);
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("worker.py"), source).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let path = bin.join("worker");
        fs::write(
            &path,
            "#!/bin/sh\nexec python3 -I -B -S \"${0%/*}/worker.py\" \"$@\"\n",
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
    #[cfg(windows)]
    {
        let path = bin.join("worker.cmd");
        fs::write(&path, "@python -I -B -S \"%~dp0worker.py\" %*\r\n").unwrap();
        path
    }
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready() {
        assert!(Instant::now() < deadline, "Timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn exited(pid: u32) -> bool {
    // SAFETY: Signal zero checks existence without delivering a signal.
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(windows)]
fn exited(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // SAFETY: Only query the fixture PID and close our own handle once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            let error = std::io::Error::last_os_error();
            return error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32);
        }
        let mut code = 0;
        let queried = GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
        queried != 0 && code != STILL_ACTIVE as u32
    }
}

const LLAMA: &str = r#"
import json, os, socketserver, sys, time
from http.server import BaseHTTPRequestHandler
from pathlib import Path

def arg(key):
    return sys.argv[sys.argv.index(key) + 1]

root = Path(__file__).parent.parent
assert arg("--host") == "127.0.0.1"
weights = root / "fixture.gguf"
assert Path(arg("--model")).samefile(weights)
assert weights.read_bytes().startswith(b"GGUF")
pid = os.getpid()
with (root / "launches").open("a") as log:
    print(pid, file=log)

class Worker(BaseHTTPRequestHandler):
    def reply(self, value, status=200):
        body = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/health":
            (root / "probed").touch()
            self.reply({}, 200 if (root / "ready").exists() else 503)
        elif self.path == "/v1/models":
            self.reply({"pid": pid})
        else:
            self.send_error(404)

    def do_POST(self):
        assert self.path == "/v1/chat/completions"
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert request["model"] == arg("--alias")
        message = {"role": "assistant", "content": f"Fixture process {pid}"}
        self.reply({"id": "fixture", "model": request["model"], "object": "chat.completion",
                    "choices": [{"index": 0, "message": message, "finish_reason": "stop"}]})

with socketserver.TCPServer(("127.0.0.1", int(arg("--port"))), Worker) as server:
    server.timeout = 1
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        server.handle_request()
"#;

fn model(dir: &Path) -> ManagedLlamaConfig {
    let path = dir.join("fixture.gguf");
    fs::write(&path, build_wave6b_gguf_bytes()).unwrap();
    let mut cfg = ManagedLlamaConfig::new("fixture", "Fixture model", path);
    cfg.binary_override = Some(sidecar(dir, "llama-runtime", LLAMA));
    cfg.startup_timeout = TIMEOUT;
    cfg
}

#[cfg(debug_assertions)]
#[test]
fn start_managed_llama() {
    use cloak_desktop_service::DesktopService;
    use cloak_desktop_service::domains::workspace_agent::{ChatMode, TurnSubmissionOutcome};

    // Keep the existing debug binary override private to this test's subprocess.
    const CHILD: &str = "CLOAK_PARITY_MANAGED_MODEL_DIR";
    if let Some(dir) = std::env::var_os(CHILD) {
        let root = PathBuf::from(dir);
        assert_eq!(
            cloak_door::locate_llama_server().unwrap().parent().unwrap(),
            root.join("llama-runtime")
        );
        let svc = DesktopService::open_production(&root, None).unwrap();
        let missing = svc
            .workspace_submit_turn_checked("Keep this draft")
            .unwrap();
        let TurnSubmissionOutcome::Rejected {
            reason, snapshot, ..
        } = missing
        else {
            panic!("Missing model must refuse the turn");
        };
        assert!(reason.contains("Install") && reason.contains("import"));
        assert_eq!(snapshot.active_thread.unwrap().draft, "Keep this draft");
        assert!(svc.running_model_worker().is_none() && !root.join("launches").exists());

        let weights = root.join("fixture.gguf");
        let installed = svc
            .workspace_import_local_model(weights.to_str().unwrap(), None, None)
            .unwrap();
        let model = installed.local_models.iter().find(|m| m.imported).unwrap();
        assert!(model.installed && model.runnable_on_host && !model.running);
        let (first, _) = svc.workspace_new_thread(ChatMode::Ask, None).unwrap();
        let (second, _) = svc.workspace_new_thread(ChatMode::Ask, None).unwrap();
        for id in [&first, &second] {
            let turn = svc
                .workspace_submit_turn_for_thread_checked(id, "Identify this process")
                .unwrap();
            assert!(matches!(turn, TurnSubmissionOutcome::Dispatched { .. }));
            wait_for("the first health check", || root.join("probed").exists());
            assert!(svc.running_model_worker().is_none());
        }
        fs::write(root.join("ready"), []).unwrap();
        wait_for("both local replies", || {
            svc.workspace_completed_assistant_replies() == 2
        });
        let launches = fs::read_to_string(root.join("launches")).unwrap();
        let pid: u32 = launches.trim().parse().expect("exactly one process");
        assert_eq!(
            svc.running_model_worker().as_ref(),
            Some(&model.display_name)
        );
        for id in [&first, &second] {
            let chat = svc.workspace_thread_by_id(id).unwrap();
            let reply = chat.messages.last().unwrap();
            assert_eq!(reply.role, "assistant");
            assert_eq!(reply.content, format!("Fixture process {pid}"));
        }
        drop(svc);
        wait_for("service worker exit", || exited(pid));
        return;
    }

    let tmp = TempDir::new().unwrap();
    let cfg = model(tmp.path());
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "managed::start_managed_llama", "--nocapture"])
        .env(CHILD, tmp.path())
        .env("CLOAK_LLAMA_SERVER_BIN", cfg.binary_override.unwrap())
        .env_remove("CLOAK_LOCAL_SERVER_URL")
        .env_remove("CLOAK_TOR_SOCKS_PORT")
        .env_remove("CLOAK_TOR_SOCKS_UNIX")
        .env_remove("CLOAK_PARITY_EVIDENCE_OUT")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(tmp.path().join("launches").is_file());
    emit_pass(
        "tauri.command.start_managed_llama",
        "parity_contracts::managed::start_managed_llama",
    );
}

async fn worker_pid(runtime: &ManagedLlamaRuntime) -> u32 {
    let client = LocalLoopbackClient::new(runtime.base_url().unwrap()).unwrap();
    let bytes = client.fetch_models().await.unwrap();
    serde_json::from_slice::<Value>(&bytes).unwrap()["pid"]
        .as_u64()
        .unwrap()
        .try_into()
        .unwrap()
}

#[tokio::test]
async fn stop_managed_llama() {
    let tmp = TempDir::new().unwrap();
    let cfg = model(tmp.path());
    fs::write(tmp.path().join("ready"), []).unwrap();
    let runtime = ManagedLlamaRuntime::new();
    let other = ManagedLlamaRuntime::new();
    other.start(cfg.clone()).await.unwrap();
    let unrelated = worker_pid(&other).await;
    for count in [2, 3] {
        let active = runtime.start(cfg.clone()).await.unwrap();
        assert!(active.running && active.model_id.as_deref() == Some("fixture"));
        let managed = runtime.pid().unwrap();
        let worker = worker_pid(&runtime).await;
        assert_ne!(worker, unrelated);
        let log = fs::read_to_string(tmp.path().join("launches")).unwrap();
        assert_eq!(log.lines().count(), count);
        let stopped = runtime.stop();
        assert_eq!(runtime.status(), stopped);
        assert!(!stopped.running && stopped.model_id.is_none() && stopped.model_name.is_none());
        assert!(stopped.base_url.is_none() && runtime.pid().is_none());
        wait_for("model process exit", || exited(managed) && exited(worker));
        assert_eq!(worker_pid(&other).await, unrelated);
    }
    other.stop();
    wait_for("unrelated fixture cleanup", || exited(unrelated));
    emit_pass(
        "tauri.command.stop_managed_llama",
        "parity_contracts::managed::stop_managed_llama",
    );
}

#[tokio::test]
async fn missing_model_does_not_launch_a_worker() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = model(tmp.path());
    cfg.weights_path = tmp.path().join("missing.gguf");
    let runtime = ManagedLlamaRuntime::new();
    let error = runtime.start(cfg).await.unwrap_err();
    assert!(matches!(error, LlamaRuntimeError::MissingWeights(_)));
    assert!(error.to_string().contains("Download the model again"));
    assert!(runtime.pid().is_none() && runtime.command().is_none());
    assert!(runtime.base_url().is_none() && runtime.status().model_id.is_none());
    assert!(!tmp.path().join("launches").exists());
}

// Terminate SOCKS and HTTP inside the fixture. Never connect to the destination.
// A direct request would instead reach the separate MockLoopbackHttp listener.
const TOR: &str = r#"
import os, socket, sys, time
from pathlib import Path

root = Path(__file__).parent.parent
spec = sys.argv[sys.argv.index("--SocksPort") + 1]
host, port = spec.split()[0].split(":")
assert host == "127.0.0.1" and "IsolateSOCKSAuth" in spec

def health(conn):
    conn.settimeout(3)
    reader = conn.makefile("rb")
    version, count = reader.read(2)
    assert version == 5
    methods = reader.read(count)
    if 2 in methods:
        conn.sendall(b"\x05\x02")
        assert reader.read(1) == b"\x01"
        for _ in range(2):
            reader.read(reader.read(1)[0])
        conn.sendall(b"\x01\x00")
    else:
        assert 0 in methods
        conn.sendall(b"\x05\x00")
    assert reader.read(3) == b"\x05\x01\x00"
    kind = reader.read(1)
    if kind == b"\x03":
        assert reader.read(reader.read(1)[0]) == b"127.0.0.1"
    else:
        assert kind == b"\x01" and reader.read(4) == socket.inet_aton("127.0.0.1")
    reader.read(2)
    conn.sendall(b"\x05\x00\x00\x01\x7f\x00\x00\x01\x00\x00")
    assert reader.readline().startswith(b"GET /health ")
    while reader.readline() not in (b"\r\n", b""):
        pass
    conn.sendall(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n" + str(os.getpid()).encode())

with socket.socket() as listener:
    listener.bind((host, int(port)))
    listener.listen()
    print("[notice] Bootstrapped 35% (loading_status): Loading", flush=True)
    (root / "pid").write_text(str(os.getpid()))
    (root / "pid").rename(root / "loading")
    deadline = time.monotonic() + 30
    while not (root / "finish").exists():
        assert time.monotonic() < deadline
        time.sleep(0.01)
    if (root / "finish").read_text() == "fail":
        sys.exit(1)
    print("[notice] Bootstrapped 100% (done): Done", flush=True)
    listener.settimeout(1)
    while time.monotonic() < deadline:
        try:
            conn, _ = listener.accept()
        except socket.timeout:
            continue
        with conn:
            health(conn)
"#;

async fn tor_health(
    manager: &TorManager,
    destination: &MockLoopbackHttp,
) -> Result<Value, TaskmarketError> {
    let port = manager.socks_addr().map(|addr| addr.port());
    DirectApiAdapter::new(
        &destination.base_url,
        SecurityProfile::PrivateCloud,
        port,
        true,
    )?
    .health()
    .await
}

async fn assert_tor_denied(manager: &TorManager, destination: &MockLoopbackHttp) {
    assert_eq!(NearRoute::pick(true, manager.socks_addr()), None);
    assert!(matches!(
        tor_health(manager, destination).await,
        Err(TaskmarketError::TorRequired(_))
    ));
    assert!(destination.recorded_requests().is_empty());
}

async fn launch_tor(dir: &Path, destination: &MockLoopbackHttp, fail: bool) -> (TorManager, u32) {
    use std::sync::Arc;

    let binary = sidecar(dir, "tor-runtime", TOR);
    let manager = Arc::new(
        TorManager::new(dir)
            .with_binary_override(Some(binary.clone()))
            .with_bootstrap_timeout(TIMEOUT),
    );
    assert_eq!(manager.status().state, TorState::Stopped);
    let starter = Arc::clone(&manager);
    let start = tokio::task::spawn_blocking(move || {
        starter.start(|chosen| {
            assert_eq!(chosen, binary);
            Ok(())
        })
    });
    wait_for("Tor bootstrap progress", || {
        dir.join("loading").exists() && manager.status().bootstrap_percent == 35
    });
    let loading = manager.status();
    assert_eq!(loading.state, TorState::Starting);
    assert!(loading.summary.contains("35%") && loading.socks_addr.is_none());
    let pid = manager.pid().unwrap();
    let worker = fs::read_to_string(dir.join("loading"))
        .unwrap()
        .parse()
        .unwrap();
    assert_tor_denied(&manager, destination).await;
    let result = if fail { "fail" } else { "ready" };
    fs::write(dir.join("result"), result).unwrap();
    fs::rename(dir.join("result"), dir.join("finish")).unwrap();
    let started = start.await.unwrap();
    if fail {
        assert!(matches!(started, Err(TorError::ExitedEarly(_))));
        let failed = manager.status();
        assert_eq!(failed.state, TorState::Failed);
        assert!(failed.last_error.is_some() && manager.pid().is_none());
        wait_for("failed Tor exit", || exited(pid) && exited(worker));
        assert_tor_denied(&manager, destination).await;
    } else {
        let ready = started.unwrap();
        assert_eq!(ready.state, TorState::Bootstrapped);
        assert_eq!(ready.bootstrap_percent, 100);
        let addr = manager.socks_addr().unwrap();
        assert!(addr.ip().is_loopback());
        assert_eq!(
            NearRoute::pick(true, Some(addr)),
            Some(NearRoute::Tor(addr))
        );
        assert_eq!(manager.pid(), Some(pid));
        let response = tor_health(&manager, destination).await.unwrap();
        assert_eq!(response, json!(worker));
        assert!(destination.recorded_requests().is_empty());
    }
    (Arc::into_inner(manager).unwrap(), worker)
}

#[tokio::test]
async fn start_tor_daemon() {
    let destination = MockLoopbackHttp::start();
    let tmp = TempDir::new().unwrap();
    let (manager, worker) = launch_tor(tmp.path(), &destination, false).await;
    manager.stop();
    wait_for("Tor fixture cleanup", || exited(worker));

    let failed = TempDir::new().unwrap();
    launch_tor(failed.path(), &destination, true).await;
    emit_pass(
        "tauri.command.start_tor_daemon",
        "parity_contracts::managed::start_tor_daemon",
    );
}

#[tokio::test]
async fn stop_tor_daemon_denies_direct_fallback() {
    let destination = MockLoopbackHttp::start();
    let tmp = TempDir::new().unwrap();
    let (manager, worker) = launch_tor(tmp.path(), &destination, false).await;
    let pid = manager.pid().unwrap();
    let stopped = manager.stop();
    assert_eq!(stopped.state, TorState::Stopped);
    assert_eq!(stopped.bootstrap_percent, 0);
    assert!(stopped.socks_addr.is_none() && stopped.unix_socks_path.is_none());
    assert_eq!(manager.status(), stopped);
    assert!(manager.pid().is_none());
    wait_for("managed Tor exit", || exited(pid) && exited(worker));
    assert_tor_denied(&manager, &destination).await;
    emit_pass(
        "tauri.command.stop_tor_daemon",
        "parity_contracts::managed::stop_tor_daemon_denies_direct_fallback",
    );
}
