//! Lifecycle teardown, clipboard guard, progress coalescing, and `MemoryGovernor` prover leases.

use chrono::Utc;
use cloak_core::memory_governor::{LeasePriority, Preemptibility, WorkLeaseKind};
use cloak_core::security_profile::SecurityProfile;
use std::time::Instant;

use crate::domains::door_gateway::DoorLifecycleAction;
use crate::domains::types::{
    LifecycleEvent, PresenceEvidence, ProverLeaseHandle, ServiceError, ServiceEvent,
    ServiceEventKind, TeardownAck,
};
use crate::domains::wallet_review::custody_bridge::{OWNED_CLIPBOARD_MARKER, wipe_string};
use crate::domains::workspace_agent::runtime::OffRuntimeServiceHandle;
use crate::service::{DesktopService, broadcast_event, profile_to_wire, wire_to_profile};
use uuid::Uuid;

struct OsAuthInProgressGuard<'a> {
    service: &'a DesktopService,
    armed: bool,
}

impl<'a> OsAuthInProgressGuard<'a> {
    fn new(service: &'a DesktopService) -> Self {
        Self {
            service,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for OsAuthInProgressGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(mut g) = self.service.inner.lock() {
            g.os_auth_in_progress = false;
            let seq = g.ledger.last_audit_seq().unwrap_or(0);
            let sgen = g.meta.service_generation;
            let locked = g.meta.locked;
            let reason = g.meta.lock_reason.clone();
            broadcast_event(
                &mut g,
                ServiceEvent {
                    seq,
                    service_generation: sgen,
                    kind: ServiceEventKind::LifecycleChanged {
                        locked,
                        reason,
                        os_auth_in_progress: false,
                    },
                },
            );
        }
    }
}

impl DesktopService {
    pub fn set_owned_clipboard_secret(
        &self,
        mut token: Option<String>,
    ) -> Result<(), ServiceError> {
        let marker = token.is_some().then(|| OWNED_CLIPBOARD_MARKER.to_owned());
        if let Some(ref mut raw) = token {
            wipe_string(raw);
        }
        drop(token);
        let mut g = self.inner.lock().expect("service lock");
        g.meta.owned_clipboard_token = marker;
        g.ledger.save_meta(&g.meta)?;
        Ok(())
    }

    /// Publishes high-rate coalesced progress while rejecting stale generations.
    pub fn publish_progress(&self, proposal_id: &str, percent: u8, generation: u64) -> bool {
        let mut g = self.inner.lock().expect("service lock");
        if generation < g.meta.service_generation {
            return false;
        }
        let seq = g.ledger.last_audit_seq().unwrap_or(0);
        let sgen = g.meta.service_generation;
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq,
                service_generation: sgen,
                kind: ServiceEventKind::ProgressCoalesced {
                    proposal_id: proposal_id.to_owned(),
                    percent: percent.min(100),
                    generation,
                },
            },
        );
        true
    }

    /// Runs OS owner presence verification off any service lock and issues a fresh,
    /// generation-fenced `PresenceEvidence` token on success.
    ///
    /// Never blocks while holding `self.inner.lock()`, and discards stale verifications if the
    /// session generation advances while the OS prompt is open.
    pub fn request_owner_presence(
        &self,
        reason: &str,
        expected_generation: u64,
    ) -> Result<PresenceEvidence, ServiceError> {
        let start_lock_epoch = {
            let mut g = self.inner.lock().expect("service lock");
            if g.os_auth_in_progress {
                return Err(ServiceError::PresenceFailed(
                    "Owner authentication is already in progress.".into(),
                ));
            }
            if g.meta.service_generation != expected_generation {
                return Err(ServiceError::PresenceFailed(format!(
                    "Session changed before owner authentication started (expected gen {expected_generation}, live gen {}).",
                    g.meta.service_generation
                )));
            }
            #[cfg(any(test, feature = "fixture-pilot"))]
            if g.fixture_mode {
                return Ok(PresenceEvidence::simulated_verified(expected_generation));
            }
            g.os_auth_in_progress = true;
            let seq = g.ledger.last_audit_seq().unwrap_or(0);
            let sgen = g.meta.service_generation;
            let locked = g.meta.locked;
            let lock_reason = g.meta.lock_reason.clone();
            broadcast_event(
                &mut g,
                ServiceEvent {
                    seq,
                    service_generation: sgen,
                    kind: ServiceEventKind::LifecycleChanged {
                        locked,
                        reason: lock_reason,
                        os_auth_in_progress: true,
                    },
                },
            );
            g.presence_lock_epoch
        };

        let mut panic_guard = OsAuthInProgressGuard::new(self);
        let nonce = Uuid::new_v4().to_string();
        let principal_str = self.owner_principal_id.to_string();
        let auth_res = self.owner_presence_auth.verify_presence_evidence(
            &principal_str,
            &self.device_id,
            reason,
            expected_generation,
            &nonce,
        );
        panic_guard.disarm();

        let mut g = self.inner.lock().expect("service lock");
        g.os_auth_in_progress = false;
        let live_gen = g.meta.service_generation;
        let live_lock_epoch = g.presence_lock_epoch;
        let fixture_mode = g.fixture_mode;
        let outcome = match auth_res {
            Ok(payload) => {
                if !payload.verified
                    || payload.auth_generation != live_gen
                    || live_lock_epoch != start_lock_epoch
                    || payload.nonce != nonce
                {
                    let _ = g.ledger.record_audit(
                        "system",
                        0,
                        "stale_os_auth_discarded",
                        &format!(
                            "Discarded stale OS presence for gen {} (live gen {live_gen}).",
                            payload.auth_generation
                        ),
                    );
                    Err(ServiceError::PresenceFailed(format!(
                        "Owner authentication completed for stale session gen {} (live gen {live_gen}).",
                        payload.auth_generation
                    )))
                } else {
                    let ev = PresenceEvidence::from_platform_payload(
                        self.owner_principal_id,
                        &self.device_id,
                        &nonce,
                        live_lock_epoch,
                        payload,
                    );
                    if ev.is_authorized_for(
                        self.owner_principal_id,
                        &self.device_id,
                        live_gen,
                        live_lock_epoch,
                        fixture_mode,
                    ) {
                        if g.pending_presence_nonces.len() >= 32 {
                            g.pending_presence_nonces.clear();
                        }
                        g.pending_presence_nonces.insert(ev.nonce.clone());
                        Ok(ev)
                    } else {
                        Err(ServiceError::PresenceFailed(
                            "Owner presence evidence was not valid for this session.".into(),
                        ))
                    }
                }
            }
            Err(err) => {
                let _ = g.ledger.record_audit(
                    "system",
                    0,
                    "os_presence_failed",
                    &format!("Owner presence check did not verify: {err}"),
                );
                Err(ServiceError::PresenceFailed(err.to_string()))
            }
        };

        let seq = g.ledger.last_audit_seq().unwrap_or(0);
        let locked = g.meta.locked;
        let lock_reason = g.meta.lock_reason.clone();
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq,
                service_generation: live_gen,
                kind: ServiceEventKind::LifecycleChanged {
                    locked,
                    reason: lock_reason,
                    os_auth_in_progress: false,
                },
            },
        );
        outcome
    }

    /// Launches OS owner presence verification on the background blocking pool and returns
    /// a one-shot `smol::channel::Receiver` so GPUI callers never block the UI thread.
    pub fn request_owner_presence_async(
        &self,
        reason: impl Into<String>,
        expected_generation: u64,
    ) -> smol::channel::Receiver<Result<PresenceEvidence, ServiceError>> {
        let (tx, rx) = smol::channel::bounded(1);
        let svc = OffRuntimeServiceHandle::new(self.clone());
        let prompt = reason.into();
        self.runtime_bridge().handle().spawn_blocking(move || {
            let res = svc
                .get()
                .request_owner_presence(&prompt, expected_generation);
            let _ = tx.send_blocking(res);
        });
        rx
    }

    /// §6 Lifecycle handler preserving exact hard-lock vs. soft-deactivation vs. OS-auth semantics.
    pub fn handle_lifecycle_event(
        &self,
        event: LifecycleEvent,
    ) -> Result<TeardownAck, ServiceError> {
        let _gate = self.dispatch_invalidation_gate.lock().expect("gate");
        let mut g = self.inner.lock().expect("service lock");
        let mut hard_locked = false;
        let mut clipboard_cleared = false;
        let mut cancelled_unclaimed = Vec::new();
        let mut preserved_claimed = Vec::new();
        let mut door_action: Option<DoorLifecycleAction> = None;
        let mut custody_teardown_reason: Option<&'static str> = None;
        let mut custody_clear_tor_cache = false;
        let message: String;

        match event {
            LifecycleEvent::ForegroundLossForOsAuth => {
                // Differentiate expected OS auth prompt from genuine lock!
                g.os_auth_in_progress = true;
                message = "OS presence prompt active; unrelated controls disabled.".into();
            }
            LifecycleEvent::OsAuthCompleted {
                auth_generation,
                succeeded,
            } => {
                g.os_auth_in_progress = false;
                if auth_generation != g.meta.service_generation {
                    let _ = g.ledger.record_audit(
                        "system",
                        0,
                        "stale_os_auth_discarded",
                        &format!("Discarded stale OS auth result for gen {auth_generation}."),
                    );
                    message = "Stale OS auth result discarded.".into();
                } else if succeeded {
                    message = "OS presence completed for active revision.".into();
                } else {
                    message = "OS presence cancelled.".into();
                }
            }
            LifecycleEvent::UnlockWithFreshPresence => {
                #[cfg(any(test, feature = "fixture-pilot"))]
                let allow_fixture_shortcut = g.fixture_mode;
                #[cfg(not(any(test, feature = "fixture-pilot")))]
                let allow_fixture_shortcut = false;

                if !allow_fixture_shortcut {
                    let _ = g.ledger.record_audit(
                        "system",
                        0,
                        "unlock_rejected_unverified_presence",
                        "Refused unverified unlock request without OS owner presence.",
                    );
                    return Err(ServiceError::PresenceFailed(
                        "Unlock requires verified OS owner presence.".into(),
                    ));
                }
                g.meta.locked = false;
                g.meta.lock_reason = None;
                g.meta.service_generation = g.meta.service_generation.saturating_add(1);
                g.presence_lock_epoch = g.presence_lock_epoch.saturating_add(1);
                g.pending_presence_nonces.clear();
                let live_gen = g.meta.service_generation;
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                let unlock_msg = format!("Fresh authorized session started at gen {live_gen}.");
                let _ = g
                    .ledger
                    .record_audit("system", 0, "session_unlocked", &unlock_msg);
                door_action = Some(DoorLifecycleAction::Unlocked);
                message = "Unlocked with fresh authorized snapshot.".into();
            }
            LifecycleEvent::UnlockWithVerifiedPresence(presence) => {
                let authorized = presence.is_authorized_for(
                    self.owner_principal_id,
                    &self.device_id,
                    g.meta.service_generation,
                    g.presence_lock_epoch,
                    g.fixture_mode,
                );
                let nonce_ok = authorized
                    && (presence.simulated || g.pending_presence_nonces.remove(&presence.nonce));
                if !nonce_ok {
                    let _ = g.ledger.record_audit(
                        "system",
                        0,
                        "unlock_rejected_unverified_presence",
                        "Refused unlock request with unverified, replayed, or stale owner presence.",
                    );
                    return Err(ServiceError::PresenceFailed(
                        presence.reason.unwrap_or_else(|| {
                            "Verified OS owner presence is required to unlock.".into()
                        }),
                    ));
                }
                g.meta.locked = false;
                g.meta.lock_reason = None;
                g.meta.service_generation = g.meta.service_generation.saturating_add(1);
                g.presence_lock_epoch = g.presence_lock_epoch.saturating_add(1);
                g.pending_presence_nonces.clear();
                let live_gen = g.meta.service_generation;
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                let unlock_msg = format!("Fresh authorized session started at gen {live_gen}.");
                let _ = g
                    .ledger
                    .record_audit("system", 0, "session_unlocked", &unlock_msg);
                door_action = Some(DoorLifecycleAction::Unlocked);
                message = "Unlocked with verified owner presence.".into();
            }
            LifecycleEvent::DoorPaused(paused) => {
                if g.meta.locked {
                    return Err(ServiceError::Locked(
                        "Unlock Cloak before changing Connected Apps pause state.".into(),
                    ));
                }
                g.meta.apps_paused = paused;
                g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                door_action = Some(DoorLifecycleAction::DoorPaused(paused));
                message = if paused {
                    "Connected Apps paused.".into()
                } else {
                    "Connected Apps resumed.".into()
                };
            }
            LifecycleEvent::TorAvailabilityChanged(avail) => {
                g.meta.tor_available = avail;
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                door_action = Some(DoorLifecycleAction::TorChanged(avail));
                if !avail {
                    custody_teardown_reason = Some("Tor route unavailable");
                    custody_clear_tor_cache = true;
                }
                message = if avail {
                    "Tor route available.".into()
                } else {
                    "Tor route unavailable.".into()
                };
            }
            LifecycleEvent::ForkReset { new_instance_gen } => {
                g.meta.chain_instance_gen = new_instance_gen.clone();
                g.meta.service_generation = g.meta.service_generation.saturating_add(1);
                g.presence_lock_epoch = g.presence_lock_epoch.saturating_add(1);
                g.pending_presence_nonces.clear();
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                let _ = g.ledger.record_audit(
                    "system",
                    0,
                    "fork_reset_detected",
                    &format!("Local chain instance changed to {new_instance_gen}."),
                );
                message = format!("Detected local chain fork reset ({new_instance_gen}).");
            }
            LifecycleEvent::RevokeGrant { grant_id } => {
                let affected = g.ledger.mark_grant_revoked(&grant_id)?;
                cancelled_unclaimed = affected;
                g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                message = format!("Revoked grant {grant_id}.");
            }
            LifecycleEvent::RpcCallerDisconnected { proposal_id } => {
                if let Some(mut att) = g.ledger.latest_attempt_for_proposal(&proposal_id)? {
                    if matches!(att.stage.as_str(), "authorized" | "prepared_in_custody") {
                        att.stage = "cancelled_before_dispatch".into();
                        att.rpc_caller_disconnected = true;
                        att.updated_at = Utc::now().to_rfc3339();
                        let mut positions = g.ledger.list_positions()?;
                        let p_hold = format!("hold-principal-{}", att.attempt_id);
                        let f_hold = format!("hold-fee-{}", att.attempt_id);
                        for pos in &mut positions {
                            pos.release_hold(&p_hold);
                            pos.release_hold(&f_hold);
                        }
                        g.ledger.upsert_attempt_and_positions(
                            &att,
                            &positions,
                            Some("caller_disconnected"),
                            "rpc_cancelled_before_dispatch",
                            &format!(
                                "Caller disconnected before dispatch claim for {proposal_id}; cancelled cleanly."
                            ),
                        )?;
                        cancelled_unclaimed.push(proposal_id);
                        message = "Pending caller disconnected before dispatch; cancelled cleanly."
                            .into();
                    } else {
                        att.rpc_caller_disconnected = true;
                        att.updated_at = Utc::now().to_rfc3339();
                        g.ledger.upsert_attempt_and_positions(
                            &att,
                            &[],
                            None,
                            "rpc_disconnected_after_claim",
                            &format!(
                                "Caller disconnected after dispatch claim for {}; reconciling.",
                                att.attempt_id
                            ),
                        )?;
                        preserved_claimed.push(att.attempt_id);
                        message = "Caller disconnected after dispatch claim; preserving attempt for reconciliation.".into();
                    }
                } else if let Some(rec) = g.ledger.get_proposal(&proposal_id)? {
                    if rec.review_state == "awaiting_review" {
                        let _ = g.ledger.commit_decline_cas(
                            &proposal_id,
                            rec.revision,
                            "rpc_disconnect",
                        )?;
                        cancelled_unclaimed.push(proposal_id);
                    }
                    message = "Pending request cancelled on caller disconnect.".into();
                } else {
                    message = "Caller disconnect recorded.".into();
                }
            }
            LifecycleEvent::LeavePrivateFunds
            | LifecycleEvent::RailChanged { .. }
            | LifecycleEvent::WindowHidden
            | LifecycleEvent::WindowMinimized
            | LifecycleEvent::WindowClosed => {
                if g.meta.owned_clipboard_token.take().is_some() {
                    clipboard_cleared = true;
                }
                g.meta.locked = true;
                g.presence_lock_epoch = g.presence_lock_epoch.saturating_add(1);
                g.pending_presence_nonces.clear();
                crate::domains::preferences::clear_all_chat_notes(&mut g);
                g.meta.lock_reason = Some(match event {
                    LifecycleEvent::LeavePrivateFunds => "Locked when leaving Private Funds".into(),
                    LifecycleEvent::RailChanged { ref new_rail } => {
                        format!("Locked after switching rail to {new_rail}")
                    }
                    _ => "Locked when window closed or hid".into(),
                });
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                for att in g.ledger.list_attempts()? {
                    if matches!(
                        att.stage.as_str(),
                        "dispatch_claimed" | "submitted" | "outcome_unknown"
                    ) {
                        preserved_claimed.push(att.attempt_id);
                    }
                }
                message = g.meta.lock_reason.clone().unwrap_or_default();
            }
            LifecycleEvent::SystemSleep
            | LifecycleEvent::ScreenSleep
            | LifecycleEvent::SessionLock
            | LifecycleEvent::UserSwitch
            | LifecycleEvent::EmergencyLockdown
            | LifecycleEvent::OfflineEnforced(true)
            | LifecycleEvent::SecurityProfileChanged(_) => {
                if let LifecycleEvent::SecurityProfileChanged(prof) = event {
                    let rank = |p: SecurityProfile| match p {
                        SecurityProfile::LocalOnly => 0u8,
                        SecurityProfile::AnonCloud => 1u8,
                        SecurityProfile::PrivateCloud => 2u8,
                    };
                    let cur = wire_to_profile(&g.meta.security_profile);
                    if g.meta.locked && rank(prof) > rank(cur) {
                        return Err(ServiceError::ExecutionBlocked(
                            "Unlock Cloak before widening Security Profile.".into(),
                        ));
                    }
                    if g.meta.offline_session_enforced && prof != SecurityProfile::LocalOnly {
                        return Err(ServiceError::ExecutionBlocked(
                            "Disable Offline Session before selecting a cloud Security Profile."
                                .into(),
                        ));
                    }
                    if g.door_gateway.is_paranoid_locked_against(prof) {
                        return Err(ServiceError::ExecutionBlocked(
                            "Connections are locked to Anonymous cloud (Tor) while Paranoid Mode is on. Turn off Paranoid Mode first."
                                .into(),
                        ));
                    }
                }
                hard_locked = true;
                g.pending_oauth_callbacks.clear();
                if g.meta.owned_clipboard_token.take().is_some() {
                    clipboard_cleared = true;
                }
                let reason = match event {
                    LifecycleEvent::SystemSleep | LifecycleEvent::ScreenSleep => {
                        door_action = Some(DoorLifecycleAction::HardSuspend(
                            "CloakDoor stopped on system sleep. Unlock to restart.",
                        ));
                        custody_teardown_reason = Some("system sleep");
                        "Locked when system went to sleep".to_owned()
                    }
                    LifecycleEvent::SessionLock => {
                        door_action = Some(DoorLifecycleAction::HardSuspend(
                            "CloakDoor stopped on OS session lock. Unlock to restart.",
                        ));
                        custody_teardown_reason = Some("OS session lock");
                        "Locked on OS session lock".to_owned()
                    }
                    LifecycleEvent::UserSwitch => {
                        door_action = Some(DoorLifecycleAction::HardSuspend(
                            "CloakDoor stopped on OS user switch. Unlock to restart.",
                        ));
                        custody_teardown_reason = Some("OS user switch");
                        "Locked on OS user switch".to_owned()
                    }
                    LifecycleEvent::EmergencyLockdown => {
                        door_action = Some(DoorLifecycleAction::HardSuspend(
                            "CloakDoor stopped by Emergency Lockdown. Unlock to restart.",
                        ));
                        custody_teardown_reason = Some("emergency lockdown");
                        "Locked by Emergency Lockdown".to_owned()
                    }
                    LifecycleEvent::OfflineEnforced(true) => {
                        g.meta.offline_session_enforced = true;
                        door_action = Some(DoorLifecycleAction::OfflineChanged(true));
                        custody_teardown_reason = Some("Offline Session enforced");
                        "Locked because Offline Session is enforced".to_owned()
                    }
                    LifecycleEvent::SecurityProfileChanged(prof) => {
                        g.meta.security_profile = profile_to_wire(prof).to_owned();
                        door_action = Some(DoorLifecycleAction::ProfileChanged(prof));
                        if prof == SecurityProfile::LocalOnly {
                            custody_teardown_reason = Some("Local only security profile");
                            "Locked in Local only security profile".to_owned()
                        } else {
                            "Locked after security profile change".to_owned()
                        }
                    }
                    _ => "Locked".to_owned(),
                };
                g.meta.locked = true;
                g.meta.lock_reason = Some(reason.clone());
                g.meta.service_generation = g.meta.service_generation.saturating_add(1);
                g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
                g.presence_lock_epoch = g.presence_lock_epoch.saturating_add(1);
                g.pending_presence_nonces.clear();
                crate::domains::preferences::clear_all_chat_notes(&mut g);
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                #[cfg(any(test, feature = "fixture-pilot"))]
                {
                    let new_gen = g.meta.service_generation;
                    if let Some(worker) = g.worker.as_mut() {
                        let _ = worker.fence_session(new_gen);
                    }
                }
                for att in g.ledger.list_attempts()? {
                    if matches!(
                        att.stage.as_str(),
                        "dispatch_claimed" | "submitted" | "outcome_unknown"
                    ) {
                        preserved_claimed.push(att.attempt_id);
                    }
                }
                let live_gen = g.meta.service_generation;
                let live_epoch = g.meta.policy_epoch;
                let cur_prof = wire_to_profile(&g.meta.security_profile);
                let cur_off = g.meta.offline_session_enforced;
                let paranoid_enabled = g.door_gateway.is_paranoid_enabled();
                g.workspace_agent.enforce_lifecycle_boundary(
                    true,
                    cur_prof,
                    cur_off,
                    paranoid_enabled,
                );
                let lock_msg = format!("Hard lock teardown at gen {live_gen} epoch {live_epoch}.");
                let _ = g
                    .ledger
                    .record_audit("system", 0, "hard_lock_teardown", &lock_msg);
                message = reason;
            }
            LifecycleEvent::OfflineEnforced(false) => {
                if g.meta.locked {
                    return Err(ServiceError::ExecutionBlocked(
                        "Unlock Cloak before disabling Offline Session.".into(),
                    ));
                }
                g.meta.offline_session_enforced = false;
                g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
                g.ledger.save_meta(&g.meta)?;
                g.ledger_was_fresh = false;
                door_action = Some(DoorLifecycleAction::OfflineChanged(false));
                message = "Offline Session disabled.".into();
            }
        }

        let mut seq = g.ledger.last_audit_seq().unwrap_or(0);
        let sgen = g.meta.service_generation;
        let locked = g.meta.locked;
        let lock_reason = g.meta.lock_reason.clone();
        let mut os_auth = g.os_auth_in_progress;
        let cur_profile = wire_to_profile(&g.meta.security_profile);
        let cur_offline = g.meta.offline_session_enforced;
        let ack = TeardownAck {
            hard_locked,
            clipboard_cleared,
            service_generation: sgen,
            policy_epoch: g.meta.policy_epoch,
            cancelled_unclaimed_proposals: cancelled_unclaimed,
            preserved_claimed_attempts: preserved_claimed,
            message,
        };
        if locked
            || cur_profile == SecurityProfile::LocalOnly
            || cur_offline
            || door_action.is_some()
            || custody_teardown_reason.is_some()
        {
            drop(g);
            if custody_clear_tor_cache {
                self.clear_custody_cached_tor();
            }
            if let Some(reason) = custody_teardown_reason {
                self.teardown_custody_sidecars(reason);
            }
            if locked || cur_profile == SecurityProfile::LocalOnly || cur_offline {
                let _ =
                    self.secrets_broker_enforce_policy_or_lock(locked, cur_profile, cur_offline);
            }
            if locked || cur_profile != SecurityProfile::PrivateCloud || cur_offline {
                let _ = self.voice_enforce_policy_teardown();
                self.model_share_enforce_policy_teardown_async(cur_profile, cur_offline);
                cloak_core::visa::stop();
            }
            if let Some(action) = door_action {
                self.door_gateway_handle_lifecycle(action);
            }
            g = self.inner.lock().expect("service lock");
            seq = g.ledger.last_audit_seq().unwrap_or(seq);
            os_auth = g.os_auth_in_progress;
        }
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq,
                service_generation: sgen,
                kind: ServiceEventKind::LifecycleChanged {
                    locked,
                    reason: lock_reason,
                    os_auth_in_progress: os_auth,
                },
            },
        );
        Ok(ack)
    }

    /// §5 Resource pressure: acquires at most 1 active `WorkLeaseKind::Prover` job via `MemoryGovernor`.
    pub fn acquire_prover_lease(
        &self,
        job_id: &str,
        estimated_bytes: u64,
    ) -> Result<ProverLeaseHandle, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        if let Some(active) = &g.active_prover {
            return Err(ServiceError::ProverBusy(format!(
                "Prover job {} is already active (stop_pending={}); max 1 prover job allowed.",
                active.job_id, active.stop_pending
            )));
        }
        let plan = g
            .governor
            .try_acquire_work_lease(
                WorkLeaseKind::Prover,
                LeasePriority::ExplicitCompute,
                Preemptibility::Checkpointable,
                estimated_bytes,
                Instant::now(),
            )
            .map_err(|e| ServiceError::ProverBusy(e.reason))?;
        let handle = ProverLeaseHandle {
            lease_id: plan.lease_id,
            job_id: job_id.to_owned(),
            stop_pending: false,
        };
        g.active_prover = Some(handle.clone());
        Ok(handle)
    }

    /// Marks a prover stop as pending; NEVER releases memory on timeout until matching quiescence ack!
    pub fn request_prover_stop(&self, lease_id: u64) -> bool {
        let mut g = self.inner.lock().expect("service lock");
        if let Some(active) = g.active_prover.as_mut()
            && active.lease_id == lease_id
        {
            active.stop_pending = true;
            return true;
        }
        false
    }

    /// Acknowledges prover quiescence for `lease_id`; ignores delayed/stale acks after a newer job starts!
    pub fn acknowledge_prover_quiescence(&self, lease_id: u64) -> bool {
        let mut g = self.inner.lock().expect("service lock");
        let matches_active = g
            .active_prover
            .as_ref()
            .is_some_and(|a| a.lease_id == lease_id);
        if !matches_active {
            return false;
        }
        let released = g
            .governor
            .release_work_lease_with_token(WorkLeaseKind::Prover, Some(lease_id));
        if released {
            g.active_prover = None;
        }
        released
    }

    pub fn active_prover_lease(&self) -> Option<ProverLeaseHandle> {
        self.inner
            .lock()
            .expect("service lock")
            .active_prover
            .clone()
    }
}
