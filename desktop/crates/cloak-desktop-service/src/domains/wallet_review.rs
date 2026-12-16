//! Wallet proposal admission, mutation, exact-effect `ApprovalBindingV3` review,
//! 7-step durable dispatch protocol, hold accounting, and crash reconciliation.

pub mod custody_bridge;

use chrono::{Duration, Utc};
use cloak_core::approval_contract::{
    APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage, ExecutionRevalidationInput,
    verify_approval_binding_for_execution,
};
use cloak_core::security_profile::SecurityProfile;
use std::collections::BTreeSet;
use uuid::Uuid;
use wallet_clear_sign_core::{
    AssetAmount, CallerStatusProjection, DecisionKind, DecisionRequest, ExecutionMode, HoldKind,
    InboxProposalRef, OperationSnapshot, OwnerChoice, OwnerReviewProjection, Position,
    PositionHold, RailKind, RecoveryAction, RedactionClass, ReviewPlanV1, ReviewSemantics,
    TxObservation, TxStatus, U256, decision_signing_payload, diff_review_plans,
    project_for_accessibility, project_for_caller, project_for_inbox, project_for_owner,
    types::UNCERTAIN_DISPATCH_MESSAGE,
};

use crate::domains::types::{
    DispatchFaultInjector, HostInterruptionPoint, LifecycleEvent, PresenceEvidence, ServiceError,
    ServiceEvent, ServiceEventKind,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use crate::fake_worker::WorkerError;
use crate::ledger::{AttemptRecord, AuthorizeAttemptCommit, IdempotencyLookup, ProposalRecord};
use crate::service::{
    DesktopService, ServiceInner, broadcast_event, build_policy_snapshot, wire_to_profile,
};

use self::custody_bridge::LiveAttemptDispatchResult;

impl DesktopService {
    /// Step 1: Admit and prepare proposal with strict idempotency key checking.
    pub fn admit_proposal(
        &self,
        caller_id: &str,
        idempotency_key: &str,
        plan: ReviewPlanV1,
        request_id: &str,
    ) -> Result<InboxProposalRef, ServiceError> {
        let plan_digest = plan.canonical_digest_sha256()?;
        let mut g = self.inner.lock().expect("service lock");
        match g
            .ledger
            .lookup_idempotency(caller_id, idempotency_key, &plan_digest)?
        {
            IdempotencyLookup::ExactMatch { proposal_id, .. } => {
                let existing = g
                    .ledger
                    .get_proposal(&proposal_id)?
                    .ok_or_else(|| ServiceError::NotFound(proposal_id.clone()))?;
                return Ok(project_for_inbox(
                    &existing.plan,
                    existing.review_state,
                    existing.updated_at,
                ));
            }
            IdempotencyLookup::Conflict {
                existing_proposal_id,
            } => {
                return Err(ServiceError::IdempotencyConflict(existing_proposal_id));
            }
            IdempotencyLookup::Fresh => {}
        }

        let now = Utc::now().to_rfc3339();
        let rec = ProposalRecord {
            proposal_id: plan.proposal_id.clone(),
            request_id: request_id.to_owned(),
            caller_id: caller_id.to_owned(),
            revision: plan.revision,
            service_generation: plan.service_generation,
            review_state: "awaiting_review".into(),
            plan: plan.clone(),
            plan_digest: plan_digest.clone(),
            prev_plan: None,
            challenge_nonce: format!("chal-{}-r{}", plan.proposal_id, plan.revision),
            decision_winner: None,
            decision_choice: None,
            decision_acks: BTreeSet::new(),
            decision_binding_json: None,
            decision_signing_sha256: None,
            grant_revoked: false,
            updated_at: now.clone(),
        };
        let ev = g.ledger.commit_admit_proposal(
            caller_id,
            idempotency_key,
            &plan_digest,
            &rec,
            &format!(
                "Admitted proposal {} rev {}.",
                rec.proposal_id, rec.revision
            ),
        )?;
        let inbox = project_for_inbox(&rec.plan, &rec.review_state, &rec.updated_at);
        let sgen = g.meta.service_generation;
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq: ev.sequence,
                service_generation: sgen,
                kind: ServiceEventKind::InboxUpdated {
                    item: inbox.clone(),
                },
            },
        );
        Ok(inbox)
    }

    /// Mutates a proposal to a new revision (e.g., `p1` rev 7 -> rev 8), invalidating prior review.
    pub fn mutate_proposal(
        &self,
        proposal_id: &str,
        mut updated_plan: ReviewPlanV1,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let _gate = self.dispatch_invalidation_gate.lock().expect("gate");
        let mut g = self.inner.lock().expect("service lock");
        updated_plan.service_generation = g.meta.service_generation;
        let new_digest = updated_plan.canonical_digest_sha256()?;
        let new_challenge = format!(
            "chal-{}-r{}",
            updated_plan.proposal_id, updated_plan.revision
        );
        let (rec, ev) = g.ledger.commit_mutate_proposal(
            proposal_id,
            &updated_plan,
            &new_digest,
            &new_challenge,
        )?;
        let a11y = project_for_accessibility(&rec.proposal_id, "mutated_review_required");
        let sgen = g.meta.service_generation;
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq: ev.sequence,
                service_generation: sgen,
                kind: ServiceEventKind::ProposalMutated {
                    proposal_id: rec.proposal_id.clone(),
                    new_revision: rec.revision,
                    announcement: a11y.text,
                },
            },
        );
        build_owner_projection_locked(&g, &rec)
    }

    /// On-demand authorized owner detail projection (refused when wallet surface is locked).
    pub fn open_owner_review(
        &self,
        proposal_id: &str,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        if g.meta.locked {
            return Err(ServiceError::Locked(
                g.meta
                    .lock_reason
                    .clone()
                    .unwrap_or_else(|| "Locked".into()),
            ));
        }
        let rec = g
            .ledger
            .get_proposal(proposal_id)?
            .ok_or_else(|| ServiceError::NotFound(proposal_id.to_owned()))?;
        build_owner_projection_locked(&g, &rec)
    }

    /// Caller-scoped projection — returns None if `requesting_caller_id` does not own `proposal_id`.
    pub fn get_caller_status(
        &self,
        requesting_caller_id: &str,
        proposal_id: &str,
    ) -> Result<Option<CallerStatusProjection>, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        let Some(rec) = g.ledger.get_proposal(proposal_id)? else {
            return Ok(None);
        };
        let op = build_operation_snapshot_locked(&g, &rec)?;
        Ok(project_for_caller(
            requesting_caller_id,
            &rec.plan,
            &rec.request_id,
            op.as_ref(),
        ))
    }

    /// Checks whether a live custody execution worker is attached before authorizing or reserving holds.
    pub fn ensure_custody_ready(&self) -> Result<(), ServiceError> {
        self.ensure_custody_ready_for_rail(RailKind::Evm)
    }

    fn ensure_custody_ready_for_rail(&self, rail: RailKind) -> Result<(), ServiceError> {
        let is_fixture = {
            let g = self.inner.lock().expect("service lock");
            if g.fixture_mode {
                ensure_fixture_custody_ready_locked(&g)?;
                true
            } else {
                false
            }
        };
        if is_fixture {
            return Ok(());
        }
        self.check_production_custody_ready_for_rail(rail)
    }

    /// Steps 2–7: Authoritative owner decision (Decline or simulated Confirm) with CAS,
    /// `ApprovalBindingV3` revalidation, atomic host reservation, two-phase worker prep,
    /// serialized dispatch claim, and per-tx observation/reconciliation.
    pub fn submit_owner_decision(
        &self,
        req: &DecisionRequest,
        winner_window_id: &str,
        presence: &PresenceEvidence,
        faults: &DispatchFaultInjector,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let (rec, live_policy, meta_snap, positions_snap, fixture_mode, live_lock_epoch, has_nonce) = {
            let mut g = self.inner.lock().expect("service lock");
            if g.meta.locked {
                return Err(ServiceError::Locked(
                    g.meta
                        .lock_reason
                        .clone()
                        .unwrap_or_else(|| "Locked".into()),
                ));
            }
            let rec = g
                .ledger
                .get_proposal(&req.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(req.proposal_id.clone()))?;

            if rec.revision != req.expected_revision
                || g.meta.service_generation != req.expected_generation
            {
                let live_gen = g.meta.service_generation;
                let stale_msg = format!(
                    "Ignored stale decision for {} rev {} gen {} (live rev {} gen {}).",
                    req.proposal_id,
                    req.expected_revision,
                    req.expected_generation,
                    rec.revision,
                    live_gen
                );
                let _ = g.ledger.record_audit(
                    &req.proposal_id,
                    req.expected_revision,
                    "stale_callback_ignored",
                    &stale_msg,
                );
                return Err(ServiceError::StaleRevisionOrGeneration {
                    expected_rev: rec.revision,
                    got_rev: req.expected_revision,
                    expected_gen: live_gen,
                    got_gen: req.expected_generation,
                });
            }
            if rec.grant_revoked {
                let _ = g.ledger.record_audit(
                    &rec.proposal_id,
                    rec.revision,
                    "decision_rejected_grant_revoked",
                    "Rejected decision because caller grant was revoked.",
                );
                return Err(ServiceError::GrantRevoked);
            }
            if rec.plan_digest != req.plan_digest_sha256 {
                return Err(ServiceError::PlanDigestMismatch);
            }
            if rec.challenge_nonce != req.challenge_nonce {
                return Err(ServiceError::ChallengeMismatch);
            }
            if rec.decision_winner.is_some() || rec.review_state != "awaiting_review" {
                return Err(ServiceError::DecisionAlreadyRecorded);
            }
            let policy = build_policy_snapshot(&g.meta)?;
            let positions = g.ledger.list_positions()?;
            let lock_epoch = g.presence_lock_epoch;
            let nonce_present =
                presence.simulated || g.pending_presence_nonces.contains(&presence.nonce);
            (
                rec,
                policy,
                g.meta.clone(),
                positions,
                g.fixture_mode,
                lock_epoch,
                nonce_present,
            )
        };

        if req.choice == OwnerChoice::Decline {
            let mut g = self.inner.lock().expect("service lock");
            let Some(ev) =
                g.ledger
                    .commit_decline_cas(&rec.proposal_id, rec.revision, winner_window_id)?
            else {
                return Err(ServiceError::DecisionAlreadyRecorded);
            };
            let updated = g
                .ledger
                .get_proposal(&rec.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(rec.proposal_id.clone()))?;
            let inbox =
                project_for_inbox(&updated.plan, &updated.review_state, &updated.updated_at);
            let sgen = g.meta.service_generation;
            broadcast_event(
                &mut g,
                ServiceEvent {
                    seq: ev.sequence,
                    service_generation: sgen,
                    kind: ServiceEventKind::InboxUpdated { item: inbox },
                },
            );
            return build_owner_projection_locked(&g, &updated);
        }

        if rec.plan.execution_mode == ExecutionMode::PreviewOnly {
            return Err(ServiceError::ExecutionBlocked(
                "Preview-only proposal has no execution path.".into(),
            ));
        }
        let cap = rec
            .plan
            .chain_context
            .capability_for(&rec.plan.operation_kind);
        if !cap.supported {
            return Err(ServiceError::ExecutionBlocked(
                cap.reason.unwrap_or_else(|| "Unsupported operation".into()),
            ));
        }
        let required_acks = rec.plan.required_ack_ids();
        let missing: Vec<String> = required_acks
            .difference(&req.acknowledged_risk_ids)
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(ServiceError::MissingRiskAcknowledgments(missing));
        }
        let presence_valid = presence.is_authorized_for(
            self.owner_principal_id,
            &self.device_id,
            meta_snap.service_generation,
            live_lock_epoch,
            fixture_mode,
        ) && has_nonce;
        if !presence_valid {
            let mut g = self.inner.lock().expect("service lock");
            let _ = g.ledger.record_audit(
                &rec.proposal_id,
                rec.revision,
                "stale_or_failed_presence",
                "Owner presence did not match active generation, was already used, or was cancelled.",
            );
            return Err(ServiceError::PresenceFailed(
                presence
                    .reason
                    .clone()
                    .unwrap_or_else(|| "stale, replayed, or denied presence".into()),
            ));
        }
        if faults.host_interrupt == Some(HostInterruptionPoint::BeforeHostDecisionCommit) {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::BeforeHostDecisionCommit,
            ));
        }
        // Verify custody readiness BEFORE reserving SQLite balance holds or committing authorization.
        self.ensure_custody_ready_for_rail(rec.plan.chain_context.rail_kind)?;

        let now = Utc::now();
        let binding = ApprovalBindingV3 {
            schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
            approval_id: Uuid::new_v4(),
            operation_kind: rec.plan.operation_kind.clone(),
            stage: ApprovalStage::from_op_id(&rec.plan.operation_kind),
            destination: rec.plan.chain_context.caip2.clone(),
            artifact_or_args_sha256: rec.plan_digest.clone(),
            max_cost_micro_usd: 100_000_000,
            currency: "USD".into(),
            expires_at_rfc3339: (now + Duration::minutes(5)).to_rfc3339(),
            policy_epoch: live_policy.policy_epoch,
            posture_hash: live_policy.posture_hash.clone(),
            challenge_nonce: req.challenge_nonce.clone(),
            approving_principal_id: presence.owner_principal_id,
            approving_device_id: presence.device_id.clone(),
        };
        let reval_input = ExecutionRevalidationInput {
            live_policy: &live_policy,
            expected_operation_kind: &rec.plan.operation_kind,
            expected_stage: binding.stage,
            expected_destination: &rec.plan.chain_context.caip2,
            live_artifact_or_args_sha256: &rec.plan_digest,
            actual_cost_micro_usd: 25_000_000,
            expected_currency: "USD",
            now,
        };
        verify_approval_binding_for_execution(&binding, &reval_input)
            .map_err(|e| ServiceError::ApprovalRevalidation(e.to_string()))?;

        let binding_jcs = String::from_utf8(
            binding
                .canonical_jcs_bytes()
                .map_err(|e| ServiceError::ApprovalRevalidation(e.to_string()))?,
        )
        .map_err(|e| ServiceError::ApprovalRevalidation(e.to_string()))?;
        let (_, decision_sig_sha256) =
            decision_signing_payload(&binding_jcs, DecisionKind::Approved);

        let attempt_id = format!(
            "att-{}-r{}-{}",
            rec.proposal_id,
            rec.revision,
            Uuid::new_v4().simple()
        );
        let reserved = reserve_holds_for_plan(&rec.plan, &attempt_id, &positions_snap)?;
        let (reserved_principal, reserved_fee, updated_positions) =
            (reserved.principal, reserved.fee, reserved.updated_positions);

        let attempt = {
            let mut g = self.inner.lock().expect("service lock");
            if g.meta.locked {
                return Err(ServiceError::Locked(
                    g.meta
                        .lock_reason
                        .clone()
                        .unwrap_or_else(|| "Locked".into()),
                ));
            }
            if g.meta.service_generation != meta_snap.service_generation {
                return Err(ServiceError::StaleRevisionOrGeneration {
                    expected_rev: rec.revision,
                    got_rev: req.expected_revision,
                    expected_gen: g.meta.service_generation,
                    got_gen: meta_snap.service_generation,
                });
            }
            if g.meta.policy_epoch != meta_snap.policy_epoch {
                return Err(ServiceError::ApprovalRevalidation(
                    "Security policy epoch changed before authorization commit.".into(),
                ));
            }
            if let Some(live_rec) = g.ledger.get_proposal(&rec.proposal_id)? {
                if live_rec.grant_revoked {
                    return Err(ServiceError::GrantRevoked);
                }
                if live_rec.revision != rec.revision || live_rec.plan_digest != rec.plan_digest {
                    return Err(ServiceError::PlanDigestMismatch);
                }
            }
            if g.fixture_mode {
                ensure_fixture_custody_ready_locked(&g)?;
            } else if g.meta.offline_session_enforced
                || wire_to_profile(&g.meta.security_profile) == SecurityProfile::LocalOnly
            {
                return Err(ServiceError::ExecutionBlocked(
                    "Custody dispatch blocked in Local only or Offline Session.".into(),
                ));
            } else if !g.meta.tor_available {
                return Err(ServiceError::Worker(
                    "Private Funds Tor circuit is unavailable; refusing clearnet fallback.".into(),
                ));
            }
            let still_authorized = presence.is_authorized_for(
                self.owner_principal_id,
                &self.device_id,
                g.meta.service_generation,
                g.presence_lock_epoch,
                g.fixture_mode,
            ) && (presence.simulated
                || g.pending_presence_nonces.contains(&presence.nonce));
            if !still_authorized {
                return Err(ServiceError::PresenceFailed(
                    "Owner presence expired or was already consumed before commit.".into(),
                ));
            }
            let nonce = g.ledger.next_nonce_for_account(1)?;
            let ts = Utc::now().to_rfc3339();
            let attempt = AttemptRecord {
                attempt_id: attempt_id.clone(),
                proposal_id: rec.proposal_id.clone(),
                revision: rec.revision,
                attempt_index: 1,
                stage: "authorized".into(),
                worker_session_gen: g.meta.service_generation,
                worker_opaque_ref: None,
                expected_tx_refs: Vec::new(),
                tx_observations: Vec::new(),
                reserved_principal,
                reserved_fee,
                actual_fee: None,
                chain_instance_gen: g.meta.chain_instance_gen.clone(),
                nonce_allocated: Some(nonce),
                rpc_caller_disconnected: false,
                last_error: None,
                created_at: ts.clone(),
                updated_at: ts,
            };
            let mut new_meta = g.meta.clone();
            new_meta.accounting_revision = new_meta.accounting_revision.saturating_add(1);
            let commit = AuthorizeAttemptCommit {
                proposal_id: &rec.proposal_id,
                expected_revision: rec.revision,
                winner_id: winner_window_id,
                acks: &req.acknowledged_risk_ids,
                binding_json: &binding_jcs,
                decision_signing_sha256: &decision_sig_sha256,
                attempt: &attempt,
                updated_positions: &updated_positions,
                updated_meta: &new_meta,
            };
            let Some(_ev) = g.ledger.commit_authorize_attempt_cas(&commit)? else {
                return Err(ServiceError::DecisionAlreadyRecorded);
            };
            if !presence.simulated {
                g.pending_presence_nonces.remove(&presence.nonce);
            }
            g.meta = new_meta;
            attempt
        };

        if faults.host_interrupt
            == Some(HostInterruptionPoint::AfterHostDecisionCommitBeforeWorkerPrep)
        {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::AfterHostDecisionCommitBeforeWorkerPrep,
            ));
        }

        self.execute_attempt_from_authorized(&attempt.attempt_id, faults)
    }

    fn execute_attempt_from_authorized(
        &self,
        attempt_id: &str,
        faults: &DispatchFaultInjector,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let is_fixture = self.inner.lock().expect("service lock").fixture_mode;
        if is_fixture {
            #[cfg(any(test, feature = "fixture-pilot"))]
            {
                return self.execute_attempt_via_fixture_worker(attempt_id, faults);
            }
            #[cfg(not(any(test, feature = "fixture-pilot")))]
            {
                return Err(ServiceError::FixtureDisabled);
            }
        }
        self.execute_attempt_via_live_custody(attempt_id, faults)
    }

    fn execute_attempt_via_live_custody(
        &self,
        attempt_id: &str,
        faults: &DispatchFaultInjector,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let (attempt, rec) = {
            let g = self.inner.lock().expect("service lock");
            let att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            let rec = g
                .ledger
                .get_proposal(&att.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
            (att, rec)
        };

        if faults.host_interrupt == Some(HostInterruptionPoint::AfterWorkerPrepBeforeHostRecord) {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::AfterWorkerPrepBeforeHostRecord,
            ));
        }

        {
            let mut g = self.inner.lock().expect("service lock");
            let mut att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            att.stage = "prepared_in_custody".into();
            att.worker_opaque_ref = Some(format!("custody-sidecar-{}", att.attempt_id));
            att.updated_at = Utc::now().to_rfc3339();
            g.ledger.upsert_attempt_and_positions(
                &att,
                &[],
                None,
                "worker_prepared",
                &format!(
                    "Prepared live custody dispatch for attempt {}.",
                    att.attempt_id
                ),
            )?;
        }

        if faults.disconnect_rpc_before_claim {
            let _ = self.handle_lifecycle_event(LifecycleEvent::RpcCallerDisconnected {
                proposal_id: attempt.proposal_id.clone(),
            });
            return Err(ServiceError::CallerDisconnectedBeforeDispatch);
        }

        if faults.host_interrupt == Some(HostInterruptionPoint::BeforeDispatchClaimCommit) {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::BeforeDispatchClaimCommit,
            ));
        }

        let claimed_att = {
            let _gate = self.dispatch_invalidation_gate.lock().expect("gate");
            let mut g = self.inner.lock().expect("service lock");
            if g.meta.locked {
                return Err(ServiceError::Locked(
                    g.meta
                        .lock_reason
                        .clone()
                        .unwrap_or_else(|| "Locked".into()),
                ));
            }
            if g.meta.offline_session_enforced
                || wire_to_profile(&g.meta.security_profile) == SecurityProfile::LocalOnly
            {
                return Err(ServiceError::ExecutionBlocked(
                    "Custody dispatch blocked in Local only or Offline Session.".into(),
                ));
            }
            let live_rec = g
                .ledger
                .get_proposal(&attempt.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt.proposal_id.clone()))?;
            let mut att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            if live_rec.grant_revoked
                || att.rpc_caller_disconnected
                || att.stage == "cancelled_before_dispatch"
            {
                return Err(ServiceError::CallerDisconnectedBeforeDispatch);
            }
            if att.worker_session_gen != g.meta.service_generation {
                return Err(ServiceError::StaleRevisionOrGeneration {
                    expected_rev: live_rec.revision,
                    got_rev: att.revision,
                    expected_gen: g.meta.service_generation,
                    got_gen: att.worker_session_gen,
                });
            }
            if !g.meta.tor_available {
                return Err(ServiceError::Worker(
                    "Private Funds Tor route unavailable; dispatch paused without clearnet fallback."
                        .into(),
                ));
            }
            att.stage = "dispatch_claimed".into();
            att.updated_at = Utc::now().to_rfc3339();
            g.ledger.upsert_attempt_and_positions(
                &att,
                &[],
                None,
                "dispatch_claimed",
                &format!(
                    "Claimed live custody dispatch for attempt {}.",
                    att.attempt_id
                ),
            )?;
            att
        };

        if faults.host_interrupt == Some(HostInterruptionPoint::AfterDispatchClaimBeforeWorkerSend)
        {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::AfterDispatchClaimBeforeWorkerSend,
            ));
        }

        let dispatch_res = self.dispatch_attempt_to_live_custody(&claimed_att, &rec);

        if faults.disconnect_rpc_after_claim {
            let _ = self.handle_lifecycle_event(LifecycleEvent::RpcCallerDisconnected {
                proposal_id: attempt.proposal_id.clone(),
            });
        }

        match dispatch_res {
            LiveAttemptDispatchResult::Observations {
                observations,
                chain_instance,
            } => self.apply_observations_and_reconcile(attempt_id, observations, chain_instance),
            LiveAttemptDispatchResult::FailedPreBroadcast(reason) => {
                self.record_attempt_failed_pre_broadcast(attempt_id, &reason)
            }
            LiveAttemptDispatchResult::OutcomeUnknown(reason) => {
                self.record_attempt_outcome_unknown(attempt_id, &reason)
            }
            LiveAttemptDispatchResult::TorUnavailable(reason) => {
                let mut g = self.inner.lock().expect("service lock");
                let mut att = g
                    .ledger
                    .get_attempt(attempt_id)?
                    .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
                att.stage = "blocked_tor_unavailable".into();
                att.last_error = Some(reason.clone());
                att.updated_at = Utc::now().to_rfc3339();
                g.ledger.upsert_attempt_and_positions(
                    &att,
                    &[],
                    None,
                    "tor_unavailable",
                    "Live custody dispatch blocked because Private Funds Tor is unavailable.",
                )?;
                Err(ServiceError::Worker(reason))
            }
        }
    }

    fn record_attempt_failed_pre_broadcast(
        &self,
        attempt_id: &str,
        reason: &str,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let mut att = g
            .ledger
            .get_attempt(attempt_id)?
            .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
        let mut positions = g.ledger.list_positions()?;
        let p_hold = format!("hold-principal-{}", att.attempt_id);
        let f_hold = format!("hold-fee-{}", att.attempt_id);
        for pos in &mut positions {
            pos.release_hold(&p_hold);
            pos.release_hold(&f_hold);
        }
        att.stage = "failed".into();
        att.last_error = Some(reason.to_owned());
        att.updated_at = Utc::now().to_rfc3339();
        let ev = g.ledger.upsert_attempt_and_positions(
            &att,
            &positions,
            None,
            "attempt_failed",
            &format!(
                "Custody sidecar failed attempt {} before broadcast.",
                att.attempt_id
            ),
        )?;
        let a11y = project_for_accessibility(&att.proposal_id, &att.stage);
        let sgen = g.meta.service_generation;
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq: ev.sequence,
                service_generation: sgen,
                kind: ServiceEventKind::OperationUpdated {
                    proposal_id: att.proposal_id.clone(),
                    attempt_id: att.attempt_id.clone(),
                    stage: att.stage.clone(),
                    announcement: a11y.text,
                },
            },
        );
        let rec = g
            .ledger
            .get_proposal(&att.proposal_id)?
            .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
        build_owner_projection_locked(&g, &rec)
    }

    fn record_attempt_outcome_unknown(
        &self,
        attempt_id: &str,
        reason: &str,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let mut att = g
            .ledger
            .get_attempt(attempt_id)?
            .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
        att.stage = "outcome_unknown".into();
        att.last_error = Some(reason.to_owned());
        if let Some(tx_hash) = custody_bridge::extract_tx_hash_from_text(reason)
            && !att
                .expected_tx_refs
                .iter()
                .any(|r| r.eq_ignore_ascii_case(&tx_hash))
        {
            att.expected_tx_refs.push(tx_hash);
        }
        if att.tx_observations.is_empty() {
            att.tx_observations = att
                .expected_tx_refs
                .iter()
                .map(|r| TxObservation {
                    tx_ref: r.clone(),
                    status: TxStatus::OutcomeUnknown,
                    status_message: reason.to_owned(),
                    block_ref: None,
                    fee_charged: None,
                    principal_settled: false,
                    receipt_verified: false,
                })
                .collect();
        }
        att.updated_at = Utc::now().to_rfc3339();
        let mut positions = g.ledger.list_positions()?;
        for pos in &mut positions {
            for h in &mut pos.holds {
                if h.operation_id == att.attempt_id {
                    h.kind = HoldKind::UnknownOutcome;
                }
            }
        }
        let ev = g.ledger.upsert_attempt_and_positions(
            &att,
            &positions,
            None,
            "dispatch_outcome_unknown",
            &format!(
                "Custody sidecar outcome unknown for {}; holds retained for reconciliation.",
                att.attempt_id
            ),
        )?;
        let a11y = project_for_accessibility(&att.proposal_id, &att.stage);
        let sgen = g.meta.service_generation;
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq: ev.sequence,
                service_generation: sgen,
                kind: ServiceEventKind::OperationUpdated {
                    proposal_id: att.proposal_id.clone(),
                    attempt_id: att.attempt_id.clone(),
                    stage: att.stage.clone(),
                    announcement: a11y.text,
                },
            },
        );
        let rec = g
            .ledger
            .get_proposal(&att.proposal_id)?
            .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
        build_owner_projection_locked(&g, &rec)
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
    fn execute_attempt_via_fixture_worker(
        &self,
        attempt_id: &str,
        faults: &DispatchFaultInjector,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let (attempt, plan_digest, tx_count) = {
            let g = self.inner.lock().expect("service lock");
            if g.worker.is_none() {
                return Err(ServiceError::ExecutionBlocked(
                    "Production custody sidecar is not attached.".into(),
                ));
            }
            let att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            let rec = g
                .ledger
                .get_proposal(&att.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
            let count = match &rec.plan.semantics {
                ReviewSemantics::PrivateMultiTx {
                    expected_tx_count, ..
                } => (*expected_tx_count).max(1) as usize,
                _ => 1,
            };
            (att, rec.plan_digest, count)
        };

        let prep_ack = {
            let mut g = self.inner.lock().expect("service lock");
            let worker = g.worker.as_mut().ok_or_else(|| {
                ServiceError::ExecutionBlocked("Production custody sidecar is not attached.".into())
            })?;
            worker.prepare_in_custody(
                &attempt.attempt_id,
                attempt.worker_session_gen,
                &plan_digest,
                &attempt.chain_instance_gen,
                tx_count,
                &faults.worker_prep,
            )
        };
        let prep_ack = match prep_ack {
            Ok(ack) => ack,
            Err(WorkerError::PrepReplyLost { .. }) => {
                return Err(ServiceError::Worker(
                    "Worker persisted preparation, but reply was lost; restart/reconcile will recover by attempt ID."
                        .into(),
                ));
            }
            Err(e) => return Err(ServiceError::Worker(e.to_string())),
        };

        if faults.host_interrupt == Some(HostInterruptionPoint::AfterWorkerPrepBeforeHostRecord) {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::AfterWorkerPrepBeforeHostRecord,
            ));
        }

        {
            let mut g = self.inner.lock().expect("service lock");
            let mut att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            att.stage = "prepared_in_custody".into();
            att.worker_opaque_ref = Some(prep_ack.opaque_ref);
            att.expected_tx_refs = prep_ack.expected_tx_refs.clone();
            att.tx_observations = prep_ack
                .expected_tx_refs
                .iter()
                .map(|r| TxObservation {
                    tx_ref: r.clone(),
                    status: TxStatus::PreparedNotSent,
                    status_message: "Prepared in custody; awaiting dispatch claim.".into(),
                    block_ref: None,
                    fee_charged: None,
                    principal_settled: false,
                    receipt_verified: false,
                })
                .collect();
            att.updated_at = Utc::now().to_rfc3339();
            g.ledger.upsert_attempt_and_positions(
                &att,
                &[],
                None,
                "worker_prepared",
                &format!("Custody worker prepared attempt {}.", att.attempt_id),
            )?;
        }

        if faults.disconnect_rpc_before_claim {
            let _ = self.handle_lifecycle_event(LifecycleEvent::RpcCallerDisconnected {
                proposal_id: attempt.proposal_id.clone(),
            });
            return Err(ServiceError::CallerDisconnectedBeforeDispatch);
        }

        if faults.host_interrupt == Some(HostInterruptionPoint::BeforeDispatchClaimCommit) {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::BeforeDispatchClaimCommit,
            ));
        }

        let claimed_session_gen = {
            let _gate = self.dispatch_invalidation_gate.lock().expect("gate");
            let mut g = self.inner.lock().expect("service lock");
            if g.meta.locked {
                return Err(ServiceError::Locked(
                    g.meta
                        .lock_reason
                        .clone()
                        .unwrap_or_else(|| "Locked".into()),
                ));
            }
            let rec = g
                .ledger
                .get_proposal(&attempt.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt.proposal_id.clone()))?;
            let mut att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            if rec.grant_revoked
                || att.rpc_caller_disconnected
                || att.stage == "cancelled_before_dispatch"
            {
                return Err(ServiceError::CallerDisconnectedBeforeDispatch);
            }
            if att.worker_session_gen != g.meta.service_generation {
                return Err(ServiceError::StaleRevisionOrGeneration {
                    expected_rev: rec.revision,
                    got_rev: att.revision,
                    expected_gen: g.meta.service_generation,
                    got_gen: att.worker_session_gen,
                });
            }
            if !g.meta.tor_available {
                return Err(ServiceError::Worker(
                    "Tor route unavailable; dispatch claim paused without changing route.".into(),
                ));
            }
            if att.worker_opaque_ref.is_none() {
                return Err(ServiceError::Worker(
                    "Missing durable worker preparation proof before dispatch claim.".into(),
                ));
            }
            att.stage = "dispatch_claimed".into();
            att.updated_at = Utc::now().to_rfc3339();
            g.ledger.upsert_attempt_and_positions(
                &att,
                &[],
                None,
                "dispatch_claimed",
                &format!("Claimed dispatch for attempt {}.", att.attempt_id),
            )?;
            att.worker_session_gen
        };

        if faults.host_interrupt == Some(HostInterruptionPoint::AfterDispatchClaimBeforeWorkerSend)
        {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::AfterDispatchClaimBeforeWorkerSend,
            ));
        }

        let dispatch_res = {
            let mut g = self.inner.lock().expect("service lock");
            let worker = g.worker.as_mut().ok_or_else(|| {
                ServiceError::ExecutionBlocked("Production custody sidecar is not attached.".into())
            })?;
            worker.dispatch_prepared(attempt_id, claimed_session_gen, &faults.worker_dispatch)
        };

        if faults.disconnect_rpc_after_claim {
            let _ = self.handle_lifecycle_event(LifecycleEvent::RpcCallerDisconnected {
                proposal_id: attempt.proposal_id.clone(),
            });
        }

        match dispatch_res {
            Ok(obs) => self.apply_observations_and_reconcile(attempt_id, obs, None),
            Err(WorkerError::DispatchReplyLost { .. }) => {
                let mut g = self.inner.lock().expect("service lock");
                let mut att = g
                    .ledger
                    .get_attempt(attempt_id)?
                    .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
                att.stage = "outcome_unknown".into();
                att.last_error = Some(UNCERTAIN_DISPATCH_MESSAGE.into());
                att.tx_observations = att
                    .expected_tx_refs
                    .iter()
                    .map(|r| TxObservation {
                        tx_ref: r.clone(),
                        status: TxStatus::OutcomeUnknown,
                        status_message: UNCERTAIN_DISPATCH_MESSAGE.into(),
                        block_ref: None,
                        fee_charged: None,
                        principal_settled: false,
                        receipt_verified: false,
                    })
                    .collect();
                att.updated_at = Utc::now().to_rfc3339();
                let mut positions = g.ledger.list_positions()?;
                for pos in &mut positions {
                    for h in &mut pos.holds {
                        if h.operation_id == att.attempt_id {
                            h.kind = HoldKind::UnknownOutcome;
                        }
                    }
                }
                g.ledger.upsert_attempt_and_positions(
                    &att,
                    &positions,
                    None,
                    "dispatch_outcome_unknown",
                    &format!(
                        "Dispatch reply lost for {}; holds retained for reconciliation.",
                        att.attempt_id
                    ),
                )?;
                let rec = g
                    .ledger
                    .get_proposal(&att.proposal_id)?
                    .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
                build_owner_projection_locked(&g, &rec)
            }
            Err(WorkerError::TorUnavailable) => {
                let mut g = self.inner.lock().expect("service lock");
                let mut att = g
                    .ledger
                    .get_attempt(attempt_id)?
                    .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
                att.stage = "blocked_tor_unavailable".into();
                att.last_error = Some("Tor route unavailable; no fallback used.".into());
                att.updated_at = Utc::now().to_rfc3339();
                g.ledger.upsert_attempt_and_positions(
                    &att,
                    &[],
                    None,
                    "tor_unavailable",
                    "Dispatch blocked because Tor route is unavailable.",
                )?;
                Err(ServiceError::Worker(
                    "Tor route unavailable; dispatch blocked without changing route.".into(),
                ))
            }
            Err(WorkerError::DispatchFailedBeforeSend(msg)) => {
                let mut g = self.inner.lock().expect("service lock");
                let mut att = g
                    .ledger
                    .get_attempt(attempt_id)?
                    .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
                att.stage = "outcome_unknown".into();
                att.last_error = Some(msg.clone());
                att.updated_at = Utc::now().to_rfc3339();
                g.ledger.upsert_attempt_and_positions(
                    &att,
                    &[],
                    None,
                    "dispatch_interrupted",
                    &format!(
                        "Dispatch interrupted for {}: status check required.",
                        att.attempt_id
                    ),
                )?;
                Err(ServiceError::Worker(msg))
            }
            Err(e) => Err(ServiceError::Worker(e.to_string())),
        }
    }

    fn apply_observations_and_reconcile(
        &self,
        attempt_id: &str,
        obs: Vec<TxObservation>,
        observed_chain_instance: Option<String>,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let mut att = g
            .ledger
            .get_attempt(attempt_id)?
            .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
        let mut positions = g.ledger.list_positions()?;

        if let Some(inst) = observed_chain_instance {
            att.chain_instance_gen = inst;
        }
        let all_confirmed = !obs.is_empty() && obs.iter().all(|t| t.status == TxStatus::Confirmed);
        let any_reverted = obs.iter().any(|t| t.status == TxStatus::RevertedWithFees);
        let any_reorg = obs.iter().any(|t| t.status == TxStatus::ReorgedMissing);
        let any_unknown = obs.iter().any(|t| t.status == TxStatus::OutcomeUnknown);

        let actual_fee = obs.iter().find_map(|t| t.fee_charged.clone());
        let prev_stage = att.stage.clone();

        let new_stage = if all_confirmed {
            "confirmed"
        } else if any_reverted {
            "reverted_with_fees"
        } else if any_reorg {
            "reorged_missing"
        } else if any_unknown {
            "outcome_unknown"
        } else if prev_stage == "confirmed" {
            "confirmed"
        } else {
            "submitted"
        };

        let principal_hold_id = format!("hold-principal-{}", att.attempt_id);
        let fee_hold_id = format!("hold-fee-{}", att.attempt_id);

        if new_stage == "confirmed" && prev_stage != "confirmed" {
            if let Some(ref principal) = att.reserved_principal {
                apply_settled_deduction(&mut positions, &principal_hold_id, principal)?;
            }
            if let Some(fee) = actual_fee.as_ref().or(att.reserved_fee.as_ref()) {
                apply_settled_deduction(&mut positions, &fee_hold_id, fee)?;
            }
            att.actual_fee = actual_fee;
        } else if new_stage == "reverted_with_fees" && prev_stage != "reverted_with_fees" {
            for pos in &mut positions {
                pos.release_hold(&principal_hold_id);
            }
            if let Some(fee) = actual_fee.as_ref().or(att.reserved_fee.as_ref()) {
                apply_settled_deduction(&mut positions, &fee_hold_id, fee)?;
            }
            att.actual_fee = actual_fee;
        } else if new_stage == "reorged_missing" && prev_stage == "confirmed" {
            if let Some(ref principal) = att.reserved_principal {
                restore_reorged_hold(
                    &mut positions,
                    &principal_hold_id,
                    &att.attempt_id,
                    principal,
                )?;
            }
            if let Some(fee) = att.actual_fee.as_ref().or(att.reserved_fee.as_ref()) {
                restore_reorged_hold(&mut positions, &fee_hold_id, &att.attempt_id, fee)?;
            }
        } else if new_stage == "outcome_unknown" {
            for pos in &mut positions {
                for h in &mut pos.holds {
                    if h.operation_id == att.attempt_id {
                        h.kind = HoldKind::UnknownOutcome;
                    }
                }
            }
        }

        att.stage = new_stage.into();
        for o in &obs {
            if !o.tx_ref.is_empty()
                && !att
                    .expected_tx_refs
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(&o.tx_ref))
            {
                att.expected_tx_refs.push(o.tx_ref.clone());
            }
        }
        att.tx_observations = obs;
        att.updated_at = Utc::now().to_rfc3339();
        let ev = g.ledger.upsert_attempt_and_positions(
            &att,
            &positions,
            None,
            "attempt_reconciled",
            &format!(
                "Attempt {} reconciled to stage {}.",
                att.attempt_id, att.stage
            ),
        )?;
        let a11y = project_for_accessibility(&att.proposal_id, &att.stage);
        let sgen = g.meta.service_generation;
        broadcast_event(
            &mut g,
            ServiceEvent {
                seq: ev.sequence,
                service_generation: sgen,
                kind: ServiceEventKind::OperationUpdated {
                    proposal_id: att.proposal_id.clone(),
                    attempt_id: att.attempt_id.clone(),
                    stage: att.stage.clone(),
                    announcement: a11y.text,
                },
            },
        );
        let rec = g
            .ledger
            .get_proposal(&att.proposal_id)?
            .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
        build_owner_projection_locked(&g, &rec)
    }

    /// Startup crash recovery: queries worker by `attempt_id` for every unresolved attempt
    /// without ever creating a duplicate send or dropping unresolved holds.
    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fn reconcile_on_startup(&self) -> Result<Vec<String>, ServiceError> {
        let attempts = {
            let g = self.inner.lock().expect("service lock");
            if g.worker.is_none() {
                return Ok(Vec::new());
            }
            g.ledger.list_attempts()?
        };
        let mut reconciled = Vec::new();
        for att in attempts {
            if matches!(
                att.stage.as_str(),
                "confirmed" | "reverted_with_fees" | "cancelled_before_dispatch" | "failed"
            ) {
                continue;
            }
            let worker_state = {
                let g = self.inner.lock().expect("service lock");
                match g.worker.as_ref() {
                    Some(worker) => worker
                        .query_by_attempt_id(&att.attempt_id)
                        .map_err(|e| ServiceError::Worker(e.to_string()))?,
                    None => None,
                }
            };
            match worker_state {
                Some(ws) if ws.dispatched => {
                    let _ = self.apply_observations_and_reconcile(
                        &att.attempt_id,
                        ws.observations,
                        Some(ws.chain_instance_gen),
                    )?;
                    reconciled.push(att.attempt_id);
                }
                Some(ws) => {
                    let mut g = self.inner.lock().expect("service lock");
                    let mut cur = g
                        .ledger
                        .get_attempt(&att.attempt_id)?
                        .ok_or_else(|| ServiceError::NotFound(att.attempt_id.clone()))?;
                    cur.stage = "prepared_not_sent_recovered".into();
                    cur.worker_opaque_ref = Some(ws.opaque_ref);
                    cur.expected_tx_refs = ws.expected_tx_refs;
                    cur.tx_observations = ws.observations;
                    cur.updated_at = Utc::now().to_rfc3339();
                    g.ledger.upsert_attempt_and_positions(
                        &cur,
                        &[],
                        None,
                        "startup_recovered_prepared",
                        &format!(
                            "Recovered prepared (unbroadcast) attempt {} without sending.",
                            cur.attempt_id
                        ),
                    )?;
                    reconciled.push(att.attempt_id);
                }
                None => {
                    let mut g = self.inner.lock().expect("service lock");
                    let mut cur = g
                        .ledger
                        .get_attempt(&att.attempt_id)?
                        .ok_or_else(|| ServiceError::NotFound(att.attempt_id.clone()))?;
                    if cur.stage == "authorized" {
                        cur.stage = "authorized_interrupted".into();
                        cur.last_error = Some(
                            "Interrupted before custody worker preparation. No transaction was sent."
                                .into(),
                        );
                        cur.updated_at = Utc::now().to_rfc3339();
                        g.ledger.upsert_attempt_and_positions(
                            &cur,
                            &[],
                            None,
                            "startup_recovered_authorized",
                            &format!("Recovered interrupted attempt {} safely.", cur.attempt_id),
                        )?;
                        reconciled.push(att.attempt_id);
                    }
                }
            }
        }
        Ok(reconciled)
    }

    /// Explicit user-triggered status check ("Check status") on an attempt (also observes reorgs/forks).
    pub fn check_attempt_status(
        &self,
        attempt_id: &str,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let (is_fixture, att, rec) = {
            let g = self.inner.lock().expect("service lock");
            let att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            let rec = g
                .ledger
                .get_proposal(&att.proposal_id)?
                .ok_or_else(|| ServiceError::NotFound(att.proposal_id.clone()))?;
            (g.fixture_mode, att, rec)
        };
        if is_fixture {
            #[cfg(any(test, feature = "fixture-pilot"))]
            {
                let obs_opt = {
                    let mut g = self.inner.lock().expect("service lock");
                    let inst = g.meta.chain_instance_gen.clone();
                    match g.worker.as_mut() {
                        Some(worker) => worker
                            .observe_attempt(attempt_id, &inst)
                            .map_err(|e| ServiceError::Worker(e.to_string()))?,
                        None => None,
                    }
                };
                if let Some((obs, inst)) = obs_opt {
                    return self.apply_observations_and_reconcile(attempt_id, obs, Some(inst));
                }
            }
            return self.open_owner_review(&att.proposal_id);
        }
        if let Some(poll) = self.query_live_attempt_status(&att, &rec.plan)? {
            self.apply_observations_and_reconcile(
                attempt_id,
                poll.observations,
                poll.chain_instance,
            )
        } else {
            self.open_owner_review(&att.proposal_id)
        }
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fn worker_broadcast_count(&self) -> u64 {
        self.inner
            .lock()
            .expect("service lock")
            .worker
            .as_ref()
            .map_or(0, |w| w.broadcast_count())
    }
}

struct ReservedHolds {
    principal: Option<AssetAmount>,
    fee: Option<AssetAmount>,
    updated_positions: Vec<Position>,
}

fn ensure_fixture_custody_ready_locked(g: &ServiceInner) -> Result<(), ServiceError> {
    #[cfg(any(test, feature = "fixture-pilot"))]
    {
        if g.worker.is_some() {
            return Ok(());
        }
    }
    let _ = g;
    Err(ServiceError::ExecutionBlocked(
        "Fixture custody worker is not attached.".into(),
    ))
}

fn reserve_holds_for_plan(
    plan: &ReviewPlanV1,
    attempt_id: &str,
    positions: &[Position],
) -> Result<ReservedHolds, ServiceError> {
    let mut updated = positions.to_vec();
    let principal = match &plan.semantics {
        ReviewSemantics::EvmTransfer { amount, .. } => Some(amount.clone()),
        _ => None,
    };
    let fee = plan.max_fees.first().cloned();

    if let Some(ref p_amt) = principal {
        let p_need = p_amt.atomic_u256()?;
        let pos = updated
            .iter_mut()
            .find(|p| p.account_id == plan.account_id && p.observed.same_asset(p_amt))
            .ok_or_else(|| ServiceError::InsufficientBalance {
                asset_id: p_amt.asset_id.clone(),
            })?;
        if pos.available_spendable()? < p_need {
            return Err(ServiceError::InsufficientBalance {
                asset_id: p_amt.asset_id.clone(),
            });
        }
        pos.upsert_hold(PositionHold {
            hold_id: format!("hold-principal-{attempt_id}"),
            operation_id: attempt_id.to_owned(),
            kind: HoldKind::Reserved,
            amount: p_amt.clone(),
            reflected_in_observed: false,
        })?;
    }
    if let Some(ref f_amt) = fee {
        let f_need = f_amt.atomic_u256()?;
        let pos = updated
            .iter_mut()
            .find(|p| p.account_id == plan.account_id && p.observed.same_asset(f_amt))
            .ok_or_else(|| ServiceError::InsufficientBalance {
                asset_id: f_amt.asset_id.clone(),
            })?;
        if pos.available_spendable()? < f_need {
            return Err(ServiceError::InsufficientBalance {
                asset_id: f_amt.asset_id.clone(),
            });
        }
        pos.upsert_hold(PositionHold {
            hold_id: format!("hold-fee-{attempt_id}"),
            operation_id: attempt_id.to_owned(),
            kind: HoldKind::Reserved,
            amount: f_amt.clone(),
            reflected_in_observed: false,
        })?;
    }
    Ok(ReservedHolds {
        principal,
        fee,
        updated_positions: updated,
    })
}

fn apply_settled_deduction(
    positions: &mut [Position],
    hold_id: &str,
    settled_amt: &AssetAmount,
) -> Result<(), ServiceError> {
    let dec = settled_amt.atomic_u256()?;
    for pos in positions.iter_mut() {
        if pos.observed.same_asset(settled_amt) {
            let cur = pos.observed.atomic_u256()?;
            let next = cur.saturating_sub(dec);
            pos.observed.atomic_decimal = next.to_dec_string();
            pos.release_hold(hold_id);
        }
    }
    Ok(())
}

fn restore_reorged_hold(
    positions: &mut [Position],
    hold_id: &str,
    attempt_id: &str,
    amt: &AssetAmount,
) -> Result<(), ServiceError> {
    let add = amt.atomic_u256()?;
    for pos in positions.iter_mut() {
        if pos.observed.same_asset(amt) {
            let cur = pos.observed.atomic_u256()?;
            let restored = cur.checked_add(add).unwrap_or(U256::MAX);
            pos.observed.atomic_decimal = restored.to_dec_string();
            pos.upsert_hold(PositionHold {
                hold_id: hold_id.to_owned(),
                operation_id: attempt_id.to_owned(),
                kind: HoldKind::UnknownOutcome,
                amount: amt.clone(),
                reflected_in_observed: false,
            })?;
        }
    }
    Ok(())
}

fn build_operation_snapshot_locked(
    g: &ServiceInner,
    rec: &ProposalRecord,
) -> Result<Option<OperationSnapshot>, ServiceError> {
    let Some(att) = g.ledger.latest_attempt_for_proposal(&rec.proposal_id)? else {
        return Ok(None);
    };
    let recovery_actions = match att.stage.as_str() {
        "confirmed" => vec![RecoveryAction::InspectDetails],
        "reverted_with_fees" | "failed" => vec![
            RecoveryAction::InspectDetails,
            RecoveryAction::DismissFailed,
        ],
        _ => vec![
            RecoveryAction::CheckStatus,
            RecoveryAction::RefreshObservation,
            RecoveryAction::InspectDetails,
        ],
    };
    let status_summary = match att.stage.as_str() {
        "confirmed" => {
            if g.fixture_mode {
                "Simulated test transfer confirmed.".into()
            } else {
                "Confirmed on chain (custody sidecar receipt verified).".into()
            }
        }
        "reverted_with_fees" => "Reverted on chain; network fee was charged.".into(),
        "failed" => att.last_error.clone().unwrap_or_else(|| {
            "Custody sidecar rejected or failed before broadcast.".into()
        }),
        "reorged_missing" => {
            "Previously confirmed receipt disappeared after a reorg. Check status before trying again."
                .into()
        }
        "outcome_unknown" => UNCERTAIN_DISPATCH_MESSAGE.into(),
        "submitted" => {
            if g.fixture_mode {
                "Submitted; awaiting confirmation.".into()
            } else {
                "Broadcast by custody sidecar; awaiting confirmation.".into()
            }
        }
        "prepared_in_custody" | "prepared_not_sent_recovered" => {
            "Prepared in isolated custody worker; not yet broadcast.".into()
        }
        "cancelled_before_dispatch" => {
            "Cancelled before dispatch; no transaction was broadcast.".into()
        }
        other => format!("Stage: {other}"),
    };
    Ok(Some(OperationSnapshot {
        request_id: rec.request_id.clone(),
        proposal_id: rec.proposal_id.clone(),
        attempt_id: Some(att.attempt_id),
        review_state: rec.review_state.clone(),
        execution_stage: att.stage,
        chain_instance_generation: att.chain_instance_gen,
        transactions: att.tx_observations,
        principal_amount: att.reserved_principal,
        actual_fee_charged: att.actual_fee,
        recovery_actions,
        status_summary,
        version: att.attempt_index,
        sequence: g.ledger.last_audit_seq().unwrap_or(0),
        redaction_class: RedactionClass::OwnerAuthorized,
    }))
}

fn build_owner_projection_locked(
    g: &ServiceInner,
    rec: &ProposalRecord,
) -> Result<OwnerReviewProjection, ServiceError> {
    let diffs = rec
        .prev_plan
        .as_ref()
        .map(|old| diff_review_plans(old, &rec.plan))
        .unwrap_or_default();
    let op = build_operation_snapshot_locked(g, rec)?;
    Ok(project_for_owner(
        &rec.plan,
        &rec.challenge_nonce,
        &rec.review_state,
        diffs,
        op,
    )?)
}

impl DesktopService {
    /// Side-effect-free Private Funds posture check across all 11 rails using Private Funds'
    /// independent Tor policy (never substituting Cloud AI token Tor settings).
    pub fn evaluate_rail_posture(
        &self,
        rail: private_funds_policy::PrivateFundsRailId,
        monerium_is_production: bool,
        monerium_prod_opted_in: bool,
        is_consequential_write: bool,
    ) -> private_funds_policy::PrivateFundsPostureDecision {
        let g = self.inner.lock().expect("service lock");
        let profile = crate::service::wire_to_profile(&g.meta.security_profile);
        private_funds_policy::evaluate_private_funds_posture(
            &private_funds_policy::PostureEvalInput {
                rail,
                profile,
                offline_enforced: g.meta.offline_session_enforced,
                private_funds_tor_available: g.meta.tor_available,
                locked: g.meta.locked,
                lock_reason: g.meta.lock_reason.as_deref(),
                monerium_is_production,
                monerium_prod_opted_in,
                is_consequential_write,
            },
        )
    }

    /// Builds a revision- and generation-bound ERC-7730 Clear-Sign plan without broadcasting.
    pub fn build_private_clear_sign_review(
        &self,
        req: &private_funds_policy::PrivateClearSignRequest,
    ) -> Result<private_funds_policy::PrivateClearSignPlan, ServiceError> {
        let (policy, sgen, posture) = {
            let g = self.inner.lock().expect("service lock");
            let profile = crate::service::wire_to_profile(&g.meta.security_profile);
            let p = private_funds_policy::evaluate_private_funds_posture(
                &private_funds_policy::PostureEvalInput {
                    rail: req.rail,
                    profile,
                    offline_enforced: g.meta.offline_session_enforced,
                    private_funds_tor_available: g.meta.tor_available,
                    locked: g.meta.locked,
                    lock_reason: g.meta.lock_reason.as_deref(),
                    monerium_is_production: req.is_mainnet,
                    monerium_prod_opted_in: req.production_opted_in,
                    is_consequential_write: true,
                },
            );
            (
                build_policy_snapshot(&g.meta)?,
                g.meta.service_generation,
                p,
            )
        };
        if posture.status_code == "surface_locked" {
            return Err(ServiceError::Locked(posture.detail));
        }
        let blocked = if req.rail == private_funds_policy::PrivateFundsRailId::PqaiEthereum {
            posture.requires_hard_teardown
        } else {
            !posture.network_allowed || !posture.writes_allowed
        };
        if blocked {
            return Err(ServiceError::ExecutionBlocked(format!(
                "{}: {}",
                posture.headline, posture.detail
            )));
        }
        private_funds_policy::build_clear_sign_plan(req, &policy, sgen)
    }
}

/// Schema, posture policy, exact integer validators, and ERC-7730 clear-sign builder for all 11 rails.
pub mod private_funds_policy {
    use chrono::{Duration, Utc};
    use cloak_core::agent_home::PolicySnapshot;
    use cloak_core::approval_contract::{
        APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage,
    };
    use cloak_core::seal::{SEAL_MAINNET_AUDITED, SEPOLIA_CHAIN_ID};
    use cloak_core::security_profile::SecurityProfile;
    use cloak_core::zama::ZAMA_MAINNET_AUDITED;
    use serde::{Deserialize, Serialize};
    use sha2::{Digest as _, Sha256};
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;
    use uuid::Uuid;
    use wallet_clear_sign_core::{
        DecodedEvmCall, SAFE_MULTISEND_CALL_ONLY_V141_HEX, SafeTxHashesCore, SafeTxInputCore, U256,
        UntrustedSource, UntrustedText, compute_safe_tx_hashes_pure, decode_evm_calldata_local,
        format_exact_decimal, parse_eip55_or_hex_address, parse_hex_bytes_strict,
        sha256_prefixed_jcs,
    };

    use crate::domains::types::ServiceError;

    pub const PQAI_MAINNET_LOCKED: bool = true;
    pub const AZTEC_MAINNET_LOCKED: bool = true;
    pub const SEAL_MAINNET_LOCKED: bool = !SEAL_MAINNET_AUDITED;
    pub const ZAMA_MAINNET_LOCKED: bool = !ZAMA_MAINNET_AUDITED;
    pub const ZCASH_MAINNET_LOCKED: bool = true;
    pub const HEGOTA_DEVNET_CHAIN_ID: u64 = 705_632_405;
    pub const MONERIUM_SANDBOX_HOST: &str = "api.monerium.dev";
    pub const MONERIUM_PROD_HOST: &str = "api.monerium.app";
    pub const MONERIUM_EURE_GNOSIS_V2_HEX: &str = "0x420CA0f9B9b604cE0fd9C18EF134C705e5Fa3430";
    pub const MONERIUM_MAX_EUR_CENTS: u64 = 1_000_000_000;
    pub const MONERIUM_DEFAULT_DAILY_CAP_CENTS: u64 = 250_000;
    pub const HARDWARE_SIGNER_BOUNDARY_NOTICE: &str = concat!(
        "USB HID framing (Ledger 0x04/0x0C, Trezor 452/464) is verified with protocol vectors ",
        "and not yet independently verified on physical devices. Hardware-derived 0zk custody ",
        "seals derived keys locally and does not prove 0zk spends on the device screen."
    );

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum PrivateFundsRailId {
        Overview,
        PrivacyPoolsV2,
        Railgun,
        Zcash,
        PqaiEthereum,
        Tacit,
        Seal,
        Aztec,
        Zama,
        Monerium,
        GnosisVpn,
        NativeSignerDefi,
    }

    impl PrivateFundsRailId {
        pub const ALL: &'static [Self] = &[
            Self::Overview,
            Self::PrivacyPoolsV2,
            Self::Railgun,
            Self::Zcash,
            Self::PqaiEthereum,
            Self::Tacit,
            Self::Seal,
            Self::Aztec,
            Self::Zama,
            Self::Monerium,
            Self::GnosisVpn,
            Self::NativeSignerDefi,
        ];
        pub const RAILS_ONLY: &'static [Self] = &[
            Self::PrivacyPoolsV2,
            Self::Railgun,
            Self::Zcash,
            Self::PqaiEthereum,
            Self::Tacit,
            Self::Seal,
            Self::Aztec,
            Self::Zama,
            Self::Monerium,
            Self::GnosisVpn,
            Self::NativeSignerDefi,
        ];

        pub const fn key(self) -> &'static str {
            PRIVATE_RAIL_SPECS[self as usize].key
        }

        pub const fn spec(self) -> &'static PrivateRailSpec {
            &PRIVATE_RAIL_SPECS[self as usize]
        }

        pub const fn is_evm_rail(self) -> bool {
            matches!(
                self,
                Self::PrivacyPoolsV2
                    | Self::Railgun
                    | Self::Tacit
                    | Self::Seal
                    | Self::Zama
                    | Self::Monerium
                    | Self::NativeSignerDefi
            )
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum PrivateTransportPolicy {
        MandatoryTor,
        AllModesOnly,
        HoprMixnetIndependent,
        OfflineDevnetPreview,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PrivateRailSpec {
        pub id: PrivateFundsRailId,
        pub key: &'static str,
        pub title: &'static str,
        pub short_label: &'static str,
        pub network_label: &'static str,
        pub transport_policy: PrivateTransportPolicy,
        pub mainnet_compile_locked: bool,
        pub summary: &'static str,
        pub privacy_disclosure: &'static str,
        pub list_heading: Option<&'static str>,
        pub list_empty: &'static str,
    }

    macro_rules! rail_spec {
        (
            $id:expr, $key:expr, $title:expr, $short:expr, $net:expr,
            $tp:expr, $locked:expr, $sum:expr, $disc:expr, $lh:expr, $le:expr $(,)?
        ) => {
            PrivateRailSpec {
                id: $id,
                key: $key,
                title: $title,
                short_label: $short,
                network_label: $net,
                transport_policy: $tp,
                mainnet_compile_locked: $locked,
                summary: $sum,
                privacy_disclosure: $disc,
                list_heading: $lh,
                list_empty: $le,
            }
        };
    }

    pub const PRIVATE_RAIL_SPECS: [PrivateRailSpec; 12] = [
        rail_spec!(
            PrivateFundsRailId::Overview,
            "overview",
            "Private Funds Overview",
            "Overview",
            "11 Unified Rails",
            PrivateTransportPolicy::MandatoryTor,
            false,
            "Unified balances, rail health, swaps/funding/bridge, and .cloakvault recovery.",
            "Private Funds enforces its own Tor policy and locks on switch, leave, or offline.",
            None,
            "",
        ),
        rail_spec!(
            PrivateFundsRailId::PrivacyPoolsV2,
            "privacy-pools-v2",
            "Privacy Pools v2 (0xbow)",
            "Privacy Pools v2",
            "Base · ETH · Sepolia",
            PrivateTransportPolicy::MandatoryTor,
            false,
            "Shield, transfer, and relayed withdraw over Tor with ASP screening and .eth ENS.",
            "Per-tx isolated Tor circuits and bulk-only ASP; Ragequit exits publicly.",
            Some("Shielded Notes & Activity"),
            "Zero Privacy Pools v2 notes on this network",
        ),
        rail_spec!(
            PrivateFundsRailId::Railgun,
            "railgun",
            "RAILGUN (0zk)",
            "RAILGUN",
            "Mainnet Opt-In · Tor",
            PrivateTransportPolicy::MandatoryTor,
            false,
            "Kohaku 0zk shielded balances, local PoI, ENS linkability guard, and viewing keys.",
            "Viewing keys require owner presence and clear immediately on lock or rail switch.",
            Some("Shielded Activity & PoI Recovery"),
            "No RAILGUN shielded activity recorded",
        ),
        rail_spec!(
            PrivateFundsRailId::Zcash,
            "zcash",
            "Zcash (ZEC)",
            "Zcash (ZEC)",
            "Testnet Beta · Orchard",
            PrivateTransportPolicy::MandatoryTor,
            ZCASH_MAINNET_LOCKED,
            "Pinned cloak-zcash-wallet sidecar with Orchard Unified Addresses and exact zatoshis.",
            "Zero transparent t-addresses; isolated 24-word vault tears down on Tor/offline.",
            Some("Orchard Notes & Activity"),
            "No shielded ZEC notes synced yet",
        ),
        rail_spec!(
            PrivateFundsRailId::PqaiEthereum,
            "pqai-ethereum",
            "PQAI Ethereum",
            "PQAI Ethereum",
            "hegota-devnet-0 · EIP-8182",
            PrivateTransportPolicy::OfflineDevnetPreview,
            PQAI_MAINNET_LOCKED,
            "Hegota devnet-0 (Chain 705632405, EIP-8141) and offline EIP-8182 6-frame dry-runs.",
            "Mainnet (1), Base (8453), and Sepolia (11155111) devnet frames compile-locked off.",
            Some("Tracked PQ Profiles & Devnets"),
            "No PQAI devnet profiles",
        ),
        rail_spec!(
            PrivateFundsRailId::Tacit,
            "tacit",
            "Tacit (STARFISH V2)",
            "Tacit",
            "STARFISH V2 · ERC-8810",
            PrivateTransportPolicy::MandatoryTor,
            false,
            "0600 journal, Tor bookmarks, exodus advisories, 4-chain ERC-8810, CreateX vanity.",
            "Hash-based Ziren proofs & hybrid ML-KEM-768 memos; reads never use clearnet.",
            Some("Tor-Verified Bookmarks & ERC-8810 PQ"),
            "No STARFISH V2 bookmarks recovered",
        ),
        rail_spec!(
            PrivateFundsRailId::Seal,
            "seal-sepolia",
            "SEAL (Sepolia)",
            "SEAL (Sepolia)",
            "Sepolia Preview · PQ SNARK",
            PrivateTransportPolicy::MandatoryTor,
            SEAL_MAINNET_LOCKED,
            "Sepolia PQ SNARK pool (zero ASPs), Aave Earn, RFQ quotes, verified-binary backup.",
            "Mainnet compile-locked off; 0600 backups verify strictly against pinned binary.",
            Some("Private Cash, Aave Earn & Peer Payments"),
            "No Sepolia SEAL positions synced",
        ),
        rail_spec!(
            PrivateFundsRailId::Aztec,
            "aztec-zkmoney",
            "Aztec · zk.money · Revolut zkTLS",
            "Aztec · zkTLS",
            "Sandbox / Testnet Alpha",
            PrivateTransportPolicy::MandatoryTor,
            AZTEC_MAINNET_LOCKED,
            "Preview Aztec notes, .cloakaztec backup, and 4-step Revolut → zkTLS mobile handoff.",
            "Mainnet locked off; banking cookies, IBANs, PANs, and wire sim flags blocked.",
            Some("Aztec Notes & Mobile Handoffs"),
            "No Aztec notes or handoff sessions",
        ),
        rail_spec!(
            PrivateFundsRailId::Zama,
            "zama-sepolia",
            "Zama (v1 Sepolia)",
            "Zama",
            "Sepolia Preview · All Modes",
            PrivateTransportPolicy::AllModesOnly,
            ZAMA_MAINNET_LOCKED,
            "Confidential ERC-20 wrap, 2-phase unwrap reconciliation, and 3-category grants.",
            "Amounts stay FHE-encrypted while addresses remain public; requires Cloud allowed.",
            Some("Confidential Operations & Access Grants"),
            "No Zama operations or grants recorded",
        ),
        rail_spec!(
            PrivateFundsRailId::Monerium,
            "monerium-sepa",
            "Monerium (SEPA IBAN ↔ EURe)",
            "Monerium",
            "Sandbox Default · API v2",
            PrivateTransportPolicy::AllModesOnly,
            false,
            "OAuth PKCE + SIWE, IBAN MOD-97, exact EUR cents, durable daily cap, ERC-7730.",
            "KYC-linked IBAN requires Cloud allowed; Sandbox default, Prod needs opt-in.",
            Some("SEPA Instant Orders & Reconciliation"),
            "No Monerium orders recorded",
        ),
        rail_spec!(
            PrivateFundsRailId::GnosisVpn,
            "gnosis-vpn-hopr",
            "Gnosis VPN (HOPR Mixnet)",
            "Gnosis VPN",
            "HOPR Mixnet · Gnosis",
            PrivateTransportPolicy::HoprMixnetIndependent,
            false,
            "SHA-256 pinned gnosis_vpn-{ctl,root,worker}, HOPR exits, Safe/wxHOPR/PIX.",
            "HOPR mixnet is separate from Cloak Tor, requires All modes, and tears down on Offline.",
            Some("HOPR Mixnet Exit Destinations"),
            "No HOPR exit destinations discovered",
        ),
        rail_spec!(
            PrivateFundsRailId::NativeSignerDefi,
            "native-signer-defi",
            "Native Signer & Local DeFi",
            "Signer & DeFi",
            "Safe v1.4.1 · ERC-7730",
            PrivateTransportPolicy::MandatoryTor,
            false,
            "4-state Allowance Revoker, Safe v1.4.1 + Zodiac caps, 4 DeFi modules, USB HID.",
            "Zero webview; every EOA and Safe batch runs ERC-7730 decode and mutation lock.",
            None,
            "",
        ),
    ];

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PrivateFundsPostureDecision {
        pub network_allowed: bool,
        pub writes_allowed: bool,
        pub uses_private_funds_tor: bool,
        pub requires_hard_teardown: bool,
        pub status_code: &'static str,
        pub headline: String,
        pub detail: String,
    }

    impl PrivateFundsPostureDecision {
        pub const fn short_human_status(&self) -> &'static str {
            match self.status_code.as_bytes() {
                b"offline_session_enforced" => "Offline",
                b"local_only_profile" => "Local only",
                b"surface_locked" => "Locked",
                b"offline_devnet_preview" => "Devnet preview",
                b"private_funds_tor_required" => "Tor required",
                b"tor_ready" => "Tor active",
                b"all_modes_required" => "Cloud allowed only",
                b"monerium_prod_gate" => "Prod opt-in",
                b"all_modes_ready" => "Ready",
                b"hopr_mixnet_ready" => "HOPR ready",
                _ => "Unavailable",
            }
        }
    }

    #[derive(Debug, Clone, Copy)]
    pub struct PostureEvalInput<'a> {
        pub rail: PrivateFundsRailId,
        pub profile: SecurityProfile,
        pub offline_enforced: bool,
        pub private_funds_tor_available: bool,
        pub locked: bool,
        pub lock_reason: Option<&'a str>,
        pub monerium_is_production: bool,
        pub monerium_prod_opted_in: bool,
        pub is_consequential_write: bool,
    }

    fn decision(
        net: bool,
        wr: bool,
        tor: bool,
        teardown: bool,
        code: &'static str,
        headline: &str,
        detail: &str,
    ) -> PrivateFundsPostureDecision {
        PrivateFundsPostureDecision {
            network_allowed: net,
            writes_allowed: wr,
            uses_private_funds_tor: tor,
            requires_hard_teardown: teardown,
            status_code: code,
            headline: headline.into(),
            detail: detail.into(),
        }
    }

    pub fn evaluate_private_funds_posture(i: &PostureEvalInput<'_>) -> PrivateFundsPostureDecision {
        let spec = i.rail.spec();
        if i.offline_enforced {
            return decision(
                false,
                false,
                false,
                true,
                "offline_session_enforced",
                "Offline Session active — Private Funds networking stopped",
                "Active rails, HOPR tunnels, and clipboard secrets are cleared until Offline ends.",
            );
        }
        if i.profile == SecurityProfile::LocalOnly {
            let preview = spec.transport_policy == PrivateTransportPolicy::OfflineDevnetPreview;
            return decision(
                false,
                false,
                false,
                !preview,
                "local_only_profile",
                if preview {
                    "Local only — offline structural dry-run available"
                } else {
                    "Local only — Private Funds network access paused"
                },
                if preview {
                    "Zero network calls; offline EIP-8182 dry-runs remain readable."
                } else {
                    "Live sessions tear down in Local only. Switch Connections to resume."
                },
            );
        }
        if i.locked {
            return decision(
                false,
                false,
                false,
                false,
                "surface_locked",
                "Private Funds locked",
                i.lock_reason
                    .unwrap_or("Unlock with fresh owner presence to resume."),
            );
        }
        match spec.transport_policy {
            PrivateTransportPolicy::OfflineDevnetPreview => decision(
                false,
                false,
                false,
                false,
                "offline_devnet_preview",
                "Devnet preview · Mainnet compile-locked off",
                "Zero background network calls; Mainnet (1), Base (8453), and Sepolia blocked.",
            ),
            PrivateTransportPolicy::MandatoryTor if !i.private_funds_tor_available => decision(
                false,
                false,
                false,
                false,
                "private_funds_tor_required",
                "Private Funds Tor circuit required",
                "Blocks requests instead of clearnet downgrade (separate from AI-token Tor).",
            ),
            PrivateTransportPolicy::MandatoryTor => decision(
                true,
                true,
                true,
                false,
                "tor_ready",
                "Private Funds Tor circuit active",
                "Isolated Tor routing enforced for Private Funds reads, relays, and packs.",
            ),
            PrivateTransportPolicy::AllModesOnly
            | PrivateTransportPolicy::HoprMixnetIndependent
                if i.profile != SecurityProfile::PrivateCloud =>
            {
                decision(
                    false,
                    false,
                    false,
                    false,
                    "all_modes_required",
                    "Paused in Anonymous cloud",
                    spec.privacy_disclosure,
                )
            }
            PrivateTransportPolicy::AllModesOnly
                if i.rail == PrivateFundsRailId::Monerium
                    && i.monerium_is_production
                    && i.is_consequential_write
                    && !i.monerium_prod_opted_in =>
            {
                decision(
                    true,
                    false,
                    i.private_funds_tor_available,
                    false,
                    "monerium_prod_gate",
                    "Production EUR transfer locked until explicit opt-in",
                    "Sandbox (api.monerium.dev) is default; enable Prod opt-in for live EUR.",
                )
            }
            PrivateTransportPolicy::AllModesOnly => decision(
                true,
                true,
                i.private_funds_tor_available,
                false,
                "all_modes_ready",
                if i.private_funds_tor_available {
                    "Cloud allowed · Tor circuit active"
                } else {
                    "Cloud allowed · Direct HTTPS (start Tor for IP isolation)"
                },
                spec.privacy_disclosure,
            ),
            PrivateTransportPolicy::HoprMixnetIndependent => decision(
                true,
                true,
                false,
                false,
                "hopr_mixnet_ready",
                "HOPR Mixnet ready (separate from Cloak Tor)",
                "Routes OS tunnel over HOPR relays; disconnects on Local only or Offline.",
            ),
        }
    }

    fn expected_sepa_iban_len(country: &str) -> Option<usize> {
        Some(match country {
            "AT" | "EE" | "LT" | "LU" => 20,
            "BE" => 16,
            "CH" | "LI" | "LV" => 21,
            "DE" | "GB" | "IE" => 22,
            "DK" | "FI" | "NL" => 18,
            "ES" | "SE" => 24,
            "FR" | "IT" => 27,
            "IS" => 26,
            "NO" => 15,
            "PL" => 28,
            "PT" => 25,
            _ => return None,
        })
    }

    pub fn validate_iban_mod97(raw: &str) -> Result<String, String> {
        let compact: String = raw
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let bytes = compact.as_bytes();
        if !(15..=34).contains(&bytes.len())
            || !bytes[0].is_ascii_uppercase()
            || !bytes[1].is_ascii_uppercase()
            || !bytes[2].is_ascii_digit()
            || !bytes[3].is_ascii_digit()
            || !bytes
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(
                "IBAN must be 15–34 alphanumeric chars starting with CC + 2 digits.".into(),
            );
        }
        if let Some(exp) = expected_sepa_iban_len(&compact[..2])
            && compact.len() != exp
        {
            return Err(format!(
                "{} IBANs must be exactly {exp} characters (got {}).",
                &compact[..2],
                compact.len()
            ));
        }
        let mut rem: u32 = 0;
        for &b in bytes[4..].iter().chain(bytes[..4].iter()) {
            if b.is_ascii_digit() {
                rem = (rem * 10 + u32::from(b - b'0')) % 97;
            } else {
                let v = u32::from(b - b'A') + 10;
                rem = (rem * 10 + (v / 10)) % 97;
                rem = (rem * 10 + (v % 10)) % 97;
            }
        }
        if rem == 1 {
            Ok(compact)
        } else {
            Err("IBAN failed ISO 13616 MOD-97 check digits.".into())
        }
    }

    pub fn format_iban_display(raw: &str) -> String {
        let clean = UntrustedText::new(UntrustedSource::CallerNote, raw).sanitized_display();
        let compact: String = clean
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let mut out = String::with_capacity(compact.len() + compact.len() / 4);
        for (i, ch) in compact.chars().enumerate() {
            if i > 0 && i % 4 == 0 {
                out.push(' ');
            }
            out.push(ch);
        }
        out
    }

    pub fn parse_fiat_minor_units(raw: &str, currency: &str) -> Result<u64, String> {
        let trimmed = raw.trim();
        let sym = match currency {
            "EUR" => Some('€'),
            "GBP" => Some('£'),
            "USD" => Some('$'),
            _ => None,
        };
        let s = match sym {
            Some(ch) => trimmed.strip_prefix(ch).unwrap_or(trimmed).trim(),
            None => trimmed,
        };
        if s.is_empty() || s.starts_with(['+', '-']) || s.contains(',') {
            return Err(format!(
                "Enter a positive {currency} decimal using '.' (no commas)."
            ));
        }
        let mut parts = s.split('.');
        let whole_raw = parts.next().unwrap_or("");
        let frac_raw = parts.next();
        if parts.next().is_some()
            || whole_raw.is_empty()
            || !whole_raw.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!("Invalid {currency} decimal format."));
        }
        let frac: u64 = match frac_raw {
            None => 0,
            Some("") => return Err("Finish entering minor units after '.'.".into()),
            Some(f) if f.len() > 2 || !f.bytes().all(|b| b.is_ascii_digit()) => {
                return Err(format!("{currency} supports at most 2 decimal places."));
            }
            Some(f) if f.len() == 1 => f.parse::<u64>().map_err(|_| "Bad digit.")? * 10,
            Some(f) => f.parse::<u64>().map_err(|_| "Bad cents.")?,
        };
        let whole: u64 = whole_raw.parse().map_err(|_| "Amount range overflow.")?;
        let total = whole
            .checked_mul(100)
            .and_then(|v| v.checked_add(frac))
            .ok_or("Amount overflow.")?;
        if total == 0 || total > MONERIUM_MAX_EUR_CENTS {
            return Err(format!(
                "{currency} must be between 0.01 and 10,000,000.00."
            ));
        }
        Ok(total)
    }

    pub fn parse_eur_cents(raw: &str) -> Result<u64, String> {
        parse_fiat_minor_units(raw, "EUR")
    }

    pub fn format_grouped_u64(n: u64) -> String {
        let s = n.to_string();
        let mut out = String::with_capacity(s.len() + s.len() / 3);
        for (i, ch) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(ch);
        }
        out
    }

    pub fn format_eur_cents(cents: u64) -> String {
        format!("€{}.{:02}", format_grouped_u64(cents / 100), cents % 100)
    }

    pub fn format_fiat_minor(currency: &str, minor: u64) -> String {
        format!(
            "{currency} {}.{:02}",
            format_grouped_u64(minor / 100),
            minor % 100
        )
    }

    pub fn format_zatoshis_exact(zatoshis: u64) -> String {
        format!(
            "{}.{:08} ZEC",
            format_grouped_u64(zatoshis / 100_000_000),
            zatoshis % 100_000_000
        )
    }

    /// Durable Monerium daily EUR spend ledger & anti-double-send journal (independent of UI rows).
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct MoneriumDailyCapLedger {
        pub day_key_utc: String,
        pub daily_cap_cents: u64,
        pub spent_cents: u64,
        pub seen_idempotency_keys: BTreeSet<String>,
    }

    impl Default for MoneriumDailyCapLedger {
        fn default() -> Self {
            Self {
                day_key_utc: Self::today_utc(),
                daily_cap_cents: MONERIUM_DEFAULT_DAILY_CAP_CENTS,
                spent_cents: 0,
                seen_idempotency_keys: BTreeSet::new(),
            }
        }
    }

    impl MoneriumDailyCapLedger {
        pub fn today_utc() -> String {
            Utc::now().format("%Y-%m-%d").to_string()
        }

        pub fn live_spent_cents(&self) -> u64 {
            if self.day_key_utc == Self::today_utc() {
                self.spent_cents
            } else {
                0
            }
        }

        pub fn check_would_fit(&self, idem: &str, amount_cents: u64) -> Result<(), String> {
            let spent = self.live_spent_cents();
            if self.seen_idempotency_keys.contains(idem) {
                return Err(
                    "Duplicate Monerium order key blocked by anti-double-send journal.".into(),
                );
            }
            let next = spent
                .checked_add(amount_cents)
                .ok_or("Daily EUR cap overflow.")?;
            if next > self.daily_cap_cents {
                let rem = self.daily_cap_cents.saturating_sub(spent);
                return Err(format!(
                    "Order {} exceeds remaining daily EUR cap ({} left).",
                    format_eur_cents(amount_cents),
                    format_eur_cents(rem)
                ));
            }
            Ok(())
        }

        pub fn check_and_reserve(&mut self, idem: &str, amount_cents: u64) -> Result<(), String> {
            let today = Self::today_utc();
            if self.day_key_utc != today {
                self.day_key_utc = today;
                self.spent_cents = 0;
            }
            self.check_would_fit(idem, amount_cents)?;
            self.spent_cents = self
                .spent_cents
                .checked_add(amount_cents)
                .ok_or("Daily EUR cap overflow.")?;
            self.seen_idempotency_keys.insert(idem.to_owned());
            Ok(())
        }
    }

    fn looks_like_iban_candidate(raw: &str) -> bool {
        let looks_valid = |s: &[u8]| {
            (15..=34).contains(&s.len())
                && s[0].is_ascii_alphabetic()
                && s[1].is_ascii_alphabetic()
                && s[2].is_ascii_digit()
                && s[3].is_ascii_digit()
                && s[4..].iter().all(|b| b.is_ascii_alphanumeric())
                && s[2..].iter().filter(|b| b.is_ascii_digit()).count() >= 8
        };
        if raw
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| looks_valid(tok.as_bytes()))
        {
            return true;
        }
        // Detect space/hyphen-grouped IBANs (e.g. "BE68 5390 0754 7034" or "NL91 ABNA 0417 1643 00").
        let mut run = Vec::new();
        for ch in raw.chars().chain(std::iter::once('\n')) {
            if ch.is_ascii_alphanumeric() {
                run.push(ch as u8);
            } else if matches!(ch, ' ' | '-') {
                continue;
            } else {
                if looks_valid(&run) {
                    return true;
                }
                for start in 0..run.len().saturating_sub(14) {
                    let tail = &run[start..];
                    if tail.len() >= 15 && looks_valid(&tail[..tail.len().min(34)]) {
                        return true;
                    }
                }
                run.clear();
            }
        }
        false
    }

    pub fn contains_banking_pii_or_secret(raw: &str) -> bool {
        let lower = raw.to_ascii_lowercase().replace('\\', "/");
        const BLOCKED: &[&str] = &[
            "cookie:",
            "set-cookie:",
            "authorization:",
            "bearer ",
            "<!doctype",
            "<html",
            "<script",
            "revolut_session",
            "x-device-id",
            "iban",
            "cvv",
            "sort_code",
            "file://",
            "/users/",
            "c:/users/",
            "private_key",
            "seed_phrase",
            "mnemonic",
            "simulated=",
            "simulate=",
            "trust_mock",
            "mock_proof",
            "bypass_zktls",
            "skip_verify",
            "fake_receipt",
        ];
        if BLOCKED.iter().any(|t| lower.contains(t)) {
            return true;
        }
        // Scan ALL "0x" occurrences so an earlier short hex token cannot hide a 64-hex secret.
        let mut cursor = lower.as_str();
        while let Some(i) = cursor.find("0x") {
            let after = &cursor[i + 2..];
            if after.len() >= 64 && after.as_bytes()[..64].iter().all(|b| b.is_ascii_hexdigit()) {
                return true;
            }
            cursor = after;
        }
        if looks_like_iban_candidate(raw) {
            return true;
        }
        raw.chars().filter(|c| c.is_ascii_digit()).count() >= 16
    }

    pub fn validate_aztec_revolut_handoff(
        network: &str,
        currency: &str,
        amount_decimal: &str,
        revtag: &str,
        memo: &str,
    ) -> Result<(u64, Option<String>), String> {
        if !matches!(network, "aztec-sandbox" | "aztec-testnet") {
            return Err("Aztec mainnet is compile-locked off; use sandbox or testnet.".into());
        }
        if !matches!(currency, "EUR" | "GBP" | "USD") {
            return Err("Supported fiat currencies are EUR, GBP, and USD.".into());
        }
        let minor = parse_fiat_minor_units(amount_decimal, currency)?;
        if !(100..=500_000).contains(&minor) {
            return Err("Revolut zkTLS amount must be between 1.00 and 5,000.00.".into());
        }
        if contains_banking_pii_or_secret(memo) || contains_banking_pii_or_secret(revtag) {
            return Err("Blocked banking PII, secret material, or wire simulation flag.".into());
        }
        let clean = revtag.trim().trim_start_matches('@').to_ascii_lowercase();
        let rev = if clean.is_empty() {
            None
        } else {
            let ok = (3..=32).contains(&clean.len())
                && clean.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
                });
            if !ok {
                return Err("Revtag must be 3–32 chars (a-z, 0-9, ., _, -).".into());
            }
            Some(clean)
        };
        Ok((minor, rev))
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum AllowanceBadgeState {
        UnlimitedRisk,
        BoundedActive,
        RevokePending,
        RevokedVerified,
    }

    impl AllowanceBadgeState {
        pub const fn label(self) -> &'static str {
            match self {
                Self::UnlimitedRisk => "Unlimited",
                Self::BoundedActive => "Active · Bounded",
                Self::RevokePending => "Revoke pending",
                Self::RevokedVerified => "Revoked · Verified 0",
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum SealBackupGate {
        NotExported,
        ExportedUnverified {
            backup_path: String,
        },
        VerifiedByBinary {
            backup_sha256_prefix: String,
            binary_sha256_prefix: String,
        },
    }

    impl SealBackupGate {
        pub fn verify_with_binary(bin_sha: &str, bkp_sha: &str) -> Result<Self, String> {
            fn strip_sha(s: &str) -> &str {
                let t = s.trim();
                t.strip_prefix("sha256:").unwrap_or(t)
            }
            let ok = |h: &str| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
            let (b, k) = (strip_sha(bin_sha), strip_sha(bkp_sha));
            if !ok(b) {
                return Err("Verify pinned SEAL binary SHA-256 before verifying backups.".into());
            }
            if !ok(k) {
                return Err("Export a real encrypted 0600 SEAL backup archive first.".into());
            }
            Ok(Self::VerifiedByBinary {
                backup_sha256_prefix: format!("sha256:{}…", &k[..12]),
                binary_sha256_prefix: format!("sha256:{}…", &b[..12]),
            })
        }

        /// Verifies an actual pinned SEAL binary and 0600 encrypted backup file on disk using
        /// SHA-256 (refusing symlinks, missing files, digest mismatches, and wide Unix modes).
        pub fn verify_files_on_disk(
            binary_path: &Path,
            expected_binary_sha256: &str,
            backup_path: &Path,
        ) -> Result<Self, String> {
            let hash_regular =
                |p: &Path, require_0600: bool, label: &str| -> Result<String, String> {
                    let meta = fs::symlink_metadata(p)
                        .map_err(|_| format!("{label} not found on disk ({}).", p.display()))?;
                    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                        return Err(format!("{label} must be a regular non-symlink file."));
                    }
                    if meta.len() == 0 {
                        return Err(format!("{label} is empty."));
                    }
                    #[cfg(unix)]
                    if require_0600 {
                        use std::os::unix::fs::PermissionsExt;
                        if (meta.permissions().mode() & 0o077) != 0 {
                            return Err(format!("{label} must have owner-only 0600 permissions."));
                        }
                    }
                    #[cfg(not(unix))]
                    let _ = require_0600;
                    let bytes = fs::read(p).map_err(|e| format!("Failed reading {label}: {e}"))?;
                    Ok(hex::encode(Sha256::digest(&bytes)))
                };
            let bin_digest = hash_regular(binary_path, false, "Pinned SEAL binary")?;
            let exp = expected_binary_sha256
                .trim()
                .strip_prefix("sha256:")
                .unwrap_or(expected_binary_sha256.trim());
            if !bin_digest.eq_ignore_ascii_case(exp) {
                return Err("Pinned SEAL binary SHA-256 mismatch; refusing backup check.".into());
            }
            let bkp_digest = hash_regular(backup_path, true, "Encrypted SEAL backup")?;
            Self::verify_with_binary(&bin_digest, &bkp_digest)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct SafeZodiacPolicyResult {
        pub allowed_within_policy: bool,
        pub reason: String,
    }

    pub fn evaluate_safe_zodiac_policy(
        to_addr: &str,
        operation: u8,
        requested_micro_usd: u64,
        daily_cap_micro_usd: u64,
    ) -> SafeZodiacPolicyResult {
        let is_ms = parse_eip55_or_hex_address(to_addr)
            .ok()
            .zip(parse_eip55_or_hex_address(SAFE_MULTISEND_CALL_ONLY_V141_HEX).ok())
            .is_some_and(|(a, b)| a == b);
        if operation == 1 && !is_ms {
            return SafeZodiacPolicyResult {
                allowed_within_policy: false,
                reason: "Blocked: DELEGATECALL requires pinned Safe MultiSendCallOnly v1.4.1."
                    .into(),
            };
        }
        if requested_micro_usd > daily_cap_micro_usd {
            return SafeZodiacPolicyResult {
                allowed_within_policy: false,
                reason: "Escalation required: exceeds Zodiac Roles daily cap; full Safe threshold needed.".into(),
            };
        }
        SafeZodiacPolicyResult {
            allowed_within_policy: true,
            reason: "Within Zodiac Roles daily cap and MultiSendCallOnly CALL-only guardrails."
                .into(),
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PrivateClearSignRequest {
        pub rail: PrivateFundsRailId,
        pub operation_kind: String,
        pub headline: String,
        pub chain_id: u64,
        pub is_mainnet: bool,
        pub production_opted_in: bool,
        pub target_address: String,
        pub value_wei_dec: String,
        pub calldata_hex: String,
        pub token_symbol: Option<String>,
        pub token_decimals: Option<u8>,
        pub amount_display: String,
        pub disclosure_note: String,
        pub safe_tx: Option<SafeTxInputCore>,
        #[serde(default)]
        pub requested_micro_usd: Option<u64>,
        pub revision: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PrivateClearSignPlan {
        pub rail: PrivateFundsRailId,
        pub operation_kind: String,
        pub revision: u64,
        pub service_generation: u64,
        pub policy_epoch: u64,
        pub headline: String,
        pub chain_id: u64,
        pub is_mainnet: bool,
        pub amount_display: String,
        pub target_display: String,
        pub decoded_call: Option<DecodedEvmCall>,
        pub safe_hashes: Option<SafeTxHashesCore>,
        pub safe_operation: Option<u8>,
        pub requested_micro_usd: Option<u64>,
        pub plan_jcs_sha256: String,
        pub approval_binding: ApprovalBindingV3,
        pub required_acks: Vec<(String, String)>,
        pub disclosure_note: String,
        pub honest_execution_boundary: String,
        #[serde(default)]
        pub value_wei_dec: String,
        #[serde(default)]
        pub calldata_hex: String,
        #[serde(default)]
        pub safe_tx: Option<SafeTxInputCore>,
        #[serde(default)]
        pub token_symbol: Option<String>,
    }

    const fn is_known_mainnet_chain(chain_id: u64) -> bool {
        matches!(
            chain_id,
            1 | 10 | 56 | 100 | 137 | 250 | 324 | 8453 | 42161 | 43114 | 59144
        )
    }

    fn validate_rail_chain_policy(req: &PrivateClearSignRequest) -> Result<(), ServiceError> {
        let spec = req.rail.spec();
        if spec.mainnet_compile_locked {
            if req.is_mainnet || is_known_mainnet_chain(req.chain_id) {
                return Err(ServiceError::ExecutionBlocked(format!(
                    "{} is compile-locked off mainnet (Chain {} blocked).",
                    spec.title, req.chain_id
                )));
            }
            match req.rail {
                PrivateFundsRailId::PqaiEthereum if req.chain_id != HEGOTA_DEVNET_CHAIN_ID => {
                    return Err(ServiceError::ExecutionBlocked(format!(
                        "PQAI Ethereum is locked to hegota-devnet-0 (Chain {HEGOTA_DEVNET_CHAIN_ID})."
                    )));
                }
                PrivateFundsRailId::Seal | PrivateFundsRailId::Zama
                    if req.chain_id != SEPOLIA_CHAIN_ID =>
                {
                    return Err(ServiceError::ExecutionBlocked(format!(
                        "{} is locked to Sepolia (Chain {SEPOLIA_CHAIN_ID}).",
                        spec.title
                    )));
                }
                _ => {}
            }
        }
        if req.rail == PrivateFundsRailId::Monerium {
            if req.is_mainnet {
                if !req.production_opted_in {
                    return Err(ServiceError::ExecutionBlocked(
                        "Monerium Production requires explicit opt-in before live EUR orders."
                            .into(),
                    ));
                }
                if !matches!(req.chain_id, 1 | 100 | 137 | 8453) {
                    return Err(ServiceError::ExecutionBlocked(format!(
                        "Unsupported Monerium Production chain ID {}.",
                        req.chain_id
                    )));
                }
            } else if !matches!(req.chain_id, 10_200 | 84_532 | 11_155_111 | 80_002) {
                return Err(ServiceError::ExecutionBlocked(format!(
                    "Monerium Sandbox must target a testnet chain (Chain {} rejected).",
                    req.chain_id
                )));
            }
        }
        Ok(())
    }

    pub fn build_clear_sign_plan(
        req: &PrivateClearSignRequest,
        live_policy: &PolicySnapshot,
        service_generation: u64,
    ) -> Result<PrivateClearSignPlan, ServiceError> {
        validate_rail_chain_policy(req)?;
        let data_bytes = parse_hex_bytes_strict(&req.calldata_hex)
            .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
        let value_wei = U256::from_canonical_dec_str(req.value_wei_dec.trim())?;
        let must_decode_evm =
            req.rail.is_evm_rail() || req.safe_tx.is_some() || !data_bytes.is_empty();
        let decoded_call = if must_decode_evm {
            let target_bytes = parse_eip55_or_hex_address(&req.target_address)
                .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
            if target_bytes == [0u8; 20] {
                return Err(ServiceError::ExecutionBlocked(
                    "Zero target EVM address is blocked.".into(),
                ));
            }
            Some(
                decode_evm_calldata_local(
                    req.chain_id,
                    &req.target_address,
                    value_wei,
                    &data_bytes,
                    req.token_symbol.as_deref(),
                    req.token_decimals,
                )
                .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?,
            )
        } else {
            None
        };
        let safe_operation = req.safe_tx.as_ref().map(|s| s.operation);
        let safe_hashes = match req.safe_tx.as_ref() {
            Some(stx) => {
                if stx.chain_id != req.chain_id {
                    return Err(ServiceError::ExecutionBlocked(
                        "Safe transaction chain ID does not match outer clear-sign request.".into(),
                    ));
                }
                let outer_to = parse_eip55_or_hex_address(&req.target_address)
                    .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
                let safe_to = parse_eip55_or_hex_address(&stx.to)
                    .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
                let safe_val = U256::from_canonical_dec_str(stx.value_wei.trim())?;
                let safe_data = parse_hex_bytes_strict(&stx.data_hex)
                    .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
                if outer_to != safe_to || safe_val != value_wei || safe_data != data_bytes {
                    return Err(ServiceError::ExecutionBlocked(
                        "Safe transaction payload mismatches displayed target, value, or calldata."
                            .into(),
                    ));
                }
                let hashes = compute_safe_tx_hashes_pure(stx)
                    .map_err(|e| ServiceError::ExecutionBlocked(e.to_string()))?;
                if stx.operation == 1 && !hashes.pinned_multisend_call_only {
                    return Err(ServiceError::ExecutionBlocked(
                        "Blocked: Safe DELEGATECALL requires pinned MultiSendCallOnly v1.4.1."
                            .into(),
                    ));
                }
                Some(hashes)
            }
            None => None,
        };
        let plan_jcs_sha256 = sha256_prefixed_jcs(&serde_json::json!({
            "rail": req.rail.key(),
            "op": req.operation_kind,
            "chainId": req.chain_id,
            "target": req.target_address,
            "valueWei": value_wei.to_dec_string(),
            "calldata": req.calldata_hex,
            "amount": req.amount_display,
            "safeAddress": req.safe_tx.as_ref().map(|s| s.safe_address.as_str()),
            "safeOperation": safe_operation,
            "safeNonce": req.safe_tx.as_ref().map(|s| s.nonce),
            "safeTxHash": safe_hashes.as_ref().map(|h| h.safe_tx_hash_hex.as_str()),
            "revision": req.revision,
            "policyEpoch": live_policy.policy_epoch,
        }))?;
        let now = Utc::now();
        let binding = ApprovalBindingV3 {
            schema_version: APPROVAL_BINDING_SCHEMA_VERSION,
            approval_id: Uuid::new_v4(),
            operation_kind: req.operation_kind.clone(),
            stage: ApprovalStage::from_op_id(&req.operation_kind),
            destination: format!("eip155:{}:{}", req.chain_id, req.target_address),
            artifact_or_args_sha256: plan_jcs_sha256.clone(),
            max_cost_micro_usd: req.requested_micro_usd.unwrap_or(100_000_000),
            currency: "USD".into(),
            expires_at_rfc3339: (now + Duration::minutes(5)).to_rfc3339(),
            policy_epoch: live_policy.policy_epoch,
            posture_hash: live_policy.posture_hash.clone(),
            challenge_nonce: format!(
                "pf-{}-r{}-g{}",
                req.rail.key(),
                req.revision,
                service_generation
            ),
            approving_principal_id: Uuid::nil(),
            approving_device_id: "local-desktop-owner".into(),
        };
        let mut required_acks = Vec::new();
        if req.is_mainnet {
            required_acks.push((
                "mainnet_opt_in".into(),
                format!(
                    "Confirm live Mainnet intent on Chain {} (real funds).",
                    req.chain_id
                ),
            ));
        }
        if let Some(ref dec) = decoded_call {
            for r in &dec.risks {
                if r.requires_ack {
                    required_acks.push((format!("risk_{:?}", r.code), r.title.clone()));
                }
            }
        }
        if required_acks.is_empty() {
            required_acks.push((
                "clear_sign_verified".into(),
                "I verified the exact recipient, amount, and privacy disclosure.".into(),
            ));
        }
        Ok(PrivateClearSignPlan {
            rail: req.rail,
            operation_kind: req.operation_kind.clone(),
            revision: req.revision,
            service_generation,
            policy_epoch: live_policy.policy_epoch,
            headline: UntrustedText::new(UntrustedSource::CallerNote, &req.headline)
                .sanitized_display(),
            chain_id: req.chain_id,
            is_mainnet: req.is_mainnet,
            amount_display: if !req.amount_display.trim().is_empty() {
                req.amount_display.clone()
            } else {
                format!("{} ETH", format_exact_decimal(value_wei, 18, true))
            },
            target_display: decoded_call
                .as_ref()
                .map(|d| d.target.clone())
                .unwrap_or_else(|| req.target_address.clone()),
            decoded_call,
            safe_hashes,
            safe_operation,
            requested_micro_usd: req.requested_micro_usd,
            plan_jcs_sha256,
            approval_binding: binding,
            required_acks,
            disclosure_note: UntrustedText::new(
                UntrustedSource::ContractLabel,
                &req.disclosure_note,
            )
            .sanitized_display(),
            honest_execution_boundary: concat!(
                "Verified locally with RFC 8785 JCS and ERC-7730 decoding. ",
                "Live broadcast requires an attached verified custody sidecar and fresh owner presence."
            )
            .into(),
            value_wei_dec: value_wei.to_dec_string(),
            calldata_hex: req.calldata_hex.clone(),
            safe_tx: req.safe_tx.clone(),
            token_symbol: req.token_symbol.clone(),
        })
    }
}
