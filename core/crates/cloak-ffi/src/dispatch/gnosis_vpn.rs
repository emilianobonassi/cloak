//! FFI dispatcher submodule for `Private → Gnosis VPN` (`gnosis_vpn.*`).

use std::path::{Path, PathBuf};

use chrono::Utc;
use cloak_core::app_platform::DomainMcpCallContext;
use cloak_core::gnosis_vpn::{
    DEFAULT_SOCKET_PATH, GnosisVpnActionRequest, GnosisVpnApprovalPrepareRequest,
    GnosisVpnBinaryRole, GnosisVpnError, GnosisVpnPostureInput, GnosisVpnProposalStatus,
    GnosisVpnRuntimeEnv, VerifiedProcessCtlRunner, current_platform_label,
    dispatch_gnosis_vpn_mcp_tool, execute_gnosis_vpn_action_with_runner, inspect_binaries,
    inspect_gnosis_vpn_status, load_gnosis_vpn_journal_read_only, pin_verified_binary,
    prepare_gnosis_vpn_approval, standard_install_dirs,
    teardown_gnosis_vpn_for_posture_with_runner, unpin_binary, update_gnosis_vpn_proposal_status,
};
use cloak_core::security_profile::SecurityProfile;
use serde::Deserialize;
use serde_json::Value;

use super::{McpCommonParams, effective_science_policy, mcp_err, parse_corpus_pairs, resolve_dir};
use crate::{FfiError, FfiResult, parse_params, val};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GnosisVpnBaseParams {
    #[serde(default)]
    data_dir: Option<PathBuf>,
    #[serde(default)]
    security_profile: Option<SecurityProfile>,
    #[serde(default)]
    offline_session_enforced: bool,
    #[serde(default)]
    cloak_tor_running: bool,
}

impl GnosisVpnBaseParams {
    fn resolve(&self) -> (PathBuf, GnosisVpnPostureInput, PathBuf) {
        let (profile, offline) = effective_science_policy(
            self.security_profile.unwrap_or(SecurityProfile::LocalOnly),
            self.offline_session_enforced,
        );
        let dir = resolve_dir(self.data_dir.clone());
        let sock = PathBuf::from(DEFAULT_SOCKET_PATH);
        let posture = GnosisVpnPostureInput {
            profile,
            offline_session_enforced: offline,
            cloak_tor_running: self.cloak_tor_running,
        };
        (dir, posture, sock)
    }
}

fn reject_socket_override(params: &Value) -> FfiResult<()> {
    let Some(raw) = params.get("socketPath") else {
        return Ok(());
    };
    if raw.is_null() {
        return Ok(());
    }
    let Some(text) = raw.as_str() else {
        return Err(FfiError::invalid(
            "Custom Gnosis VPN socketPath overrides are not permitted.",
        ));
    };
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == DEFAULT_SOCKET_PATH {
        return Ok(());
    }
    Err(FfiError::invalid(
        "Custom Gnosis VPN socketPath overrides are not permitted.",
    ))
}

fn map_err(err: GnosisVpnError) -> FfiError {
    FfiError::new(err.code(), err.to_string())
}

pub(super) fn dispatch(op: &str, params: Value) -> FfiResult {
    let now = Utc::now();
    reject_socket_override(&params)?;
    match op {
        "gnosis_vpn.status" => {
            let base: GnosisVpnBaseParams = parse_params(params)?;
            let (dir, posture, _) = base.resolve();
            let snap = inspect_gnosis_vpn_status(&dir, posture, None, now).map_err(map_err)?;
            val(snap)
        }
        "gnosis_vpn.verify_binaries" => {
            let base: GnosisVpnBaseParams = parse_params(params)?;
            let (dir, _, sock) = base.resolve();
            let journal = load_gnosis_vpn_journal_read_only(&dir).map_err(map_err)?;
            let dirs = standard_install_dirs();
            let report = inspect_binaries(
                &journal.pinned_binaries,
                &dirs,
                &sock,
                current_platform_label(),
            );
            val(report)
        }
        "gnosis_vpn.pin_binary" => {
            let p = ffi_params!(params;
                #[serde(default)] data_dir: Option<PathBuf>,
                role: String,
                binary_path: PathBuf,
                expected_sha256: String,
                #[serde(default)] release_tag: Option<String>,
            );
            let dir = resolve_dir(p.data_dir);
            let role = GnosisVpnBinaryRole::parse(&p.role).ok_or_else(|| {
                FfiError::invalid(format!("Unknown Gnosis VPN binary role: {}", p.role))
            })?;
            let entry = pin_verified_binary(
                &dir,
                role,
                &p.binary_path,
                &p.expected_sha256,
                p.release_tag,
                now,
            )
            .map_err(map_err)?;
            val(entry)
        }
        "gnosis_vpn.unpin_binary" => {
            let p = ffi_params!(params;
                #[serde(default)] data_dir: Option<PathBuf>,
                role: String,
            );
            let dir = resolve_dir(p.data_dir);
            let role = GnosisVpnBinaryRole::parse(&p.role).ok_or_else(|| {
                FfiError::invalid(format!("Unknown Gnosis VPN binary role: {}", p.role))
            })?;
            let removed = unpin_binary(&dir, role, now).map_err(map_err)?;
            val(serde_json::json!({ "removed": removed }))
        }
        "gnosis_vpn.prepare_approval" => {
            let p = ffi_params!(params;
                #[serde(flatten)] base: GnosisVpnBaseParams,
                #[serde(flatten)] req: GnosisVpnApprovalPrepareRequest,
            );
            let (dir, posture, _) = p.base.resolve();
            let dirs = standard_install_dirs();
            let review =
                prepare_gnosis_vpn_approval(&dir, posture, &p.req, &dirs, now).map_err(map_err)?;
            val(review)
        }
        "gnosis_vpn.execute_action" => {
            let p = ffi_params!(params;
                #[serde(flatten)] base: GnosisVpnBaseParams,
                #[serde(flatten)] req: GnosisVpnActionRequest,
            );
            let (dir, posture, sock) = p.base.resolve();
            let dirs = standard_install_dirs();
            let runner = VerifiedProcessCtlRunner;
            let env = GnosisVpnRuntimeEnv {
                search_dirs: &dirs,
                socket_path: &sock,
                platform: current_platform_label(),
                runner: &runner,
            };
            let outcome = execute_gnosis_vpn_action_with_runner(&dir, posture, p.req, env, now)
                .map_err(map_err)?;
            val(outcome)
        }
        "gnosis_vpn.teardown_for_posture" => {
            let p = ffi_params!(params;
                #[serde(default)] data_dir: Option<PathBuf>,
                #[serde(default)] reason: Option<String>,
            );
            let dir = resolve_dir(p.data_dir);
            let dirs = standard_install_dirs();
            let sock = PathBuf::from(DEFAULT_SOCKET_PATH);
            let runner = VerifiedProcessCtlRunner;
            let reason = p.reason.as_deref().unwrap_or("security_posture_downgrade");
            let out = teardown_gnosis_vpn_for_posture_with_runner(
                &dir,
                reason,
                &dirs,
                Path::new(&sock),
                &runner,
                now,
            )
            .map_err(map_err)?;
            val(out)
        }
        "gnosis_vpn.resolve_proposal" => {
            let p = ffi_params!(params;
                #[serde(default)] data_dir: Option<PathBuf>,
                proposal_id: String,
                status: GnosisVpnProposalStatus,
            );
            let dir = resolve_dir(p.data_dir);
            let updated = update_gnosis_vpn_proposal_status(&dir, &p.proposal_id, p.status, now)
                .map_err(map_err)?;
            val(updated)
        }
        "gnosis_vpn.mcp_call" => {
            let p: McpCommonParams = parse_params(params)?;
            let (profile, offline) = p.resolve_strict_policy()?;
            let dir = resolve_dir(p.data_dir);
            let ctx = DomainMcpCallContext {
                caller_label: p.caller_label,
                is_remote: p.is_remote,
                security_profile: Some(profile),
                offline_session_enforced: offline,
                require_tor: None,
                tor_socks_port: p.tor_socks_port,
                tor_socks_unix_path: p.tor_socks_unix_path,
                private_terms: p.private_terms,
                private_corpus: parse_corpus_pairs(p.private_corpus),
            };
            dispatch_gnosis_vpn_mcp_tool(&dir, &p.name, &p.arguments, &ctx).map_err(mcp_err)
        }
        _ => Err(FfiError::new(
            "unknown_op",
            format!("unsupported gnosis_vpn op: {op}"),
        )),
    }
}
