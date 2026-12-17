//! Tauri v2 IPC bridge for `Private → Gnosis VPN` (delegates directly to `cloak_core::gnosis_vpn`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use cloak_core::PolicySnapshot;
use cloak_core::gnosis_vpn::{
    DEFAULT_SOCKET_PATH, GnosisVpnActionKind, GnosisVpnActionRequest,
    GnosisVpnApprovalPrepareRequest, GnosisVpnBinaryRole, GnosisVpnError, GnosisVpnPostureInput,
    GnosisVpnProposalStatus, GnosisVpnRuntimeEnv, VerifiedProcessCtlRunner, current_platform_label,
    execute_gnosis_vpn_action_with_runner, inspect_binaries, inspect_gnosis_vpn_status,
    load_gnosis_vpn_journal_read_only, pin_verified_binary, prepare_gnosis_vpn_approval,
    standard_install_dirs, teardown_gnosis_vpn_for_posture_with_runner, unpin_binary,
    update_gnosis_vpn_proposal_status,
};
use serde_json::{Value, json};
use tauri::{AppHandle, State, WebviewWindow};

use crate::{AppError, CloakRuntime, agent_home_policy, platform_io, session_log, taskmarket_auth};

fn map_err(err: GnosisVpnError) -> AppError {
    match err.code() {
        "gnosis_vpn_blocked_offline" | "gnosis_vpn_profile_blocked" => {
            AppError::SecurityProfileBlocked(err.to_string())
        }
        "invalid_destination"
        | "invalid_keep_alive"
        | "invalid_sha256"
        | "gnosis_vpn_unsafe_binary" => AppError::InvalidInput(err.to_string()),
        _ => AppError::Runtime(format!("{}: {}", err.code(), err)),
    }
}

fn live_posture(rt: &CloakRuntime) -> GnosisVpnPostureInput {
    let cfg = rt.door_state.config();
    GnosisVpnPostureInput {
        profile: cfg.effective_security_profile(),
        offline_session_enforced: cfg.offline_session_enforced,
        cloak_tor_running: platform_io::tor_socks5h_proxy(rt).is_some(),
    }
}

fn reject_socket_override(params: &Value) -> Result<(), AppError> {
    let Some(raw) = params.get("socketPath") else {
        return Ok(());
    };
    if raw.is_null() {
        return Ok(());
    }
    let Some(text) = raw.as_str() else {
        return Err(AppError::InvalidInput(
            "Custom Gnosis VPN socketPath overrides are not permitted.".into(),
        ));
    };
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == DEFAULT_SOCKET_PATH {
        return Ok(());
    }
    Err(AppError::InvalidInput(
        "Custom Gnosis VPN socketPath overrides are not permitted.".into(),
    ))
}

fn observe_policy(rt: &CloakRuntime) -> Result<PolicySnapshot, AppError> {
    let cfg = rt.door_state.config();
    let host_ctx = agent_home_policy::host_policy_context(rt, &cfg);
    agent_home_policy::observe_live_policy(&rt.data_dir, &cfg, &host_ctx, Utc::now())
        .map_err(|e| AppError::Runtime(format!("Policy snapshot unavailable: {e}")))
}

#[tauri::command]
pub async fn gnosis_vpn_action(
    action: String,
    params: Option<Value>,
    app: AppHandle,
    window: WebviewWindow,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    let p = params.unwrap_or_else(|| json!({}));
    reject_socket_override(&p)?;

    let mutating = matches!(
        action.as_str(),
        "pin_binary" | "unpin_binary" | "prepare_approval" | "execute_action" | "resolve_proposal"
    );
    if mutating && window.label() != "main" {
        return Err(AppError::InvalidInput(
            "Gnosis VPN changes are only permitted from the main Cloak window.".into(),
        ));
    }

    match action.as_str() {
        "pin_binary" | "unpin_binary" => {
            let role_raw = p
                .get("role")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing binary role.".into()))?;
            let role = GnosisVpnBinaryRole::parse(role_raw)
                .ok_or_else(|| AppError::InvalidInput(format!("Unknown role: {role_raw}")))?;
            let live_policy = observe_policy(&runtime)?;
            let verb = if action == "pin_binary" {
                "pin the verified SHA-256 digest for"
            } else {
                "remove the SHA-256 pin for"
            };
            let prompt = format!(
                "Confirm it's you to {verb} {} (policy epoch {}).",
                role.binary_name(),
                live_policy.policy_epoch
            );
            taskmarket_auth::verify_owner_and_recheck_epoch(&runtime, &app, &prompt, &live_policy)
                .await?;
        }
        "prepare_approval" => {
            let _ = observe_policy(&runtime)?;
        }
        "execute_action" => {
            let req: GnosisVpnActionRequest = serde_json::from_value(p.clone())
                .map_err(|e| AppError::InvalidInput(format!("Invalid action params: {e}")))?;
            if req.action.requires_approval_binding() {
                let live_policy = observe_policy(&runtime)?;
                let prompt = match req.action {
                    GnosisVpnActionKind::StartWorker => format!(
                        "Confirm it's you to start your Gnosis VPN HOPR worker (policy epoch {}).",
                        live_policy.policy_epoch
                    ),
                    GnosisVpnActionKind::Connect => format!(
                        "Confirm it's you to route this machine through Gnosis VPN exit '{}' (epoch {}).",
                        req.destination_id.as_deref().unwrap_or("unknown").trim(),
                        live_policy.policy_epoch
                    ),
                    _ => format!(
                        "Confirm Gnosis VPN action {} (policy epoch {}).",
                        req.action.op_id(),
                        live_policy.policy_epoch
                    ),
                };
                taskmarket_auth::verify_owner_and_recheck_epoch(
                    &runtime,
                    &app,
                    &prompt,
                    &live_policy,
                )
                .await?;
            }
        }
        _ => {}
    }

    let rt = Arc::clone(&runtime);
    tokio::task::spawn_blocking(move || dispatch_blocking(&rt, &action, p))
        .await
        .map_err(|_| AppError::Runtime("Gnosis VPN request was interrupted.".into()))?
}

/// Awaited tunnel disconnect & worker stop on `Local only`, `Anon only`, or `Offline Session`
/// transitions, including when `GnosisVpnView` is unmounted. No-ops immediately when unpinned.
pub(crate) async fn teardown_for_posture_async(data_dir: PathBuf, reason: &'static str) {
    let res = tokio::task::spawn_blocking(move || {
        let dirs = standard_install_dirs();
        let sock = PathBuf::from(DEFAULT_SOCKET_PATH);
        let runner = VerifiedProcessCtlRunner;
        teardown_gnosis_vpn_for_posture_with_runner(
            &data_dir,
            reason,
            &dirs,
            &sock,
            &runner,
            Utc::now(),
        )
    })
    .await;
    match res {
        Ok(Ok(out)) if out.disconnected => session_log::note("gnosis_vpn", out.note),
        Ok(Ok(_)) => {}
        Ok(Err(err)) => {
            session_log::note("gnosis_vpn", format!("teardown failed ({reason}): {err}"));
        }
        Err(err) => {
            session_log::note(
                "gnosis_vpn",
                format!("teardown join error ({reason}): {err}"),
            );
        }
    }
}

fn dispatch_blocking(rt: &CloakRuntime, action: &str, p: Value) -> Result<Value, AppError> {
    let now = Utc::now();
    let dir = rt.data_dir.clone();
    let posture = live_posture(rt);
    let sock = PathBuf::from(DEFAULT_SOCKET_PATH);
    let dirs = standard_install_dirs();

    match action {
        "status" => {
            let snap = inspect_gnosis_vpn_status(&dir, posture, None, now).map_err(map_err)?;
            platform_io::to_json_value(snap)
        }
        "verify_binaries" => {
            let journal = load_gnosis_vpn_journal_read_only(&dir).map_err(map_err)?;
            let report = inspect_binaries(
                &journal.pinned_binaries,
                &dirs,
                &sock,
                current_platform_label(),
            );
            platform_io::to_json_value(report)
        }
        "pin_binary" => {
            let role_raw = p
                .get("role")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing binary role.".into()))?;
            let role = GnosisVpnBinaryRole::parse(role_raw)
                .ok_or_else(|| AppError::InvalidInput(format!("Unknown role: {role_raw}")))?;
            let path = p
                .get("binaryPath")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .ok_or_else(|| AppError::InvalidInput("Missing binaryPath.".into()))?;
            let sha = p
                .get("expectedSha256")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing expectedSha256.".into()))?;
            let tag = p
                .get("releaseTag")
                .and_then(Value::as_str)
                .map(String::from);
            let entry = pin_verified_binary(&dir, role, &path, sha, tag, now).map_err(map_err)?;
            platform_io::to_json_value(entry)
        }
        "unpin_binary" => {
            let role_raw = p
                .get("role")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing binary role.".into()))?;
            let role = GnosisVpnBinaryRole::parse(role_raw)
                .ok_or_else(|| AppError::InvalidInput(format!("Unknown role: {role_raw}")))?;
            let removed = unpin_binary(&dir, role, now).map_err(map_err)?;
            Ok(json!({ "removed": removed }))
        }
        "prepare_approval" => {
            let req: GnosisVpnApprovalPrepareRequest = serde_json::from_value(p)
                .map_err(|e| AppError::InvalidInput(format!("Invalid approval params: {e}")))?;
            let review =
                prepare_gnosis_vpn_approval(&dir, posture, &req, &dirs, now).map_err(map_err)?;
            platform_io::to_json_value(review)
        }
        "execute_action" => {
            let req: GnosisVpnActionRequest = serde_json::from_value(p)
                .map_err(|e| AppError::InvalidInput(format!("Invalid action params: {e}")))?;
            let runner = VerifiedProcessCtlRunner;
            let env = GnosisVpnRuntimeEnv {
                search_dirs: &dirs,
                socket_path: &sock,
                platform: current_platform_label(),
                runner: &runner,
            };
            let outcome = execute_gnosis_vpn_action_with_runner(&dir, posture, req, env, now)
                .map_err(map_err)?;
            platform_io::to_json_value(outcome)
        }
        "teardown_for_posture" => {
            let reason = p
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("security_posture_downgrade");
            let runner = VerifiedProcessCtlRunner;
            let out = teardown_gnosis_vpn_for_posture_with_runner(
                &dir,
                reason,
                &dirs,
                Path::new(&sock),
                &runner,
                now,
            )
            .map_err(map_err)?;
            platform_io::to_json_value(out)
        }
        "resolve_proposal" => {
            let proposal_id = p
                .get("proposalId")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("Missing proposalId.".into()))?;
            let status: GnosisVpnProposalStatus = serde_json::from_value(
                p.get("status")
                    .cloned()
                    .ok_or_else(|| AppError::InvalidInput("Missing status.".into()))?,
            )
            .map_err(|e| AppError::InvalidInput(format!("Invalid proposal status: {e}")))?;
            let updated = update_gnosis_vpn_proposal_status(&dir, proposal_id, status, now)
                .map_err(map_err)?;
            platform_io::to_json_value(updated)
        }
        other => Err(AppError::InvalidInput(format!(
            "Unknown gnosis_vpn_action '{other}'"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_posture_and_invalid_errors_accurately() {
        let offline = map_err(GnosisVpnError::new("gnosis_vpn_blocked_offline", "offline"));
        assert!(matches!(offline, AppError::SecurityProfileBlocked(_)));

        let bad_sha = map_err(GnosisVpnError::new("invalid_sha256", "bad"));
        assert!(matches!(bad_sha, AppError::InvalidInput(_)));

        assert!(reject_socket_override(&json!({})).is_ok());
        assert!(reject_socket_override(&json!({ "socketPath": null })).is_ok());
        assert!(reject_socket_override(&json!({ "socketPath": DEFAULT_SOCKET_PATH })).is_ok());
        assert!(matches!(
            reject_socket_override(&json!({ "socketPath": "/tmp/custom.sock" })),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            reject_socket_override(&json!({ "socketPath": "--help" })),
            Err(AppError::InvalidInput(_))
        ));
    }
}
