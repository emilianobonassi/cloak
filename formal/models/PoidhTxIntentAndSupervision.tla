---- MODULE PoidhTxIntentAndSupervision ----
(***************************************************************************)
(* Regents Cloak POIDH v3 Transaction Supervision, JCS Intent Binding,     *)
(* Atomic Pre-Dispatch Op Journal & Read-Only MCP Boundary.                *)
(*                                                                         *)
(* Code-mapped to:                                                         *)
(*   - core/crates/cloak-core/src/poidh/tx.rs                              *)
(*     (prepare_poidh_tx, execute_prepared_poidh_tx, reconcile_poidh_op,   *)
(*      try_mutate_and_persist, is_allowed_v3_selector)                    *)
(*   - core/crates/cloak-core/src/poidh/mcp.rs (dispatch_poidh_mcp_tool)   *)
(*   - app/Sources/CloakChat/PoidhStore.swift                              *)
(*     (OwnerAuth.authenticateForSigning(..., bypassGrace: true))          *)
(*                                                                         *)
(* Planted-bug failure modes captured:                                     *)
(*   1. EnforceHumanAndIntentMatch = FALSE:                                *)
(*      Signing/broadcasting without human biometric approval, after quote *)
(*      expiry, with tampered JCS intent hash, or outside the v3 selector  *)
(*      allowlist breaks NoSignWithoutHumanAndIntentMatch.                 *)
(*   2. EnforceSingleDispatch = FALSE:                                     *)
(*      Re-signing/re-broadcasting an op already in Dispatching/Submitted  *)
(*      breaks NoDoubleDispatchOrReSign.                                   *)
(*   3. EnforceTerminalMonotonicity = FALSE:                               *)
(*      A lagging RPC reply or stale reconcile overwriting Confirmed or    *)
(*      Reverted breaks NoTerminalStateRegression.                         *)
(*   4. EnforceMcpReadOnly = FALSE:                                        *)
(*      An MCP tool call triggering signing/broadcast without foreground   *)
(*      human approval breaks NoMcpAutoSigning.                            *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  EnforceHumanAndIntentMatch,
  EnforceSingleDispatch,
  EnforceTerminalMonotonicity,
  EnforceMcpReadOnly

OpStatuses == {
  "none", "prepared", "dispatching", "submitted",
  "confirmed", "reverted", "failedPreSend"
}

VARIABLES
  opStatus,
  humanApproved,
  intentTampered,
  quoteExpired,
  selectorAllowed,
  broadcastCount,
  laggingReplyPending,
  mcpCalled,
  unboundSignViol,
  doubleDispatchViol,
  terminalRegressViol,
  mcpAutoSignViol

vars == <<
  opStatus, humanApproved, intentTampered, quoteExpired, selectorAllowed,
  broadcastCount, laggingReplyPending, mcpCalled,
  unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol
>>

TypeOK ==
  /\ opStatus \in OpStatuses
  /\ humanApproved \in BOOLEAN
  /\ intentTampered \in BOOLEAN
  /\ quoteExpired \in BOOLEAN
  /\ selectorAllowed \in BOOLEAN
  /\ broadcastCount \in 0..2
  /\ laggingReplyPending \in BOOLEAN
  /\ mcpCalled \in BOOLEAN
  /\ unboundSignViol \in BOOLEAN
  /\ doubleDispatchViol \in BOOLEAN
  /\ terminalRegressViol \in BOOLEAN
  /\ mcpAutoSignViol \in BOOLEAN

Init ==
  /\ opStatus = "none"
  /\ humanApproved = FALSE
  /\ intentTampered = FALSE
  /\ quoteExpired = FALSE
  /\ selectorAllowed = TRUE
  /\ broadcastCount = 0
  /\ laggingReplyPending = FALSE
  /\ mcpCalled = FALSE
  /\ unboundSignViol = FALSE
  /\ doubleDispatchViol = FALSE
  /\ terminalRegressViol = FALSE
  /\ mcpAutoSignViol = FALSE

PrepareValidTx ==
  /\ opStatus = "none"
  /\ opStatus' = "prepared"
  /\ humanApproved' = FALSE
  /\ intentTampered' = FALSE
  /\ quoteExpired' = FALSE
  /\ selectorAllowed' = TRUE
  /\ UNCHANGED <<broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

PrepareBadSelectorTx ==
  /\ opStatus = "none"
  /\ opStatus' = "prepared"
  /\ humanApproved' = FALSE
  /\ intentTampered' = FALSE
  /\ quoteExpired' = FALSE
  /\ selectorAllowed' = FALSE
  /\ UNCHANGED <<broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

HumanBiometricApprove ==
  /\ opStatus = "prepared"
  /\ ~humanApproved
  /\ humanApproved' = TRUE
  /\ UNCHANGED <<opStatus, intentTampered, quoteExpired, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

TamperPersistedIntent ==
  /\ opStatus = "prepared"
  /\ ~intentTampered
  /\ intentTampered' = TRUE
  /\ UNCHANGED <<opStatus, humanApproved, quoteExpired, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

ExpirePreparedQuote ==
  /\ opStatus = "prepared"
  /\ ~quoteExpired
  /\ quoteExpired' = TRUE
  /\ UNCHANGED <<opStatus, humanApproved, intentTampered, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

DiscardInvalidPrepared ==
  /\ opStatus = "prepared"
  /\ (intentTampered \/ quoteExpired \/ ~selectorAllowed)
  /\ opStatus' = "failedPreSend"
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

\* Atomic Prepared -> Dispatching journal commit before eth_sendRawTransaction.
ExecuteTx ==
  /\ opStatus \in {"prepared", "dispatching", "submitted"}
  /\ broadcastCount < 2
  /\ (EnforceSingleDispatch => (opStatus = "prepared" /\ broadcastCount = 0))
  /\ (EnforceHumanAndIntentMatch => (humanApproved /\ ~intentTampered /\ ~quoteExpired /\ selectorAllowed))
  /\ opStatus' = "dispatching"
  /\ broadcastCount' = broadcastCount + 1
  /\ laggingReplyPending' = TRUE
  /\ unboundSignViol' = (unboundSignViol \/ ~humanApproved \/ intentTampered \/ quoteExpired \/ ~selectorAllowed)
  /\ doubleDispatchViol' = (doubleDispatchViol \/ opStatus /= "prepared" \/ broadcastCount > 0)
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, mcpCalled, terminalRegressViol, mcpAutoSignViol>>

RpcAcceptedToMempool ==
  /\ opStatus = "dispatching"
  /\ opStatus' = "submitted"
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

RpcRejectPreSend ==
  /\ opStatus = "dispatching"
  /\ opStatus' = "failedPreSend"
  /\ laggingReplyPending' = FALSE
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, broadcastCount, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

ReconcileConfirmed ==
  /\ opStatus \in {"dispatching", "submitted"}
  /\ opStatus' = "confirmed"
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

ReconcileReverted ==
  /\ opStatus \in {"dispatching", "submitted"}
  /\ opStatus' = "reverted"
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, broadcastCount, laggingReplyPending, mcpCalled, unboundSignViol, doubleDispatchViol, terminalRegressViol, mcpAutoSignViol>>

\* Lagging broadcast reply or stale RPC reconcile arriving after Confirmed/Reverted.
LaggingRpcWriteAfterTerminal ==
  /\ opStatus \in {"confirmed", "reverted"}
  /\ laggingReplyPending
  /\ laggingReplyPending' = FALSE
  /\ IF EnforceTerminalMonotonicity THEN
       UNCHANGED <<opStatus, terminalRegressViol>>
     ELSE
       /\ opStatus' = "submitted"
       /\ terminalRegressViol' = TRUE
  /\ UNCHANGED <<humanApproved, intentTampered, quoteExpired, selectorAllowed, broadcastCount, mcpCalled, unboundSignViol, doubleDispatchViol, mcpAutoSignViol>>

\* Agent invoking cloak_poidh_* over Cloak Door MCP must remain strictly read-only.
McpToolInvoke ==
  /\ ~mcpCalled
  /\ mcpCalled' = TRUE
  /\ IF EnforceMcpReadOnly THEN
       UNCHANGED <<broadcastCount, mcpAutoSignViol>>
     ELSE
       /\ broadcastCount < 2
       /\ broadcastCount' = broadcastCount + 1
       /\ mcpAutoSignViol' = TRUE
  /\ UNCHANGED <<opStatus, humanApproved, intentTampered, quoteExpired, selectorAllowed, laggingReplyPending, unboundSignViol, doubleDispatchViol, terminalRegressViol>>

TerminalIdle ==
  /\ opStatus \in {"confirmed", "reverted", "failedPreSend"}
  /\ ~laggingReplyPending
  /\ UNCHANGED vars

Next ==
  \/ PrepareValidTx
  \/ PrepareBadSelectorTx
  \/ HumanBiometricApprove
  \/ TamperPersistedIntent
  \/ ExpirePreparedQuote
  \/ DiscardInvalidPrepared
  \/ ExecuteTx
  \/ RpcAcceptedToMempool
  \/ RpcRejectPreSend
  \/ ReconcileConfirmed
  \/ ReconcileReverted
  \/ LaggingRpcWriteAfterTerminal
  \/ McpToolInvoke
  \/ TerminalIdle

ProgressAction ==
  RpcRejectPreSend \/ ReconcileConfirmed \/ ReconcileReverted

Spec ==
  /\ Init
  /\ [][Next]_vars
  /\ WF_vars(ProgressAction)

\* --- Safety Invariants ---

NoSignWithoutHumanAndIntentMatch ==
  ~unboundSignViol

NoDoubleDispatchOrReSign ==
  ~doubleDispatchViol /\ (EnforceMcpReadOnly => broadcastCount <= 1)

NoTerminalStateRegression ==
  ~terminalRegressViol

NoMcpAutoSigning ==
  ~mcpAutoSignViol

\* --- Liveness Property ---

DispatchedOpEventuallyTerminates ==
  [](opStatus \in {"dispatching", "submitted"}
     => <>(opStatus \in {"confirmed", "reverted", "failedPreSend"}))
====
