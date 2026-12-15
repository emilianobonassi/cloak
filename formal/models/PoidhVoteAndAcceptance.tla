---- MODULE PoidhVoteAndAcceptance ----
(***************************************************************************)
(* Regents Cloak POIDH v3 Open-Bounty Governance, Weighted Voting &        *)
(* Pull-Payment Withdrawal Lifecycle.                                      *)
(*                                                                         *)
(* Code-mapped to:                                                         *)
(*   - core/crates/cloak-core/src/poidh/rpc.rs                             *)
(*     (verify_bounty_on_chain, ever_had_external_contributor,             *)
(*      query_bounty_claims_on_chain, query_pending_withdrawals)           *)
(*   - core/crates/cloak-core/src/poidh/tx.rs                              *)
(*     (verify_live_preconditions: AcceptClaim, SubmitClaimForVote,        *)
(*      VoteClaim, ResolveVote, CancelOpenBounty, Withdraw)                *)
(*   - app/Sources/RegentsCloak/LocalWork/PoidhWorkspaceView.swift         *)
(*                                                                         *)
(* Planted-bug failure modes captured:                                     *)
(*   1. EnforceExternalContribVoteGate = FALSE:                            *)
(*      Calling direct acceptClaim on an open bounty where                 *)
(*      everHadExternalContributor is TRUE (even after contributor exits)  *)
(*      breaks NoDirectAcceptWithExternalContributor.                      *)
(*   2. EnforceDeadlineOrder = FALSE:                                      *)
(*      Calling resolveVote before block.timestamp >= votingDeadline       *)
(*      breaks NoResolveBeforeDeadline.                                    *)
(*   3. EnforceSingleVotePerRound = FALSE:                                 *)
(*      Casting a second vote in the same active voting round breaks       *)
(*      NoDoubleVoteSameRound.                                             *)
(*   4. EnforcePullPaymentWithdraw = FALSE:                                *)
(*      Treating claim acceptance as direct ETH push payout instead of     *)
(*      crediting pendingWithdrawals until explicit withdraw() breaks      *)
(*      NoPayoutWithoutExplicitWithdraw.                                   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  EnforceExternalContribVoteGate,
  EnforceDeadlineOrder,
  EnforceSingleVotePerRound,
  EnforcePullPaymentWithdraw

BountyStates == {"none", "open", "accepted", "canceled"}
ClockPhases == {"idle", "beforeDeadline", "afterDeadline"}

VARIABLES
  bountyState,
  isOpenPool,
  externalPresent,
  everExternalContrib,
  votingActive,
  clockPhase,
  hasVoted,
  voteYes,
  pendingWithdrawal,
  ethPaidOut,
  directAcceptViol,
  earlyResolveViol,
  doubleVoteViol,
  pushPayoutViol

vars == <<
  bountyState, isOpenPool, externalPresent, everExternalContrib,
  votingActive, clockPhase, hasVoted, voteYes, pendingWithdrawal, ethPaidOut,
  directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol
>>

TypeOK ==
  /\ bountyState \in BountyStates
  /\ isOpenPool \in BOOLEAN
  /\ externalPresent \in BOOLEAN
  /\ everExternalContrib \in BOOLEAN
  /\ votingActive \in BOOLEAN
  /\ clockPhase \in ClockPhases
  /\ hasVoted \in BOOLEAN
  /\ voteYes \in BOOLEAN
  /\ pendingWithdrawal \in BOOLEAN
  /\ ethPaidOut \in BOOLEAN
  /\ directAcceptViol \in BOOLEAN
  /\ earlyResolveViol \in BOOLEAN
  /\ doubleVoteViol \in BOOLEAN
  /\ pushPayoutViol \in BOOLEAN

Init ==
  /\ bountyState = "none"
  /\ isOpenPool = FALSE
  /\ externalPresent = FALSE
  /\ everExternalContrib = FALSE
  /\ votingActive = FALSE
  /\ clockPhase = "idle"
  /\ hasVoted = FALSE
  /\ voteYes = FALSE
  /\ pendingWithdrawal = FALSE
  /\ ethPaidOut = FALSE
  /\ directAcceptViol = FALSE
  /\ earlyResolveViol = FALSE
  /\ doubleVoteViol = FALSE
  /\ pushPayoutViol = FALSE

CreateSoloBounty ==
  /\ bountyState = "none"
  /\ bountyState' = "open"
  /\ isOpenPool' = FALSE
  /\ UNCHANGED <<externalPresent, everExternalContrib, votingActive, clockPhase, hasVoted, voteYes, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

CreateOpenBounty ==
  /\ bountyState = "none"
  /\ bountyState' = "open"
  /\ isOpenPool' = TRUE
  /\ UNCHANGED <<externalPresent, everExternalContrib, votingActive, clockPhase, hasVoted, voteYes, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

ExternalContributorJoins ==
  /\ bountyState = "open"
  /\ isOpenPool
  /\ ~votingActive
  /\ ~externalPresent
  /\ externalPresent' = TRUE
  /\ everExternalContrib' = TRUE
  /\ UNCHANGED <<bountyState, isOpenPool, votingActive, clockPhase, hasVoted, voteYes, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

\* Leaving an open pool drops externalPresent but NEVER clears sticky everHadExternalContributor.
ExternalContributorLeaves ==
  /\ bountyState = "open"
  /\ isOpenPool
  /\ ~votingActive
  /\ externalPresent
  /\ externalPresent' = FALSE
  /\ UNCHANGED <<bountyState, isOpenPool, everExternalContrib, votingActive, clockPhase, hasVoted, voteYes, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

DirectAcceptClaim ==
  /\ bountyState = "open"
  /\ ~votingActive
  /\ (EnforceExternalContribVoteGate => ~(isOpenPool /\ everExternalContrib))
  /\ bountyState' = "accepted"
  /\ directAcceptViol' = (directAcceptViol \/ (isOpenPool /\ everExternalContrib))
  /\ IF EnforcePullPaymentWithdraw THEN
       /\ pendingWithdrawal' = TRUE
       /\ UNCHANGED <<ethPaidOut, pushPayoutViol>>
     ELSE
       /\ pendingWithdrawal' = FALSE
       /\ ethPaidOut' = TRUE
       /\ pushPayoutViol' = TRUE
  /\ UNCHANGED <<isOpenPool, externalPresent, everExternalContrib, votingActive, clockPhase, hasVoted, voteYes, earlyResolveViol, doubleVoteViol>>

StartVoteRound ==
  /\ bountyState = "open"
  /\ isOpenPool
  /\ ~votingActive
  /\ votingActive' = TRUE
  /\ clockPhase' = "beforeDeadline"
  /\ hasVoted' = FALSE
  /\ voteYes' = FALSE
  /\ UNCHANGED <<bountyState, isOpenPool, externalPresent, everExternalContrib, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

CastVoteYes ==
  /\ bountyState = "open"
  /\ votingActive
  /\ clockPhase = "beforeDeadline"
  /\ (EnforceSingleVotePerRound => ~hasVoted)
  /\ doubleVoteViol' = (doubleVoteViol \/ hasVoted)
  /\ hasVoted' = TRUE
  /\ voteYes' = TRUE
  /\ UNCHANGED <<bountyState, isOpenPool, externalPresent, everExternalContrib, votingActive, clockPhase, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, pushPayoutViol>>

CastVoteNo ==
  /\ bountyState = "open"
  /\ votingActive
  /\ clockPhase = "beforeDeadline"
  /\ (EnforceSingleVotePerRound => ~hasVoted)
  /\ doubleVoteViol' = (doubleVoteViol \/ hasVoted)
  /\ hasVoted' = TRUE
  /\ voteYes' = FALSE
  /\ UNCHANGED <<bountyState, isOpenPool, externalPresent, everExternalContrib, votingActive, clockPhase, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, pushPayoutViol>>

AdvancePastDeadline ==
  /\ bountyState = "open"
  /\ votingActive
  /\ clockPhase = "beforeDeadline"
  /\ clockPhase' = "afterDeadline"
  /\ UNCHANGED <<bountyState, isOpenPool, externalPresent, everExternalContrib, votingActive, hasVoted, voteYes, pendingWithdrawal, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

ResolveVotePass ==
  /\ bountyState = "open"
  /\ votingActive
  /\ hasVoted
  /\ voteYes
  /\ (EnforceDeadlineOrder => clockPhase = "afterDeadline")
  /\ earlyResolveViol' = (earlyResolveViol \/ clockPhase /= "afterDeadline")
  /\ bountyState' = "accepted"
  /\ votingActive' = FALSE
  /\ clockPhase' = "idle"
  /\ hasVoted' = FALSE
  /\ voteYes' = FALSE
  /\ IF EnforcePullPaymentWithdraw THEN
       /\ pendingWithdrawal' = TRUE
       /\ UNCHANGED <<ethPaidOut, pushPayoutViol>>
     ELSE
       /\ pendingWithdrawal' = FALSE
       /\ ethPaidOut' = TRUE
       /\ pushPayoutViol' = TRUE
  /\ UNCHANGED <<isOpenPool, externalPresent, everExternalContrib, directAcceptViol, doubleVoteViol>>

ResolveVoteReject ==
  /\ bountyState = "open"
  /\ votingActive
  /\ (~hasVoted \/ ~voteYes)
  /\ (EnforceDeadlineOrder => clockPhase = "afterDeadline")
  /\ earlyResolveViol' = (earlyResolveViol \/ clockPhase /= "afterDeadline")
  /\ votingActive' = FALSE
  /\ clockPhase' = "idle"
  /\ hasVoted' = FALSE
  /\ voteYes' = FALSE
  /\ UNCHANGED <<bountyState, isOpenPool, externalPresent, everExternalContrib, pendingWithdrawal, ethPaidOut, directAcceptViol, doubleVoteViol, pushPayoutViol>>

CancelBounty ==
  /\ bountyState = "open"
  /\ ~votingActive
  /\ bountyState' = "canceled"
  /\ pendingWithdrawal' = TRUE
  /\ UNCHANGED <<isOpenPool, externalPresent, everExternalContrib, votingActive, clockPhase, hasVoted, voteYes, ethPaidOut, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

ExplicitWithdraw ==
  /\ pendingWithdrawal
  /\ ~ethPaidOut
  /\ pendingWithdrawal' = FALSE
  /\ ethPaidOut' = TRUE
  /\ UNCHANGED <<bountyState, isOpenPool, externalPresent, everExternalContrib, votingActive, clockPhase, hasVoted, voteYes, directAcceptViol, earlyResolveViol, doubleVoteViol, pushPayoutViol>>

TerminalIdle ==
  /\ bountyState \in {"accepted", "canceled"}
  /\ ~pendingWithdrawal
  /\ UNCHANGED vars

Next ==
  \/ CreateSoloBounty
  \/ CreateOpenBounty
  \/ ExternalContributorJoins
  \/ ExternalContributorLeaves
  \/ DirectAcceptClaim
  \/ StartVoteRound
  \/ CastVoteYes
  \/ CastVoteNo
  \/ AdvancePastDeadline
  \/ ResolveVotePass
  \/ ResolveVoteReject
  \/ CancelBounty
  \/ ExplicitWithdraw
  \/ TerminalIdle

ProgressAction ==
  AdvancePastDeadline \/ ResolveVotePass \/ ResolveVoteReject \/ ExplicitWithdraw

Spec ==
  /\ Init
  /\ [][Next]_vars
  /\ WF_vars(ProgressAction)

\* --- Safety Invariants ---

NoDirectAcceptWithExternalContributor ==
  ~directAcceptViol

NoResolveBeforeDeadline ==
  ~earlyResolveViol

NoDoubleVoteSameRound ==
  ~doubleVoteViol

NoPayoutWithoutExplicitWithdraw ==
  ~pushPayoutViol /\ (ethPaidOut => ~pendingWithdrawal)

\* --- Liveness Properties ---

ActiveVoteEventuallyResolves ==
  [](votingActive => <>(~votingActive))

PendingWithdrawalEventuallyWithdrawable ==
  [](pendingWithdrawal => <>(ethPaidOut /\ ~pendingWithdrawal))
====
