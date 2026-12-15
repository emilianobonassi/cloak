//! Background Tor cover-traffic worker (single-worker bounded session) and IPC commands.

use crate::{AppError, CloakRuntime};
use cloak_core::{CoverLiveState, CoverSessionController, CoverTrafficPolicy};
use cloak_door::{
    CoverEntry, CoverLog, CoverLogClear, LiveParanoidReadiness, cover_fetch_wait, cover_idle_wait,
    fetch_cover_page, pick_cover_page, pick_cover_pages,
};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

pub const EVENT_COVER_LOG_CHANGED: &str = "cloak://cover-log-changed";

fn cover_tor(runtime: &CloakRuntime) -> Option<SocketAddr> {
    let cfg = runtime.door_state.config();
    (cfg.effective_security_profile().allows_any_cloud() && cfg.firewall_snapshot.cover)
        .then(|| runtime.tor_manager.socks_addr())
        .flatten()
}

fn sync_door_paranoid_readiness(runtime: &CloakRuntime, cover_state: CoverLiveState) {
    let tor_ready = runtime.tor_manager.status().state == cloak_core::TorState::Bootstrapped;
    let zkapi_ready = runtime.current_zkapi_client().is_some();
    runtime
        .door_state
        .set_live_paranoid_readiness(LiveParanoidReadiness {
            tor_ready,
            cover_state,
            zkapi_ready,
        });
}

pub fn spawn_cover_traffic(app: AppHandle, runtime: Arc<CloakRuntime>) {
    let log = Arc::new(CoverLog::open(runtime.data_dir.join("cover-log.jsonl")));
    let ctrl = Arc::new(Mutex::new(CoverSessionController::default()));
    app.manage(Arc::clone(&log));
    app.manage(Arc::clone(&ctrl));
    tauri::async_runtime::spawn(async move {
        let pool: Vec<String> = CoverTrafficPolicy::embedded()
            .urls()
            .iter()
            .filter(|u| cloak_core::is_allowed_cover_url(u))
            .cloned()
            .collect();
        let mut pages = Vec::new();
        loop {
            let Some(tor) = cover_tor(&runtime) else {
                pages.clear();
                let st = ctrl
                    .lock()
                    .map(|mut g| {
                        g.on_tor_disconnected();
                        g.state
                    })
                    .unwrap_or(CoverLiveState::Off);
                sync_door_paranoid_readiness(&runtime, st);
                tokio::time::sleep(cover_idle_wait()).await;
                continue;
            };
            let (allowed, st) = ctrl
                .lock()
                .map(|mut g| {
                    if g.state == CoverLiveState::StoppedSessionEnded {
                        return (false, g.state);
                    }
                    let ok = g.acquire_worker("tauri-host-cover").is_ok() && !g.is_cap_reached();
                    (ok, g.state)
                })
                .unwrap_or((false, CoverLiveState::Off));
            sync_door_paranoid_readiness(&runtime, st);
            if !allowed {
                tokio::time::sleep(cover_idle_wait()).await;
                continue;
            }
            if pages.is_empty() {
                pages = pick_cover_pages(&pool);
                tokio::time::sleep(cover_idle_wait()).await;
                continue;
            }
            let Some(url) = pick_cover_page(&pages) else {
                continue;
            };
            let entry = fetch_cover_page(tor, &url).await;
            let next_st = ctrl
                .lock()
                .map(|mut g| g.record_fetch(entry.bytes, entry.error.is_some()))
                .unwrap_or(CoverLiveState::Off);
            sync_door_paranoid_readiness(&runtime, next_st);
            if cover_tor(&runtime).is_some() {
                let _ = log.append(entry);
                let _ = app.emit(EVENT_COVER_LOG_CHANGED, ());
            }
            tokio::time::sleep(cover_fetch_wait()).await;
        }
    });
}

#[tauri::command]
pub async fn get_cover_log(log: State<'_, Arc<CoverLog>>) -> Result<Vec<CoverEntry>, AppError> {
    Ok(log.entries())
}

#[tauri::command]
pub async fn clear_cover_log(
    which: CoverLogClear,
    log: State<'_, Arc<CoverLog>>,
) -> Result<Vec<CoverEntry>, AppError> {
    log.clear(which)
        .map_err(|e| AppError::Storage(e.to_string()))
}

#[tauri::command]
pub async fn get_paranoid_cover_status(
    ctrl: State<'_, Arc<Mutex<CoverSessionController>>>,
) -> Result<CoverSessionController, AppError> {
    Ok(ctrl.lock().map_err(|_| AppError::StateLock)?.clone())
}

#[tauri::command]
pub async fn set_paranoid_cover_cap(
    max_mb: u64,
    stop_session: bool,
    runtime: State<'_, Arc<CloakRuntime>>,
    ctrl: State<'_, Arc<Mutex<CoverSessionController>>>,
) -> Result<CoverSessionController, AppError> {
    if stop_session && runtime.door_state.config().paranoid_mode_enabled {
        return Err(AppError::SecurityProfileBlocked(
            "Cover traffic stays on while Paranoid Mode is on. You can still adjust the session cap."
                .into(),
        ));
    }
    let mut g = ctrl.lock().map_err(|_| AppError::StateLock)?;
    let max_req = g.max_requests_per_session;
    if stop_session {
        g.end_protected_session();
    } else {
        g.resume_protected_session();
        g.set_limits(max_mb.clamp(1, 512) * 1024 * 1024, max_req);
    }
    let snapshot = g.clone();
    drop(g);
    sync_door_paranoid_readiness(&runtime, snapshot.state);
    Ok(snapshot)
}
