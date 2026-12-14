---- MODULE PoidhReadAndIsolation ----
\* POIDH read token isolation (A -> Cancel -> A), unavailable detail cache poisoning,
\* isolated Chat draft context exclusion, and ExternalBrowserConfirmSheet gate.
EXTENDS Naturals

CONSTANTS EnforceContextIsolation, EnforceReadToken, EnforceUnavailablePoison, EnforceBrowserConfirm

DetailStates == {"none", "loaded", "unavailable"}

VARIABLES
  draftIsolated, localContextInjected, isolationViol,
  activeToken, staleInFlight, staleOverwriteViol,
  detailState, briefEnabled, resurrectViol,
  confirmPromptOpen, browserOpened, clearnetViol

vars == <<
  draftIsolated, localContextInjected, isolationViol,
  activeToken, staleInFlight, staleOverwriteViol,
  detailState, briefEnabled, resurrectViol,
  confirmPromptOpen, browserOpened, clearnetViol
>>

TypeOK ==
  /\ draftIsolated \in BOOLEAN /\ localContextInjected \in BOOLEAN /\ isolationViol \in BOOLEAN
  /\ activeToken \in 0..2 /\ staleInFlight \in BOOLEAN /\ staleOverwriteViol \in BOOLEAN
  /\ detailState \in DetailStates /\ briefEnabled \in BOOLEAN /\ resurrectViol \in BOOLEAN
  /\ confirmPromptOpen \in BOOLEAN /\ browserOpened \in BOOLEAN /\ clearnetViol \in BOOLEAN

Init ==
  /\ draftIsolated = FALSE /\ localContextInjected = FALSE /\ isolationViol = FALSE
  /\ activeToken = 0 /\ staleInFlight = FALSE /\ staleOverwriteViol = FALSE
  /\ detailState = "none" /\ briefEnabled = FALSE /\ resurrectViol = FALSE
  /\ confirmPromptOpen = FALSE /\ browserOpened = FALSE /\ clearnetViol = FALSE

StartRead1 ==
  /\ activeToken = 0 /\ ~staleInFlight
  /\ activeToken' = 1
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

CancelAndStartRead2 ==
  /\ activeToken = 1
  /\ activeToken' = 2 /\ staleInFlight' = TRUE
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, staleOverwriteViol, detailState, briefEnabled, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

StaleRead1Completes ==
  /\ staleInFlight
  /\ staleInFlight' = FALSE
  /\ IF EnforceReadToken THEN UNCHANGED <<activeToken, staleOverwriteViol>>
     ELSE /\ activeToken' = 0 /\ staleOverwriteViol' = TRUE
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, detailState, briefEnabled, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

FinishRead2 ==
  /\ activeToken = 2
  /\ activeToken' = 0
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

LoadDetailOk ==
  /\ detailState /= "loaded"
  /\ detailState' = "loaded" /\ briefEnabled' = TRUE
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

DetailRefreshUnavailable ==
  /\ detailState = "loaded"
  /\ detailState' = "unavailable" /\ briefEnabled' = FALSE
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

RecentRefreshAfterUnavailable ==
  /\ detailState = "unavailable"
  /\ IF EnforceUnavailablePoison THEN UNCHANGED <<detailState, briefEnabled, resurrectViol>>
     ELSE /\ briefEnabled' = TRUE /\ resurrectViol' = TRUE /\ UNCHANGED detailState
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, confirmPromptOpen, browserOpened, clearnetViol>>

OpenIsolatedDraft ==
  /\ briefEnabled /\ ~draftIsolated
  /\ draftIsolated' = TRUE
  /\ UNCHANGED <<localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

SendIsolatedTurn ==
  /\ draftIsolated /\ ~localContextInjected
  /\ IF EnforceContextIsolation THEN UNCHANGED <<localContextInjected, isolationViol>>
     ELSE /\ localContextInjected' = TRUE /\ isolationViol' = TRUE
  /\ UNCHANGED <<draftIsolated, activeToken, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol, confirmPromptOpen, browserOpened, clearnetViol>>

ClickExternalLink ==
  /\ ~confirmPromptOpen /\ ~browserOpened
  /\ IF EnforceBrowserConfirm THEN
       /\ confirmPromptOpen' = TRUE /\ UNCHANGED <<browserOpened, clearnetViol>>
     ELSE
       /\ browserOpened' = TRUE /\ clearnetViol' = TRUE /\ UNCHANGED confirmPromptOpen
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol>>

ConfirmExternalLink ==
  /\ confirmPromptOpen
  /\ confirmPromptOpen' = FALSE /\ browserOpened' = TRUE
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol, clearnetViol>>

CancelExternalLink ==
  /\ confirmPromptOpen
  /\ confirmPromptOpen' = FALSE
  /\ UNCHANGED <<draftIsolated, localContextInjected, isolationViol, activeToken, staleInFlight, staleOverwriteViol, detailState, briefEnabled, resurrectViol, browserOpened, clearnetViol>>

Next ==
  \/ StartRead1 \/ CancelAndStartRead2 \/ StaleRead1Completes \/ FinishRead2
  \/ LoadDetailOk \/ DetailRefreshUnavailable \/ RecentRefreshAfterUnavailable
  \/ OpenIsolatedDraft \/ SendIsolatedTurn
  \/ ClickExternalLink \/ ConfirmExternalLink \/ CancelExternalLink

Spec == Init /\ [][Next]_vars

NoLocalContextLeakToIsolatedDraft == ~isolationViol /\ (draftIsolated => ~localContextInjected)
NoStaleReadOverwrite == ~staleOverwriteViol
NoUnavailableDetailDraftingResurrection == ~resurrectViol /\ (detailState = "unavailable" => ~briefEnabled)
NoClearnetOpenWithoutConfirm == ~clearnetViol
====
