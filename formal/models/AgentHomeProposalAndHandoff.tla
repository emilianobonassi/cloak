---- MODULE AgentHomeProposalAndHandoff ----
\* Regents Cloak Personal Agent Home Stage 2 exact-epoch proposal approval, verified
\* two-agent handoff delivery, and honest job stop confirmation
\* (core/crates/cloak-core/src/agent_home.rs).
\* Proves:
\*   1. Proposals are never committed after policyEpoch or pack state snapshot drift.
\*   2. Agent #2 never receives a handoff whose on-disk SHA-256 was tampered or contains secrets.
\*   3. Durable jobs never report "stopped" unless stop confirmation actually occurred.
\* Model assumptions: bounded single proposal, single handoff artifact, two policy epochs,
\* and abstract OS file operations; does NOT model kernel filesystem internals.
EXTENDS Naturals

CONSTANTS
  EnforceExactEpochCommit,
  EnforceHandoffReadVerify,
  EnforceHonestStopConfirm

VARIABLES
  liveEpoch,          \* 1..2 monotonic policy epoch
  livePackVersion,    \* 1..2 monotonic pack state snapshot version
  proposalExists,     \* BOOLEAN
  proposalEpoch,      \* 0..2
  proposalPackVer,    \* 0..2
  committedOnDrift,   \* BOOLEAN: bad commit occurred when epoch or pack version drifted
  artifactCommitted,  \* BOOLEAN
  artifactTampered,   \* BOOLEAN: external disk tamper or secret injection after commit
  deliveredTampered,  \* BOOLEAN: bad delivery of tampered handoff to Agent #2
  jobState,           \* "running" | "stopRequested" | "stopUnconfirmed" | "stopped"
  stopConfirmed       \* BOOLEAN

vars == <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, jobState, stopConfirmed>>

TypeOK ==
  /\ liveEpoch \in 1..2
  /\ livePackVersion \in 1..2
  /\ proposalExists \in BOOLEAN
  /\ proposalEpoch \in 0..2
  /\ proposalPackVer \in 0..2
  /\ committedOnDrift \in BOOLEAN
  /\ artifactCommitted \in BOOLEAN
  /\ artifactTampered \in BOOLEAN
  /\ deliveredTampered \in BOOLEAN
  /\ jobState \in {"running", "stopRequested", "stopUnconfirmed", "stopped"}
  /\ stopConfirmed \in BOOLEAN

Init ==
  /\ liveEpoch = 1
  /\ livePackVersion = 1
  /\ proposalExists = FALSE
  /\ proposalEpoch = 0
  /\ proposalPackVer = 0
  /\ committedOnDrift = FALSE
  /\ artifactCommitted = FALSE
  /\ artifactTampered = FALSE
  /\ deliveredTampered = FALSE
  /\ jobState = "running"
  /\ stopConfirmed = FALSE

RehearseProposal ==
  /\ ~proposalExists
  /\ proposalExists' = TRUE
  /\ proposalEpoch' = liveEpoch
  /\ proposalPackVer' = livePackVersion
  /\ UNCHANGED <<liveEpoch, livePackVersion, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, jobState, stopConfirmed>>

BumpPolicyEpoch ==
  /\ liveEpoch = 1
  /\ liveEpoch' = 2
  /\ UNCHANGED <<livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, jobState, stopConfirmed>>

BumpPackVersion ==
  /\ livePackVersion = 1
  /\ livePackVersion' = 2
  /\ UNCHANGED <<liveEpoch, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, jobState, stopConfirmed>>

CommitProposal ==
  /\ proposalExists
  /\ ~artifactCommitted
  /\ IF EnforceExactEpochCommit
     THEN (proposalEpoch = liveEpoch /\ proposalPackVer = livePackVersion)
     ELSE TRUE
  /\ artifactCommitted' = TRUE
  /\ committedOnDrift' = (proposalEpoch # liveEpoch \/ proposalPackVer # livePackVersion)
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, artifactTampered, deliveredTampered, jobState, stopConfirmed>>

TamperHandoffOnDisk ==
  /\ artifactCommitted
  /\ ~artifactTampered
  /\ artifactTampered' = TRUE
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, deliveredTampered, jobState, stopConfirmed>>

ReadHandoffByAgent2 ==
  /\ artifactCommitted
  /\ IF EnforceHandoffReadVerify
     THEN ~artifactTampered
     ELSE TRUE
  /\ deliveredTampered' = (deliveredTampered \/ artifactTampered)
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, jobState, stopConfirmed>>

RequestJobStop ==
  /\ jobState = "running"
  /\ jobState' = "stopRequested"
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, stopConfirmed>>

MarkJobStopUnconfirmed ==
  /\ jobState = "stopRequested"
  /\ jobState' = "stopUnconfirmed"
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, stopConfirmed>>

ConfirmJobStop ==
  /\ jobState \in {"stopRequested", "stopUnconfirmed"}
  /\ stopConfirmed' = TRUE
  /\ jobState' = "stopped"
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered>>

LieJobStopped ==
  /\ jobState \in {"running", "stopRequested"}
  /\ ~EnforceHonestStopConfirm
  /\ jobState' = "stopped"
  /\ UNCHANGED <<liveEpoch, livePackVersion, proposalExists, proposalEpoch, proposalPackVer, committedOnDrift, artifactCommitted, artifactTampered, deliveredTampered, stopConfirmed>>

Stutter == UNCHANGED vars

Next ==
  RehearseProposal \/ BumpPolicyEpoch \/ BumpPackVersion \/ CommitProposal
  \/ TamperHandoffOnDisk \/ ReadHandoffByAgent2
  \/ RequestJobStop \/ MarkJobStopUnconfirmed \/ ConfirmJobStop \/ LieJobStopped
  \/ Stutter

Spec == Init /\ [][Next]_vars

NoCommitOnStalePolicyEpoch ==
  ~committedOnDrift

NoDeliveryOfTamperedHandoff ==
  ~deliveredTampered

NoFalseStoppedWithoutConfirm ==
  (jobState = "stopped") => stopConfirmed
====
