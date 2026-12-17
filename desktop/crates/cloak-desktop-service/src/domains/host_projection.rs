//! Read-only host projections, deep-link routing, in-memory PKCE handoff, and tray posture.

use cloak_core::models::scan_installed_models;
use cloak_core::security_profile::SecurityProfile;
use std::collections::BTreeSet;
use std::path::Path;

use crate::domains::types::ServiceError;
use crate::host_readonly::{
    DeepLinkAction, OAuthCallbackParams, ReadOnlyHostSnapshot, TrayMenuAction,
    TrayStatusProjection, evaluate_update_channel, inspect_readonly_host_dir,
    parse_deep_link_with_oauth_params,
};
use crate::service::{DesktopService, profile_to_wire, wire_to_profile};

impl DesktopService {
    /// Attaches a host Cloak directory strictly READ-ONLY (zero writes to `host_dir`),
    /// syncing pause and profile parity into the live snapshot.
    pub fn attach_readonly_host_dir(
        &self,
        host_dir: &Path,
    ) -> Result<ReadOnlyHostSnapshot, ServiceError> {
        let snap = inspect_readonly_host_dir(Some(host_dir));
        {
            let mut g = self.inner.lock().expect("service lock");
            g.readonly_host_dir = Some(host_dir.to_path_buf());
            g.workspace_agent.readonly_host_dir = Some(host_dir.to_path_buf());
            g.workspace_agent.local_models_refresh_gen =
                g.workspace_agent.local_models_refresh_gen.saturating_add(1);
            if snap.config_found
                && g.ledger_was_fresh
                && !g.meta.locked
                && !g.door_gateway.is_paranoid_enabled()
            {
                let mut next_meta = g.meta.clone();
                next_meta.security_profile = profile_to_wire(snap.security_profile).to_owned();
                next_meta.apps_paused = snap.door_paused;
                next_meta.offline_session_enforced = snap.offline_session_enforced;
                g.ledger.save_meta(&next_meta)?;
                g.meta = next_meta;
            }
            g.ledger_was_fresh = false;
            g.readonly_host_snapshot = snap.clone();
        }
        let _ = self.refresh_local_models_off_lock();
        Ok(snap)
    }

    pub fn readonly_host_snapshot(&self) -> ReadOnlyHostSnapshot {
        let g = self.inner.lock().expect("service lock");
        let mut snap = g.readonly_host_snapshot.clone();
        let active_profile = wire_to_profile(&g.meta.security_profile);
        let effective = if g.meta.offline_session_enforced {
            SecurityProfile::LocalOnly
        } else {
            active_profile
        };
        snap.security_profile = active_profile;
        snap.effective_profile = effective;
        snap.offline_session_enforced = g.meta.offline_session_enforced;
        snap.door_paused = g.meta.apps_paused;
        snap.update_channel = evaluate_update_channel(
            effective,
            g.meta.offline_session_enforced,
            snap.update_channel.auto_check_enabled,
        );
        snap
    }

    pub fn handle_deep_link(&self, raw_url: &str) -> Result<DeepLinkAction, ServiceError> {
        let (action, oauth_params) = parse_deep_link_with_oauth_params(raw_url)?;
        let mut g = self.inner.lock().expect("service lock");
        if let Some(params) = oauth_params {
            if g.meta.locked || g.meta.offline_session_enforced {
                return Err(ServiceError::ExecutionBlocked(
                    "Unlock Cloak and disable Offline Session before handling OAuth callbacks."
                        .into(),
                ));
            }
            g.pending_oauth_callbacks
                .insert(params.provider().to_owned(), params);
        }
        let summary = match &action {
            DeepLinkAction::OpenSphere { sphere, sub_route } => format!(
                "Deep link navigated to sphere '{sphere}' (sub={}).",
                sub_route.as_deref().unwrap_or("default")
            ),
            DeepLinkAction::OAuthCallbackRedacted { provider } => {
                format!("Deep link received redacted OAuth callback for '{provider}'.")
            }
        };
        let _ = g
            .ledger
            .record_audit("system", 0, "deep_link_dispatched", &summary);
        Ok(action)
    }

    /// One-shot in-memory consumption of PKCE OAuth callback parameters for `provider`
    /// (`orbio`, `monerium`, `openrouter`). Never persisted, never logged, cleared on lock/offline.
    pub fn take_pending_oauth_callback(&self, provider: &str) -> Option<OAuthCallbackParams> {
        let mut g = self.inner.lock().expect("service lock");
        if g.meta.locked || g.meta.offline_session_enforced {
            return None;
        }
        g.pending_oauth_callbacks
            .remove(&provider.to_ascii_lowercase())
    }

    pub fn tray_status_projection(&self) -> Result<TrayStatusProjection, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        let proposals = g.ledger.list_proposals()?;
        let pending_inbox_count = proposals
            .iter()
            .filter(|p| p.review_state == "awaiting_review")
            .count();
        let profile = wire_to_profile(&g.meta.security_profile);
        let effective = if g.meta.offline_session_enforced {
            SecurityProfile::LocalOnly
        } else {
            profile
        };
        let profile_label = if g.meta.offline_session_enforced {
            "Offline"
        } else {
            match effective {
                SecurityProfile::LocalOnly => "Local only",
                SecurityProfile::AnonCloud => "Anonymous cloud",
                SecurityProfile::PrivateCloud => "Private cloud",
            }
        }
        .to_owned();
        let mut installed_ids: BTreeSet<String> = g
            .readonly_host_snapshot
            .local_models
            .iter()
            .filter(|m| m.installed)
            .map(|m| m.id.clone())
            .collect();
        let service_models_dir = g
            .db_path
            .parent()
            .map(|p| p.join("models"))
            .unwrap_or_else(|| g.workspace_agent.workspace_root.join("models"));
        if service_models_dir.is_dir()
            && let Ok(statuses) = scan_installed_models(&service_models_dir, None)
        {
            for st in statuses {
                if st.installed {
                    installed_ids.insert(st.spec.id);
                }
            }
        }
        let installed_model_count = installed_ids.len();
        let installed_pack_count = g
            .readonly_host_snapshot
            .offline_packs
            .iter()
            .filter(|p| p.installed_files > 0)
            .count();
        let upd = evaluate_update_channel(
            effective,
            g.meta.offline_session_enforced,
            g.readonly_host_snapshot.update_channel.auto_check_enabled,
        );
        Ok(TrayStatusProjection {
            profile_label,
            apps_paused: g.meta.apps_paused,
            locked: g.meta.locked,
            pending_inbox_count,
            installed_model_count,
            installed_pack_count,
            update_check_allowed: upd.check_allowed,
            available_actions: vec![
                TrayMenuAction::ShowChat,
                TrayMenuAction::ShowLocal,
                TrayMenuAction::ShowCloud,
                TrayMenuAction::ShowApps,
                TrayMenuAction::ShowPrivateFunds,
                TrayMenuAction::ShowWork,
                TrayMenuAction::ShowRegents,
                TrayMenuAction::ShowSettings,
                TrayMenuAction::TogglePause,
                TrayMenuAction::LockNow,
                TrayMenuAction::CheckUpdates,
                TrayMenuAction::Quit,
            ],
        })
    }
}
