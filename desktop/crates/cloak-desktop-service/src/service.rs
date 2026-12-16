//! Shared UI-agnostic Rust application service implementing §2–§7 of the GPUI Kit refactor spec.

use chrono::{Duration, Utc};
use cloak_core::agent_home::{CapabilityScope, PolicyDimensions, PolicySnapshot};
use cloak_core::ai_profile::AiProfileCategory;
use cloak_core::approval_contract::{
    APPROVAL_BINDING_SCHEMA_VERSION, ApprovalBindingV3, ApprovalStage, ExecutionRevalidationInput,
    verify_approval_binding_for_execution,
};
use cloak_core::memory_governor::{LeasePriority, MemoryGovernor, Preemptibility, WorkLeaseKind};
use cloak_core::security_profile::SecurityProfile;
use cloak_preferences::{
    OnefoldImportPreview, PendingSharePlan, PreferenceItem, PreferenceScope, PreferenceSource,
    PreferencesDocument, PreferencesError, PreferencesPreview, RemovePlanPreview, RemoveResult,
    ResolveRequest, ResolvedPreferences, ShareApplyResult, ShareCheckReport, SharePlanPreview,
    ShareTargetApp, accept_onefold_import, apply_remove_plan, apply_share_plan,
    check_shared_targets, inspect_onefold_folder_readonly, plan_remove_targets, plan_share_to_apps,
    preview_preferences, resolve_preferences,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use thiserror::Error;
use uuid::Uuid;
use wallet_clear_sign_core::{
    AssetAmount, CallerStatusProjection, DecisionKind, DecisionRequest, ExecutionMode, HoldKind,
    InboxProposalRef, OperationSnapshot, OwnerChoice, OwnerReviewProjection, Position,
    PositionHold, RecoveryAction, RedactedEventSummary, RedactionClass, ReviewPlanV1,
    ReviewSemantics, decision_signing_payload, diff_review_plans, project_for_accessibility,
    project_for_caller, project_for_inbox, project_for_owner, sha256_prefixed_jcs,
    types::UNCERTAIN_DISPATCH_MESSAGE,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use wallet_clear_sign_core::{TxObservation, TxStatus, U256};

#[cfg(any(test, feature = "fixture-pilot"))]
use crate::fake_worker::{
    FakeCustodyWorker, WorkerDispatchBehavior, WorkerError, WorkerPrepBehavior,
};
use crate::host_readonly::{
    DeepLinkAction, HostReadOnlyError, OAuthCallbackParams, ReadOnlyHostSnapshot, TrayMenuAction,
    TrayStatusProjection, evaluate_update_channel, inspect_readonly_host_dir,
    parse_deep_link_with_oauth_params,
};
use crate::ledger::{
    AttemptRecord, AuthorizeAttemptCommit, HostLedger, IdempotencyLookup, LedgerError,
    ProposalRecord, ServiceMeta,
};
#[cfg(any(test, feature = "fixture-pilot"))]
use crate::preferences::seed_juniper_pottery_preferences;
use crate::preferences::{
    JUNIPER_REVOKED_NOTICE, JuniperAgentRun, JuniperProjectFixture, apply_juniper_run_patch,
    execute_juniper_pottery_check,
};

pub const DEFAULT_EVENT_QUEUE_CAPACITY: usize = 64;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("ledger error: {0}")]
    Ledger(#[from] LedgerError),
    #[error("canonicalization error: {0}")]
    Jcs(#[from] wallet_clear_sign_core::JcsError),
    #[error("invalid amount: {0}")]
    Amount(#[from] wallet_clear_sign_core::DecimalParseError),
    #[error("position error: {0}")]
    Position(#[from] wallet_clear_sign_core::types::PositionError),
    #[error("proposal not found: {0}")]
    NotFound(String),
    #[error("idempotency key conflict against existing proposal {0}")]
    IdempotencyConflict(String),
    #[error("wallet surface is locked ({0}); re-authenticate to continue")]
    Locked(String),
    #[error(
        "stale revision or generation (expected rev {expected_rev}, got {got_rev}; expected gen {expected_gen}, got {got_gen})"
    )]
    StaleRevisionOrGeneration {
        expected_rev: u64,
        got_rev: u64,
        expected_gen: u64,
        got_gen: u64,
    },
    #[error("plan digest mismatch; review changed before decision")]
    PlanDigestMismatch,
    #[error("one-time review challenge mismatch")]
    ChallengeMismatch,
    #[error("grant was revoked before execution")]
    GrantRevoked,
    #[error("decision already recorded for this proposal")]
    DecisionAlreadyRecorded,
    #[error("missing required risk acknowledgments: {0:?}")]
    MissingRiskAcknowledgments(Vec<String>),
    #[error("owner presence verification failed or was cancelled: {0}")]
    PresenceFailed(String),
    #[error("operation cannot execute: {0}")]
    ExecutionBlocked(String),
    #[error("approval binding revalidation failed: {0}")]
    ApprovalRevalidation(String),
    #[error("insufficient spendable balance for {asset_id}")]
    InsufficientBalance { asset_id: String },
    #[error("interrupted at host stage {0:?}")]
    InjectedHostInterruption(HostInterruptionPoint),
    #[error("worker unavailable or failed: {0}")]
    Worker(String),
    #[error("fixture pilot is disabled in this build")]
    FixtureDisabled,
    #[error("memory governor denied prover lease: {0}")]
    ProverBusy(String),
    #[error("caller disconnected before dispatch claim; request cancelled cleanly")]
    CallerDisconnectedBeforeDispatch,
    #[error("preferences error: {0}")]
    Preferences(#[from] PreferencesError),
    #[error("host read-only error: {0}")]
    HostReadOnly(#[from] HostReadOnlyError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostInterruptionPoint {
    BeforeHostDecisionCommit,
    AfterHostDecisionCommitBeforeWorkerPrep,
    AfterWorkerPrepBeforeHostRecord,
    BeforeDispatchClaimCommit,
    AfterDispatchClaimBeforeWorkerSend,
}

#[derive(Debug, Clone, Default)]
pub struct DispatchFaultInjector {
    pub host_interrupt: Option<HostInterruptionPoint>,
    #[cfg(any(test, feature = "fixture-pilot"))]
    pub worker_prep: WorkerPrepBehavior,
    #[cfg(any(test, feature = "fixture-pilot"))]
    pub worker_dispatch: WorkerDispatchBehavior,
    pub disconnect_rpc_before_claim: bool,
    pub disconnect_rpc_after_claim: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceEvidence {
    pub owner_principal_id: Uuid,
    pub device_id: String,
    pub auth_generation: u64,
    pub verified: bool,
    pub reason: Option<String>,
}

impl PresenceEvidence {
    pub fn simulated_verified(auth_generation: u64) -> Self {
        Self {
            owner_principal_id: Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0001),
            device_id: "fixture-owner-presence".into(),
            auth_generation,
            verified: true,
            reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleEvent {
    SystemSleep,
    ScreenSleep,
    SessionLock,
    UserSwitch,
    EmergencyLockdown,
    OfflineEnforced(bool),
    SecurityProfileChanged(SecurityProfile),
    DoorPaused(bool),
    LeavePrivateFunds,
    RailChanged {
        new_rail: String,
    },
    WindowHidden,
    WindowMinimized,
    WindowClosed,
    ForegroundLossForOsAuth,
    OsAuthCompleted {
        auth_generation: u64,
        succeeded: bool,
    },
    UnlockWithFreshPresence,
    RpcCallerDisconnected {
        proposal_id: String,
    },
    RevokeGrant {
        grant_id: String,
    },
    ForkReset {
        new_instance_gen: String,
    },
    TorAvailabilityChanged(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeardownAck {
    pub hard_locked: bool,
    pub clipboard_cleared: bool,
    pub service_generation: u64,
    pub policy_epoch: u64,
    pub cancelled_unclaimed_proposals: Vec<String>,
    pub preserved_claimed_attempts: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: u64,
    pub role: String,
    pub content: String,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatReplayState {
    pub messages: Vec<ChatMessage>,
    pub total_chunks_emitted: u64,
    pub streaming_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSnapshot {
    pub cursor_seq: u64,
    pub service_generation: u64,
    pub policy_epoch: u64,
    pub accounting_revision: u64,
    pub security_profile: SecurityProfile,
    pub apps_paused: bool,
    pub offline_session_enforced: bool,
    pub tor_available: bool,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub os_auth_in_progress: bool,
    pub clipboard_has_owned_secret: bool,
    pub inbox: Vec<InboxProposalRef>,
    pub positions: Vec<Position>,
    pub recent_audit: Vec<RedactedEventSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ServiceEventKind {
    InboxUpdated {
        item: InboxProposalRef,
    },
    ProposalMutated {
        proposal_id: String,
        new_revision: u64,
        announcement: String,
    },
    OperationUpdated {
        proposal_id: String,
        attempt_id: String,
        stage: String,
        announcement: String,
    },
    LifecycleChanged {
        locked: bool,
        reason: Option<String>,
        os_auth_in_progress: bool,
    },
    ProgressCoalesced {
        proposal_id: String,
        percent: u8,
        generation: u64,
    },
    SnapshotResync {
        snapshot: Box<ServiceSnapshot>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceEvent {
    pub seq: u64,
    pub service_generation: u64,
    pub kind: ServiceEventKind,
}

/// Bounded cursor-ordered event subscriber with separate coalesced progress & resnapshot fallback.
#[derive(Debug)]
pub struct EventSubscriber {
    capacity: usize,
    queue: VecDeque<ServiceEvent>,
    coalesced_progress: Option<ServiceEvent>,
    overflowed: bool,
    last_delivered_seq: u64,
}

impl EventSubscriber {
    fn new(capacity: usize, initial_cursor: u64) -> Self {
        Self {
            capacity: capacity.max(2),
            queue: VecDeque::new(),
            coalesced_progress: None,
            overflowed: false,
            last_delivered_seq: initial_cursor,
        }
    }

    fn push_event(&mut self, event: ServiceEvent) {
        if matches!(event.kind, ServiceEventKind::ProgressCoalesced { .. }) {
            // High-rate progress coalesces independently and never crowds out durable transitions.
            self.coalesced_progress = Some(event);
            return;
        }
        if self.queue.len() >= self.capacity {
            self.queue.clear();
            self.overflowed = true;
            return;
        }
        self.queue.push_back(event);
    }

    pub fn needs_resync(&self) -> bool {
        self.overflowed
    }

    pub fn drain(&mut self, snapshot_fn: impl FnOnce() -> ServiceSnapshot) -> Vec<ServiceEvent> {
        if self.overflowed {
            self.overflowed = false;
            self.queue.clear();
            self.coalesced_progress = None;
            let snap = snapshot_fn();
            let seq = snap.cursor_seq;
            let sgen = snap.service_generation;
            self.last_delivered_seq = seq;
            return vec![ServiceEvent {
                seq,
                service_generation: sgen,
                kind: ServiceEventKind::SnapshotResync {
                    snapshot: Box::new(snap),
                },
            }];
        }
        let mut out: Vec<ServiceEvent> = self.queue.drain(..).collect();
        if let Some(prog) = self.coalesced_progress.take() {
            out.push(prog);
        }
        if let Some(last) = out.last() {
            self.last_delivered_seq = self.last_delivered_seq.max(last.seq);
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProverLeaseHandle {
    pub lease_id: u64,
    pub job_id: String,
    pub stop_pending: bool,
}

struct ServiceInner {
    ledger: HostLedger,
    #[cfg(any(test, feature = "fixture-pilot"))]
    worker: FakeCustodyWorker,
    meta: ServiceMeta,
    os_auth_in_progress: bool,
    active_prover: Option<ProverLeaseHandle>,
    governor: MemoryGovernor,
    subscribers: Vec<Arc<Mutex<EventSubscriber>>>,
    chat: ChatReplayState,
    chat_stream_cursor: usize,
    db_path: PathBuf,
    preferences: PreferencesDocument,
    juniper_project: JuniperProjectFixture,
    last_juniper_run: Option<JuniperAgentRun>,
    pending_share_plan: Option<PendingSharePlan>,
    disposable_apps_home: PathBuf,
    cloak_onefold_data_dir: PathBuf,
    readonly_host_dir: Option<PathBuf>,
    readonly_host_snapshot: ReadOnlyHostSnapshot,
    pending_oauth_callbacks: BTreeMap<String, OAuthCallbackParams>,
}

/// Shared UI-agnostic desktop application service.
#[derive(Clone)]
pub struct DesktopService {
    inner: Arc<Mutex<ServiceInner>>,
    /// Serializes invalidation/teardown/disconnect against the Step 5 dispatch claim.
    dispatch_invalidation_gate: Arc<Mutex<()>>,
}

pub const STREAM_CHUNKS: &[&str] = &[
    "Checking local workspace status and verifying offline fixture integrity... ",
    "Wallet review plans freeze exact unsigned 256-bit quantities before display. ",
    "Canonical RFC 8785 JCS binds every recipient, asset ID, fee ceiling, and signer route. ",
    "When a proposal changes mid-review, prior acknowledgments clear automatically. ",
    "Host commits use a single SQLite WAL transaction while custody stays isolated by attempt ID. ",
    "Meanwhile, this chat continues streaming smoothly without blocking wallet interactions.\n",
];

impl DesktopService {
    /// Opens the isolated fixture pilot service (only compiled with `test` or `fixture-pilot`).
    #[cfg(any(test, feature = "fixture-pilot"))]
    pub fn open_fixture_pilot(dir: &Path) -> Result<Self, ServiceError> {
        let db_path = dir.join("host_ledger.sqlite");
        let worker_path = dir.join("fake_custody_worker.sqlite");
        let is_fresh = !db_path.exists();
        let ledger = HostLedger::open(&db_path)?;
        let worker = FakeCustodyWorker::open(&worker_path)
            .map_err(|e| ServiceError::Worker(e.to_string()))?;
        let meta = ledger.load_meta()?;
        let preferences = match ledger.load_preferences()? {
            Some(saved) => saved,
            None => {
                let seeded = seed_juniper_pottery_preferences();
                ledger.save_preferences(&seeded)?;
                seeded
            }
        };
        let disposable_apps_home = dir.join("disposable_apps_home");
        let cloak_onefold_data_dir = dir.join("cloak_onefold_data");
        let readonly_host_snapshot = inspect_readonly_host_dir(None);
        let governor = MemoryGovernor::default();
        governor.set_memory_budget(8 * 1024 * 1024 * 1024, 0, 0, 0);

        let mut initial_messages = Vec::with_capacity(64);
        for i in 0..48u64 {
            initial_messages.push(ChatMessage {
                id: i * 2 + 1,
                role: "user".into(),
                content: format!(
                    "Fixture history turn #{}: summarize local policy boundary and check receipt #{}.",
                    i + 1,
                    1000 + i
                ),
                streaming: false,
            });
            initial_messages.push(ChatMessage {
                id: i * 2 + 2,
                role: "assistant".into(),
                content: format!(
                    "Local reply #{}: Offline fixture mode active. All routing remains local with zero external calls.",
                    i + 1
                ),
                streaming: false,
            });
        }
        initial_messages.push(ChatMessage {
            id: 200,
            role: "assistant".into(),
            content: "Live replay stream initialized. ".into(),
            streaming: true,
        });

        let inner = ServiceInner {
            ledger,
            worker,
            meta,
            os_auth_in_progress: false,
            active_prover: None,
            governor,
            subscribers: Vec::new(),
            chat: ChatReplayState {
                messages: initial_messages,
                total_chunks_emitted: 0,
                streaming_active: true,
            },
            chat_stream_cursor: 0,
            db_path,
            preferences,
            juniper_project: JuniperProjectFixture::default(),
            last_juniper_run: None,
            pending_share_plan: None,
            disposable_apps_home,
            cloak_onefold_data_dir,
            readonly_host_dir: None,
            readonly_host_snapshot,
            pending_oauth_callbacks: BTreeMap::new(),
        };
        let svc = Self {
            inner: Arc::new(Mutex::new(inner)),
            dispatch_invalidation_gate: Arc::new(Mutex::new(())),
        };
        if is_fresh {
            svc.seed_pilot_fixtures()?;
        } else {
            svc.reconcile_on_startup()?;
        }
        Ok(svc)
    }

    #[cfg(not(any(test, feature = "fixture-pilot")))]
    pub fn open_fixture_pilot(_dir: &Path) -> Result<Self, ServiceError> {
        Err(ServiceError::FixtureDisabled)
    }

    #[cfg(any(test, feature = "fixture-pilot"))]
    fn seed_pilot_fixtures(&self) -> Result<(), ServiceError> {
        use wallet_clear_sign_core::fixtures;

        let p1 = fixtures::fixture_p1_rev7();
        let (p2, p2_op) = fixtures::fixture_p2_private_two_tx();
        let p3 = fixtures::fixture_p3_simulated_confirm();
        let p4 = fixtures::fixture_p4_safe_v141_batch();
        let positions = fixtures::fixture_initial_positions();

        let mut g = self.inner.lock().expect("service lock");
        g.ledger.save_positions(&positions)?;
        drop(g);

        let _ = self.admit_proposal("agent.pilot.fixture-1", "idem-p1-r7", p1, "req-p1")?;
        let _ = self.admit_proposal("owner.local.desktop", "idem-p2-r1", p2, "req-p2")?;
        let _ = self.admit_proposal("agent.pilot.fixture-2", "idem-p3-r1", p3, "req-p3")?;
        let _ = self.admit_proposal("agent.pilot.safe-1", "idem-p4-r1", p4, "req-p4")?;

        // Persist fixture p2's pre-existing two-tx partial outcome so UI displays it immediately.
        let mut g = self.inner.lock().expect("service lock");
        let now = Utc::now().to_rfc3339();
        let p2_attempt = AttemptRecord {
            attempt_id: p2_op
                .attempt_id
                .clone()
                .unwrap_or_else(|| "att-fixture-p2-001".into()),
            proposal_id: "p2".into(),
            revision: 1,
            attempt_index: 1,
            stage: "outcome_unknown".into(),
            worker_session_gen: g.meta.service_generation,
            worker_opaque_ref: Some("fixture-zcash-ref-p2".into()),
            expected_tx_refs: p2_op
                .transactions
                .iter()
                .map(|t| t.tx_ref.clone())
                .collect(),
            tx_observations: p2_op.transactions.clone(),
            reserved_principal: None,
            reserved_fee: None,
            actual_fee: None,
            chain_instance_gen: p2_op.chain_instance_generation.clone(),
            nonce_allocated: None,
            rpc_caller_disconnected: false,
            last_error: Some(UNCERTAIN_DISPATCH_MESSAGE.into()),
            created_at: now.clone(),
            updated_at: now,
        };
        g.ledger.upsert_attempt_and_positions(
            &p2_attempt,
            &[],
            Some("authorized"),
            "fixture_p2_seeded",
            "Seeded private two-transaction fixture p2.",
        )?;
        Ok(())
    }

    pub fn db_path(&self) -> PathBuf {
        self.inner.lock().expect("service lock").db_path.clone()
    }

    pub fn subscribe(&self, capacity: usize) -> Arc<Mutex<EventSubscriber>> {
        let mut g = self.inner.lock().expect("service lock");
        let cursor = g.ledger.last_audit_seq().unwrap_or(0);
        let sub = Arc::new(Mutex::new(EventSubscriber::new(capacity, cursor)));
        g.subscribers.push(Arc::clone(&sub));
        sub
    }

    pub fn snapshot(&self) -> Result<ServiceSnapshot, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        build_snapshot_locked(&g)
    }

    pub fn chat_state(&self) -> ChatReplayState {
        self.inner.lock().expect("service lock").chat.clone()
    }

    /// Advances the large streaming chat replay by one chunk without blocking wallet operations.
    pub fn tick_chat_stream(&self) -> ChatReplayState {
        let mut g = self.inner.lock().expect("service lock");
        if !g.chat.streaming_active {
            return g.chat.clone();
        }
        let chunk = STREAM_CHUNKS[g.chat_stream_cursor % STREAM_CHUNKS.len()];
        g.chat_stream_cursor = g.chat_stream_cursor.wrapping_add(1);
        g.chat.total_chunks_emitted = g.chat.total_chunks_emitted.saturating_add(1);
        let rollover_next_id = match g.chat.messages.last_mut() {
            Some(last) if last.content.len().saturating_add(chunk.len()) > 4096 => {
                last.streaming = false;
                Some(last.id.saturating_add(1))
            }
            Some(last) => {
                last.content.push_str(chunk);
                None
            }
            None => Some(1),
        };
        if let Some(next_id) = rollover_next_id {
            g.chat.messages.push(ChatMessage {
                id: next_id,
                role: "assistant".into(),
                content: chunk.to_owned(),
                streaming: true,
            });
        }
        g.chat.clone()
    }

    pub fn set_chat_streaming(&self, active: bool) {
        self.inner
            .lock()
            .expect("service lock")
            .chat
            .streaming_active = active;
    }

    pub fn append_chat_user_message(&self, text: &str) -> ChatReplayState {
        let mut g = self.inner.lock().expect("service lock");
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return g.chat.clone();
        }
        for msg in &mut g.chat.messages {
            msg.streaming = false;
        }
        let next_id = g.chat.messages.last().map_or(1, |m| m.id + 1);
        g.chat.messages.push(ChatMessage {
            id: next_id,
            role: "user".into(),
            content: trimmed.to_owned(),
            streaming: false,
        });
        g.chat.messages.push(ChatMessage {
            id: next_id + 1,
            role: "assistant".into(),
            content: format!("Offline fixture reply to \"{trimmed}\": "),
            streaming: true,
        });
        g.chat.clone()
    }

    pub fn set_owned_clipboard_secret(&self, token: Option<String>) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.meta.owned_clipboard_token = token;
        g.ledger.save_meta(&g.meta)?;
        Ok(())
    }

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
        // Phase A: Validate revision, generation, digest, challenge, grant, and presence
        // WITHOUT holding any DB write lock during presence validation.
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

        // Handle Decline cleanly via single-winner CAS (zero holds, zero worker contact).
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

        // Confirm path checks:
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

        // Build and revalidate exact-effect ApprovalBindingV3 BEFORE reserving spend or touching worker.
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

        // Compute principal + max-fee reservations across live positions.
        let attempt_id = format!(
            "att-{}-r{}-{}",
            rec.proposal_id,
            rec.revision,
            Uuid::new_v4().simple()
        );
        let reserved = reserve_holds_for_plan(&rec.plan, &attempt_id, &positions_snap)?;
        let (reserved_principal, reserved_fee, updated_positions) =
            (reserved.principal, reserved.fee, reserved.updated_positions);

        // Step 3: Single atomic host commit (CAS decision + holds + accounting_revision + attempt).
        // Notice: `accounting_revision` increments; `policy_epoch` does NOT drift from our own hold!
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
        // Step 4: Prepare in isolated custody worker (no broadcast yet).
        let (attempt, plan_digest, tx_count) = {
            let g = self.inner.lock().expect("service lock");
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
            g.worker.prepare_in_custody(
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
                // Worker persisted, host never got the reply -> stays `authorized`, recoverable on restart.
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

        // Persist host acknowledgment of Step 4 preparation (still NOT broadcast).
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

        // Step 5: Claim dispatch — serialized against invalidation, teardown, and disconnect.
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

        // Step 6: Execute worker dispatch (at-most-once by attempt_id, fenced by session_gen).
        let dispatch_res = {
            let mut g = self.inner.lock().expect("service lock");
            g.worker
                .dispatch_prepared(attempt_id, claimed_session_gen, &faults.worker_dispatch)
        };

        if faults.disconnect_rpc_after_claim {
            let _ = self.handle_lifecycle_event(LifecycleEvent::RpcCallerDisconnected {
                proposal_id: attempt.proposal_id.clone(),
            });
        }

        match dispatch_res {
            Ok(obs) => self.apply_observations_and_reconcile(attempt_id, obs, None),
            Err(WorkerError::DispatchReplyLost { .. }) => {
                // Network accepted tx, host lost reply -> mark outcome_unknown, keep holds intact!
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
                // Proven not sent before broadcast: retain prepared state for explicit check without releasing holds prematurely.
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
        Err(ServiceError::FixtureDisabled)
    }

    /// Step 7: Applies chain observations, settles/retains/releases holds exactly once,
    /// books actual fees even on revert, and restores holds on reorg disappearance.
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

        // Reconcile accounting holds idempotently:
        let principal_hold_id = format!("hold-principal-{}", att.attempt_id);
        let fee_hold_id = format!("hold-fee-{}", att.attempt_id);

        if new_stage == "confirmed" && prev_stage != "confirmed" {
            // Settle principal & actual fee exactly once: deduct actuals from observed and release holds.
            if let Some(ref principal) = att.reserved_principal {
                apply_settled_deduction(&mut positions, &principal_hold_id, principal)?;
            }
            if let Some(fee) = actual_fee.as_ref().or(att.reserved_fee.as_ref()) {
                apply_settled_deduction(&mut positions, &fee_hold_id, fee)?;
            }
            att.actual_fee = actual_fee;
        } else if new_stage == "reverted_with_fees" && prev_stage != "reverted_with_fees" {
            // Principal was NOT transferred -> release principal hold without deducting observed.
            for pos in &mut positions {
                pos.release_hold(&principal_hold_id);
            }
            // Actual fee WAS burned on chain -> deduct actual fee from observed and release fee hold!
            if let Some(fee) = actual_fee.as_ref().or(att.reserved_fee.as_ref()) {
                apply_settled_deduction(&mut positions, &fee_hold_id, fee)?;
            }
            att.actual_fee = actual_fee;
        } else if new_stage == "reorged_missing" && prev_stage == "confirmed" {
            // Receipt vanished after reorg: restore observed amount and reinstate unresolved holds!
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
                g.worker
                    .query_by_attempt_id(&att.attempt_id)
                    .map_err(|e| ServiceError::Worker(e.to_string()))?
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
                    // Signed/prepared in worker, never broadcast -> recover reference safely, NO auto-send!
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
                    // Authorized on host before worker persisted -> mark blocked/status check needed,
                    // preserve holds, never automatically sign or send on startup!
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
            let obs = g
                .worker
                .observe_attempt(attempt_id, &inst)
                .map_err(|e| ServiceError::Worker(e.to_string()))?;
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
            .broadcast_count()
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
                            &format!("Caller disconnected before dispatch claim for {proposal_id}; cancelled cleanly."),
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
                // Soft deactivation: clear owned clipboard, redact sensitive surface, preserve claimed attempts!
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
                    let _ = g.worker.fence_session(new_gen);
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
            // Delayed/stale ack for an older lease MUST NOT release a newer job's lease!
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

    // -------------------------------------------------------------------------
    // Host-owned AI Profile & Onefold Portable Preferences (§1–§6)
    // -------------------------------------------------------------------------

    pub fn preferences_snapshot(&self) -> PreferencesDocument {
        self.inner.lock().expect("service lock").preferences.clone()
    }

    pub fn disposable_apps_home(&self) -> PathBuf {
        self.inner
            .lock()
            .expect("service lock")
            .disposable_apps_home
            .clone()
    }

    pub fn cloak_onefold_data_dir(&self) -> PathBuf {
        self.inner
            .lock()
            .expect("service lock")
            .cloak_onefold_data_dir
            .clone()
    }

    pub fn juniper_project(&self) -> JuniperProjectFixture {
        self.inner
            .lock()
            .expect("service lock")
            .juniper_project
            .clone()
    }

    pub fn last_juniper_run(&self) -> Option<JuniperAgentRun> {
        self.inner
            .lock()
            .expect("service lock")
            .last_juniper_run
            .clone()
    }

    /// Approves a pending candidate preference with optional user-edited text.
    /// Saving a Cloak preference NEVER touches any external coding-app files!
    pub fn save_candidate_preference(
        &self,
        id: Uuid,
        edited_text: Option<&str>,
    ) -> Result<PreferenceItem, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = g.preferences.approve_item_with_text(id, edited_text)?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn dismiss_candidate_preference(&self, id: Uuid) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.dismiss_item(id)?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn add_manual_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
    ) -> Result<PreferenceItem, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = PreferenceItem::new_approved(category, text, scope, PreferenceSource::Manual)?;
        g.preferences.add_or_update_item(item.clone());
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn add_candidate_preference(
        &self,
        category: AiProfileCategory,
        text: &str,
        scope: PreferenceScope,
        conversation_label: &str,
    ) -> Result<PreferenceItem, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = PreferenceItem::new_candidate(
            category,
            text,
            scope,
            PreferenceSource::SuggestedFromChat {
                conversation_label: conversation_label.to_owned(),
            },
        )?;
        g.preferences.add_or_update_item(item.clone());
        g.ledger.save_preferences(&g.preferences)?;
        Ok(item)
    }

    pub fn set_preference_enabled(&self, id: Uuid, enabled: bool) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.set_item_enabled(id, enabled)?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn set_personalization_toggles(
        &self,
        chat_enabled: bool,
        agent_enabled: bool,
    ) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.chat_personalization_enabled = chat_enabled;
        g.preferences.agent_personalization_enabled = agent_enabled;
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn set_active_agent_guide(&self, guide_id: Option<String>) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.active_agent_guide_id = guide_id;
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn approve_guide(&self, id: &str) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.approve_guide(id)?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn dismiss_guide(&self, id: &str) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        g.preferences.dismiss_guide(id)?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn set_preference_share_target(
        &self,
        id: Uuid,
        app: ShareTargetApp,
        allowed: bool,
    ) -> Result<(), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let item = g
            .preferences
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or_else(|| PreferencesError::NotFound(id.to_string()))?;
        if allowed {
            item.scopes.insert(PreferenceScope::ShareableExternal);
            item.approved_share_targets.insert(app);
        } else {
            item.approved_share_targets.remove(&app);
            if item.approved_share_targets.is_empty() {
                item.scopes.remove(&PreferenceScope::ShareableExternal);
            }
        }
        item.updated_at = Utc::now();
        g.preferences.revision_counter = g.preferences.revision_counter.saturating_add(1);
        g.ledger.save_preferences(&g.preferences)?;
        Ok(())
    }

    pub fn preview_preferences_for(
        &self,
        req: &ResolveRequest,
    ) -> Result<PreferencesPreview, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(preview_preferences(&g.preferences, req)?)
    }

    pub fn resolve_preferences_for(
        &self,
        req: &ResolveRequest,
    ) -> Result<ResolvedPreferences, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(resolve_preferences(&g.preferences, req)?)
    }

    /// Runs the two-tool (`read_file` + `propose_patch`) Juniper Pottery check without ever
    /// auto-writing files.
    pub fn run_juniper_pottery_check(
        &self,
        req_override: Option<ResolveRequest>,
    ) -> Result<JuniperAgentRun, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let req = req_override.unwrap_or_else(|| {
            ResolveRequest::for_local_agent(g.preferences.active_agent_guide_id.clone())
        });
        let run = execute_juniper_pottery_check(&g.preferences, &g.juniper_project, &req)?;
        g.last_juniper_run = Some(run.clone());
        Ok(run)
    }

    /// Explicitly applies the proposed Juniper Pottery patch after verifying revision and file hash.
    pub fn apply_juniper_patch(
        &self,
        run_id: &str,
        expected_revision: &str,
    ) -> Result<JuniperAgentRun, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let Some(mut run) = g.last_juniper_run.clone() else {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        };
        if run.run_id != run_id {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        }
        let prefs = g.preferences.clone();
        apply_juniper_run_patch(&prefs, &mut g.juniper_project, &mut run, expected_revision)?;
        g.last_juniper_run = Some(run.clone());
        Ok(run)
    }

    /// Revokes the active agent run's preference revision, invalidates any pending patch, and
    /// blocks resume with the old revision ("Changes apply to new conversations.").
    pub fn revoke_active_agent_preferences(
        &self,
        run_id: &str,
    ) -> Result<JuniperAgentRun, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let Some(mut run) = g.last_juniper_run.clone() else {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        };
        if run.run_id != run_id {
            return Err(ServiceError::NotFound(run_id.to_owned()));
        }
        g.preferences.revoke_revision(run.pinned_revision.clone());
        g.preferences.agent_personalization_enabled = false;
        g.ledger.save_preferences(&g.preferences)?;
        run.patch_invalidated = true;
        run.revoked = true;
        run.notice = Some(JUNIPER_REVOKED_NOTICE.to_owned());
        g.last_juniper_run = Some(run.clone());
        Ok(run)
    }

    /// Host-only read-only Onefold folder inspection (never auto-discovers `$HOME`).
    pub fn inspect_onefold_folder(
        &self,
        explicit_home_dir: &Path,
        explicit_config_dir: &Path,
        explicit_data_dir: &Path,
        explicit_t3_dir: &Path,
    ) -> Result<OnefoldImportPreview, ServiceError> {
        Ok(inspect_onefold_folder_readonly(
            explicit_home_dir,
            explicit_config_dir,
            explicit_data_dir,
            explicit_t3_dir,
        )?)
    }

    pub fn accept_onefold_import(
        &self,
        preview: &OnefoldImportPreview,
        selected_core_indices: &BTreeSet<usize>,
        selected_guide_ids: &BTreeSet<String>,
        auto_approve: bool,
    ) -> Result<(usize, usize), ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let counts = accept_onefold_import(
            &mut g.preferences,
            preview,
            selected_core_indices,
            selected_guide_ids,
            auto_approve,
        )?;
        g.ledger.save_preferences(&g.preferences)?;
        Ok(counts)
    }

    /// Host-only preview for sharing approved preferences to external apps in the isolated home.
    pub fn plan_external_share(
        &self,
        target_apps: &[ShareTargetApp],
    ) -> Result<SharePlanPreview, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let pending = plan_share_to_apps(
            &g.preferences,
            target_apps,
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
        )?;
        let preview = pending.preview.clone();
        g.pending_share_plan = Some(pending);
        Ok(preview)
    }

    pub fn apply_external_share(
        &self,
        plan_id: &str,
        expected_digest: &str,
        owner_approved: bool,
    ) -> Result<ShareApplyResult, ServiceError> {
        let mut g = self.inner.lock().expect("service lock");
        let Some(pending) = g.pending_share_plan.take() else {
            return Err(PreferencesError::SharePlanNotFound(plan_id.to_owned()).into());
        };
        if pending.preview.plan_id != plan_id {
            g.pending_share_plan = Some(pending);
            return Err(PreferencesError::SharePlanNotFound(plan_id.to_owned()).into());
        }
        Ok(apply_share_plan(pending, expected_digest, owner_approved)?)
    }

    pub fn check_external_share(&self) -> Result<ShareCheckReport, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(check_shared_targets(
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
        )?)
    }

    pub fn plan_external_remove(&self) -> Result<RemovePlanPreview, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(plan_remove_targets(
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
        )?)
    }

    pub fn apply_external_remove(
        &self,
        owner_approved: bool,
    ) -> Result<RemoveResult, ServiceError> {
        let g = self.inner.lock().expect("service lock");
        Ok(apply_remove_plan(
            &g.disposable_apps_home,
            &g.cloak_onefold_data_dir,
            owner_approved,
        )?)
    }

    // -------------------------------------------------------------------------
    // Change D: Read-only host projections, deep links, tray & update posture
    // -------------------------------------------------------------------------

    /// Attaches a host Cloak directory strictly READ-ONLY (zero writes to `host_dir`),
    /// syncing pause and profile parity into the live snapshot.
    pub fn attach_readonly_host_dir(
        &self,
        host_dir: &Path,
    ) -> Result<ReadOnlyHostSnapshot, ServiceError> {
        let snap = inspect_readonly_host_dir(Some(host_dir));
        let mut g = self.inner.lock().expect("service lock");
        g.readonly_host_dir = Some(host_dir.to_path_buf());
        if snap.config_found {
            g.meta.security_profile = profile_to_wire(snap.security_profile).to_owned();
            g.meta.apps_paused = snap.door_paused;
            g.meta.offline_session_enforced = snap.offline_session_enforced;
            g.ledger.save_meta(&g.meta)?;
        }
        g.readonly_host_snapshot = snap.clone();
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
        self.inner
            .lock()
            .expect("service lock")
            .pending_oauth_callbacks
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
        let installed_model_count = g
            .readonly_host_snapshot
            .local_models
            .iter()
            .filter(|m| m.installed)
            .count();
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

fn profile_to_wire(p: SecurityProfile) -> &'static str {
    match p {
        SecurityProfile::LocalOnly => "localOnly",
        SecurityProfile::AnonCloud => "anonCloud",
        SecurityProfile::PrivateCloud => "privateCloud",
    }
}

fn wire_to_profile(s: &str) -> SecurityProfile {
    match s {
        "anonCloud" => SecurityProfile::AnonCloud,
        "privateCloud" => SecurityProfile::PrivateCloud,
        _ => SecurityProfile::LocalOnly,
    }
}

fn build_policy_snapshot(meta: &ServiceMeta) -> Result<PolicySnapshot, ServiceError> {
    let dims = PolicyDimensions {
        security_profile: wire_to_profile(&meta.security_profile),
        apps_paused: meta.apps_paused,
        offline_session_enforced: meta.offline_session_enforced,
        tor_running: meta.tor_available,
        ..PolicyDimensions::default()
    };
    let posture_hash = sha256_prefixed_jcs(&dims)?;
    Ok(PolicySnapshot {
        policy_epoch: meta.policy_epoch,
        posture_hash,
        dimensions: dims,
        hard_blocked_scopes: CapabilityScope::HARD_BLOCKED.to_vec(),
        captured_at: Utc::now(),
    })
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

fn build_snapshot_locked(g: &ServiceInner) -> Result<ServiceSnapshot, ServiceError> {
    let proposals = g.ledger.list_proposals()?;
    let inbox = proposals
        .iter()
        .map(|p| project_for_inbox(&p.plan, &p.review_state, &p.updated_at))
        .collect();
    let positions = g.ledger.list_positions()?;
    let audit = g.ledger.list_audit_events()?;
    let cursor_seq = audit.last().map_or(0, |a| a.sequence);
    Ok(ServiceSnapshot {
        cursor_seq,
        service_generation: g.meta.service_generation,
        policy_epoch: g.meta.policy_epoch,
        accounting_revision: g.meta.accounting_revision,
        security_profile: wire_to_profile(&g.meta.security_profile),
        apps_paused: g.meta.apps_paused,
        offline_session_enforced: g.meta.offline_session_enforced,
        tor_available: g.meta.tor_available,
        locked: g.meta.locked,
        lock_reason: g.meta.lock_reason.clone(),
        os_auth_in_progress: g.os_auth_in_progress,
        clipboard_has_owned_secret: g.meta.owned_clipboard_token.is_some(),
        inbox,
        positions,
        recent_audit: audit,
    })
}

fn broadcast_event(g: &mut ServiceInner, event: ServiceEvent) {
    g.subscribers.retain(|sub| Arc::strong_count(sub) > 1);
    for sub in &g.subscribers {
        if let Ok(mut s) = sub.lock() {
            s.push_event(event.clone());
        }
    }
}
