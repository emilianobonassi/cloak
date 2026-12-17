//! Windows & Linux Tauri IPC commands for Malibu Cloud Client (`api.malibu.tech`).
//!
//! Malibu Cloud Client inference is portable across macOS, Windows, and Linux;
//! MLX compute hosting (`macprovider-cli`) remains Apple Silicon macOS only.

use std::sync::Arc;

use cloak_core::{
    DoorRoute, MALIBU_DEFAULT_MODEL, MalibuAgentRoutePlan, MalibuPoolSnapshot,
    MalibuRoutePlanInput, SecurityProfile, build_malibu_agent_route_plan,
    fetch_malibu_pool_snapshot, save_cached_malibu_pool_snapshot,
};

use crate::{AppError, CloakRuntime, lock_state};

pub(crate) fn is_malibu_pre_charge_code(code: &str) -> bool {
    matches!(
        code,
        "malibu_unauthorized"
            | "malibu_unsupported_n"
            | "malibu_quota_exhausted"
            | "malibu_no_ready_host"
            | "model_not_found"
            | "rate_limited"
            | "redirect_refused"
            | "provider_unauthorized"
            | "provider_unreachable"
            | "tor_down"
    )
}

#[tauri::command]
pub async fn get_malibu_pool_snapshot(
    runtime: tauri::State<'_, Arc<CloakRuntime>>,
) -> Result<MalibuPoolSnapshot, AppError> {
    let cfg = runtime.door_state.config();
    let profile = cfg.effective_security_profile();
    let via_tor = cfg.firewall_snapshot.token_tor;
    let proxy = runtime
        .tor_manager
        .socks_addr()
        .map(|addr| format!("socks5h://{addr}"));
    let snap = fetch_malibu_pool_snapshot(
        profile,
        cfg.offline_session_enforced,
        via_tor,
        proxy.as_deref(),
    )
    .await
    .map_err(AppError::Runtime)?;
    let post_cfg = runtime.door_state.config();
    if post_cfg.offline_session_enforced
        || post_cfg.effective_security_profile() != SecurityProfile::PrivateCloud
    {
        return Err(AppError::Runtime(
            "Security posture changed while loading Malibu telemetry.".into(),
        ));
    }
    let _ = save_cached_malibu_pool_snapshot(&runtime.data_dir, &snap);
    Ok(snap)
}

#[tauri::command]
pub fn get_malibu_agent_route_plan(
    runtime: tauri::State<'_, Arc<CloakRuntime>>,
    model: Option<String>,
    harness: Option<String>,
) -> Result<MalibuAgentRoutePlan, AppError> {
    let cfg = runtime.door_state.config();
    let selected = model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cfg.chat_models
                .get(&DoorRoute::Malibu)
                .map(String::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(MALIBU_DEFAULT_MODEL);
    let has_key = lock_state(&runtime.credentials)?
        .provider_api_key("malibu")
        .is_some();
    let fw = &cfg.firewall_snapshot;
    let shield_on = fw.block_secrets || fw.mask_entities;
    Ok(build_malibu_agent_route_plan(MalibuRoutePlanInput {
        door_port: cfg.door_port,
        model_id: Some(selected),
        profile: cfg.effective_security_profile(),
        offline_session_enforced: cfg.offline_session_enforced,
        via_tor: fw.token_tor,
        tor_running: runtime.tor_manager.socks_addr().is_some(),
        privacy_shield_enabled: Some(shield_on),
        api_key_configured: Some(has_key),
        harness_filter: harness.as_deref(),
    }))
}
