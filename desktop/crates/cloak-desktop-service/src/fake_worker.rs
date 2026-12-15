//! Dev-only isolated fake custody worker (`#[cfg(any(test, feature = "fixture-pilot"))]`).
//!
//! Unreachable in production builds. Uses its own separate SQLite database to model the real
//! host-vs-worker persistence boundary, durable preparation by `attempt_id`, worker session
//! fencing, and injectable interruption/chain failure scenarios.

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::path::Path;
use thiserror::Error;
use wallet_clear_sign_core::{
    AssetAmount, PrecisionProvenance, TxObservation, TxStatus, types::UNCERTAIN_DISPATCH_MESSAGE,
};

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("worker storage error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("worker json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("worker session generation {provided} is fenced (< {min_valid})")]
    SessionFenced { provided: u64, min_valid: u64 },
    #[error("worker preparation failed before persistence: {0}")]
    PrepFailed(String),
    #[error("worker persisted preparation for {attempt_id}, but reply was lost")]
    PrepReplyLost { attempt_id: String },
    #[error("worker dispatch failed before broadcast: {0}")]
    DispatchFailedBeforeSend(String),
    #[error("worker broadcast attempt {attempt_id}, but reply was lost")]
    DispatchReplyLost { attempt_id: String },
    #[error("attempt {0} not prepared in custody worker")]
    AttemptNotPrepared(String),
    #[error("Tor route unavailable; dispatch paused without silent fallback")]
    TorUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WorkerPrepBehavior {
    #[default]
    Normal,
    FailBeforePersist,
    PersistThenDropReply,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WorkerDispatchBehavior {
    #[default]
    NormalConfirmed,
    FailBeforeSend,
    SendThenDropReply,
    PartialTwoTxOneUnknown,
    RevertedWithFees {
        actual_fee_wei: String,
    },
    ReorgAfterConfirm,
    ForkResetSameChainId {
        new_instance_gen: String,
    },
    TorRouteUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerPreparedAck {
    pub attempt_id: String,
    pub opaque_ref: String,
    pub expected_tx_refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerAttemptState {
    pub attempt_id: String,
    pub session_gen: u64,
    pub opaque_ref: String,
    pub expected_tx_refs: Vec<String>,
    pub dispatched: bool,
    pub observations: Vec<TxObservation>,
    pub chain_instance_gen: String,
}

pub struct FakeCustodyWorker {
    conn: Connection,
    min_valid_session_gen: u64,
    broadcast_count: u64,
}

impl FakeCustodyWorker {
    pub fn open(path: &Path) -> Result<Self, WorkerError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS worker_meta (
                key TEXT PRIMARY KEY,
                value INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS prepared_attempts (
                attempt_id TEXT PRIMARY KEY,
                session_gen INTEGER NOT NULL,
                scope_digest TEXT NOT NULL,
                opaque_ref TEXT NOT NULL,
                expected_tx_refs_json TEXT NOT NULL,
                dispatched INTEGER NOT NULL DEFAULT 0,
                observations_json TEXT NOT NULL,
                chain_instance_gen TEXT NOT NULL,
                reorg_pending INTEGER NOT NULL DEFAULT 0
             );",
        )?;
        let min_gen: u64 = conn
            .query_row(
                "SELECT value FROM worker_meta WHERE key = 'min_session_gen'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(1) as u64;
        let bc: u64 = conn
            .query_row(
                "SELECT value FROM worker_meta WHERE key = 'broadcast_count'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0) as u64;
        Ok(Self {
            conn,
            min_valid_session_gen: min_gen,
            broadcast_count: bc,
        })
    }

    pub fn broadcast_count(&self) -> u64 {
        self.broadcast_count
    }

    pub fn fence_session(&mut self, new_min_session_gen: u64) -> Result<(), WorkerError> {
        if new_min_session_gen > self.min_valid_session_gen {
            self.min_valid_session_gen = new_min_session_gen;
            self.conn.execute(
                "INSERT INTO worker_meta (key, value) VALUES ('min_session_gen', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![self.min_valid_session_gen as i64],
            )?;
        }
        Ok(())
    }

    /// Step 4: Idempotently prepares and durably persists signed work without broadcasting.
    pub fn prepare_in_custody(
        &mut self,
        attempt_id: &str,
        session_gen: u64,
        scope_digest: &str,
        chain_instance_gen: &str,
        tx_count: usize,
        behavior: &WorkerPrepBehavior,
    ) -> Result<WorkerPreparedAck, WorkerError> {
        if session_gen < self.min_valid_session_gen {
            return Err(WorkerError::SessionFenced {
                provided: session_gen,
                min_valid: self.min_valid_session_gen,
            });
        }
        if let Some(existing) = self.query_by_attempt_id(attempt_id)? {
            return Ok(WorkerPreparedAck {
                attempt_id: existing.attempt_id,
                opaque_ref: existing.opaque_ref,
                expected_tx_refs: existing.expected_tx_refs,
            });
        }
        if matches!(behavior, WorkerPrepBehavior::FailBeforePersist) {
            return Err(WorkerError::PrepFailed(
                "injected fault before custody persistence".into(),
            ));
        }

        let tag =
            hex::encode(&Sha256::digest(format!("{attempt_id}:{scope_digest}")).as_slice()[..8]);
        let opaque_ref = format!("fake-custody-ref-{tag}");
        let count = tx_count.max(1);
        let expected_tx_refs: Vec<String> = (0..count)
            .map(|idx| format!("0xfake{tag}{idx:02x}"))
            .collect();
        let initial_obs: Vec<TxObservation> = expected_tx_refs
            .iter()
            .map(|r| TxObservation {
                tx_ref: r.clone(),
                status: TxStatus::PreparedNotSent,
                status_message: "Signed in fake custody worker; not yet broadcast.".into(),
                block_ref: None,
                fee_charged: None,
                principal_settled: false,
                receipt_verified: false,
            })
            .collect();

        self.conn.execute(
            "INSERT INTO prepared_attempts (
                attempt_id, session_gen, scope_digest, opaque_ref,
                expected_tx_refs_json, dispatched, observations_json, chain_instance_gen, reorg_pending
             ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, 0)",
            params![
                attempt_id,
                session_gen as i64,
                scope_digest,
                opaque_ref,
                serde_json::to_string(&expected_tx_refs)?,
                serde_json::to_string(&initial_obs)?,
                chain_instance_gen,
            ],
        )?;

        if matches!(behavior, WorkerPrepBehavior::PersistThenDropReply) {
            return Err(WorkerError::PrepReplyLost {
                attempt_id: attempt_id.to_owned(),
            });
        }
        Ok(WorkerPreparedAck {
            attempt_id: attempt_id.to_owned(),
            opaque_ref,
            expected_tx_refs,
        })
    }

    /// Queries the worker's own durable store by `attempt_id` for crash/lost-reply recovery.
    pub fn query_by_attempt_id(
        &self,
        attempt_id: &str,
    ) -> Result<Option<WorkerAttemptState>, WorkerError> {
        let row: Option<(String, i64, String, String, i64, String, String)> = self
            .conn
            .query_row(
                "SELECT attempt_id, session_gen, opaque_ref, expected_tx_refs_json,
                        dispatched, observations_json, chain_instance_gen
                 FROM prepared_attempts WHERE attempt_id = ?1",
                params![attempt_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((aid, sgen, oref, refs_json, disp, obs_json, inst)) => {
                Ok(Some(WorkerAttemptState {
                    attempt_id: aid,
                    session_gen: sgen as u64,
                    opaque_ref: oref,
                    expected_tx_refs: serde_json::from_str(&refs_json)?,
                    dispatched: disp != 0,
                    observations: serde_json::from_str(&obs_json)?,
                    chain_instance_gen: inst,
                }))
            }
        }
    }

    /// Step 5/6: Dispatches an already-prepared artifact once, fenced by `session_gen`.
    pub fn dispatch_prepared(
        &mut self,
        attempt_id: &str,
        session_gen: u64,
        behavior: &WorkerDispatchBehavior,
    ) -> Result<Vec<TxObservation>, WorkerError> {
        if session_gen < self.min_valid_session_gen {
            return Err(WorkerError::SessionFenced {
                provided: session_gen,
                min_valid: self.min_valid_session_gen,
            });
        }
        let existing = self
            .query_by_attempt_id(attempt_id)?
            .ok_or_else(|| WorkerError::AttemptNotPrepared(attempt_id.to_owned()))?;
        if existing.dispatched {
            // Idempotent: never broadcast twice for the same attempt_id.
            return Ok(existing.observations);
        }
        match behavior {
            WorkerDispatchBehavior::FailBeforeSend => {
                return Err(WorkerError::DispatchFailedBeforeSend(
                    "injected fault before fake network send".into(),
                ));
            }
            WorkerDispatchBehavior::TorRouteUnavailable => {
                return Err(WorkerError::TorUnavailable);
            }
            _ => {}
        }

        let fee_standard = AssetAmount::new(
            "eip155:31337",
            "native:demo-eth",
            Some("Demo ETH".into()),
            "18000000000000",
            18,
            PrecisionProvenance::VerifiedFixture,
        )
        .expect("valid fake fee");

        let mut reorg_pending = 0i64;
        let mut effective_inst = existing.chain_instance_gen.clone();
        let obs: Vec<TxObservation> = match behavior {
            WorkerDispatchBehavior::NormalConfirmed | WorkerDispatchBehavior::SendThenDropReply => {
                existing
                    .expected_tx_refs
                    .iter()
                    .map(|r| TxObservation {
                        tx_ref: r.clone(),
                        status: TxStatus::Confirmed,
                        status_message: "Simulated confirmation recorded at fixture block #101."
                            .into(),
                        block_ref: Some("fixture-block:101".into()),
                        fee_charged: Some(fee_standard.clone()),
                        principal_settled: true,
                        receipt_verified: true,
                    })
                    .collect()
            }
            WorkerDispatchBehavior::PartialTwoTxOneUnknown => {
                let mut refs = existing.expected_tx_refs.clone();
                if refs.len() < 2 {
                    refs.push(format!("{}-tx2", refs[0]));
                }
                vec![
                    TxObservation {
                        tx_ref: refs[0].clone(),
                        status: TxStatus::Submitted,
                        status_message: "First transaction submitted; awaiting confirmation."
                            .into(),
                        block_ref: None,
                        fee_charged: Some(fee_standard.clone()),
                        principal_settled: false,
                        receipt_verified: false,
                    },
                    TxObservation {
                        tx_ref: refs[1].clone(),
                        status: TxStatus::OutcomeUnknown,
                        status_message: UNCERTAIN_DISPATCH_MESSAGE.into(),
                        block_ref: None,
                        fee_charged: None,
                        principal_settled: false,
                        receipt_verified: false,
                    },
                ]
            }
            WorkerDispatchBehavior::RevertedWithFees { actual_fee_wei } => {
                let rev_fee = AssetAmount::new(
                    "eip155:31337",
                    "native:demo-eth",
                    Some("Demo ETH".into()),
                    actual_fee_wei,
                    18,
                    PrecisionProvenance::VerifiedFixture,
                )
                .unwrap_or(fee_standard.clone());
                existing
                    .expected_tx_refs
                    .iter()
                    .map(|r| TxObservation {
                        tx_ref: r.clone(),
                        status: TxStatus::RevertedWithFees,
                        status_message: "Transaction reverted on chain; network fee was charged."
                            .into(),
                        block_ref: Some("fixture-block:101".into()),
                        fee_charged: Some(rev_fee.clone()),
                        principal_settled: false,
                        receipt_verified: true,
                    })
                    .collect()
            }
            WorkerDispatchBehavior::ReorgAfterConfirm => {
                reorg_pending = 1;
                existing
                    .expected_tx_refs
                    .iter()
                    .map(|r| TxObservation {
                        tx_ref: r.clone(),
                        status: TxStatus::Confirmed,
                        status_message: "Included at fixture block #101 (awaiting finality)."
                            .into(),
                        block_ref: Some("fixture-block:101".into()),
                        fee_charged: Some(fee_standard.clone()),
                        principal_settled: true,
                        receipt_verified: true,
                    })
                    .collect()
            }
            WorkerDispatchBehavior::ForkResetSameChainId { new_instance_gen } => {
                effective_inst = new_instance_gen.clone();
                existing
                    .expected_tx_refs
                    .iter()
                    .map(|r| TxObservation {
                        tx_ref: r.clone(),
                        status: TxStatus::OutcomeUnknown,
                        status_message: format!(
                            "Local chain instance reset ({new_instance_gen}). {UNCERTAIN_DISPATCH_MESSAGE}"
                        ),
                        block_ref: None,
                        fee_charged: None,
                        principal_settled: false,
                        receipt_verified: false,
                    })
                    .collect()
            }
            WorkerDispatchBehavior::FailBeforeSend
            | WorkerDispatchBehavior::TorRouteUnavailable => {
                unreachable!()
            }
        };

        self.broadcast_count = self.broadcast_count.saturating_add(1);
        self.conn.execute(
            "INSERT INTO worker_meta (key, value) VALUES ('broadcast_count', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![self.broadcast_count as i64],
        )?;
        self.conn.execute(
            "UPDATE prepared_attempts SET
                dispatched = 1,
                observations_json = ?2,
                chain_instance_gen = ?3,
                reorg_pending = ?4
             WHERE attempt_id = ?1",
            params![
                attempt_id,
                serde_json::to_string(&obs)?,
                effective_inst,
                reorg_pending,
            ],
        )?;

        if matches!(behavior, WorkerDispatchBehavior::SendThenDropReply) {
            return Err(WorkerError::DispatchReplyLost {
                attempt_id: attempt_id.to_owned(),
            });
        }
        Ok(obs)
    }

    /// Simulates a subsequent observation check (triggering reorg disappearance if scheduled).
    pub fn observe_attempt(
        &mut self,
        attempt_id: &str,
        current_chain_instance_gen: &str,
    ) -> Result<Option<(Vec<TxObservation>, String)>, WorkerError> {
        let row: Option<(String, String, i64, i64)> = self
            .conn
            .query_row(
                "SELECT observations_json, chain_instance_gen, dispatched, reorg_pending
                 FROM prepared_attempts WHERE attempt_id = ?1",
                params![attempt_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((obs_json, stored_inst, dispatched, reorg_pending)) = row else {
            return Ok(None);
        };
        let mut obs: Vec<TxObservation> = serde_json::from_str(&obs_json)?;
        if dispatched != 0 && reorg_pending != 0 {
            for t in &mut obs {
                t.status = TxStatus::ReorgedMissing;
                t.status_message =
                    "Previously observed receipt disappeared after a chain reorg. Check status before trying again."
                        .into();
                t.block_ref = None;
                t.principal_settled = false;
                t.receipt_verified = false;
            }
            self.conn.execute(
                "UPDATE prepared_attempts SET observations_json = ?2, reorg_pending = 0
                 WHERE attempt_id = ?1",
                params![attempt_id, serde_json::to_string(&obs)?],
            )?;
            return Ok(Some((obs, stored_inst)));
        }
        if dispatched != 0 && stored_inst != current_chain_instance_gen {
            for t in &mut obs {
                t.status = TxStatus::OutcomeUnknown;
                t.status_message = format!(
                    "Chain fork/instance changed ({stored_inst} -> {current_chain_instance_gen}). {UNCERTAIN_DISPATCH_MESSAGE}"
                );
                t.principal_settled = false;
                t.receipt_verified = false;
            }
            return Ok(Some((obs, current_chain_instance_gen.to_owned())));
        }
        Ok(Some((obs, stored_inst)))
    }
}
