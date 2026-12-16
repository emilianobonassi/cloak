//! Lifecycle teardown, clipboard guard, progress coalescing, and `MemoryGovernor` prover leases.

use chrono::Utc;
use cloak_core::memory_governor::{LeasePriority, Preemptibility, WorkLeaseKind};
use cloak_core::security_profile::SecurityProfile;
use std::time::Instant;

use crate::domains::types::{
    LifecycleEvent, ProverLeaseHandle, ServiceError, ServiceEvent, ServiceEventKind, TeardownAck,
};
use crate::service::{DesktopService, broadcast_event, profile_to_wire, wire_to_profile};

impl DesktopService {
    pub fn set_owned_clipboard_secret(&self, token: Option<String>) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.meta.owned_clipboard_token = token;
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
                g.meta.locked = false;
                g.meta.lock_reason = None;
                g.meta.service_generation = g.meta.service_generation.saturating_add(1);
                let live_gen = g.meta.service_generation;
                g.ledger.save_meta(&g.meta)?;
                let unlock_msg = format!("Fresh authorized session started at gen {live_gen}.");
                let _ = g
                    .ledger
                    .record_audit("system", 0, "session_unlocked", &unlock_msg);
                message = "Unlocked with fresh authorized snapshot.".into();
            }
            LifecycleEvent::DoorPaused(paused) => {
                g.meta.apps_paused = paused;
                g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
                g.ledger.save_meta(&g.meta)?;
                message = if paused {
                    "Connected Apps paused.".into()
                } else {
                    "Connected Apps resumed.".into()
                };
            }
            LifecycleEvent::TorAvailabilityChanged(avail) => {
                g.meta.tor_available = avail;
                g.ledger.save_meta(&g.meta)?;
                message = if avail {
                    "Tor route available.".into()
                } else {
                    "Tor route unavailable.".into()
                };
            }
            LifecycleEvent::ForkReset { new_instance_gen } => {
                g.meta.chain_instance_gen = new_instance_gen.clone();
                g.meta.service_generation = g.meta.service_generation.saturating_add(1);
                g.ledger.save_meta(&g.meta)?;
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
                g.meta.lock_reason = Some(match event {
                    LifecycleEvent::LeavePrivateFunds => "Locked when leaving Private Funds".into(),
                    LifecycleEvent::RailChanged { ref new_rail } => {
                        format!("Locked after switching rail to {new_rail}")
                    }
                    _ => "Locked when window closed or hid".into(),
                });
                g.ledger.save_meta(&g.meta)?;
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
                hard_locked = true;
                g.pending_oauth_callbacks.clear();
                if g.meta.owned_clipboard_token.take().is_some() {
                    clipboard_cleared = true;
                }
                let reason = match event {
                    LifecycleEvent::SystemSleep | LifecycleEvent::ScreenSleep => {
                        "Locked when system went to sleep".to_owned()
                    }
                    LifecycleEvent::SessionLock => "Locked on OS session lock".to_owned(),
                    LifecycleEvent::UserSwitch => "Locked on OS user switch".to_owned(),
                    LifecycleEvent::EmergencyLockdown => "Locked by Emergency Lockdown".to_owned(),
                    LifecycleEvent::OfflineEnforced(true) => {
                        g.meta.offline_session_enforced = true;
                        "Locked because Offline Session is enforced".to_owned()
                    }
                    LifecycleEvent::SecurityProfileChanged(prof) => {
                        g.meta.security_profile = profile_to_wire(prof).to_owned();
                        if prof == SecurityProfile::LocalOnly {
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
                g.ledger.save_meta(&g.meta)?;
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
                g.workspace_agent
                    .enforce_lifecycle_boundary(true, cur_prof, cur_off);
                let lock_msg = format!("Hard lock teardown at gen {live_gen} epoch {live_epoch}.");
                let _ = g
                    .ledger
                    .record_audit("system", 0, "hard_lock_teardown", &lock_msg);
                message = reason;
            }
            LifecycleEvent::OfflineEnforced(false) => {
                g.meta.offline_session_enforced = false;
                g.meta.policy_epoch = g.meta.policy_epoch.saturating_add(1);
                g.ledger.save_meta(&g.meta)?;
                message = "Offline Session disabled.".into();
            }
        }

        let seq = g.ledger.last_audit_seq().unwrap_or(0);
        let sgen = g.meta.service_generation;
        let locked = g.meta.locked;
        let lock_reason = g.meta.lock_reason.clone();
        let os_auth = g.os_auth_in_progress;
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
        Ok(TeardownAck {
            hard_locked,
            clipboard_cleared,
            service_generation: g.meta.service_generation,
            policy_epoch: g.meta.policy_epoch,
            cancelled_unclaimed_proposals: cancelled_unclaimed,
            preserved_claimed_attempts: preserved_claimed,
            message,
        })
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
