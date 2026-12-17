//! Tauri v2 IPC bridge for Tacit & STARFISH V2 on Windows and Linux.
//! Delegates all registry, archive verification, Tor-only RPC, vanity salt mining, and
//! `ApprovalBindingV3` operation journaling to `cloak_core`, and subprocess management to
//! [`prover`].

mod prover;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use cloak_core::security_profile::SecurityProfile;
use cloak_core::starfish::{self, MAX_ARCHIVE_BYTES, has_forbidden_control_or_bidi};
use cloak_core::starfish_journal::{self, StarfishOpExpectation, StarfishOpKind};
use cloak_core::starfish_live::{self, VanityMineRequest, eip55_checksum, parse_address_strict};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, State};
use uuid::Uuid;

pub(crate) use prover::TacitRuntime;
use prover::{
    PROVER_HEALTH_URL, sanitize_log_line, spawn_managed_prover, verify_and_stage_prover_binary,
};

use crate::{AppError, CloakRuntime, agent_home_policy, taskmarket_auth};

const MAX_PROVER_HEALTH_BYTES: usize = 65_536;

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TacitOwnerPrincipal {
    #[serde(default)]
    principal_id: Option<Uuid>,
}

fn effective_tor_proxy(rt: &CloakRuntime) -> Option<String> {
    rt.tor_manager.status().unix_socks_path.or_else(|| {
        rt.tor_manager
            .socks_addr()
            .map(|a| format!("socks5h://{a}"))
    })
}

pub(super) fn effective_policy(rt: &CloakRuntime) -> (SecurityProfile, bool) {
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

async fn require_owner_auth(
    rt: &CloakRuntime,
    app: Option<&AppHandle>,
    prompt: &str,
    before: &cloak_core::PolicySnapshot,
) -> Result<(), AppError> {
    let Some(handle) = app else {
        return Err(AppError::Vault(
            "OS owner authentication is required for this Tacit action.".into(),
        ));
    };
    taskmarket_auth::verify_owner_and_recheck_epoch(rt, handle, prompt, before).await
}

fn resolve_or_create_owner_principal(data_dir: &Path) -> Result<Uuid, AppError> {
    let path = data_dir.join("tacit").join("owner-principal.json");
    let store = cloak_core::app_platform::OwnerOnlyJournal::<TacitOwnerPrincipal>::new(path);
    let (_, id) = store.mutate_typed(
        |rec| {
            if let Some(existing) = rec.principal_id.filter(|id| !id.is_nil()) {
                return Ok((false, existing));
            }
            let created = Uuid::new_v4();
            rec.principal_id = Some(created);
            Ok((true, created))
        },
        |e| AppError::Storage(format!("Owner principal symlink rejected: {e}")),
        |e| AppError::Storage(format!("Could not persist owner principal: {e}")),
    )?;
    Ok(id)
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

fn require_managed_prover_posture(profile: SecurityProfile, offline: bool) -> Result<(), AppError> {
    if offline || matches!(profile, SecurityProfile::LocalOnly) {
        return Err(AppError::SecurityProfileBlocked(
            "Switch out of Local only / Offline mode to start managed proving.".into(),
        ));
    }
    if !matches!(profile, SecurityProfile::PrivateCloud) {
        return Err(AppError::SecurityProfileBlocked(
            "Managed tacit-prover requires All modes on Windows and Linux because loopback-only \
             network isolation is not enforced on this platform."
                .into(),
        ));
    }
    Ok(())
}

pub(crate) async fn run_tacit_action(
    rt: &CloakRuntime,
    app: Option<&AppHandle>,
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
            let now = Utc::now();
            let snap = cloak_core::PolicyEpochStore::open(&rt.data_dir)
                .current(now)
                .ok()
                .flatten();
            let view = starfish_journal::build_journal_view(&rt.data_dir, now).map_err(j_err)?;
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
        "journal_stage_op" => {
            let (profile, offline) = effective_policy(rt);
            if offline || matches!(profile, SecurityProfile::LocalOnly) {
                return Err(AppError::SecurityProfileBlocked(
                    "Switch out of Local only / Offline mode before staging Tacit actions.".into(),
                ));
            }
            if matches!(
                str_arg("kind"),
                Some("proverLocalLaunch" | "proverPoolMiningLaunch")
            ) {
                require_managed_prover_posture(profile, offline)?;
            }
            let snap = sync_live_policy(rt)?;
            require_owner_auth(
                rt,
                app,
                "Authenticate to stage a Tacit operation approval binding.",
                &snap,
            )
            .await?;
            let live = sync_live_policy(rt)?;
            let principal = resolve_or_create_owner_principal(&rt.data_dir)?;
            let mut bound_params = params.clone();
            if let Some(obj) = bound_params.as_object_mut() {
                obj.insert("approvingPrincipalId".into(), json!(principal.to_string()));
            }
            starfish_journal::dispatch_journal_action(
                &rt.data_dir,
                "journal_stage_op",
                &bound_params,
                live.dimensions.security_profile,
                live.dimensions.offline_session_enforced,
                Utc::now(),
            )
            .map_err(j_err)
        }
        "journal_consume_op" => {
            let snap = sync_live_policy(rt)?;
            require_owner_auth(
                rt,
                app,
                "Authenticate to consume a Tacit operation approval binding.",
                &snap,
            )
            .await?;
            let live = sync_live_policy(rt)?;
            starfish_journal::dispatch_journal_action(
                &rt.data_dir,
                "journal_consume_op",
                &params,
                live.dimensions.security_profile,
                live.dimensions.offline_session_enforced,
                Utc::now(),
            )
            .map_err(j_err)
        }
        "journal_revalidate_op" => {
            let live = sync_live_policy(rt)?;
            starfish_journal::dispatch_journal_action(
                &rt.data_dir,
                "journal_revalidate_op",
                &params,
                live.dimensions.security_profile,
                live.dimensions.offline_session_enforced,
                Utc::now(),
            )
            .map_err(j_err)
        }
        act if act.starts_with("journal_") => {
            let (profile, offline) = effective_policy(rt);
            if act == "journal_reconcile" {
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
            let mut resp = client.get(PROVER_HEALTH_URL).send().await.map_err(|_| {
                AppError::Runtime("No local tacit-prover answered on 127.0.0.1:47815.".into())
            })?;
            let status = resp.status().as_u16();
            let bytes = cloak_core::read_bounded_bytes(&mut resp, MAX_PROVER_HEALTH_BYTES)
                .await
                .map_err(|e| match e {
                    cloak_core::BoundedReadError::Oversized => AppError::Runtime(
                        "Local tacit-prover health response exceeded 64 KiB limit.".into(),
                    ),
                    cloak_core::BoundedReadError::Transport => AppError::Runtime(
                        "Failed reading local tacit-prover health response.".into(),
                    ),
                })?;
            let text = String::from_utf8_lossy(&bytes);
            let clean = sanitize_log_line(&text.chars().take(180).collect::<String>());
            Ok(json!({
                "healthy": (200..300).contains(&status),
                "httpStatus": status,
                "summary": if clean.is_empty() {
                    format!("HTTP {status} on 127.0.0.1:47815")
                } else {
                    clean
                },
            }))
        }
        "prover_start" => {
            let (profile, offline) = effective_policy(rt);
            require_managed_prover_posture(profile, offline)?;
            let pool_mining = params
                .get("poolMiningOptIn")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let bin_raw = str_arg("binaryPath")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::InvalidInput("Select a local tacit-prover binary.".into())
                })?;
            if has_forbidden_control_or_bidi(bin_raw) {
                return Err(AppError::InvalidInput(
                    "Remove hidden control or bidirectional override characters from path.".into(),
                ));
            }
            let expected_sha = str_arg("expectedSha256")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::InvalidInput(
                        "Enter the expected 64-hex SHA-256 checksum before launching.".into(),
                    )
                })?
                .to_string();
            let op_id = str_arg("approvalOpId")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::InvalidInput(
                        "Stage a matching prover launch approval before launching.".into(),
                    )
                })?
                .to_string();
            let (expected_kind, expected_dest, payout) = if pool_mining {
                let raw = str_arg("payoutAddress").unwrap_or("");
                let bytes = parse_address_strict(raw, false).map_err(AppError::InvalidInput)?;
                let checksum = eip55_checksum(&bytes);
                (
                    StarfishOpKind::ProverPoolMiningLaunch,
                    checksum.clone(),
                    Some(checksum),
                )
            } else {
                (
                    StarfishOpKind::ProverLocalLaunch,
                    "tacit-local-prover".to_string(),
                    None,
                )
            };

            let snap = sync_live_policy(rt)?;
            require_owner_auth(
                rt,
                app,
                "Authenticate to launch the verified tacit-prover subprocess.",
                &snap,
            )
            .await?;
            let live = sync_live_policy(rt)?;
            let live_profile = live.dimensions.security_profile;
            let live_offline = live.dimensions.offline_session_enforced;
            require_managed_prover_posture(live_profile, live_offline)?;

            let bin_path = PathBuf::from(bin_raw);
            let staging_dir = rt.data_dir.join("tacit").join("prover-bin");
            let (staged_path, digest, _) = tokio::task::spawn_blocking(move || {
                verify_and_stage_prover_binary(&bin_path, &expected_sha, &staging_dir)
            })
            .await
            .map_err(|e| AppError::Runtime(format!("Staging task interrupted: {e}")))??;

            let _ = starfish_journal::consume_operation_for_execution(
                &rt.data_dir,
                &op_id,
                StarfishOpExpectation {
                    kind: expected_kind,
                    destination: Some(&expected_dest),
                    binary_sha256: Some(&digest),
                },
                live_profile,
                live_offline,
                Utc::now(),
            )
            .map_err(j_err)?;

            let status =
                spawn_managed_prover(rt, &staged_path, digest, pool_mining, payout.as_deref())?;
            to_val(status)
        }
        _ => Err(AppError::InvalidInput(format!(
            "Unsupported tacit_action '{action}'."
        ))),
    }
}

#[tauri::command]
pub(crate) async fn tacit_action(
    app: AppHandle,
    action: String,
    params: Value,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    run_tacit_action(&runtime, Some(&app), &action, params).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs::File;
    use std::io::Write;

    #[test]
    fn sanitize_log_line_strips_ansi_and_bidi_override() {
        let dirty = "\u{001B}[31mALERT\u{001B}[0m \u{202E}evil\u{0007} ok";
        assert_eq!(sanitize_log_line(dirty), "ALERT evil ok");
    }

    #[test]
    fn verify_and_stage_prover_binary_enforces_sha_basename_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let stage = dir.path().join("staged");
        let name = if cfg!(windows) {
            "tacit-prover.exe"
        } else {
            "tacit-prover"
        };
        let bin = dir.path().join(name);
        let payload = b"synthetic-prover-bytes";
        let mut f = File::create(&bin).unwrap();
        f.write_all(payload).unwrap();
        drop(f);
        let sha = hex::encode(Sha256::digest(payload));

        // Missing or mismatched SHA-256 must fail.
        assert!(verify_and_stage_prover_binary(&bin, "", &stage).is_err());
        assert!(verify_and_stage_prover_binary(&bin, &"00".repeat(32), &stage).is_err());

        // Wrong basename must fail.
        let wrong = dir.path().join("evil-bin");
        fs::copy(&bin, &wrong).unwrap();
        assert!(verify_and_stage_prover_binary(&wrong, &sha, &stage).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            // Symlink must fail via O_NOFOLLOW.
            let link_dir = tempfile::tempdir().unwrap();
            let link = link_dir.path().join(name);
            symlink(&bin, &link).unwrap();
            assert!(verify_and_stage_prover_binary(&link, &sha, &stage).is_err());

            // Group-writable binary (0o020) must fail.
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o664)).unwrap();
            assert!(verify_and_stage_prover_binary(&bin, &sha, &stage).is_err());

            // Restore owner-only permissions -> valid staged copy with 0o500.
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o644)).unwrap();
        }

        let (staged_path, got_sha, size) =
            verify_and_stage_prover_binary(&bin, &sha, &stage).unwrap();
        assert_eq!(size, payload.len() as u64);
        assert_eq!(got_sha, sha);
        assert!(staged_path.starts_with(&stage));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&staged_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o500);
        }
    }

    #[tokio::test]
    async fn tacit_action_blocks_unauthenticated_stage_anon_prover_and_keeps_status_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let rt = CloakRuntime::open_in_dir(dir.path().join("data"), dir.path().join("home"));
        let reg = run_tacit_action(&rt, None, "registry", json!({}))
            .await
            .unwrap();
        assert_eq!(reg["contracts"].as_array().unwrap().len(), 14);
        assert_eq!(reg["actionGraph"].as_array().unwrap().len(), 5);

        // host_status must remain strictly read-only and never synthesize a PolicyEpoch snapshot.
        let status = run_tacit_action(&rt, None, "host_status", json!({}))
            .await
            .unwrap();
        assert_eq!(status["livePolicyEpoch"], Value::Null);
        assert!(
            cloak_core::PolicyEpochStore::open(&rt.data_dir)
                .current(Utc::now())
                .unwrap()
                .is_none()
        );

        // LocalOnly blocks live_status.
        rt.door_state.update_config(|c| {
            c.set_security_profile(SecurityProfile::LocalOnly);
            c.offline_session_enforced = false;
        });
        assert!(
            run_tacit_action(&rt, None, "live_status", json!({}))
                .await
                .is_err()
        );

        // AnonCloud blocks managed prover_start on Windows/Linux (no loopback-only netns).
        rt.door_state.update_config(|c| {
            c.set_security_profile(SecurityProfile::AnonCloud);
            c.offline_session_enforced = false;
        });
        assert!(
            run_tacit_action(
                &rt,
                None,
                "prover_start",
                json!({
                    "binaryPath": "/usr/local/bin/tacit-prover",
                    "expectedSha256": "aa".repeat(32),
                    "approvalOpId": "tacit-op-1",
                    "poolMiningOptIn": false
                }),
            )
            .await
            .is_err()
        );
        // AnonCloud also blocks staging proverLocalLaunch on Win/Linux.
        assert!(
            run_tacit_action(
                &rt,
                None,
                "journal_stage_op",
                json!({
                    "kind": "proverLocalLaunch",
                    "binarySha256": "aa".repeat(32)
                }),
            )
            .await
            .is_err()
        );

        // PrivateCloud still requires OS owner authentication (AppHandle) to stage or launch.
        rt.door_state.update_config(|c| {
            c.set_security_profile(SecurityProfile::PrivateCloud);
            c.offline_session_enforced = false;
        });
        let stage_err = run_tacit_action(
            &rt,
            None,
            "journal_stage_op",
            json!({
                "kind": "starfishExit",
                "asset": "ETH",
                "amountHuman": "1.0",
                "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
            }),
        )
        .await
        .unwrap_err();
        assert!(matches!(stage_err, AppError::Vault(_)));

        let start_err = run_tacit_action(
            &rt,
            None,
            "prover_start",
            json!({
                "binaryPath": "/usr/local/bin/tacit-prover",
                "expectedSha256": "aa".repeat(32),
                "approvalOpId": "tacit-op-1",
                "poolMiningOptIn": false
            }),
        )
        .await
        .unwrap_err();
        assert!(matches!(start_err, AppError::Vault(_)));

        // Persistent owner principal stays stable across calls once created.
        let p1 = resolve_or_create_owner_principal(&rt.data_dir).unwrap();
        let p2 = resolve_or_create_owner_principal(&rt.data_dir).unwrap();
        assert_eq!(p1, p2);
        assert!(!p1.is_nil());

        // journal_revalidate_op succeeds once a verified principal stages under the live epoch.
        let _ = sync_live_policy(&rt).unwrap();
        let staged = starfish_journal::dispatch_journal_action(
            &rt.data_dir,
            "journal_stage_op",
            &json!({
                "kind": "starfishExit",
                "asset": "ETH",
                "amountHuman": "1.0",
                "destination": "0x0000000000000c9e1d42cbd694a1dd3715e22d83",
                "approvingPrincipalId": p1.to_string()
            }),
            SecurityProfile::PrivateCloud,
            false,
            Utc::now(),
        )
        .unwrap();
        let op_id = staged["operation"]["opId"].as_str().unwrap().to_string();
        let armed = run_tacit_action(&rt, None, "journal_revalidate_op", json!({ "opId": op_id }))
            .await
            .unwrap();
        assert_eq!(armed["operation"]["phase"], json!("awaitingExecution"));
    }
}
