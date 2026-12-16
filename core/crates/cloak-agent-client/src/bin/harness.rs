//! Developer-only headless qualification harness for Cloak Agent PRD v1 §2.
//!
//! Invokes the exact same `AgentService`, confined `cloak-agent` worker, and CloakDoor
//! `/v1/responses` gateway used by the desktop apps against the canonical acceptance fixture.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use cloak_agent_client::{
    AgentService, AgentServiceConfig, ApplyOutcome, DoorHttpTransport, SessionPhase,
};
use cloak_core::agent_home::{CapabilityScope, PolicyDimensions, PolicySnapshot};
use cloak_core::{CloakConfig, DoorRoute, SpendLedger};
use cloak_door::{DoorServer, DoorState, LoopbackUpstreamAdapter};
use serde_json::json;

fn default_policy() -> PolicySnapshot {
    let dims = PolicyDimensions::default();
    let hash = dims.canonical_hash().unwrap_or_default();
    PolicySnapshot {
        policy_epoch: 1,
        posture_hash: hash,
        dimensions: dims,
        hard_blocked_scopes: CapabilityScope::HARD_BLOCKED.to_vec(),
        captured_at: Utc::now(),
    }
}

struct HarnessArgs {
    upstream_url: String,
    model: String,
    worker_bin: PathBuf,
    run_turn2: bool,
    run_yarn: bool,
}

fn parse_args() -> Result<HarnessArgs, String> {
    let mut args = std::env::args().skip(1);
    let mut upstream_url = None;
    let mut model = None;
    let mut worker_bin = None;
    let mut run_turn2 = false;
    let mut run_yarn = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--upstream" => upstream_url = args.next(),
            "--model" => model = args.next(),
            "--worker" => worker_bin = args.next().map(PathBuf::from),
            "--turn2" => run_turn2 = true,
            "--yarn" => run_yarn = true,
            other => return Err(format!("Unknown argument '{other}'.")),
        }
    }
    Ok(HarnessArgs {
        upstream_url: upstream_url.ok_or("Missing --upstream http://127.0.0.1:<port>")?,
        model: model.ok_or("Missing --model <installed-local-model-id>")?,
        worker_bin: worker_bin.ok_or("Missing --worker <path-to-cloak-agent>")?,
        run_turn2,
        run_yarn,
    })
}

async fn run_fixture(
    args: &HarnessArgs,
    door_url: &str,
    api_key: &str,
    pkg_manager: &str,
    expected_cmd: &str,
    run_turn2: bool,
) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "cloak-agent-fixture-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let readme = dir.join("README.md");
    let pkg = dir.join("package.json");
    let initial_readme = "Run the tests with npm test.\n";
    let initial_pkg = format!(
        "{{\"packageManager\":\"{pkg_manager}\",\"scripts\":{{\"test\":\"node --test\"}}}}\n"
    );
    fs::write(&readme, initial_readme).map_err(|e| e.to_string())?;
    fs::write(&pkg, &initial_pkg).map_err(|e| e.to_string())?;

    let service = AgentService::new(AgentServiceConfig {
        worker_binary: Some(args.worker_bin.clone()),
        model_deadline: Duration::from_secs(120),
        ..AgentServiceConfig::default()
    });
    service
        .choose_project(&dir, &args.model, &args.model)
        .map_err(|e| e.to_string())?;
    let transport = Arc::new(DoorHttpTransport::new(door_url, api_key).map_err(|e| e.to_string())?);
    let policy_fn = Arc::new(default_policy);

    let turn1_prompt = "Read README.md and package.json. Which test command matches the declared package manager? Cite both files.";
    let snap1 = service
        .start_turn(turn1_prompt, transport.clone(), policy_fn.clone())
        .await
        .map_err(|e| format!("Turn 1 failed: {e}"))?;

    let answer1 = snap1
        .messages
        .last()
        .map(|m| m.text.clone())
        .unwrap_or_default();
    let read_both = snap1.sources_read.iter().any(|s| s == "README.md")
        && snap1.sources_read.iter().any(|s| s == "package.json");
    let has_expected = answer1.contains(expected_cmd);
    let timings1 = snap1.last_timings.clone();
    println!(
        "{}",
        json!({
            "fixture": pkg_manager,
            "turn": 1,
            "sources_read": snap1.sources_read,
            "read_both": read_both,
            "expected_cmd": expected_cmd,
            "has_expected": has_expected,
            "timings": timings1,
            "answer_preview": answer1.chars().take(300).collect::<String>(),
        })
    );
    if !read_both || !has_expected {
        let _ = service.clear().await;
        let _ = fs::remove_dir_all(&dir);
        return Err(format!(
            "Turn 1 verification failed for {pkg_manager}: read_both={read_both}, has_expected={has_expected}"
        ));
    }

    if run_turn2 {
        let turn2_prompt =
            "Propose a correction to README.md only. Leave everything else unchanged.";
        let snap2 = service
            .start_turn(turn2_prompt, transport.clone(), policy_fn.clone())
            .await
            .map_err(|e| format!("Turn 2 failed: {e}"))?;
        if snap2.phase != SessionPhase::Review {
            let _ = service.clear().await;
            let _ = fs::remove_dir_all(&dir);
            return Err(format!(
                "Expected Review phase after Turn 2, got {:?}",
                snap2.phase
            ));
        }
        let prop1 = snap2
            .staged_proposal
            .ok_or("Missing staged proposal after Turn 2.")?;
        // Verify zero disk modification before Apply.
        if fs::read_to_string(&readme).map_err(|e| e.to_string())? != initial_readme
            || fs::read_to_string(&pkg).map_err(|e| e.to_string())? != initial_pkg
        {
            return Err("Files changed before explicit Apply!".into());
        }
        // Discard first proposal, request a fresh proposal, then Apply and replay operation ID.
        service
            .discard(prop1.operation_id)
            .map_err(|e| e.to_string())?;
        let snap3 = service
            .start_turn(turn2_prompt, transport, policy_fn)
            .await
            .map_err(|e| format!("Turn 2 retry failed: {e}"))?;
        let prop2 = snap3
            .staged_proposal
            .ok_or("Missing staged proposal on retry.")?;
        let policy = default_policy();
        let applied = service
            .apply(prop2.operation_id, &policy)
            .map_err(|e| format!("Apply failed: {e}"))?;
        let replay = service
            .apply(prop2.operation_id, &policy)
            .map_err(|e| format!("Replay failed: {e}"))?;
        let after_readme = fs::read_to_string(&readme).map_err(|e| e.to_string())?;
        let after_pkg = fs::read_to_string(&pkg).map_err(|e| e.to_string())?;
        println!(
            "{}",
            json!({
                "fixture": pkg_manager,
                "turn": 2,
                "applied": applied,
                "replay": replay,
                "readme_after": after_readme,
                "pkg_unchanged": after_pkg == initial_pkg,
            })
        );
        if after_readme != format!("Run the tests with {expected_cmd}.\n")
            || after_pkg != initial_pkg
            || !matches!(
                replay,
                ApplyOutcome::Applied {
                    idempotent_replay: true,
                    ..
                }
            )
        {
            let _ = service.clear().await;
            let _ = fs::remove_dir_all(&dir);
            return Err("Turn 2 post-apply verification failed.".into());
        }
    }

    let _ = service.clear().await;
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("cloak-agent-harness: {msg}");
            return ExitCode::from(2);
        }
    };
    let upstream = match LoopbackUpstreamAdapter::new(Some(args.upstream_url.clone())) {
        Ok(u) => Arc::new(u),
        Err(e) => {
            eprintln!("cloak-agent-harness: invalid upstream URL: {e}");
            return ExitCode::from(2);
        }
    };
    let cfg = CloakConfig {
        default_route: DoorRoute::Local,
        ..CloakConfig::default()
    };
    let state = DoorState::new(cfg, SpendLedger::in_memory(), upstream);
    let created = state.create_app("Cloak Agent Harness");
    let srv = match DoorServer::bind(state, 0).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cloak-agent-harness: failed binding local CloakDoor: {e}");
            return ExitCode::from(1);
        }
    };
    let door_url = format!("http://127.0.0.1:{}", srv.port());

    let res = async {
        run_fixture(
            &args,
            &door_url,
            &created.one_time_api_key,
            "pnpm@10.0.0",
            "pnpm test",
            args.run_turn2,
        )
        .await?;
        if args.run_yarn {
            run_fixture(
                &args,
                &door_url,
                &created.one_time_api_key,
                "yarn@4.0.0",
                "yarn test",
                false,
            )
            .await?;
        }
        Ok::<(), String>(())
    }
    .await;

    srv.shutdown().await;
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("HARNESS_FAIL: {msg}");
            ExitCode::from(1)
        }
    }
}
