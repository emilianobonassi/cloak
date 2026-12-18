use super::*;
use std::process::{Command, id};

// Exercise the sampler against this process with a rendered workspace. The
// budget result belongs to the test process, not an installed release build.
#[gpui_kit::test]
fn sample_live_and_missing_process(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let svc = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    let (_window, _view) = open_test_workspace(cx, svc);
    let probe = |pid: u32| {
        let python = if cfg!(windows) { "python" } else { "python3" };
        let output = Command::new(python)
            .current_dir(repo_root())
            .args(["-B", "scripts/bench_memory.py", "--json", "--live-pid"])
            .arg(pid.to_string())
            .output()
            .expect("run memory sampler");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
            panic!(
                "sampler failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        let live = &report["live"];
        assert_eq!(live["pid"], pid);
        assert_eq!(live["regime"], "idle");
        assert_eq!(live["within_budget"], output.status.success());
        live.clone()
    };

    let missing = probe(i32::MAX as u32);
    assert_eq!(missing["valid"], false);
    assert_eq!(missing["within_budget"], false);
    assert_eq!(missing["primary_mib"], Value::Null);
    assert!(missing["error"].as_str().is_some_and(|s| !s.is_empty()));

    let live = probe(id());
    assert_eq!(live["valid"], true);
    assert!(live["metric"].as_str().is_some_and(|s| !s.is_empty()));
    let measured = live["primary_mib"].as_f64().unwrap();
    let ceiling = live["ceiling_mib"].as_f64().unwrap();
    assert!(measured > 0.0 && ceiling > 0.0);
    assert_eq!(live["within_budget"], measured <= ceiling);
    emit_pass(
        "capability.memory_benchmark_live_gate",
        "parity_ui_contracts::live_memory::sample_live_and_missing_process",
    );
}
