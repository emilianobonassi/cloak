//! Wallet proposal admission, mutation, exact-effect `ApprovalBindingV3` review,
//! 7-step durable dispatch protocol, hold accounting, and crash reconciliation.

use chrono::{Duration, Utc};
use cloak_core::approval_contract::{
    APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage, ExecutionRevalidationInput,
    verify_approval_binding_for_execution,
};
use std::collections::BTreeSet;
use uuid::Uuid;
use wallet_clear_sign_core::{
    AssetAmount, CallerStatusProjection, DecisionKind, DecisionRequest, ExecutionMode, HoldKind,
    InboxProposalRef, OperationSnapshot, OwnerChoice, OwnerReviewProjection, Position,
    PositionHold, RecoveryAction, RedactionClass, ReviewPlanV1, ReviewSemantics,
    decision_signing_payload, diff_review_plans, project_for_accessibility, project_for_caller,
    project_for_inbox, project_for_owner, types::UNCERTAIN_DISPATCH_MESSAGE,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use wallet_clear_sign_core::{TxObservation, TxStatus, U256};

#[cfg(any(test, feature = "fixture-pilot"))]
use crate::domains::types::LifecycleEvent;
use crate::domains::types::{
    DispatchFaultInjector, HostInterruptionPoint, PresenceEvidence, ServiceError, ServiceEvent,
    ServiceEventKind,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use crate::fake_worker::WorkerError;
use crate::ledger::{AttemptRecord, AuthorizeAttemptCommit, IdempotencyLookup, ProposalRecord};
use crate::service::{DesktopService, ServiceInner, broadcast_event, build_policy_snapshot};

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
        let (rec, live_policy, meta_snap, positions_snap) = {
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
            (rec, policy, g.meta.clone(), positions)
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
        if !presence.verified || presence.auth_generation != meta_snap.service_generation {
            let mut g = self.inner.lock().expect("service lock");
            let _ = g.ledger.record_audit(
                &rec.proposal_id,
                rec.revision,
                "stale_or_failed_presence",
                "Owner presence did not match active generation or was cancelled.",
            );
            return Err(ServiceError::PresenceFailed(
                presence
                    .reason
                    .clone()
                    .unwrap_or_else(|| "stale or denied presence".into()),
            ));
        }
        if faults.host_interrupt == Some(HostInterruptionPoint::BeforeHostDecisionCommit) {
            return Err(ServiceError::InjectedHostInterruption(
                HostInterruptionPoint::BeforeHostDecisionCommit,
            ));
        }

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

    #[cfg(any(test, feature = "fixture-pilot"))]
    fn execute_attempt_from_authorized(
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

    #[cfg(not(any(test, feature = "fixture-pilot")))]
    fn execute_attempt_from_authorized(
        &self,
        _attempt_id: &str,
        _faults: &DispatchFaultInjector,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        Err(ServiceError::ExecutionBlocked(
            "Production custody sidecar is not attached.".into(),
        ))
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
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
                "confirmed" | "reverted_with_fees" | "cancelled_before_dispatch"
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
    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fn check_attempt_status(
        &self,
        attempt_id: &str,
    ) -> Result<OwnerReviewProjection, ServiceError> {
        let (obs_opt, proposal_id) = {
            let mut g = self.inner.lock().expect("service lock");
            let att = g
                .ledger
                .get_attempt(attempt_id)?
                .ok_or_else(|| ServiceError::NotFound(attempt_id.to_owned()))?;
            let inst = g.meta.chain_instance_gen.clone();
            let obs = match g.worker.as_mut() {
                Some(worker) => worker
                    .observe_attempt(attempt_id, &inst)
                    .map_err(|e| ServiceError::Worker(e.to_string()))?,
                None => None,
            };
            (obs, att.proposal_id)
        };
        if let Some((obs, inst)) = obs_opt {
            self.apply_observations_and_reconcile(attempt_id, obs, Some(inst))
        } else {
            self.open_owner_review(&proposal_id)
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

#[cfg(any(test, feature = "fixture-pilot"))]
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

#[cfg(any(test, feature = "fixture-pilot"))]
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
        "reverted_with_fees" => vec![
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
        "confirmed" => "Simulated test transfer confirmed.".into(),
        "reverted_with_fees" => "Reverted on chain; network fee was charged.".into(),
        "reorged_missing" => {
            "Previously confirmed receipt disappeared after a reorg. Check status before trying again."
                .into()
        }
        "outcome_unknown" => UNCERTAIN_DISPATCH_MESSAGE.into(),
        "submitted" => "Submitted; awaiting confirmation.".into(),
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
