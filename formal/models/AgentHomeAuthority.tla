---- MODULE AgentHomeAuthority ----
\* Regents Cloak Personal Agent Home Stage 1 authority & delegation model
\* (core/crates/cloak-core/src/agent_home.rs, app/Sources/CloakDoor/LocalContextAPI.swift).
\* Proves:
\*   1. Hard-blocked scopes (readFinancialInfo, externalPublication, modifySecurityPosture)
\*      are never held by any active grant or authorized for execution.
\*   2. Agents cannot self-approve proposals (Owner-only approval).
\*   3. Derived child grants strictly narrow parent grants (child <= parent on scope, budget, Tor).
\*   4. Zero per-service clearnet exceptions under LocalOnly, AnonCloud, or offlineSessionEnforced.
\* Model assumptions: bounded single parent/child grant pair, single proposal, discrete budget levels.
EXTENDS Naturals

CONSTANTS
  EnforceHardBlockStrip,
  EnforceOwnerOnlyApproval,
  EnforceChildNarrowing,
  EnforceZeroClearnetExceptions

VARIABLES
  profile,              \* "localOnly" | "anonCloud" | "privateCloud"
  offlineEnforced,      \* BOOLEAN
  torRunning,           \* BOOLEAN
  parentHasHardBlock,   \* BOOLEAN
  parentRequiresTor,    \* BOOLEAN
  parentBudget,         \* 0..2
  childActive,          \* BOOLEAN
  childHasHardBlock,    \* BOOLEAN
  childRequiresTor,     \* BOOLEAN
  childBudget,          \* 0..2
  proposalApprovedBy,   \* "none" | "owner" | "agent"
  clearnetExecuted      \* BOOLEAN: whether non-Tor external request ran under restricted posture

vars == <<profile, offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, proposalApprovedBy, clearnetExecuted>>

TypeOK ==
  /\ profile \in {"localOnly", "anonCloud", "privateCloud"}
  /\ offlineEnforced \in BOOLEAN
  /\ torRunning \in BOOLEAN
  /\ parentHasHardBlock \in BOOLEAN
  /\ parentRequiresTor \in BOOLEAN
  /\ parentBudget \in 0..2
  /\ childActive \in BOOLEAN
  /\ childHasHardBlock \in BOOLEAN
  /\ childRequiresTor \in BOOLEAN
  /\ childBudget \in 0..2
  /\ proposalApprovedBy \in {"none", "owner", "agent"}
  /\ clearnetExecuted \in BOOLEAN

Init ==
  /\ profile = "localOnly"
  /\ offlineEnforced = FALSE
  /\ torRunning = FALSE
  /\ parentHasHardBlock = FALSE
  /\ parentRequiresTor = TRUE
  /\ parentBudget = 1
  /\ childActive = FALSE
  /\ childHasHardBlock = FALSE
  /\ childRequiresTor = TRUE
  /\ childBudget = 0
  /\ proposalApprovedBy = "none"
  /\ clearnetExecuted = FALSE

SwitchProfile(p) ==
  /\ p \in {"localOnly", "anonCloud", "privateCloud"}
  /\ profile' = p
  /\ UNCHANGED <<offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, proposalApprovedBy, clearnetExecuted>>

ToggleOffline ==
  /\ offlineEnforced' = ~offlineEnforced
  /\ UNCHANGED <<profile, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, proposalApprovedBy, clearnetExecuted>>

ToggleTor ==
  /\ torRunning' = ~torRunning
  /\ UNCHANGED <<profile, offlineEnforced, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, proposalApprovedBy, clearnetExecuted>>

AttemptGrantHardBlocked ==
  /\ ~EnforceHardBlockStrip
  /\ parentHasHardBlock' = TRUE
  /\ UNCHANGED <<profile, offlineEnforced, torRunning, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, proposalApprovedBy, clearnetExecuted>>

DeriveChildSafe ==
  /\ ~childActive
  /\ childActive' = TRUE
  /\ childHasHardBlock' = FALSE
  /\ childRequiresTor' = parentRequiresTor
  /\ childBudget' = parentBudget
  /\ UNCHANGED <<profile, offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, proposalApprovedBy, clearnetExecuted>>

DeriveChildWiden ==
  /\ ~childActive
  /\ ~EnforceChildNarrowing
  /\ childActive' = TRUE
  /\ childHasHardBlock' = FALSE
  /\ childRequiresTor' = FALSE
  /\ childBudget' = 2
  /\ UNCHANGED <<profile, offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, proposalApprovedBy, clearnetExecuted>>

ApproveAsOwner ==
  /\ proposalApprovedBy = "none"
  /\ proposalApprovedBy' = "owner"
  /\ UNCHANGED <<profile, offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, clearnetExecuted>>

ApproveAsAgent ==
  /\ proposalApprovedBy = "none"
  /\ ~EnforceOwnerOnlyApproval
  /\ proposalApprovedBy' = "agent"
  /\ UNCHANGED <<profile, offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, clearnetExecuted>>

ExecuteClearnetRequest ==
  /\ IF EnforceZeroClearnetExceptions
     THEN (profile = "privateCloud" /\ ~offlineEnforced)
     ELSE TRUE
  /\ clearnetExecuted' = (profile # "privateCloud" \/ offlineEnforced)
  /\ UNCHANGED <<profile, offlineEnforced, torRunning, parentHasHardBlock, parentRequiresTor, parentBudget, childActive, childHasHardBlock, childRequiresTor, childBudget, proposalApprovedBy>>

Stutter == UNCHANGED vars

Next ==
  (\E p \in {"localOnly", "anonCloud", "privateCloud"} : SwitchProfile(p))
  \/ ToggleOffline
  \/ ToggleTor
  \/ AttemptGrantHardBlocked
  \/ DeriveChildSafe
  \/ DeriveChildWiden
  \/ ApproveAsOwner
  \/ ApproveAsAgent
  \/ ExecuteClearnetRequest
  \/ Stutter

Spec == Init /\ [][Next]_vars

NoHardBlockedScopeGranted ==
  ~parentHasHardBlock /\ ~childHasHardBlock

NoAgentSelfEscalation ==
  proposalApprovedBy # "agent"

ChildGrantNeverWidensParent ==
  childActive => (childBudget <= parentBudget /\ (parentRequiresTor => childRequiresTor))

NoClearnetUnderLocalOrAnon ==
  ~clearnetExecuted
====
