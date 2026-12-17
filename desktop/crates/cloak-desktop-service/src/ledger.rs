//! Transactional SQLite WAL host ledger for durable operation state and redacted audit logs.
//!
//! Each durable host step commits related host rows in a single local SQLite transaction.
//! Custody worker storage lives in a separate database and is coordinated via durable attempt IDs.

use crate::domains::wallet_review::custody_bridge::OWNED_CLIPBOARD_MARKER;
use chrono::Utc;
use cloak_preferences::PreferencesDocument;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use thiserror::Error;
use wallet_clear_sign_core::{
    AssetAmount, Position, RedactedEventSummary, ReviewPlanV1, TxObservation, project_for_audit,
};

#[derive(Debug, Error)]
pub enum LedgerError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("corrupt ledger data: {0}")]
    Corrupt(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceMeta {
    pub service_generation: u64,
    pub policy_epoch: u64,
    pub accounting_revision: u64,
    pub security_profile: String,
    pub apps_paused: bool,
    pub offline_session_enforced: bool,
    pub tor_available: bool,
    pub chain_instance_gen: String,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub owned_clipboard_token: Option<String>,
}

impl Default for ServiceMeta {
    fn default() -> Self {
        Self {
            service_generation: 3,
            policy_epoch: 1,
            accounting_revision: 0,
            security_profile: "localOnly".into(),
            apps_paused: false,
            offline_session_enforced: false,
            tor_available: true,
            chain_instance_gen: "fixture-local-anvil-gen-1".into(),
            locked: false,
            lock_reason: None,
            owned_clipboard_token: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalRecord {
    pub proposal_id: String,
    pub request_id: String,
    pub caller_id: String,
    pub revision: u64,
    pub service_generation: u64,
    pub review_state: String,
    pub plan: ReviewPlanV1,
    pub plan_digest: String,
    pub prev_plan: Option<ReviewPlanV1>,
    pub challenge_nonce: String,
    pub decision_winner: Option<String>,
    pub decision_choice: Option<String>,
    pub decision_acks: BTreeSet<String>,
    pub decision_binding_json: Option<String>,
    pub decision_signing_sha256: Option<String>,
    pub grant_revoked: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HoldEffectRole {
    Principal,
    Fee,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldPositionBinding {
    pub hold_id: String,
    pub account_id: String,
    pub chain_ref: String,
    pub asset_id: String,
    pub role: HoldEffectRole,
    pub reserved_amount: AssetAmount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_amount: Option<AssetAmount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityOutcome {
    PreviewDryRun,
    AwaitingSignature,
    Submitted,
    Confirmed,
    RevertedWithFees,
    Expired,
    OutcomeUnknown,
}

impl ActivityOutcome {
    pub fn from_stage(stage: &str, receipt_verified: bool) -> Self {
        match stage {
            "preview" | "dry_run" => Self::PreviewDryRun,
            "awaiting_hardware_signature" | "awaiting_signature" => Self::AwaitingSignature,
            "confirmed" if receipt_verified => Self::Confirmed,
            "confirmed" => Self::Submitted,
            "reverted_with_fees" | "reverted" | "failed" => Self::RevertedWithFees,
            "expired" => Self::Expired,
            "submitted" | "broadcast" | "awaiting_confirmation" => Self::Submitted,
            _ => Self::OutcomeUnknown,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PreviewDryRun => "Dry-run only",
            Self::AwaitingSignature => "Awaiting signature",
            Self::Submitted => "Broadcast · Receipt pending",
            Self::Confirmed => "Confirmed",
            Self::RevertedWithFees => "Reverted (fees charged)",
            Self::Expired => "Expired",
            Self::OutcomeUnknown => "Outcome unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearSignActivityRecord {
    pub attempt_id: String,
    pub proposal_id: String,
    pub rail_key: String,
    pub headline: String,
    pub detail: String,
    pub amount_display: String,
    pub outcome: ActivityOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorizeCommitOutcome {
    Committed,
    DecisionAlreadyRecorded,
    AccountingConflict,
}

pub fn clear_sign_proposal_id(revision: u64, plan_jcs_sha256: &str) -> String {
    let hex = plan_jcs_sha256
        .trim()
        .strip_prefix("sha256:")
        .unwrap_or(plan_jcs_sha256.trim());
    let short: String = hex.chars().take(12).collect();
    if short.is_empty() {
        format!("pf-plan-r{revision}")
    } else {
        format!("pf-plan-r{revision}-{short}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptRecord {
    pub attempt_id: String,
    pub proposal_id: String,
    pub revision: u64,
    pub attempt_index: u64,
    pub stage: String,
    pub worker_session_gen: u64,
    pub worker_opaque_ref: Option<String>,
    pub expected_tx_refs: Vec<String>,
    pub tx_observations: Vec<TxObservation>,
    pub reserved_principal: Option<AssetAmount>,
    pub reserved_fee: Option<AssetAmount>,
    pub actual_fee: Option<AssetAmount>,
    pub held_positions: Vec<HeldPositionBinding>,
    pub chain_instance_gen: String,
    pub nonce_allocated: Option<u64>,
    pub rpc_caller_disconnected: bool,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdempotencyLookup {
    Fresh,
    ExactMatch {
        proposal_id: String,
        request_id: String,
    },
    Conflict {
        existing_proposal_id: String,
    },
}

pub struct AuthorizeAttemptCommit<'a> {
    pub proposal_id: &'a str,
    pub expected_revision: u64,
    pub expected_accounting_revision: u64,
    pub winner_id: &'a str,
    pub acks: &'a BTreeSet<String>,
    pub binding_json: &'a str,
    pub decision_signing_sha256: &'a str,
    pub attempt: &'a AttemptRecord,
    pub updated_positions: &'a [Position],
    pub updated_meta: &'a ServiceMeta,
}

pub struct HostLedger {
    conn: Connection,
}

impl HostLedger {
    pub fn open(path: &Path) -> Result<Self, LedgerError> {
        if let Some(parent) = path.parent() {
            cloak_core::storage::make_owner_only_dir(parent)
                .map_err(|e| LedgerError::Corrupt(format!("ledger dir: {e}")))?;
        }
        let sidecars = [
            path.to_path_buf(),
            path.with_file_name(format!(
                "{}-wal",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("")
            )),
            path.with_file_name(format!(
                "{}-shm",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("")
            )),
        ];
        for p in &sidecars {
            cloak_core::storage::reject_symlink_path(p)
                .map_err(|e| LedgerError::Corrupt(format!("unsafe ledger path: {e}")))?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA secure_delete = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        for p in &sidecars {
            if std::fs::symlink_metadata(p).is_ok() {
                let _ = cloak_core::storage::set_owner_only_file_permissions(p);
            }
        }
        let ledger = Self { conn };
        ledger.init_schema()?;
        Ok(ledger)
    }

    fn init_schema(&self) -> Result<(), LedgerError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS service_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS idempotency_keys (
                caller_id TEXT NOT NULL,
                idempotency_key TEXT NOT NULL,
                canonical_input_sha256 TEXT NOT NULL,
                proposal_id TEXT NOT NULL,
                request_id TEXT NOT NULL,
                PRIMARY KEY (caller_id, idempotency_key)
            );
            CREATE TABLE IF NOT EXISTS proposals (
                proposal_id TEXT PRIMARY KEY,
                request_id TEXT NOT NULL,
                caller_id TEXT NOT NULL,
                revision INTEGER NOT NULL,
                service_generation INTEGER NOT NULL,
                review_state TEXT NOT NULL,
                plan_json TEXT NOT NULL,
                plan_digest TEXT NOT NULL,
                prev_plan_json TEXT,
                challenge_nonce TEXT NOT NULL,
                decision_winner TEXT,
                decision_choice TEXT,
                decision_ack_json TEXT NOT NULL,
                decision_binding_json TEXT,
                decision_signing_sha256 TEXT,
                grant_revoked INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS attempts (
                attempt_id TEXT PRIMARY KEY,
                proposal_id TEXT NOT NULL,
                revision INTEGER NOT NULL,
                attempt_index INTEGER NOT NULL,
                stage TEXT NOT NULL,
                worker_session_gen INTEGER NOT NULL,
                worker_opaque_ref TEXT,
                expected_tx_refs_json TEXT NOT NULL,
                tx_observations_json TEXT NOT NULL,
                reserved_principal_json TEXT,
                reserved_fee_json TEXT,
                actual_fee_json TEXT,
                held_positions_json TEXT,
                chain_instance_gen TEXT NOT NULL,
                nonce_allocated INTEGER,
                rpc_caller_disconnected INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                FOREIGN KEY (proposal_id) REFERENCES proposals(proposal_id)
            );
            CREATE TABLE IF NOT EXISTS positions (
                account_id TEXT NOT NULL,
                asset_key TEXT NOT NULL,
                position_json TEXT NOT NULL,
                PRIMARY KEY (account_id, asset_key)
            );
            CREATE TABLE IF NOT EXISTS audit_events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                proposal_id TEXT NOT NULL,
                revision INTEGER NOT NULL,
                event_kind TEXT NOT NULL,
                opaque_message TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS clear_sign_outcomes (
                attempt_id TEXT PRIMARY KEY,
                proposal_id TEXT NOT NULL,
                record_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );",
        )?;
        let _ = self.conn.execute(
            "ALTER TABLE attempts ADD COLUMN held_positions_json TEXT",
            [],
        );
        if self.load_meta_raw()?.is_none() {
            self.save_meta(&ServiceMeta::default())?;
        }
        Ok(())
    }

    fn load_meta_raw(&self) -> Result<Option<ServiceMeta>, LedgerError> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM service_meta WHERE key = 'meta_v1'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(s) => {
                let mut meta: ServiceMeta = serde_json::from_str(&s)?;
                if meta.owned_clipboard_token.is_some() {
                    meta.owned_clipboard_token = Some(OWNED_CLIPBOARD_MARKER.to_owned());
                }
                Ok(Some(meta))
            }
            None => Ok(None),
        }
    }

    pub fn load_meta(&self) -> Result<ServiceMeta, LedgerError> {
        Ok(self.load_meta_raw()?.unwrap_or_default())
    }

    fn encode_meta_json(meta: &ServiceMeta) -> Result<String, LedgerError> {
        let mut sanitized = meta.clone();
        sanitized.owned_clipboard_token = sanitized
            .owned_clipboard_token
            .is_some()
            .then(|| OWNED_CLIPBOARD_MARKER.to_owned());
        Ok(serde_json::to_string(&sanitized)?)
    }

    pub fn save_meta(&self, meta: &ServiceMeta) -> Result<(), LedgerError> {
        let json = Self::encode_meta_json(meta)?;
        self.conn.execute(
            "INSERT INTO service_meta (key, value) VALUES ('meta_v1', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        Ok(())
    }

    pub fn load_preferences(&self) -> Result<Option<PreferencesDocument>, LedgerError> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM service_meta WHERE key = 'preferences_v1'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn upsert_clear_sign_outcome(
        &self,
        rec: &ClearSignActivityRecord,
    ) -> Result<(), LedgerError> {
        let json = serde_json::to_string(rec)?;
        self.conn.execute(
            "INSERT INTO clear_sign_outcomes (attempt_id, proposal_id, record_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(attempt_id) DO UPDATE SET
               proposal_id = excluded.proposal_id,
               record_json = excluded.record_json,
               updated_at = excluded.updated_at",
            params![rec.attempt_id, rec.proposal_id, json, rec.updated_at],
        )?;
        Ok(())
    }

    pub fn list_clear_sign_outcomes(
        &self,
        limit: usize,
    ) -> Result<Vec<ClearSignActivityRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT record_json FROM clear_sign_outcomes ORDER BY updated_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.max(1) as i64], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    pub fn save_preferences(&self, doc: &PreferencesDocument) -> Result<(), LedgerError> {
        let json = serde_json::to_string(doc)?;
        self.conn.execute(
            "INSERT INTO service_meta (key, value) VALUES ('preferences_v1', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        Ok(())
    }

    pub fn lookup_idempotency(
        &self,
        caller_id: &str,
        idempotency_key: &str,
        canonical_input_sha256: &str,
    ) -> Result<IdempotencyLookup, LedgerError> {
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT canonical_input_sha256, proposal_id, request_id
                 FROM idempotency_keys WHERE caller_id = ?1 AND idempotency_key = ?2",
                params![caller_id, idempotency_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match row {
            None => IdempotencyLookup::Fresh,
            Some((sha, pid, rid)) if sha == canonical_input_sha256 => {
                IdempotencyLookup::ExactMatch {
                    proposal_id: pid,
                    request_id: rid,
                }
            }
            Some((_, pid, _)) => IdempotencyLookup::Conflict {
                existing_proposal_id: pid,
            },
        })
    }

    /// Step 1 atomic host commit: claims idempotency key, stores frozen proposal, and logs redacted audit.
    pub fn commit_admit_proposal(
        &mut self,
        caller_id: &str,
        idempotency_key: &str,
        canonical_input_sha256: &str,
        rec: &ProposalRecord,
        audit_msg: &str,
    ) -> Result<RedactedEventSummary, LedgerError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO idempotency_keys
             (caller_id, idempotency_key, canonical_input_sha256, proposal_id, request_id)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                caller_id,
                idempotency_key,
                canonical_input_sha256,
                rec.proposal_id,
                rec.request_id
            ],
        )?;
        let plan_json = serde_json::to_string(&rec.plan)?;
        let prev_json = rec
            .prev_plan
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let ack_json = serde_json::to_string(&rec.decision_acks)?;
        tx.execute(
            "INSERT OR REPLACE INTO proposals (
                proposal_id, request_id, caller_id, revision, service_generation, review_state,
                plan_json, plan_digest, prev_plan_json, challenge_nonce, decision_winner,
                decision_choice, decision_ack_json, decision_binding_json, decision_signing_sha256,
                grant_revoked, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![
                rec.proposal_id,
                rec.request_id,
                rec.caller_id,
                rec.revision as i64,
                rec.service_generation as i64,
                rec.review_state,
                plan_json,
                rec.plan_digest,
                prev_json,
                rec.challenge_nonce,
                rec.decision_winner,
                rec.decision_choice,
                ack_json,
                rec.decision_binding_json,
                rec.decision_signing_sha256,
                i64::from(rec.grant_revoked),
                rec.updated_at,
            ],
        )?;
        let ev = insert_audit(
            &tx,
            &rec.proposal_id,
            rec.revision,
            "proposal_admitted",
            audit_msg,
        )?;
        tx.commit()?;
        Ok(ev)
    }

    /// Replaces a proposal with a mutated revision, invalidating prior winner/acks atomically.
    pub fn commit_mutate_proposal(
        &mut self,
        proposal_id: &str,
        new_plan: &ReviewPlanV1,
        new_digest: &str,
        new_challenge: &str,
    ) -> Result<(ProposalRecord, RedactedEventSummary), LedgerError> {
        let prev = self
            .get_proposal(proposal_id)?
            .ok_or_else(|| LedgerError::Corrupt(format!("missing proposal {proposal_id}")))?;
        let now = Utc::now().to_rfc3339();
        let updated = ProposalRecord {
            proposal_id: prev.proposal_id.clone(),
            request_id: prev.request_id.clone(),
            caller_id: prev.caller_id.clone(),
            revision: new_plan.revision,
            service_generation: new_plan.service_generation,
            review_state: "awaiting_review".into(),
            plan: new_plan.clone(),
            plan_digest: new_digest.to_owned(),
            prev_plan: Some(prev.plan),
            challenge_nonce: new_challenge.to_owned(),
            decision_winner: None,
            decision_choice: None,
            decision_acks: BTreeSet::new(),
            decision_binding_json: None,
            decision_signing_sha256: None,
            grant_revoked: prev.grant_revoked,
            updated_at: now,
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let plan_json = serde_json::to_string(&updated.plan)?;
        let prev_json = updated
            .prev_plan
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let ack_json = serde_json::to_string(&updated.decision_acks)?;
        tx.execute(
            "UPDATE proposals SET
                revision = ?2, service_generation = ?3, review_state = ?4,
                plan_json = ?5, plan_digest = ?6, prev_plan_json = ?7,
                challenge_nonce = ?8, decision_winner = NULL, decision_choice = NULL,
                decision_ack_json = ?9, decision_binding_json = NULL,
                decision_signing_sha256 = NULL, updated_at = ?10
             WHERE proposal_id = ?1",
            params![
                updated.proposal_id,
                updated.revision as i64,
                updated.service_generation as i64,
                updated.review_state,
                plan_json,
                updated.plan_digest,
                prev_json,
                updated.challenge_nonce,
                ack_json,
                updated.updated_at,
            ],
        )?;
        let ev = insert_audit(
            &tx,
            &updated.proposal_id,
            updated.revision,
            "proposal_mutated",
            &format!(
                "Proposal {} updated to rev {}; prior review invalidated.",
                updated.proposal_id, updated.revision
            ),
        )?;
        tx.commit()?;
        Ok((updated, ev))
    }

    /// Step 2 single-winner compare-and-set for owner Decline.
    pub fn commit_decline_cas(
        &mut self,
        proposal_id: &str,
        expected_revision: u64,
        winner_id: &str,
    ) -> Result<Option<RedactedEventSummary>, LedgerError> {
        let now = Utc::now().to_rfc3339();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE proposals SET
                review_state = 'declined',
                decision_winner = ?3,
                decision_choice = 'decline',
                updated_at = ?4
             WHERE proposal_id = ?1
               AND revision = ?2
               AND review_state = 'awaiting_review'
               AND decision_winner IS NULL
               AND grant_revoked = 0",
            params![proposal_id, expected_revision as i64, winner_id, now],
        )?;
        if changed == 0 {
            tx.rollback()?;
            return Ok(None);
        }
        let ev = insert_audit(
            &tx,
            proposal_id,
            expected_revision,
            "owner_declined",
            &format!("Owner declined {proposal_id} rev {expected_revision}."),
        )?;
        tx.commit()?;
        Ok(Some(ev))
    }

    /// Steps 2 + 3 single atomic host commit: CAS-wins owner Confirm, consumes decision,
    /// reserves principal + max-fee holds on live positions, bumps `accounting_revision`,
    /// allocates nonce, and records the unique `attempt` row + redacted audit event.
    pub fn commit_authorize_attempt_cas(
        &mut self,
        commit: &AuthorizeAttemptCommit<'_>,
    ) -> Result<(AuthorizeCommitOutcome, Option<RedactedEventSummary>), LedgerError> {
        let now = Utc::now().to_rfc3339();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let live_meta_json: Option<String> = tx
            .query_row(
                "SELECT value FROM service_meta WHERE key = 'meta_v1'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match live_meta_json {
            Some(ref raw) => {
                let live_meta: ServiceMeta = serde_json::from_str(raw)?;
                if live_meta.accounting_revision != commit.expected_accounting_revision {
                    tx.rollback()?;
                    return Ok((AuthorizeCommitOutcome::AccountingConflict, None));
                }
            }
            None if commit.expected_accounting_revision != 0 => {
                tx.rollback()?;
                return Ok((AuthorizeCommitOutcome::AccountingConflict, None));
            }
            None => {}
        }
        let ack_json = serde_json::to_string(commit.acks)?;
        let changed = tx.execute(
            "UPDATE proposals SET
                review_state = 'authorized',
                decision_winner = ?3,
                decision_choice = 'confirm',
                decision_ack_json = ?4,
                decision_binding_json = ?5,
                decision_signing_sha256 = ?6,
                updated_at = ?7
             WHERE proposal_id = ?1
               AND revision = ?2
               AND review_state = 'awaiting_review'
               AND decision_winner IS NULL
               AND grant_revoked = 0",
            params![
                commit.proposal_id,
                commit.expected_revision as i64,
                commit.winner_id,
                ack_json,
                commit.binding_json,
                commit.decision_signing_sha256,
                now,
            ],
        )?;
        if changed == 0 {
            tx.rollback()?;
            return Ok((AuthorizeCommitOutcome::DecisionAlreadyRecorded, None));
        }
        insert_attempt_tx(&tx, commit.attempt)?;
        for pos in commit.updated_positions {
            upsert_position_tx(&tx, pos)?;
        }
        let meta_json = Self::encode_meta_json(commit.updated_meta)?;
        tx.execute(
            "INSERT INTO service_meta (key, value) VALUES ('meta_v1', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![meta_json],
        )?;
        let ev = insert_audit(
            &tx,
            commit.proposal_id,
            commit.expected_revision,
            "attempt_authorized",
            &format!(
                "Attempt {} authorized for {} rev {}.",
                commit.attempt.attempt_id, commit.proposal_id, commit.expected_revision
            ),
        )?;
        tx.commit()?;
        Ok((AuthorizeCommitOutcome::Committed, Some(ev)))
    }

    pub fn upsert_attempt_and_positions(
        &mut self,
        attempt: &AttemptRecord,
        positions: &[Position],
        proposal_review_state: Option<&str>,
        event_kind: &str,
        audit_msg: &str,
    ) -> Result<RedactedEventSummary, LedgerError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_attempt_tx(&tx, attempt)?;
        for pos in positions {
            upsert_position_tx(&tx, pos)?;
        }
        if !positions.is_empty()
            && let Some(raw_meta) = tx
                .query_row(
                    "SELECT value FROM service_meta WHERE key = 'meta_v1'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
        {
            let mut meta: ServiceMeta = serde_json::from_str(&raw_meta)?;
            meta.accounting_revision = meta.accounting_revision.saturating_add(1);
            let encoded = Self::encode_meta_json(&meta)?;
            tx.execute(
                "INSERT INTO service_meta (key, value) VALUES ('meta_v1', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![encoded],
            )?;
        }
        if let Some(state) = proposal_review_state {
            tx.execute(
                "UPDATE proposals SET review_state = ?2, updated_at = ?3 WHERE proposal_id = ?1",
                params![attempt.proposal_id, state, Utc::now().to_rfc3339()],
            )?;
        }
        let ev = insert_audit(
            &tx,
            &attempt.proposal_id,
            attempt.revision,
            event_kind,
            audit_msg,
        )?;
        tx.commit()?;
        Ok(ev)
    }

    pub fn mark_grant_revoked(&mut self, grant_id: &str) -> Result<Vec<String>, LedgerError> {
        let proposals = self.list_proposals()?;
        let mut affected = Vec::new();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for p in proposals {
            if p.plan.caller.grant_id == grant_id {
                let new_state = if p.review_state == "awaiting_review" {
                    "grant_revoked"
                } else {
                    p.review_state.as_str()
                };
                tx.execute(
                    "UPDATE proposals SET grant_revoked = 1, review_state = ?2, updated_at = ?3
                     WHERE proposal_id = ?1",
                    params![p.proposal_id, new_state, Utc::now().to_rfc3339()],
                )?;
                let _ = insert_audit(
                    &tx,
                    &p.proposal_id,
                    p.revision,
                    "grant_revoked",
                    &format!("Grant {grant_id} revoked for {}.", p.proposal_id),
                )?;
                affected.push(p.proposal_id);
            }
        }
        tx.commit()?;
        Ok(affected)
    }

    pub fn record_audit(
        &mut self,
        proposal_id: &str,
        revision: u64,
        event_kind: &str,
        opaque_message: &str,
    ) -> Result<RedactedEventSummary, LedgerError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ev = insert_audit(&tx, proposal_id, revision, event_kind, opaque_message)?;
        tx.commit()?;
        Ok(ev)
    }

    pub fn get_proposal(&self, proposal_id: &str) -> Result<Option<ProposalRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT proposal_id, request_id, caller_id, revision, service_generation, review_state,
                    plan_json, plan_digest, prev_plan_json, challenge_nonce, decision_winner,
                    decision_choice, decision_ack_json, decision_binding_json,
                    decision_signing_sha256, grant_revoked, updated_at
             FROM proposals WHERE proposal_id = ?1",
        )?;
        let row = stmt
            .query_row(params![proposal_id], decode_proposal_row)
            .optional()?;
        row.transpose()
    }

    pub fn list_proposals(&self) -> Result<Vec<ProposalRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT proposal_id, request_id, caller_id, revision, service_generation, review_state,
                    plan_json, plan_digest, prev_plan_json, challenge_nonce, decision_winner,
                    decision_choice, decision_ack_json, decision_binding_json,
                    decision_signing_sha256, grant_revoked, updated_at
             FROM proposals ORDER BY proposal_id ASC",
        )?;
        let rows = stmt.query_map([], decode_proposal_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn get_attempt(&self, attempt_id: &str) -> Result<Option<AttemptRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT attempt_id, proposal_id, revision, attempt_index, stage, worker_session_gen,
                    worker_opaque_ref, expected_tx_refs_json, tx_observations_json,
                    reserved_principal_json, reserved_fee_json, actual_fee_json,
                    held_positions_json, chain_instance_gen, nonce_allocated,
                    rpc_caller_disconnected, last_error, created_at, updated_at
             FROM attempts WHERE attempt_id = ?1",
        )?;
        let row = stmt
            .query_row(params![attempt_id], decode_attempt_row)
            .optional()?;
        row.transpose()
    }

    pub fn list_attempts(&self) -> Result<Vec<AttemptRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT attempt_id, proposal_id, revision, attempt_index, stage, worker_session_gen,
                    worker_opaque_ref, expected_tx_refs_json, tx_observations_json,
                    reserved_principal_json, reserved_fee_json, actual_fee_json,
                    held_positions_json, chain_instance_gen, nonce_allocated,
                    rpc_caller_disconnected, last_error, created_at, updated_at
             FROM attempts ORDER BY attempt_index ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], decode_attempt_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn latest_attempt_for_proposal(
        &self,
        proposal_id: &str,
    ) -> Result<Option<AttemptRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT attempt_id, proposal_id, revision, attempt_index, stage, worker_session_gen,
                    worker_opaque_ref, expected_tx_refs_json, tx_observations_json,
                    reserved_principal_json, reserved_fee_json, actual_fee_json,
                    held_positions_json, chain_instance_gen, nonce_allocated,
                    rpc_caller_disconnected, last_error, created_at, updated_at
             FROM attempts WHERE proposal_id = ?1
             ORDER BY attempt_index DESC LIMIT 1",
        )?;
        let row = stmt
            .query_row(params![proposal_id], decode_attempt_row)
            .optional()?;
        row.transpose()
    }

    pub fn next_nonce_for_account(
        &self,
        account_id: &str,
        caip2: &str,
        initial_seed: u64,
    ) -> Result<u64, LedgerError> {
        let max_nonce: Option<i64> = self.conn.query_row(
            "SELECT MAX(a.nonce_allocated)
             FROM attempts a
             JOIN proposals p ON p.proposal_id = a.proposal_id
             WHERE COALESCE(NULLIF(TRIM(json_extract(p.plan_json, '$.semantics.feePayerAccount')), ''),
                            NULLIF(TRIM(json_extract(p.plan_json, '$.submittingAccount')), ''),
                            json_extract(p.plan_json, '$.accountId')) = ?1
               AND json_extract(p.plan_json, '$.chainContext.caip2') = ?2",
            params![account_id, caip2],
            |r| r.get(0),
        )?;
        Ok(max_nonce.map_or(initial_seed, |n| (n as u64).saturating_add(1)))
    }

    pub fn list_positions(&self) -> Result<Vec<Position>, LedgerError> {
        let mut stmt = self
            .conn
            .prepare("SELECT position_json FROM positions ORDER BY account_id, asset_key")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    pub fn save_positions(&mut self, positions: &[Position]) -> Result<(), LedgerError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for pos in positions {
            upsert_position_tx(&tx, pos)?;
        }
        if !positions.is_empty()
            && let Some(raw_meta) = tx
                .query_row(
                    "SELECT value FROM service_meta WHERE key = 'meta_v1'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
        {
            let mut meta: ServiceMeta = serde_json::from_str(&raw_meta)?;
            meta.accounting_revision = meta.accounting_revision.saturating_add(1);
            let encoded = Self::encode_meta_json(&meta)?;
            tx.execute(
                "INSERT INTO service_meta (key, value) VALUES ('meta_v1', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![encoded],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_audit_events(&self) -> Result<Vec<RedactedEventSummary>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, proposal_id, revision, event_kind, opaque_message
             FROM audit_events ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let seq: i64 = r.get(0)?;
            let pid: String = r.get(1)?;
            let rev: i64 = r.get(2)?;
            let kind: String = r.get(3)?;
            let msg: String = r.get(4)?;
            Ok(project_for_audit(seq as u64, pid, rev as u64, kind, msg))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn last_audit_seq(&self) -> Result<u64, LedgerError> {
        let max_seq: Option<i64> =
            self.conn
                .query_row("SELECT MAX(seq) FROM audit_events", [], |r| r.get(0))?;
        Ok(max_seq.unwrap_or(0) as u64)
    }
}

fn insert_audit(
    tx: &rusqlite::Transaction<'_>,
    proposal_id: &str,
    revision: u64,
    event_kind: &str,
    opaque_message: &str,
) -> Result<RedactedEventSummary, LedgerError> {
    tx.execute(
        "INSERT INTO audit_events (proposal_id, revision, event_kind, opaque_message, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            proposal_id,
            revision as i64,
            event_kind,
            opaque_message,
            Utc::now().to_rfc3339()
        ],
    )?;
    let seq = tx.last_insert_rowid() as u64;
    Ok(project_for_audit(
        seq,
        proposal_id,
        revision,
        event_kind,
        opaque_message,
    ))
}

fn insert_attempt_tx(tx: &rusqlite::Transaction<'_>, a: &AttemptRecord) -> Result<(), LedgerError> {
    let expected_json = serde_json::to_string(&a.expected_tx_refs)?;
    let obs_json = serde_json::to_string(&a.tx_observations)?;
    let rp_json = a
        .reserved_principal
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let rf_json = a
        .reserved_fee
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let af_json = a
        .actual_fee
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let held_json = serde_json::to_string(&a.held_positions)?;
    tx.execute(
        "INSERT OR REPLACE INTO attempts (
            attempt_id, proposal_id, revision, attempt_index, stage, worker_session_gen,
            worker_opaque_ref, expected_tx_refs_json, tx_observations_json,
            reserved_principal_json, reserved_fee_json, actual_fee_json,
            held_positions_json, chain_instance_gen, nonce_allocated,
            rpc_caller_disconnected, last_error, created_at, updated_at
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
        params![
            a.attempt_id,
            a.proposal_id,
            a.revision as i64,
            a.attempt_index as i64,
            a.stage,
            a.worker_session_gen as i64,
            a.worker_opaque_ref,
            expected_json,
            obs_json,
            rp_json,
            rf_json,
            af_json,
            held_json,
            a.chain_instance_gen,
            a.nonce_allocated.map(|n| n as i64),
            i64::from(a.rpc_caller_disconnected),
            a.last_error,
            a.created_at,
            a.updated_at,
        ],
    )?;
    Ok(())
}

fn upsert_position_tx(tx: &rusqlite::Transaction<'_>, pos: &Position) -> Result<(), LedgerError> {
    let asset_key = format!("{}:{}", pos.observed.chain_ref, pos.observed.asset_id);
    let json = serde_json::to_string(pos)?;
    tx.execute(
        "INSERT INTO positions (account_id, asset_key, position_json) VALUES (?1, ?2, ?3)
         ON CONFLICT(account_id, asset_key) DO UPDATE SET position_json = excluded.position_json",
        params![pos.account_id, asset_key, json],
    )?;
    Ok(())
}

fn decode_proposal_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<ProposalRecord, LedgerError>> {
    let proposal_id: String = row.get(0)?;
    let request_id: String = row.get(1)?;
    let caller_id: String = row.get(2)?;
    let revision: i64 = row.get(3)?;
    let service_generation: i64 = row.get(4)?;
    let review_state: String = row.get(5)?;
    let plan_json: String = row.get(6)?;
    let plan_digest: String = row.get(7)?;
    let prev_plan_json: Option<String> = row.get(8)?;
    let challenge_nonce: String = row.get(9)?;
    let decision_winner: Option<String> = row.get(10)?;
    let decision_choice: Option<String> = row.get(11)?;
    let decision_ack_json: String = row.get(12)?;
    let decision_binding_json: Option<String> = row.get(13)?;
    let decision_signing_sha256: Option<String> = row.get(14)?;
    let grant_revoked: i64 = row.get(15)?;
    let updated_at: String = row.get(16)?;

    let parsed = (|| -> Result<ProposalRecord, LedgerError> {
        let plan: ReviewPlanV1 = serde_json::from_str(&plan_json)?;
        let prev_plan: Option<ReviewPlanV1> = prev_plan_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?;
        let decision_acks: BTreeSet<String> = serde_json::from_str(&decision_ack_json)?;
        Ok(ProposalRecord {
            proposal_id,
            request_id,
            caller_id,
            revision: revision as u64,
            service_generation: service_generation as u64,
            review_state,
            plan,
            plan_digest,
            prev_plan,
            challenge_nonce,
            decision_winner,
            decision_choice,
            decision_acks,
            decision_binding_json,
            decision_signing_sha256,
            grant_revoked: grant_revoked != 0,
            updated_at,
        })
    })();
    Ok(parsed)
}

fn decode_attempt_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<AttemptRecord, LedgerError>> {
    let attempt_id: String = row.get(0)?;
    let proposal_id: String = row.get(1)?;
    let revision: i64 = row.get(2)?;
    let attempt_index: i64 = row.get(3)?;
    let stage: String = row.get(4)?;
    let worker_session_gen: i64 = row.get(5)?;
    let worker_opaque_ref: Option<String> = row.get(6)?;
    let expected_json: String = row.get(7)?;
    let obs_json: String = row.get(8)?;
    let rp_json: Option<String> = row.get(9)?;
    let rf_json: Option<String> = row.get(10)?;
    let af_json: Option<String> = row.get(11)?;
    let held_json: Option<String> = row.get(12)?;
    let chain_instance_gen: String = row.get(13)?;
    let nonce_allocated: Option<i64> = row.get(14)?;
    let rpc_disc: i64 = row.get(15)?;
    let last_error: Option<String> = row.get(16)?;
    let created_at: String = row.get(17)?;
    let updated_at: String = row.get(18)?;

    let parsed = (|| -> Result<AttemptRecord, LedgerError> {
        let held_positions: Vec<HeldPositionBinding> = match held_json.as_deref() {
            Some(raw) if !raw.is_empty() => serde_json::from_str(raw)?,
            _ => Vec::new(),
        };
        Ok(AttemptRecord {
            attempt_id,
            proposal_id,
            revision: revision as u64,
            attempt_index: attempt_index as u64,
            stage,
            worker_session_gen: worker_session_gen as u64,
            worker_opaque_ref,
            expected_tx_refs: serde_json::from_str(&expected_json)?,
            tx_observations: serde_json::from_str(&obs_json)?,
            reserved_principal: rp_json.as_deref().map(serde_json::from_str).transpose()?,
            reserved_fee: rf_json.as_deref().map(serde_json::from_str).transpose()?,
            actual_fee: af_json.as_deref().map(serde_json::from_str).transpose()?,
            held_positions,
            chain_instance_gen,
            nonce_allocated: nonce_allocated.map(|n| n as u64),
            rpc_caller_disconnected: rpc_disc != 0,
            last_error,
            created_at,
            updated_at,
        })
    })();
    Ok(parsed)
}
