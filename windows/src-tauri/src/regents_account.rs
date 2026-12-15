//! Thin Tauri v2 IPC bridge over `cloak_core::regents_account::RegentsAccountManager`.

use std::{path::Path, sync::{Arc, Mutex}};
use cloak_core::{SecretStore, SecurityProfile, regents_account::{
    DEFAULT_REGENTS_API_BASE, DeviceLinkPollStatus, PendingDeviceLink, RegentsAccountError,
    RegentsAccountManager, RegentsAccountStatusDto, RegentsAccountSummary,
    RegentsInboxApprovalRequest, RegentsInboxCreateResponse, RegentsTechtreeDownloadResult,
    RegentsTechtreeOrder, assert_profile_allows_regents_account,
}};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use crate::{AppError, CloakRuntime, lock_state, platform_io};

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DeviceLinkPollOutcomeDto {
    Pending { expires_at_unix: i64 }, Approved { device_id: String, account: RegentsAccountSummary }, Denied, Expired, Consumed,
}
impl From<DeviceLinkPollStatus> for DeviceLinkPollOutcomeDto {
    fn from(s: DeviceLinkPollStatus) -> Self {
        match s {
            DeviceLinkPollStatus::Pending { expires_at_unix } => Self::Pending { expires_at_unix },
            DeviceLinkPollStatus::Approved { device_id, account } => Self::Approved { device_id, account },
            DeviceLinkPollStatus::Denied => Self::Denied,
            DeviceLinkPollStatus::Expired => Self::Expired,
            DeviceLinkPollStatus::Consumed => Self::Consumed,
        }
    }
}

camel_struct!(@ser pub struct RegentsAccountPollResultDto { pub poll: DeviceLinkPollOutcomeDto, pub status: RegentsAccountStatusDto });
pub struct RegentsAccountRuntime { manager: RegentsAccountManager, pending: Mutex<Option<PendingDeviceLink>> }

impl RegentsAccountRuntime {
    pub fn open(data_dir: &Path) -> Self {
        let api_base = std::env::var("CLOAK_REGENTS_API_BASE").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| DEFAULT_REGENTS_API_BASE.into());
        let manager = RegentsAccountManager::with_api_base(data_dir, SecretStore::new(data_dir), &api_base, false)
            .unwrap_or_else(|_| RegentsAccountManager::new(data_dir, SecretStore::new(data_dir)).expect("default HTTPS manager"));
        Self { manager, pending: Mutex::new(None) }
    }
    #[cfg(test)]
    pub(crate) fn with_test_api_base(data_dir: &Path, api_base: &str) -> Self {
        Self { manager: RegentsAccountManager::with_api_base(data_dir, SecretStore::with_local_key_file(data_dir), api_base, true).expect("test manager"), pending: Mutex::new(None) }
    }
    pub fn clear_pending(&self) { if let Ok(mut s) = self.pending.lock() { *s = None; } }
    fn clear_pending_if_matches(&self, link_id: &str) {
        if let Ok(mut s) = self.pending.lock() && s.as_ref().is_some_and(|p| p.link_id == link_id) { *s = None; }
    }
    pub fn status(&self, profile: SecurityProfile) -> Result<RegentsAccountStatusDto, AppError> {
        self.status_with_offline(profile, false)
    }
    pub fn status_with_offline(&self, profile: SecurityProfile, offline: bool) -> Result<RegentsAccountStatusDto, AppError> {
        if offline || !profile.allows_cloud_integrations() { self.clear_pending(); }
        let mut st = self.manager.status(profile).map_err(map_err)?;
        if offline {
            st.allowed_in_current_profile = false;
            st.suspended_by_profile = st.connected;
            st.profile_notice = Some(if st.connected {
                "Offline Session is active — Regents Account paused (zero background requests).".into()
            } else {
                "Offline Session is active — Regents Account connections are paused.".into()
            });
        }
        Ok(st)
    }
    pub async fn start_link(&self, profile: SecurityProfile, offline: bool, cloak_version: &str) -> Result<PendingDeviceLink, AppError> {
        if offline { self.clear_pending(); return Err(offline_blocked_err()); }
        let os = if cfg!(windows) { "Windows" } else if cfg!(target_os = "linux") { "Linux" } else { "macOS" };
        let label = format!("{} ({os})", platform_io::host_device_name("This PC"));
        let pending = self.manager.start_device_link(profile, &label, platform_io::platform_wire_name(), cloak_version).await.map_err(map_err)?;
        *lock_state(&self.pending)? = Some(pending.clone());
        Ok(pending)
    }
    pub async fn post_inbox_approval(&self, profile: SecurityProfile, req: &RegentsInboxApprovalRequest) -> Result<RegentsInboxCreateResponse, AppError> {
        self.manager.post_inbox_approval(profile, req).await.map_err(map_err)
    }
    pub async fn poll_link(&self, profile: SecurityProfile, offline: bool) -> Result<RegentsAccountPollResultDto, AppError> {
        if offline { self.clear_pending(); return Err(offline_blocked_err()); }
        if !profile.allows_cloud_integrations() { self.clear_pending(); }
        let pending = lock_state(&self.pending)?.clone().ok_or_else(|| AppError::InvalidInput("No active Regents device link challenge. Start a new QR code.".into()))?;
        match self.manager.poll_device_link(profile, &pending).await {
            Ok(outcome) => {
                if !matches!(outcome, DeviceLinkPollStatus::Pending { .. }) { self.clear_pending_if_matches(&pending.link_id); }
                Ok(RegentsAccountPollResultDto { poll: outcome.into(), status: self.status_with_offline(profile, false)? })
            }
            Err(err @ RegentsAccountError::ChallengeExpired) => { self.clear_pending_if_matches(&pending.link_id); Err(map_err(err)) }
            Err(err) => Err(map_err(err)),
        }
    }
    pub fn active_qr_url(&self, profile: SecurityProfile, offline: bool) -> Result<String, AppError> {
        if offline { self.clear_pending(); return Err(offline_blocked_err()); }
        assert_profile_allows_regents_account(profile).map_err(map_err)?;
        Ok(lock_state(&self.pending)?.as_ref().ok_or_else(|| AppError::InvalidInput("Start a Regents Account QR code first.".into()))?.qr_url.clone())
    }
    pub async fn refresh(&self, profile: SecurityProfile, offline: bool) -> Result<RegentsAccountStatusDto, AppError> {
        if offline { self.clear_pending(); return Err(offline_blocked_err()); }
        self.manager.refresh_summary(profile).await.map_err(map_err)?;
        self.status_with_offline(profile, false)
    }
    pub async fn disconnect(&self, profile: SecurityProfile, offline: bool) -> Result<RegentsAccountStatusDto, AppError> {
        self.clear_pending();
        let _ = self.manager.disconnect(if offline { SecurityProfile::LocalOnly } else { profile }).await.map_err(map_err)?;
        self.status_with_offline(profile, offline)
    }
    pub async fn list_techtree_orders(&self, profile: SecurityProfile, offline: bool) -> Result<Vec<RegentsTechtreeOrder>, AppError> {
        if offline { return Err(offline_blocked_err()); }
        self.manager.fetch_techtree_orders(profile).await.map_err(map_err)
    }
    pub async fn download_techtree_package(
        &self,
        profile: SecurityProfile,
        offline: bool,
        order_id: &str,
        expected_sha256: Option<&str>,
        preferred_filename: Option<&str>,
        dest_dir: &Path,
    ) -> Result<RegentsTechtreeDownloadResult, AppError> {
        if offline { return Err(offline_blocked_err()); }
        self.manager
            .download_techtree_order_package(profile, order_id, expected_sha256, preferred_filename, dest_dir)
            .await
            .map_err(map_err)
    }
}

fn map_err(err: RegentsAccountError) -> AppError {
    match err {
        RegentsAccountError::ProfileBlocked(m) => AppError::SecurityProfileBlocked(m),
        RegentsAccountError::ChallengeExpired | RegentsAccountError::HttpsRequired => AppError::InvalidInput(err.to_string()),
        RegentsAccountError::ChallengeRejected(m) | RegentsAccountError::InvalidEndpoint(m) => AppError::InvalidInput(m),
        RegentsAccountError::Storage(e) => AppError::Vault(e.to_string()),
        other => AppError::Runtime(other.to_string()),
    }
}
fn offline_blocked_err() -> AppError {
    AppError::SecurityProfileBlocked("Offline Session is active — Regents Account connections are paused.".into())
}
fn profile_and_offline(rt: &CloakRuntime) -> (SecurityProfile, bool) {
    let cfg = rt.door_state.config();
    (cfg.security_profile(), cfg.offline_session_enforced)
}

tauri_rt_cmd!(pub get_regents_account_state() -> RegentsAccountStatusDto, |rt| { let (p, off) = profile_and_offline(rt); rt.regents_account.status_with_offline(p, off) });
tauri_rt_cmd!(pub poll_regents_device_link() -> RegentsAccountPollResultDto, |rt| { let (p, off) = profile_and_offline(rt); rt.regents_account.poll_link(p, off).await });
tauri_rt_cmd!(pub cancel_regents_device_link() -> (), |rt| { rt.regents_account.clear_pending(); Ok(()) });
tauri_rt_cmd!(pub refresh_regents_account() -> RegentsAccountStatusDto, |rt| { let (p, off) = profile_and_offline(rt); rt.regents_account.refresh(p, off).await });
tauri_rt_cmd!(pub disconnect_regents_account() -> RegentsAccountStatusDto, |rt| { let (p, off) = profile_and_offline(rt); rt.regents_account.disconnect(p, off).await });
tauri_rt_cmd!(pub list_regents_techtree_orders() -> Vec<RegentsTechtreeOrder>, |rt| { let (p, off) = profile_and_offline(rt); rt.regents_account.list_techtree_orders(p, off).await });

#[tauri::command]
pub async fn download_regents_techtree_package(
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
    order_id: String,
    expected_sha256: Option<String>,
    preferred_filename: Option<String>,
) -> Result<RegentsTechtreeDownloadResult, AppError> {
    let (p, off) = profile_and_offline(&runtime);
    let dest_dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().app_data_dir().map(|d| d.join("downloads")))
        .map_err(|e| AppError::Runtime(format!("Could not resolve Downloads directory: {e}")))?;
    runtime
        .regents_account
        .download_techtree_package(
            p,
            off,
            &order_id,
            expected_sha256.as_deref(),
            preferred_filename.as_deref(),
            &dest_dir,
        )
        .await
}

#[tauri::command]
pub async fn start_regents_device_link(app: AppHandle, runtime: State<'_, Arc<CloakRuntime>>) -> Result<PendingDeviceLink, AppError> {
    let (p, off) = profile_and_offline(&runtime);
    runtime.regents_account.start_link(p, off, &app.package_info().version.to_string()).await
}
#[tauri::command]
pub async fn open_regents_device_link_browser(app: AppHandle, runtime: State<'_, Arc<CloakRuntime>>) -> Result<(), AppError> {
    let (p, off) = profile_and_offline(&runtime);
    let url = runtime.regents_account.active_qr_url(p, off)?;
    app.opener().open_url(&url, None::<&str>).map_err(|e| AppError::Runtime(format!("Couldn't open browser for Regents Account link: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn profile_gate_blocks_start_and_reports_disallowed_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let rt = RegentsAccountRuntime::with_test_api_base(dir.path(), "http://127.0.0.1:1");
        for p in [SecurityProfile::LocalOnly, SecurityProfile::AnonCloud] {
            let st = rt.status(p).unwrap();
            assert!(!st.connected && !st.allowed_in_current_profile && st.profile_notice.is_some());
            assert!(matches!(rt.start_link(p, false, "0.7.1").await.unwrap_err(), AppError::SecurityProfileBlocked(_)));
            assert!(matches!(rt.active_qr_url(p, false).unwrap_err(), AppError::SecurityProfileBlocked(_)));
        }
        let ok = rt.status(SecurityProfile::PrivateCloud).unwrap();
        assert!(!ok.connected && ok.allowed_in_current_profile && ok.profile_notice.is_none());

        let st_off = rt.status_with_offline(SecurityProfile::PrivateCloud, true).unwrap();
        assert!(!st_off.allowed_in_current_profile && st_off.profile_notice.as_deref().is_some_and(|n| n.contains("Offline Session")));
        assert!(matches!(rt.start_link(SecurityProfile::PrivateCloud, true, "0.7.1").await.unwrap_err(), AppError::SecurityProfileBlocked(_)));
        assert!(matches!(rt.poll_link(SecurityProfile::PrivateCloud, true).await.unwrap_err(), AppError::SecurityProfileBlocked(_)));
        assert!(matches!(rt.refresh(SecurityProfile::PrivateCloud, true).await.unwrap_err(), AppError::SecurityProfileBlocked(_)));
        assert!(matches!(rt.active_qr_url(SecurityProfile::PrivateCloud, true).unwrap_err(), AppError::SecurityProfileBlocked(_)));
        let disc = rt.disconnect(SecurityProfile::PrivateCloud, true).await.unwrap();
        assert!(!disc.connected && !disc.allowed_in_current_profile);
    }
}
