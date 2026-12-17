//! Modular FFI dispatcher for Arcium Blackthorn (`blackthorn.*` ops).

use std::path::PathBuf;

use chrono::Utc;
use cloak_core::blackthorn::{
    self, BlackthornMcpDispatchContext, BlackthornReceiptRecord, blackthorn_active_spend_summary,
    clear_blackthorn_receipts_preserving_spend, detect_blackthorn_cli,
    dispatch_blackthorn_mcp_tool, evaluate_blackthorn_readiness,
    fetch_and_verify_blackthorn_attestation, known_blackthorn_models, load_blackthorn_state,
    mutate_blackthorn_state, probe_blackthorn_bridge, record_blackthorn_receipt,
    run_blackthorn_cli_verify, validate_blackthorn_port,
};
use cloak_core::security_profile::SecurityProfile;
use serde_json::{Value, json};

use crate::{FfiError, FfiResult, val};

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("blackthorn ffi tokio runtime")
    })
}

pub(crate) fn dispatch(
    op: &str,
    params: Value,
    clamp_policy: fn(SecurityProfile, bool) -> (SecurityProfile, bool),
) -> FfiResult {
    match op {
        "blackthorn.status" => {
            let p = ffi_params!(params;
                data_dir: PathBuf,
                security_profile: SecurityProfile,
                #[serde(default)] offline_session_enforced: bool,
                #[serde(default)] has_api_key: bool,
                #[serde(default)] tor_running: bool
            );
            let (profile, offline) = clamp_policy(p.security_profile, p.offline_session_enforced);
            let state = load_blackthorn_state(&p.data_dir);
            let now = Utc::now();
            let spend = blackthorn_active_spend_summary(&state, now);
            let ctx = BlackthornMcpDispatchContext {
                data_dir: &p.data_dir,
                security_profile: profile,
                has_api_key: p.has_api_key,
                is_remote_lease: false,
                offline_session_enforced: offline,
                tor_running: p.tor_running,
            };
            let readiness = evaluate_blackthorn_readiness(&ctx, &state, now);
            let cli = detect_blackthorn_cli();
            val(json!({
                "state": state,
                "spend": spend,
                "cli": cli,
                "knownModels": known_blackthorn_models(),
                "readiness": readiness,
            }))
        }
        "blackthorn.save_config" => {
            let p = ffi_params!(params;
                data_dir: PathBuf,
                #[serde(default)] bridge_port: Option<u16>,
                #[serde(default)] selected_model_id: Option<String>,
                #[serde(default)] via_tor_attestation: Option<bool>,
                #[serde(default)] require_verified_attestation: Option<bool>,
                #[serde(default)] daily_spend_cap_micro_usd: Option<u64>,
                #[serde(default)] per_request_cap_micro_usd: Option<u64>
            );
            let next = mutate_blackthorn_state(&p.data_dir, |st| {
                if let Some(port) = p.bridge_port {
                    st.config.bridge_port = validate_blackthorn_port(port)?;
                }
                if let Some(model) = p.selected_model_id {
                    let trimmed = model.trim();
                    if !trimmed.is_empty() {
                        st.config.selected_model_id = trimmed.to_string();
                    }
                }
                if let Some(via_tor) = p.via_tor_attestation {
                    st.config.via_tor_attestation = via_tor;
                }
                if let Some(req_att) = p.require_verified_attestation {
                    st.config.require_verified_attestation = req_att;
                }
                if let Some(daily) = p.daily_spend_cap_micro_usd {
                    st.config.daily_spend_cap_micro_usd = daily;
                }
                if let Some(per_req) = p.per_request_cap_micro_usd {
                    st.config.per_request_cap_micro_usd = per_req;
                }
                Ok(())
            })
            .map_err(|e| FfiError::new(e.code(), e.to_string()))?;
            val(next)
        }
        "blackthorn.verify_live" => {
            let p = ffi_params!(params;
                data_dir: PathBuf,
                security_profile: SecurityProfile,
                #[serde(default)] offline_session_enforced: bool,
                #[serde(default)] via_tor: bool,
                #[serde(default)] tor_socks_proxy: Option<String>,
                #[serde(default)] include_cli_verify: bool
            );
            let persisted = load_blackthorn_state(&p.data_dir);
            if persisted.config.via_tor_attestation && !p.via_tor {
                return Err(FfiError::new(
                    "blackthorn_tor_downgrade_blocked",
                    "Blackthorn Tor routing is enabled; refusing to downgrade to direct HTTPS.",
                ));
            }
            let effective_tor = p.via_tor || persisted.config.via_tor_attestation;
            let (profile, offline) = clamp_policy(p.security_profile, p.offline_session_enforced);
            let mut bundle = runtime()
                .block_on(fetch_and_verify_blackthorn_attestation(
                    profile,
                    offline,
                    effective_tor,
                    p.tor_socks_proxy.as_deref(),
                ))
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?;
            let (mid_profile, mid_offline) =
                clamp_policy(p.security_profile, p.offline_session_enforced);
            let mid_tor = load_blackthorn_state(&p.data_dir)
                .config
                .via_tor_attestation;
            if mid_profile != SecurityProfile::PrivateCloud || mid_offline {
                return Err(FfiError::new(
                    "blackthorn_posture_changed",
                    "Blackthorn check cancelled after security posture changed.",
                ));
            }
            if mid_tor && !effective_tor {
                return Err(FfiError::new(
                    "blackthorn_tor_downgrade_blocked",
                    "Blackthorn Tor routing was enabled during check; discarding direct result.",
                ));
            }
            // Skip invoking external `blackthorn` CLI when Tor is enabled so it
            // can never open a direct clearnet connection bypassing Tor.
            if p.include_cli_verify
                && !effective_tor
                && !mid_tor
                && let Ok(cli_checks) = run_blackthorn_cli_verify(mid_profile, mid_offline)
            {
                bundle.cli_checks = cli_checks;
            }
            let (post_profile, post_offline) =
                clamp_policy(p.security_profile, p.offline_session_enforced);
            let post_tor = load_blackthorn_state(&p.data_dir)
                .config
                .via_tor_attestation;
            if post_profile != SecurityProfile::PrivateCloud
                || post_offline
                || (post_tor && !effective_tor)
            {
                return Err(FfiError::new(
                    "blackthorn_posture_changed",
                    "Blackthorn check cancelled before saving after posture changed.",
                ));
            }
            let saved = bundle.clone();
            let _ = mutate_blackthorn_state(&p.data_dir, |st| {
                st.last_attestation = Some(saved);
                Ok(())
            });
            val(bundle)
        }
        "blackthorn.probe_bridge" => {
            let p = ffi_params!(params;
                data_dir: PathBuf,
                security_profile: SecurityProfile,
                #[serde(default)] offline_session_enforced: bool,
                #[serde(default)] bridge_port: Option<u16>
            );
            let (profile, offline) = clamp_policy(p.security_profile, p.offline_session_enforced);
            let state = load_blackthorn_state(&p.data_dir);
            let port = p.bridge_port.unwrap_or(state.config.bridge_port);
            let probe = runtime()
                .block_on(probe_blackthorn_bridge(profile, offline, port))
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?;
            let models_copy = probe.models.clone();
            let checked_copy = probe.checked_at.clone();
            let _ = mutate_blackthorn_state(&p.data_dir, |st| {
                st.last_bridge_models = models_copy;
                st.last_bridge_checked_at = Some(checked_copy);
                Ok(())
            });
            val(probe)
        }
        "blackthorn.record_receipt" => {
            let p = ffi_params!(params; data_dir: PathBuf, receipt: BlackthornReceiptRecord);
            let next = record_blackthorn_receipt(&p.data_dir, p.receipt, Utc::now())
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?;
            val(next)
        }
        "blackthorn.clear_receipts" => {
            let p = ffi_params!(params; data_dir: PathBuf);
            let next = clear_blackthorn_receipts_preserving_spend(&p.data_dir)
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?;
            val(next)
        }
        "blackthorn.mcp_tools" => {
            Ok(json!({ "tools": blackthorn::blackthorn_mcp_tool_definitions() }))
        }
        "blackthorn.mcp_dispatch" => {
            let p = ffi_params!(params;
                data_dir: PathBuf,
                name: String,
                #[serde(default)] arguments: Value,
                security_profile: SecurityProfile,
                #[serde(default)] has_api_key: bool,
                #[serde(default)] is_remote_lease: bool,
                #[serde(default)] offline_session_enforced: bool,
                #[serde(default)] tor_running: bool
            );
            let (profile, offline) = clamp_policy(p.security_profile, p.offline_session_enforced);
            let ctx = BlackthornMcpDispatchContext {
                data_dir: &p.data_dir,
                security_profile: profile,
                has_api_key: p.has_api_key,
                is_remote_lease: p.is_remote_lease,
                offline_session_enforced: offline,
                tor_running: p.tor_running,
            };
            let out = dispatch_blackthorn_mcp_tool(&ctx, &p.name, &p.arguments)
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?;
            val(out)
        }
        _ => Err(FfiError::new(
            "unknown_op",
            format!("unsupported blackthorn FFI op: {op}"),
        )),
    }
}
