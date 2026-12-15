---- MODULE YukonPublishFSM ----
(***************************************************************************)
(* Regents Cloak Yukon Candidate Freeze, ApprovalBindingV3, Single-Dispatch*)
(* and Ambiguous-Outcome Reconciliation FSM                                *)
(* (core/crates/cloak-core/src/yukon_ops.rs).                              *)
(*                                                                         *)
(* Models the exact safety invariants required by Cloak's Yukon spec:      *)
(*   1. AtMostOnceDispatch: persisted single-dispatch lock guarantees      *)
(*      dispatchCount <= 1 across double-clicks, timeouts, and crashes.    *)
(*   2. NoDispatchWithTamperedCandidate: mutating any outgoing file or     *)
(*      note after approval invalidates dispatch fail-closed.              *)
(*   3. NoDispatchWithoutVerifiedTraceAndPosture: dispatch requires        *)
(*      verified trace-capture off, PrivateCloud posture, and matching     *)
(*      PolicyEpoch.                                                       *)
(*   4. WithdrawnNeverDispatched: local withdrawal cannot rewrite or       *)
(*      cancel an already-dispatched attempt.                              *)
(*                                                                         *)
(* Toggle guard constants to reproduce planted bugs:                       *)
(*   EnforceSingleDispatch  = FALSE -> breaks AtMostOnceDispatch           *)
(*   EnforceArtifactMatch   = FALSE -> breaks NoDispatchWithTampered...    *)
(*   EnforcePostureAndTrace = FALSE -> breaks NoDispatchWithoutVerified... *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  EnforceSingleDispatch,
  EnforceArtifactMatch,
  EnforcePostureAndTrace

Phases == {
  "staged", "pendingReview", "approved", "dispatched", "checking",
  "needsAttention", "accepted", "rejected", "promoted", "cancelled", "withdrawn"
}

Postures == {"privateCloud", "localOnly"}

VARIABLES
  phase,
  liveHash,
  approvedHash,
  liveEpoch,
  approvedEpoch,
  posture,
  traceOff,
  dispatchCount,
  dispatchedTampered,
  dispatchedUnsafePosture

vars == <<
  phase, liveHash, approvedHash, liveEpoch, approvedEpoch,
  posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture
>>

TypeOK ==
  /\ phase \in Phases
  /\ liveHash \in 1..2
  /\ approvedHash \in 0..2
  /\ liveEpoch \in 1..2
  /\ approvedEpoch \in 0..2
  /\ posture \in Postures
  /\ traceOff \in BOOLEAN
  /\ dispatchCount \in 0..2
  /\ dispatchedTampered \in BOOLEAN
  /\ dispatchedUnsafePosture \in BOOLEAN

Init ==
  /\ phase = "staged"
  /\ liveHash = 1
  /\ approvedHash = 0
  /\ liveEpoch = 1
  /\ approvedEpoch = 0
  /\ posture = "privateCloud"
  /\ traceOff \in BOOLEAN
  /\ dispatchCount = 0
  /\ dispatchedTampered = FALSE
  /\ dispatchedUnsafePosture = FALSE

Propose ==
  /\ phase = "staged"
  /\ phase' = "pendingReview"
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

Approve ==
  /\ phase = "pendingReview"
  /\ posture = "privateCloud"
  /\ phase' = "approved"
  /\ approvedHash' = liveHash
  /\ approvedEpoch' = liveEpoch
  /\ UNCHANGED <<liveHash, liveEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

EditCandidate ==
  /\ phase \in {"staged", "pendingReview", "approved"}
  /\ liveHash = 1
  /\ liveHash' = 2
  /\ UNCHANGED <<phase, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

DriftPosture ==
  /\ posture = "privateCloud"
  /\ posture' = "localOnly"
  /\ liveEpoch' = 2
  /\ UNCHANGED <<phase, liveHash, approvedHash, approvedEpoch, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

EnableTraceOff ==
  /\ ~traceOff
  /\ traceOff' = TRUE
  /\ UNCHANGED <<phase, liveHash, approvedHash, liveEpoch, approvedEpoch, posture, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

Dispatch ==
  /\ (phase = "approved" \/ (~EnforceSingleDispatch /\ phase \in {"dispatched", "checking"}))
  /\ dispatchCount < 2
  /\ (EnforceSingleDispatch => dispatchCount = 0)
  /\ (EnforceArtifactMatch => (approvedHash # 0 /\ approvedHash = liveHash))
  /\ (EnforcePostureAndTrace => (traceOff /\ posture = "privateCloud" /\ approvedEpoch # 0 /\ approvedEpoch = liveEpoch))
  /\ phase' = "dispatched"
  /\ dispatchCount' = dispatchCount + 1
  /\ dispatchedTampered' = (dispatchedTampered \/ approvedHash # liveHash)
  /\ dispatchedUnsafePosture' = (dispatchedUnsafePosture \/ ~traceOff \/ posture # "privateCloud" \/ approvedEpoch # liveEpoch)
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff>>

TimeoutOrCrash ==
  /\ phase = "dispatched"
  /\ phase' = "checking"
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

ReconcileFound ==
  /\ phase \in {"dispatched", "checking", "needsAttention"}
  /\ phase' \in {"accepted", "rejected", "promoted", "cancelled"}
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

ReconcileAmbiguous ==
  /\ phase \in {"dispatched", "checking"}
  /\ phase' = "needsAttention"
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

ManualResolve ==
  /\ phase = "needsAttention"
  /\ phase' \in {"checking", "cancelled"}
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

PromoteAccepted ==
  /\ phase = "accepted"
  /\ phase' = "promoted"
  /\ UNCHANGED <<liveHash, approvedHash, liveEpoch, approvedEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

Withdraw ==
  /\ phase \in {"staged", "pendingReview", "approved"}
  /\ dispatchCount = 0
  /\ phase' = "withdrawn"
  /\ approvedHash' = 0
  /\ approvedEpoch' = 0
  /\ UNCHANGED <<liveHash, liveEpoch, posture, traceOff, dispatchCount, dispatchedTampered, dispatchedUnsafePosture>>

Done ==
  /\ phase \in {"accepted", "rejected", "promoted", "cancelled", "withdrawn"}
  /\ UNCHANGED vars

Next ==
  \/ Propose
  \/ Approve
  \/ EditCandidate
  \/ DriftPosture
  \/ EnableTraceOff
  \/ Dispatch
  \/ TimeoutOrCrash
  \/ ReconcileFound
  \/ ReconcileAmbiguous
  \/ ManualResolve
  \/ PromoteAccepted
  \/ Withdraw
  \/ Done

Spec == Init /\ [][Next]_vars

AtMostOnceDispatch == dispatchCount <= 1
NoDispatchWithTamperedCandidate == ~dispatchedTampered
NoDispatchWithoutVerifiedTraceAndPosture == ~dispatchedUnsafePosture
WithdrawnNeverDispatched == (phase = "withdrawn") => (dispatchCount = 0)

====
