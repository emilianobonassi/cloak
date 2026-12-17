//! Tauri v2 IPC bridge for Tacit & STARFISH V2 on Windows and Linux.
//! Delegates all registry, archive verification, Tor-only RPC, vanity salt mining, and
//! `ApprovalBindingV3` operation journaling to `cloak_core`, and subprocess confinement to
//! [`prover`].

mod prover;

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::starfish::{self, MAX_ARCHIVE_BYTES, has_forbidden_control_or_bidi};
use cloak_core::starfish_journal;
use cloak_core::starfish_live::{self, VanityMineRequest, eip55_checksum, parse_address_strict};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;

pub(crate) use prover::TacitRuntime;
use prover::{PROVER_HEALTH_URL, sanitize_log_line, spawn_confined_prover, verify_prover_binary};

use crate::{AppError, CloakRuntime, agent_home_policy};

fn effective_tor_proxy(rt: &CloakRuntime) -> Option<String> {
    rt.tor_manager.status().unix_socks_path.or_else(|| {
        rt.tor_manager
            .socks_addr()
            .map(|a| format!("socks5h://{a}"))
    })
}

fn effective_policy(rt: &CloakRuntime) -> (SecurityProfile, bool) {
    let cfg = rt.door_state.config();
    let offline = cfg.offline_session_enforced;
    let profile = if offline {
        SecurityProfile::LocalOnly
    } else {
        cfg.security_profile()
    };
    (profile, offline)
}

fn sync_live_policy(rt: &CloakRuntime) -> Result<cloak_core::PolicySnapshot, AppError> {
    let cfg = rt.door_state.config();
    let ctx = agent_home_policy::host_policy_context(rt, &cfg);
    agent_home_policy::observe_live_policy(&rt.data_dir, &cfg, &ctx, Utc::now())
        .map_err(|e| AppError::Runtime(format!("Could not sync PolicyEpochStore: {e}")))
}

fn read_archive_file_safe(path: &Path) -> Result<String, AppError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| AppError::InvalidInput("Selected archive file was not found.".into()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(AppError::InvalidInput(
            "Select a regular JSON archive file (symlinks are rejected).".into(),
        ));
    }
    if meta.len() > MAX_ARCHIVE_BYTES as u64 {
        return Err(AppError::InvalidInput(
            "Archive file exceeds Cloak's 1 MiB safety limit.".into(),
        ));
    }
    fs::read_to_string(path)
        .map_err(|e| AppError::InvalidInput(format!("Could not read archive UTF-8 text: {e}")))
}

pub(crate) async fn run_tacit_action(
    rt: &CloakRuntime,
    action: &str,
    params: Value,
) -> Result<Value, AppError> {
    fn to_val<T: Serialize>(v: T) -> Result<Value, AppError> {
        serde_json::to_value(v).map_err(|e| AppError::Runtime(e.to_string()))
    }
    let str_arg = |k: &str| params.get(k).and_then(Value::as_str);
    let j_err = |e: starfish_journal::StarfishJournalError| {
        AppError::InvalidInput(format!("{}: {}", e.code, e.message))
    };

    match action {
        "registry" => to_val(starfish::registry_snapshot()),
        "host_status" => {
            let (profile, offline) = effective_policy(rt);
            let tor_proxy = effective_tor_proxy(rt);
            let snap = sync_live_policy(rt).ok();
            let view =
                starfish_journal::build_journal_view(&rt.data_dir, Utc::now()).map_err(j_err)?;
            Ok(json!({
                "securityProfile": profile,
                "offlineSessionEnforced": offline,
                "torRunning": tor_proxy.is_some(),
                "platform": std::env::consts::OS,
                "livePolicyEpoch": snap.map(|s| s.policy_epoch),
                "proverStatus": rt.tacit.prover_status(),
                "journalView": view,
            }))
        }
        "live_status" => {
            let (profile, offline) = effective_policy(rt);
            let tor_proxy = effective_tor_proxy(rt);
            let req_id = str_arg("requestId").map(ToOwned::to_owned);
            let snap = starfish_live::fetch_starfish_live_status(
                profile,
                offline,
                tor_proxy.as_deref(),
                req_id.as_deref(),
            )
            .await
            .map_err(|e| AppError::Runtime(format!("{}: {}", e.code, e.message)))?;
            let view =
                starfish_journal::record_live_snapshot(&rt.data_dir, snap.clone(), Utc::now())
                    .map_err(j_err)?;
            Ok(json!({ "snapshot": snap, "journalView": view }))
        }
        "pq_coverage" => {
            let (profile, offline) = effective_policy(rt);
            let tor_proxy = effective_tor_proxy(rt);
            let account = str_arg("account")
                .ok_or_else(|| AppError::InvalidInput("Enter a 0x Ethereum address.".into()))?;
            let req_id = str_arg("requestId").map(ToOwned::to_owned);
            let report = starfish_live::fetch_pq_coverage(
                profile,
                offline,
                tor_proxy.as_deref(),
                account,
                req_id.as_deref(),
            )
            .await
            .map_err(|e| AppError::Runtime(format!("{}: {}", e.code, e.message)))?;
            to_val(report)
        }
        "mine_vanity_batch" => {
            let req: VanityMineRequest = serde_json::from_value(params)
                .map_err(|e| AppError::InvalidInput(format!("Invalid vanity request: {e}")))?;
            let res = tokio::task::spawn_blocking(move || starfish_live::mine_vanity_batch(&req))
                .await
                .map_err(|e| AppError::Runtime(e.to_string()))?
                .map_err(AppError::InvalidInput)?;
            to_val(res)
        }
        "cancel" => {
            if let Some(req_id) = str_arg("requestId") {
                starfish_live::cancel_live_request(req_id);
            }
            Ok(json!({ "canceled": true }))
        }
        "verify_archive" => {
            let raw = str_arg("rawJson").unwrap_or("");
            let report = starfish::verify_archive(raw).map_err(AppError::InvalidInput)?;
            to_val(report)
        }
        "verify_archive_file" => {
            let path_s = str_arg("path")
                .ok_or_else(|| AppError::InvalidInput("Missing archive file path.".into()))?;
            let raw = read_archive_file_safe(Path::new(path_s))?;
            let save = params
                .get("saveToJournal")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if save {
                let (report, added, view) =
                    starfish_journal::ingest_verified_archive(&rt.data_dir, &raw, Utc::now())
                        .map_err(j_err)?;
                Ok(json!({ "report": report, "newlyAdded": added, "journalView": view }))
            } else {
                let report = starfish::verify_archive(&raw).map_err(AppError::InvalidInput)?;
                Ok(json!({ "report": report, "newlyAdded": 0 }))
            }
        }
        act if act.starts_with("journal_") => {
            let (profile, offline) = effective_policy(rt);
            if matches!(act, "journal_stage_op" | "journal_revalidate_op") {
                let _ = sync_live_policy(rt)?;
            } else if act == "journal_reconcile" {
                let _ = sync_live_policy(rt);
            }
            starfish_journal::dispatch_journal_action(
                &rt.data_dir,
                act,
                &params,
                profile,
                offline,
                Utc::now(),
            )
            .map_err(j_err)
        }
        "prover_status" => to_val(rt.tacit.prover_status()),
        "prover_stop" => to_val(rt.tacit.stop_prover()),
        "prover_health" => {
            let (profile, offline) = effective_policy(rt);
            if offline || matches!(profile, SecurityProfile::LocalOnly) {
                return Err(AppError::SecurityProfileBlocked(
                    "Local prover health probe is paused in Local only / Offline mode.".into(),
                ));
            }
            let client = cloak_core::build_strict_loopback_client(
                Some(Duration::from_secs(2)),
                Duration::from_secs(3),
            )
            .map_err(|e| AppError::Runtime(e.to_string()))?;
            let resp = client.get(PROVER_HEALTH_URL).send().await.map_err(|_| {
                AppError::Runtime("No local tacit-prover answered on 127.0.0.1:47815.".into())
            })?;
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let clean = sanitize_log_line(&text.chars().take(180).collect::<String>());
            Ok(json!({
                "healthy": (200..300).contains(&status),
                "httpStatus": status,
                "summary": if clean.is_empty() { format!("HTTP {status} on 127.0.0.1:47815") } else { clean },
            }))
        }
        "prover_start" => {
            let (profile, offline) = effective_policy(rt);
            if offline || matches!(profile, SecurityProfile::LocalOnly) {
                return Err(AppError::SecurityProfileBlocked(
                    "Switch out of Local only / Offline mode to start managed proving.".into(),
                ));
            }
            let pool_mining = params
                .get("poolMiningOptIn")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let payout = if pool_mining {
                if !matches!(profile, SecurityProfile::PrivateCloud) {
                    return Err(AppError::SecurityProfileBlocked(
                        "Remote pool mining requires All modes. Uncheck pool mining for loopback."
                            .into(),
                    ));
                }
                let raw = str_arg("payoutAddress").unwrap_or("");
                let bytes = parse_address_strict(raw, false).map_err(AppError::InvalidInput)?;
                let op_id = str_arg("approvalOpId").ok_or_else(|| {
                    AppError::InvalidInput(
                        "Stage and confirm a Prover Pool Mining operation before launching.".into(),
                    )
                })?;
                let _ = sync_live_policy(rt)?;
                let _ = starfish_journal::revalidate_operation_for_execution(
                    &rt.data_dir,
                    op_id,
                    profile,
                    offline,
                    Utc::now(),
                )
                .map_err(j_err)?;
                Some(eip55_checksum(&bytes))
            } else {
                None
            };
            let bin_raw = str_arg("binaryPath").ok_or_else(|| {
                AppError::InvalidInput("Select a local tacit-prover binary.".into())
            })?;
            if has_forbidden_control_or_bidi(bin_raw) {
                return Err(AppError::InvalidInput(
                    "Remove hidden control or bidirectional override characters from path.".into(),
                ));
            }
            let expected_sha = str_arg("expectedSha256");
            let (canonical, digest, _) = verify_prover_binary(Path::new(bin_raw), expected_sha)?;
            let status =
                spawn_confined_prover(rt, &canonical, digest, pool_mining, payout.as_deref())?;
            to_val(status)
        }
        _ => Err(AppError::InvalidInput(format!(
            "Unsupported tacit_action '{action}'."
        ))),
    }
}

#[tauri::command]
pub(crate) async fn tacit_action(
    action: String,
    params: Value,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    run_tacit_action(&runtime, &action, params).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;

    #[test]
    fn sanitize_log_line_strips_ansi_and_bidi_override() {
        let dirty = "\u{001B}[31mALERT\u{001B}[0m \u{202E}evil\u{0007} ok";
        assert_eq!(sanitize_log_line(dirty), "ALERT evil ok");
    }

    #[test]
    fn verify_prover_binary_checks_sha256_and_rejects_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("tacit-prover");
        let mut f = File::create(&bin).unwrap();
        f.write_all(b"synthetic-prover-bytes").unwrap();
        let (_, sha, size) = verify_prover_binary(&bin, None).unwrap();
        assert_eq!(size, 22);
        assert!(verify_prover_binary(&bin, Some(&sha)).is_ok());
        assert!(verify_prover_binary(&bin, Some(&"00".repeat(32))).is_err());
    }

    #[tokio::test]
    async fn tacit_action_enforces_local_only_and_journals_ops() {
        let dir = tempfile::tempdir().unwrap();
        let rt = CloakRuntime::open_in_dir(dir.path().join("data"), dir.path().join("home"));
        let reg = run_tacit_action(&rt, "registry", json!({})).await.unwrap();
        assert_eq!(reg["contracts"].as_array().unwrap().len(), 14);
        assert_eq!(reg["actionGraph"].as_array().unwrap().len(), 5);

        // Under LocalOnly -> live_status and staging must be blocked.
        rt.door_state.update_config(|c| {
            c.set_security_profile(SecurityProfile::LocalOnly);
            c.offline_session_enforced = false;
        });
        assert!(
            run_tacit_action(&rt, "live_status", json!({}))
                .await
                .is_err()
        );
        assert!(
            run_tacit_action(
                &rt,
                "journal_stage_op",
                json!({
                    "kind": "starfishExit",
                    "asset": "ETH",
                    "amountHuman": "1.0",
                    "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
                }),
            )
            .await
            .is_err()
        );

        // Switch to AnonCloud -> stage & revalidate succeed; pool mining still blocked.
        rt.door_state.update_config(|c| {
            c.set_security_profile(SecurityProfile::AnonCloud);
            c.offline_session_enforced = false;
        });
        assert!(
            run_tacit_action(
                &rt,
                "journal_stage_op",
                json!({
                    "kind": "proverPoolMiningLaunch",
                    "asset": "ETH",
                    "amountHuman": "0",
                    "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
                }),
            )
            .await
            .is_err()
        );
        let staged = run_tacit_action(
            &rt,
            "journal_stage_op",
            json!({
                "kind": "starfishExit",
                "asset": "ETH",
                "amountHuman": "1.0",
                "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
            }),
        )
        .await
        .unwrap();
        let op_id = staged["operation"]["opId"].as_str().unwrap().to_string();
        let armed = run_tacit_action(&rt, "journal_revalidate_op", json!({ "opId": op_id }))
            .await
            .unwrap();
        assert_eq!(armed["operation"]["phase"], json!("awaitingExecution"));
    }
}
